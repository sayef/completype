//! Versioned databases: named indexes over segment files, committed optimistically through
//! create-only manifest writes, with rebase on conflict, cleanup and leases.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{Error, Load, Store};

/// Log target, kept from when this code lived in completype.
const TARGET: &str = "completype::database";

/// The namespace a transaction writes to unless told otherwise.
pub const DEFAULT_NAMESPACE: &str = "default";

const VERSIONS: &str = "_versions";
const SEGMENTS: &str = "segments";
const LOCKS: &str = "_locks";

/// Level of a segment written by an overwrite or a full compaction; tiered compaction skips it.
pub const BASE_LEVEL: u32 = 255;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SegmentRef {
    pub id: String,
    pub key: String,
    pub level: u32,
    pub documents: u64,
    pub deletes: u64,
    /// Size of the segment file.
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct IndexEntry {
    pub max_score: f64,
    /// Oldest first.
    pub segments: Vec<SegmentRef>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
}

/// Index metadata key naming the segment format; absent means [`COMPLETION`].
pub const KIND: &str = "kind";
/// The format of completype's autocompletion segments.
pub const COMPLETION: &str = "completion";

impl IndexEntry {
    /// The segment format of this index, from its [`KIND`] metadata.
    pub fn kind(&self) -> &str {
        self.metadata.get(KIND).map_or(COMPLETION, String::as_str)
    }

    fn new(max_score: f64) -> Self {
        Self {
            max_score,
            segments: Vec::new(),
            metadata: BTreeMap::new(),
        }
    }
}

/// Indexes of one namespace by name.
pub type Indexes = BTreeMap<String, IndexEntry>;

/// The full state of a database at one version. Version 0 is the empty database and has no file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Manifest {
    pub version: u64,
    pub parent: Option<u64>,
    pub timestamp_ms: u64,
    /// Namespaces by name; none is empty.
    #[serde(default)]
    pub namespaces: BTreeMap<String, Indexes>,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
    /// Unique to the commit that wrote this version, so a writer can recognise its own write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_id: Option<String>,
}

impl Manifest {
    pub fn index(&self, namespace: &str, name: &str) -> Option<&IndexEntry> {
        self.namespaces.get(namespace)?.get(name)
    }

    /// Index names of `namespace`, sorted; empty if it does not exist.
    pub fn index_names(&self, namespace: &str) -> Vec<String> {
        self.namespaces
            .get(namespace)
            .map(|n| n.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Every index as `(namespace, name, entry)`.
    pub fn entries(&self) -> impl Iterator<Item = (&str, &str, &IndexEntry)> {
        self.namespaces.iter().flat_map(|(namespace, indexes)| {
            indexes
                .iter()
                .map(move |(name, entry)| (namespace.as_str(), name.as_str(), entry))
        })
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("manifest serialises")
    }

    pub fn from_json(data: &[u8]) -> Result<Self, Error> {
        serde_json::from_slice(data).map_err(|e| Error::Corrupt(format!("invalid manifest: {e}")))
    }
}

#[doc(hidden)]
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn version_key(version: u64) -> String {
    format!("{VERSIONS}/{version:020}.json")
}

fn parse_version(key: &str) -> Option<u64> {
    key.strip_prefix(VERSIONS)?
        .strip_prefix('/')?
        .strip_suffix(".json")?
        .parse()
        .ok()
}

/// Namespace and index names: 1 to 128 ASCII letters, digits, `.`, `_` or `-`.
pub fn validate_name(what: &str, name: &str) -> Result<(), Error> {
    let valid = (1..=128).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !valid {
        return Err(Error::input(format!(
            "{what} name {name:?} must be 1 to 128 letters, digits, '.', '_' or '-'"
        )));
    }
    Ok(())
}

/// Named indexes in named namespaces, stored under one store prefix.
#[derive(Clone, Debug)]
pub struct Database {
    store: Store,
}

impl Database {
    pub fn new(store: Store) -> Self {
        Self { store }
    }

    pub async fn open<K: Into<String>, V: Into<String>>(
        url: &str,
        options: impl IntoIterator<Item = (K, V)>,
    ) -> Result<Self, Error> {
        Ok(Self::new(Store::open_with(url, options).await?))
    }

    /// Tags every object this database writes, e.g. to select bucket lifecycle rules.
    pub fn with_tags<K: AsRef<str>, V: AsRef<str>>(
        self,
        tags: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        Self {
            store: self.store.with_tags(tags),
        }
    }

    /// Caches downloaded segments in `dir` and memory-maps them.
    pub fn with_cache_dir(self, dir: impl AsRef<std::path::Path>) -> Result<Self, Error> {
        Ok(Self {
            store: self.store.with_cache_dir(dir)?,
        })
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Committed versions, ascending.
    pub async fn versions(&self) -> Result<Vec<u64>, Error> {
        let objects = self.store.list_objects(VERSIONS).await?;
        let mut versions: Vec<u64> = objects
            .iter()
            .filter_map(|o| parse_version(&o.key))
            .collect();
        versions.sort_unstable();
        Ok(versions)
    }

    /// The newest version above `after`, if any. Lists only keys after it, so polling stays cheap.
    pub async fn latest_version_after(&self, after: u64) -> Result<Option<u64>, Error> {
        let objects = self
            .store
            .list_objects_after(VERSIONS, &version_key(after))
            .await?;
        Ok(objects
            .iter()
            .filter_map(|o| parse_version(&o.key))
            .filter(|&v| v > after)
            .max())
    }

    pub async fn latest_version(&self) -> Result<u64, Error> {
        Ok(self.latest_version_after(0).await?.unwrap_or(0))
    }

    pub async fn manifest(&self, version: u64) -> Result<Manifest, Error> {
        if version == 0 {
            return Ok(Manifest::default());
        }
        let manifest = Manifest::from_json(&self.store.get(&version_key(version)).await?)?;
        if manifest.version != version {
            return Err(Error::Corrupt(format!(
                "manifest {version} claims version {}",
                manifest.version
            )));
        }
        Ok(manifest)
    }

    pub async fn latest(&self) -> Result<Manifest, Error> {
        self.manifest(self.latest_version().await?).await
    }

    /// A transaction against the latest version, writing to the default namespace.
    pub async fn begin(&self) -> Result<Transaction, Error> {
        Ok(self.transaction(self.latest().await?))
    }

    /// A transaction against `read`; commits made since are rebased over where that is safe.
    pub fn transaction(&self, read: Manifest) -> Transaction {
        Transaction {
            database: self.clone(),
            namespace: DEFAULT_NAMESPACE.to_owned(),
            read,
            ops: Vec::new(),
            strict: false,
            max_retries: 32,
            invalid: None,
        }
    }

    /// Segment files are never overwritten, so cached copies are used without a round trip.
    pub async fn load<T: Load>(&self, segment: &SegmentRef) -> Result<T, Error> {
        self.store
            .load_immutable(&segment.key, (segment.bytes > 0).then_some(segment.bytes))
            .await
    }

    /// Deletes old manifests, segment files no retained manifest references, and stale probes.
    ///
    /// Only objects older than `policy.older_than` by the store's clock are touched, which protects
    /// lagging readers and uploads of transactions that have not committed yet.
    pub async fn cleanup(&self, policy: &CleanupPolicy) -> Result<CleanupStats, Error> {
        let cutoff = self.store.now_ms().await? - policy.older_than.as_millis() as i64;
        let mut versions: Vec<(u64, i64)> = self
            .store
            .list_objects(VERSIONS)
            .await?
            .into_iter()
            .filter_map(|o| parse_version(&o.key).map(|v| (v, o.modified_ms)))
            .collect();
        versions.sort_unstable();
        let keep_from = versions.len().saturating_sub(policy.keep_versions.max(1));
        let (old, recent) = versions.split_at(keep_from);
        let (removable, kept_old): (Vec<_>, Vec<_>) =
            old.iter().partition(|(_, modified)| *modified <= cutoff);

        let mut referenced = std::collections::HashSet::new();
        for &(version, _) in kept_old.iter().chain(recent) {
            let manifest = self.manifest(version).await?;
            referenced.extend(
                manifest
                    .entries()
                    .flat_map(|(_, _, e)| e.segments.iter().map(|s| s.key.clone())),
            );
        }
        let mut stats = CleanupStats::default();
        for &(version, _) in &removable {
            self.store.delete(&version_key(version)).await?;
            stats.versions_removed += 1;
        }
        for object in self.store.list_objects(SEGMENTS).await? {
            if object.modified_ms <= cutoff && !referenced.contains(&object.key) {
                self.store.delete(&object.key).await?;
                stats.segments_removed += 1;
                stats.bytes_removed += object.size;
            }
        }
        // Probe objects outlive a process that stopped between writing and deleting them.
        for prefix in ["_probe", "_clock"] {
            for object in self.store.list_objects(prefix).await? {
                if object.modified_ms <= cutoff {
                    self.store.delete(&object.key).await?;
                }
            }
        }
        tracing::info!(
            target: TARGET,
            versions = stats.versions_removed,
            segments = stats.segments_removed,
            bytes = stats.bytes_removed,
            "cleaned up"
        );
        Ok(stats)
    }

    /// Takes the lease `name` if it is free, released or expired. Returns `None` while someone
    /// else holds it.
    pub async fn acquire_lease(
        &self,
        name: &str,
        owner: &str,
        ttl: Duration,
    ) -> Result<Option<Lease>, Error> {
        let prefix = format!("{LOCKS}/{name}");
        let current = self
            .store
            .list_objects(&prefix)
            .await?
            .into_iter()
            .filter_map(|o| Some((parse_generation(&prefix, &o.key)?, o.modified_ms)))
            .max();
        if let Some((generation, modified_ms)) = current {
            match self.store.get(&lease_key(&prefix, generation)).await {
                Ok(data) => {
                    let record: LeaseRecord = serde_json::from_slice(&data)
                        .map_err(|e| Error::Corrupt(format!("invalid lease: {e}")))?;
                    let live = match record.ttl_ms {
                        _ if record.released => false,
                        // The store's clock, so a holder or taker with a fast clock cannot cut it short.
                        Some(ttl) => self.store.now_ms().await? < modified_ms + ttl as i64,
                        None => record.expires_at_ms > now_ms(),
                    };
                    if live {
                        return Ok(None);
                    }
                }
                // A newer generation replaced it meanwhile; let the caller retry later.
                Err(Error::NotFound(_)) => return Ok(None),
                Err(e) => return Err(e),
            }
        }
        let mut lease = Lease {
            store: self.store.clone(),
            prefix,
            owner: owner.to_owned(),
            generation: current.map_or(0, |(generation, _)| generation),
            expires_at_ms: 0,
        };
        Ok(lease.advance(ttl, false).await?.then_some(lease))
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct CompactionPolicy {
    /// Merge this many consecutive segments of one level into one of the next level.
    pub fanout: usize,
    /// Above this many segments, and with no tiered merge available, merge everything into one base.
    pub max_segments: usize,
    /// Above this fraction of superseded or deleted documents, merge everything into one base.
    pub max_hidden_fraction: f64,
}

setters!(CompactionPolicy {
    fanout: usize,
    max_segments: usize,
    max_hidden_fraction: f64,
});

impl Default for CompactionPolicy {
    fn default() -> Self {
        Self {
            fanout: 4,
            max_segments: 16,
            max_hidden_fraction: 0.25,
        }
    }
}

impl CompactionPolicy {
    /// The lowest-level run of at least `fanout` consecutive same-level segments.
    #[doc(hidden)]
    pub fn tiered_run(&self, segments: &[SegmentRef]) -> Option<(usize, usize, u32)> {
        let mut best: Option<(usize, usize, u32)> = None;
        let mut start = 0;
        while start < segments.len() {
            let level = segments[start].level;
            let end = start
                + segments[start..]
                    .iter()
                    .take_while(|s| s.level == level)
                    .count();
            if level < BASE_LEVEL
                && end - start >= self.fanout.max(2)
                && best.is_none_or(|b| level < b.2)
            {
                best = Some((start, end, level + 1));
            }
            start = end;
        }
        best
    }
}

#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct CleanupPolicy {
    /// Newest versions always kept, at least one.
    pub keep_versions: usize,
    pub older_than: Duration,
}

setters!(CleanupPolicy {
    keep_versions: usize,
    older_than: std::time::Duration,
});

impl Default for CleanupPolicy {
    fn default() -> Self {
        Self {
            keep_versions: 10,
            older_than: Duration::from_secs(3600),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CleanupStats {
    pub versions_removed: usize,
    pub segments_removed: usize,
    pub bytes_removed: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    namespace: String,
    index: String,
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} in namespace {}", self.index, self.namespace)
    }
}

enum Op {
    Append {
        target: Target,
        segment: Arc<dyn SegmentData>,
    },
    Overwrite {
        target: Target,
        segment: Arc<dyn SegmentData>,
    },
    Replace {
        target: Target,
        remove: Vec<String>,
        segment: Arc<dyn SegmentData>,
        level: u32,
    },
    Drop {
        target: Target,
    },
    MaxScore {
        target: Target,
        max_score: f64,
    },
    IndexMetadata {
        target: Target,
        key: String,
        value: Option<String>,
    },
    /// Refuses to commit if metadata `key` holds a higher generation, then records ours.
    Fence {
        key: String,
        generation: u64,
    },
    /// Refuses to commit if metadata `key` (a JSON list) already holds one of `ids`, then sets it
    /// to `keep` plus `ids`.
    Claim {
        key: String,
        ids: Vec<String>,
        keep: Vec<String>,
    },
    Metadata {
        key: String,
        value: Option<String>,
    },
}

impl Op {
    fn target(&self) -> Option<&Target> {
        match self {
            Op::Append { target, .. }
            | Op::Overwrite { target, .. }
            | Op::Replace { target, .. }
            | Op::Drop { target }
            | Op::MaxScore { target, .. }
            | Op::IndexMetadata { target, .. } => Some(target),
            Op::Metadata { .. } | Op::Fence { .. } | Op::Claim { .. } => None,
        }
    }

    fn segment(&self) -> Option<&Arc<dyn SegmentData>> {
        match self {
            Op::Append { segment, .. }
            | Op::Overwrite { segment, .. }
            | Op::Replace { segment, .. } => Some(segment),
            _ => None,
        }
    }
}

/// A segment to upload: its encoded bytes and what the manifest records about it.
pub trait SegmentData: Send + Sync {
    fn to_bytes(&self) -> Vec<u8>;
    fn documents(&self) -> u64;
    /// Deletions of documents in older segments that this segment carries.
    fn deletes(&self) -> u64;
    /// The segment format, recorded as the index's [`KIND`] metadata.
    fn kind(&self) -> &str {
        COMPLETION
    }

    /// Score scale for an index that starts with this segment; 0 when the format has none.
    fn max_score(&self) -> Result<f64, Error> {
        Ok(0.0)
    }
}

/// Changes staged against one manifest and committed together.
///
/// Index operations write to the transaction's namespace, or to another through
/// [`Transaction::namespace`]. On a concurrent commit, appends, drops and metadata rebase onto the
/// newer version; overwrites, and everything in strict mode, fail with [`Error::Conflict`] if an
/// index they touch changed.
pub struct Transaction {
    database: Database,
    namespace: String,
    read: Manifest,
    ops: Vec<Op>,
    strict: bool,
    max_retries: usize,
    invalid: Option<Error>,
}

/// Index operations of a [`Transaction`] in one namespace.
pub struct NamespaceTransaction<'a> {
    txn: &'a mut Transaction,
    namespace: String,
}

impl NamespaceTransaction<'_> {
    fn target(&mut self, index: &str) -> Target {
        if self.txn.invalid.is_none() {
            self.txn.invalid = validate_name("index", index).err();
        }
        Target {
            namespace: self.namespace.clone(),
            index: index.to_owned(),
        }
    }

    /// Adds a segment on top of `index`, creating the index if needed.
    pub fn append(&mut self, index: &str, segment: Arc<dyn SegmentData>) -> &mut Self {
        let target = self.target(index);
        self.txn.ops.push(Op::Append { target, segment });
        self
    }

    /// Replaces all segments of `index` with one.
    pub fn overwrite(&mut self, index: &str, segment: Arc<dyn SegmentData>) -> &mut Self {
        let target = self.target(index);
        self.txn.ops.push(Op::Overwrite { target, segment });
        self
    }

    /// Replaces the consecutive segments `remove` of `index` with `segment` at `level`; fails with
    /// [`Error::Conflict`] if they are no longer consecutive in the index.
    pub fn replace(
        &mut self,
        index: &str,
        remove: Vec<String>,
        segment: Arc<dyn SegmentData>,
        level: u32,
    ) -> &mut Self {
        let target = self.target(index);
        self.txn.ops.push(Op::Replace {
            target,
            remove,
            segment,
            level,
        });
        self
    }

    pub fn drop_index(&mut self, index: &str) -> &mut Self {
        let target = self.target(index);
        self.txn.ops.push(Op::Drop { target });
        self
    }

    /// Pins `index`'s score normalisation. New indexes otherwise estimate it from their first segment.
    pub fn set_max_score(&mut self, index: &str, max_score: f64) -> &mut Self {
        let target = self.target(index);
        self.txn.ops.push(Op::MaxScore { target, max_score });
        self
    }

    /// Sets or, with `None`, removes metadata `key` of `index`.
    pub fn set_index_metadata(&mut self, index: &str, key: &str, value: Option<&str>) -> &mut Self {
        let target = self.target(index);
        self.txn.ops.push(Op::IndexMetadata {
            target,
            key: key.to_owned(),
            value: value.map(str::to_owned),
        });
        self
    }
}

impl Transaction {
    fn here(&mut self) -> NamespaceTransaction<'_> {
        let namespace = self.namespace.clone();
        NamespaceTransaction {
            txn: self,
            namespace,
        }
    }

    /// Adds a segment on top of `index` in the transaction's namespace, creating it if needed.
    pub fn append(&mut self, index: &str, segment: Arc<dyn SegmentData>) -> &mut Self {
        self.here().append(index, segment);
        self
    }

    /// Replaces all segments of `index` with one.
    pub fn overwrite(&mut self, index: &str, segment: Arc<dyn SegmentData>) -> &mut Self {
        self.here().overwrite(index, segment);
        self
    }

    pub fn drop_index(&mut self, index: &str) -> &mut Self {
        self.here().drop_index(index);
        self
    }

    pub fn set_max_score(&mut self, index: &str, max_score: f64) -> &mut Self {
        self.here().set_max_score(index, max_score);
        self
    }

    pub fn set_index_metadata(&mut self, index: &str, key: &str, value: Option<&str>) -> &mut Self {
        self.here().set_index_metadata(index, key, value);
        self
    }

    /// Makes `name` the namespace index operations on the transaction itself write to.
    pub fn with_default_namespace(mut self, name: &str) -> Self {
        if self.invalid.is_none() {
            self.invalid = validate_name("namespace", name).err();
        }
        self.namespace = name.to_owned();
        self
    }

    /// The version this transaction reads.
    pub fn read(&self) -> &Manifest {
        &self.read
    }

    pub fn database(&self) -> &Database {
        &self.database
    }
}

impl Transaction {
    /// Whether nothing is staged; committing would still make a new version.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn read_version(&self) -> u64 {
        self.read.version
    }

    /// The namespace index operations on the transaction itself write to.
    pub fn default_namespace(&self) -> &str {
        &self.namespace
    }

    /// Index operations in namespace `name`, committed with the rest of this transaction.
    pub fn namespace(&mut self, name: &str) -> NamespaceTransaction<'_> {
        if self.invalid.is_none() {
            self.invalid = validate_name("namespace", name).err();
        }
        NamespaceTransaction {
            txn: self,
            namespace: name.to_owned(),
        }
    }

    /// Fences this commit with a lease `generation`: it fails with [`Error::Conflict`] once a
    /// commit with a higher generation for `key` has landed.
    pub fn fence(&mut self, key: &str, generation: u64) -> &mut Self {
        self.ops.push(Op::Fence {
            key: key.to_owned(),
            generation,
        });
        self
    }

    #[doc(hidden)]
    pub fn claim(&mut self, key: &str, ids: Vec<String>, keep: Vec<String>) -> &mut Self {
        self.ops.push(Op::Claim {
            key: key.to_owned(),
            ids,
            keep,
        });
        self
    }

    pub fn set_metadata(&mut self, key: &str, value: Option<&str>) -> &mut Self {
        self.ops.push(Op::Metadata {
            key: key.to_owned(),
            value: value.map(str::to_owned),
        });
        self
    }

    /// Fail instead of rebasing when any touched index changed since the read version.
    pub fn strict(&mut self, strict: bool) -> &mut Self {
        self.strict = strict;
        self
    }

    /// Retries of the create-only manifest write before giving up with [`Error::Conflict`].
    pub fn max_retries(&mut self, retries: usize) -> &mut Self {
        self.max_retries = retries;
        self
    }

    /// Uploads the new segments, then commits the next version with a create-only write.
    pub async fn commit(self) -> Result<Manifest, Error> {
        self.commit_with_attempts()
            .await
            .map(|(manifest, _)| manifest)
    }

    /// Like [`Transaction::commit`], also returning how many manifest writes it took.
    pub async fn commit_with_attempts(mut self) -> Result<(Manifest, usize), Error> {
        if let Some(error) = self.invalid.take() {
            return Err(error);
        }
        for op in &self.ops {
            if let Op::MaxScore { max_score, .. } = op {
                if !(max_score.is_finite() && *max_score > 0.0) {
                    return Err(Error::input("max_score must be positive and finite"));
                }
            }
        }
        let store = &self.database.store;
        store.check_create_only().await?;
        let mut refs = Vec::with_capacity(self.ops.len());
        for op in &self.ops {
            let Some(segment) = op.segment() else {
                refs.push(None);
                continue;
            };
            let id = uuid::Uuid::new_v4().simple().to_string();
            let key = format!("{SEGMENTS}/{id}.seg");
            let data = segment.to_bytes();
            let bytes = data.len() as u64;
            store.put(&key, data).await?;
            let level = match op {
                Op::Replace { level, .. } => *level,
                Op::Overwrite { .. } => BASE_LEVEL,
                _ => 0,
            };
            let reference = SegmentRef {
                id,
                key,
                level,
                documents: segment.documents(),
                deletes: segment.deletes(),
                bytes,
            };
            refs.push(Some(reference));
        }

        let commit_id = uuid::Uuid::new_v4().simple().to_string();
        // Versions written with an unknown outcome, until read back.
        let mut uncertain: Vec<u64> = Vec::new();
        let mut latest = self.read.clone();
        for attempt in 0..=self.max_retries {
            if attempt > 0 {
                crate::backoff(attempt).await;
            }
            if let Some(ours) = self.landed(&mut uncertain, &commit_id).await? {
                return Ok((ours, attempt));
            }
            match self.refresh(&mut latest).await {
                Err(e) if !uncertain.is_empty() => {
                    return Err(Error::OutcomeUnknown(format!(
                        "version {} could not be read back: {e}",
                        uncertain[0]
                    )))
                }
                result => result?,
            }
            self.check_conflicts(&latest)?;
            let mut next = self.apply(&latest, &refs)?;
            next.commit_id = Some(commit_id.clone());
            match store
                .put_unique_if_absent(&version_key(next.version), next.to_json().into_bytes())
                .await
            {
                Ok(true) => {
                    tracing::info!(
                        target: TARGET,
                        version = next.version,
                        attempts = attempt + 1,
                        segments = refs.iter().flatten().count(),
                        "committed"
                    );
                    return Ok((next, attempt + 1));
                }
                Ok(false) => {}
                Err(e) if ambiguous(&e) => {
                    tracing::warn!(target: TARGET, version = next.version, error = %e, "manifest write outcome unknown");
                    uncertain.push(next.version);
                }
                Err(e) => return Err(e),
            }
        }
        if let Some(ours) = self.landed(&mut uncertain, &commit_id).await? {
            return Ok((ours, self.max_retries + 1));
        }
        if let Some(version) = uncertain.first() {
            return Err(Error::OutcomeUnknown(format!(
                "version {version} may still be written by this commit"
            )));
        }
        tracing::warn!(
            target: TARGET,
            attempts = self.max_retries + 1,
            "commit gave up under contention"
        );
        Err(Error::Conflict(format!(
            "gave up after {} concurrent commits",
            self.max_retries + 1
        )))
    }

    /// Moves `latest` to the newest version, if there is a newer one.
    async fn refresh(&self, latest: &mut Manifest) -> Result<(), Error> {
        if let Some(version) = self.database.latest_version_after(latest.version).await? {
            *latest = self.database.manifest(version).await?;
        }
        Ok(())
    }

    /// Reads back `uncertain` versions: the one this commit wrote, if any landed. Versions found
    /// written by others are dropped; ones still missing stay.
    async fn landed(
        &self,
        uncertain: &mut Vec<u64>,
        commit_id: &str,
    ) -> Result<Option<Manifest>, Error> {
        let mut index = 0;
        while index < uncertain.len() {
            let version = uncertain[index];
            let mut read = None;
            for attempt in 0..OUTCOME_READS {
                if attempt > 0 {
                    crate::backoff(attempt).await;
                }
                match self.database.manifest(version).await {
                    Ok(manifest) => {
                        read = Some(Some(manifest));
                        break;
                    }
                    Err(Error::NotFound(_)) => {
                        read = Some(None);
                        break;
                    }
                    Err(e) => {
                        tracing::warn!(target: TARGET, version, error = %e, "reading back a manifest")
                    }
                }
            }
            match read {
                None => {
                    return Err(Error::OutcomeUnknown(format!(
                        "version {version} could not be read back"
                    )))
                }
                Some(Some(manifest)) if manifest.commit_id.as_deref() == Some(commit_id) => {
                    tracing::info!(target: TARGET, version, "commit found landed after an ambiguous write");
                    return Ok(Some(manifest));
                }
                Some(Some(_)) => {
                    uncertain.remove(index);
                }
                Some(None) => index += 1,
            }
        }
        Ok(None)
    }

    fn check_conflicts(&self, latest: &Manifest) -> Result<(), Error> {
        for op in &self.ops {
            match op {
                Op::Fence { key, generation } => {
                    let current = latest
                        .metadata
                        .get(key)
                        .and_then(|v| v.parse::<u64>().ok())
                        .unwrap_or(0);
                    if current > *generation {
                        return Err(Error::Conflict(format!(
                            "{key} is held by a newer generation {current}"
                        )));
                    }
                }
                Op::Claim { key, ids, .. }
                    if claimed(latest, key).iter().any(|c| ids.contains(c)) =>
                {
                    return Err(Error::Conflict(format!("{key} already applied")));
                }
                _ => {}
            }
            let Some(index) = op.target() else { continue };
            let entry = |m: &Manifest| m.index(&index.namespace, &index.index).cloned();
            let changed = entry(&self.read) != entry(latest);
            match op {
                Op::Replace { remove, .. } => {
                    let current = latest
                        .index(&index.namespace, &index.index)
                        .map_or(&[][..], |e| &e.segments[..]);
                    if find_run(current, remove).is_none() {
                        return Err(Error::Conflict(format!(
                            "segments of {index} being replaced changed"
                        )));
                    }
                }
                _ if changed && (self.strict || matches!(op, Op::Overwrite { .. })) => {
                    return Err(Error::Conflict(format!(
                        "{index} {} {}",
                        crate::CHANGED_SINCE,
                        self.read.version
                    )));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn apply(&self, latest: &Manifest, refs: &[Option<SegmentRef>]) -> Result<Manifest, Error> {
        let mut next = latest.clone();
        next.version = latest.version + 1;
        next.parent = (latest.version > 0).then_some(latest.version);
        next.timestamp_ms = now_ms();
        for (op, staged) in self.ops.iter().zip(refs) {
            let staged = staged.as_ref();
            match op {
                Op::Append { target, segment } => {
                    let reference = staged.unwrap();
                    let entry = entry_mut(&mut next, target);
                    match_kind(entry, segment.kind(), target)?;
                    // An index without segments and a pinned max_score takes it from its first.
                    if entry.segments.is_empty() && entry.max_score == 0.0 {
                        entry.max_score = segment.max_score()?;
                    }
                    // The first segment of an index is its base.
                    let level = if entry.segments.is_empty() {
                        BASE_LEVEL
                    } else {
                        reference.level
                    };
                    entry.segments.push(SegmentRef {
                        level,
                        ..reference.clone()
                    });
                }
                Op::Overwrite { target, segment } => {
                    let reference = staged.unwrap();
                    let entry = entry_mut(&mut next, target);
                    match_kind(entry, segment.kind(), target)?;
                    if entry.max_score == 0.0 {
                        entry.max_score = segment.max_score()?;
                    }
                    entry.segments = vec![reference.clone()];
                }
                Op::Replace {
                    target,
                    remove,
                    segment,
                    ..
                } => {
                    let reference = staged.unwrap();
                    let entry = next
                        .namespaces
                        .get_mut(&target.namespace)
                        .and_then(|n| n.get_mut(&target.index))
                        .ok_or_else(|| Error::Conflict(format!("{target} was dropped")))?;
                    match_kind(entry, segment.kind(), target)?;
                    let start = find_run(&entry.segments, remove).ok_or_else(|| {
                        Error::Conflict(format!("segments of {target} being replaced changed"))
                    })?;
                    entry
                        .segments
                        .splice(start..start + remove.len(), [reference.clone()]);
                }
                Op::Drop { target } => {
                    if let Some(indexes) = next.namespaces.get_mut(&target.namespace) {
                        indexes.remove(&target.index);
                        if indexes.is_empty() {
                            next.namespaces.remove(&target.namespace);
                        }
                    }
                }
                Op::MaxScore { target, max_score } => {
                    entry_mut(&mut next, target).max_score = *max_score;
                }
                Op::IndexMetadata { target, key, value } => {
                    let metadata = &mut entry_mut(&mut next, target).metadata;
                    match value {
                        Some(value) => metadata.insert(key.clone(), value.clone()),
                        None => metadata.remove(key),
                    };
                }
                Op::Fence { key, generation } => {
                    next.metadata.insert(key.clone(), generation.to_string());
                }
                Op::Claim { key, ids, keep } => {
                    let all: Vec<&String> = keep.iter().chain(ids).collect();
                    next.metadata.insert(
                        key.clone(),
                        serde_json::to_string(&all).expect("ids serialise"),
                    );
                }
                Op::Metadata { key, value } => match value {
                    Some(value) => {
                        next.metadata.insert(key.clone(), value.clone());
                    }
                    None => {
                        next.metadata.remove(key);
                    }
                },
            }
        }
        Ok(next)
    }
}

/// Records `kind` on an index without segments; fails if the index holds another format.
fn match_kind(entry: &mut IndexEntry, kind: &str, target: &Target) -> Result<(), Error> {
    if entry.segments.is_empty() && !entry.metadata.contains_key(KIND) {
        if kind != COMPLETION {
            entry.metadata.insert(KIND.to_owned(), kind.to_owned());
        }
        return Ok(());
    }
    if entry.kind() != kind {
        return Err(Error::input(format!(
            "{target} holds {} segments, not {kind}",
            entry.kind()
        )));
    }
    Ok(())
}

/// The entry of `target`, created empty if missing.
fn entry_mut<'a>(manifest: &'a mut Manifest, target: &Target) -> &'a mut IndexEntry {
    manifest
        .namespaces
        .entry(target.namespace.clone())
        .or_default()
        .entry(target.index.clone())
        .or_insert_with(|| IndexEntry::new(0.0))
}
/// Reads of a version written with an unknown outcome before giving up with [`Error::OutcomeUnknown`].
const OUTCOME_READS: usize = 3;

/// Whether a failed write may still have taken effect: anything but a definite rejection.
fn ambiguous(error: &Error) -> bool {
    match error {
        Error::Io(_) => true,
        Error::Store(e) => !matches!(
            e,
            object_store::Error::PermissionDenied { .. }
                | object_store::Error::Unauthenticated { .. }
                | object_store::Error::NotSupported { .. }
                | object_store::Error::NotImplemented { .. }
                | object_store::Error::InvalidPath { .. }
        ),
        _ => false,
    }
}

/// The ids a JSON-list metadata entry records.
#[doc(hidden)]
pub fn claimed(manifest: &Manifest, key: &str) -> Vec<String> {
    manifest
        .metadata
        .get(key)
        .and_then(|v| serde_json::from_str(v).ok())
        .unwrap_or_default()
}

fn find_run(segments: &[SegmentRef], ids: &[String]) -> Option<usize> {
    if ids.is_empty() {
        return None;
    }
    segments
        .windows(ids.len())
        .position(|w| w.iter().zip(ids).all(|(s, id)| s.id == *id))
}

#[derive(Serialize, Deserialize)]
struct LeaseRecord {
    owner: String,
    /// By the holder's clock; only for leases written before `ttl_ms`.
    expires_at_ms: u64,
    released: bool,
    /// Lifetime from the lease object's modification time, by the store's clock.
    #[serde(default)]
    ttl_ms: Option<u64>,
}

fn lease_key(prefix: &str, generation: u64) -> String {
    format!("{prefix}/{generation:020}.json")
}

fn parse_generation(prefix: &str, key: &str) -> Option<u64> {
    key.strip_prefix(prefix)?
        .strip_prefix('/')?
        .strip_suffix(".json")?
        .parse()
        .ok()
}

/// An advisory, expiring lock, e.g. to run one writer or compactor at a time.
///
/// Every acquire, renew and release creates the next generation file create-only, so exactly
/// one contender wins it on any store. The generation is a fencing token. Expiry is measured by
/// the store's clock; commits stay safe without the lease.
#[derive(Debug)]
pub struct Lease {
    store: Store,
    prefix: String,
    owner: String,
    generation: u64,
    expires_at_ms: u64,
}

impl Lease {
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn owner(&self) -> &str {
        &self.owner
    }

    pub fn expires_at_ms(&self) -> u64 {
        self.expires_at_ms
    }

    async fn advance(&mut self, ttl: Duration, released: bool) -> Result<bool, Error> {
        let expires_at_ms = if released {
            0
        } else {
            now_ms() + ttl.as_millis() as u64
        };
        let record = LeaseRecord {
            owner: self.owner.clone(),
            expires_at_ms,
            released,
            ttl_ms: Some(ttl.as_millis() as u64),
        };
        let data = serde_json::to_vec(&record).expect("lease serialises");
        self.store.check_create_only().await?;
        let next = self.generation + 1;
        if !self
            .store
            .put_unique_if_absent(&lease_key(&self.prefix, next), data)
            .await?
        {
            return Ok(false);
        }
        if self.generation > 0 {
            let _ = self
                .store
                .delete(&lease_key(&self.prefix, self.generation))
                .await;
        }
        self.generation = next;
        self.expires_at_ms = expires_at_ms;
        Ok(true)
    }

    /// Extends the lease; `false` means it was lost to someone else.
    pub async fn renew(&mut self, ttl: Duration) -> Result<bool, Error> {
        self.advance(ttl, false).await
    }

    pub async fn release(mut self) -> Result<(), Error> {
        self.advance(Duration::ZERO, true).await.map(|_| ())
    }
}
