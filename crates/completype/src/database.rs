//! [`Database`], [`Transaction`] and [`Replica`] over completype-store, for completion segments.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use completype_store as store;
use rustc_hash::FxHashMap;

pub use store::{
    CleanupPolicy, CleanupStats, CompactionPolicy, IndexEntry, Lease, Manifest, SegmentRef,
    BASE_LEVEL,
};

use crate::{
    BuildOptions, Document, Engine, Error, Index, IndexOptions, Namespace, Segment, Store,
    DEFAULT_NAMESPACE,
};

pub(crate) use store::{claimed, now_ms};

/// Namespace and index names: 1 to 128 ASCII letters, digits, `.`, `_` or `-`.
pub fn validate_name(what: &str, name: &str) -> Result<(), Error> {
    Ok(store::validate_name(what, name)?)
}

/// A completion segment staged for upload.
struct Upload(Arc<Segment>);

impl store::SegmentData for Upload {
    fn to_bytes(&self) -> Vec<u8> {
        self.0.to_bytes()
    }

    fn documents(&self) -> u64 {
        self.0.len() as u64
    }

    fn deletes(&self) -> u64 {
        self.0.deletes().len() as u64
    }

    fn max_score(&self) -> Result<f64, store::Error> {
        Ok(Index::new(vec![self.0.clone()], IndexOptions::default())?.max_score())
    }
}

fn upload(segment: impl Into<Arc<Segment>>) -> Arc<dyn store::SegmentData> {
    Arc::new(Upload(segment.into()))
}

impl store::Load for Segment {
    fn open(path: &std::path::Path) -> Result<Self, store::Error> {
        Ok(Segment::open(path)?)
    }

    fn from_bytes(data: Vec<u8>) -> Result<Self, store::Error> {
        Ok(Segment::from_bytes(data)?)
    }

    fn verify(&self) -> Result<(), store::Error> {
        Ok(Segment::verify(self)?)
    }
}

/// Segment reads and writes on a [`Store`].
pub trait SegmentStore {
    fn put_segment(
        &self,
        key: &str,
        segment: &Segment,
    ) -> impl std::future::Future<Output = Result<(), Error>> + Send;
    /// Loads a segment. Local and cached files are memory-mapped rather than read.
    fn get_segment(
        &self,
        key: &str,
    ) -> impl std::future::Future<Output = Result<Segment, Error>> + Send;
    /// Like [`SegmentStore::get_segment`] for a key that is never overwritten, so a cached copy is
    /// used without asking the store. `size`, if known, must match the cached file.
    fn get_immutable_segment(
        &self,
        key: &str,
        size: Option<u64>,
    ) -> impl std::future::Future<Output = Result<Segment, Error>> + Send;
}

impl SegmentStore for Store {
    async fn put_segment(&self, key: &str, segment: &Segment) -> Result<(), Error> {
        Ok(self.put(key, segment.to_bytes()).await?)
    }

    async fn get_segment(&self, key: &str) -> Result<Segment, Error> {
        Ok(self.load(key).await?)
    }

    async fn get_immutable_segment(&self, key: &str, size: Option<u64>) -> Result<Segment, Error> {
        Ok(self.load_immutable(key, size).await?)
    }
}

/// [`SegmentStore`] for synchronous callers.
pub trait BlockingSegmentStore {
    fn put_segment(&self, key: &str, segment: &Segment) -> Result<(), Error>;
    fn get_segment(&self, key: &str) -> Result<Segment, Error>;
    fn get_immutable_segment(&self, key: &str, size: Option<u64>) -> Result<Segment, Error>;
}

impl BlockingSegmentStore for store::BlockingStore {
    fn put_segment(&self, key: &str, segment: &Segment) -> Result<(), Error> {
        Ok(self.put(key, segment.to_bytes())?)
    }

    fn get_segment(&self, key: &str) -> Result<Segment, Error> {
        Ok(self.load(key)?)
    }

    fn get_immutable_segment(&self, key: &str, size: Option<u64>) -> Result<Segment, Error> {
        Ok(self.load_immutable(key, size)?)
    }
}

/// Named indexes in named namespaces, stored under one store prefix.
#[derive(Clone, Debug)]
pub struct Database {
    inner: store::Database,
    segment_config: BuildOptions,
}

impl Database {
    pub fn new(store: Store) -> Self {
        Self {
            inner: store::Database::new(store),
            segment_config: BuildOptions::default(),
        }
    }

    /// Build settings for segments this database writes from documents.
    pub fn with_build_options(mut self, config: BuildOptions) -> Self {
        self.segment_config = config;
        self
    }

    pub fn build_options(&self) -> BuildOptions {
        self.segment_config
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
            inner: self.inner.with_tags(tags),
            ..self
        }
    }

    /// Caches downloaded segments in `dir` and memory-maps them.
    pub fn with_cache_dir(self, dir: impl AsRef<std::path::Path>) -> Result<Self, Error> {
        Ok(Self {
            inner: self.inner.with_cache_dir(dir)?,
            ..self
        })
    }

    pub fn store(&self) -> &Store {
        self.inner.store()
    }

    /// The format-independent database, to commit other kinds of segments with these.
    pub fn inner(&self) -> &store::Database {
        &self.inner
    }

    /// Committed versions, ascending.
    pub async fn versions(&self) -> Result<Vec<u64>, Error> {
        Ok(self.inner.versions().await?)
    }

    /// The newest version above `after`, if any. Lists only keys after it, so polling stays cheap.
    pub async fn latest_version_after(&self, after: u64) -> Result<Option<u64>, Error> {
        Ok(self.inner.latest_version_after(after).await?)
    }

    pub async fn latest_version(&self) -> Result<u64, Error> {
        Ok(self.inner.latest_version().await?)
    }

    pub async fn manifest(&self, version: u64) -> Result<Manifest, Error> {
        Ok(self.inner.manifest(version).await?)
    }

    pub async fn latest(&self) -> Result<Manifest, Error> {
        Ok(self.inner.latest().await?)
    }

    /// Namespace `name`, for writing, opening and compacting its indexes. Does no I/O.
    pub fn namespace(&self, name: &str) -> Result<DatabaseNamespace, Error> {
        validate_name("namespace", name)?;
        Ok(DatabaseNamespace {
            database: self.clone(),
            name: name.to_owned(),
        })
    }

    fn default_namespace(&self) -> DatabaseNamespace {
        DatabaseNamespace {
            database: self.clone(),
            name: DEFAULT_NAMESPACE.to_owned(),
        }
    }

    /// A transaction against the latest version, writing to the default namespace.
    pub async fn begin(&self) -> Result<Transaction, Error> {
        Ok(self.transaction(self.latest().await?))
    }

    /// A transaction against `read`; commits made since are rebased over where that is safe.
    pub fn transaction(&self, read: Manifest) -> Transaction {
        Transaction {
            inner: self.inner.transaction(read),
            config: self.segment_config,
            served: None,
        }
    }

    /// Segment files are never overwritten, so cached copies are used without a round trip.
    pub async fn load_segment(&self, segment: &SegmentRef) -> Result<Segment, Error> {
        Ok(self.inner.load(segment).await?)
    }

    async fn load_segments(&self, refs: &[SegmentRef]) -> Result<Vec<Arc<Segment>>, Error> {
        let loads = refs
            .iter()
            .map(|r| async move { self.load_segment(r).await.map(Arc::new) });
        futures::future::try_join_all(loads).await
    }

    /// [`DatabaseNamespace::open_index`] in the default namespace.
    pub async fn open_index(
        &self,
        manifest: &Manifest,
        name: &str,
        config: IndexOptions,
    ) -> Result<Index, Error> {
        self.default_namespace()
            .open_index(manifest, name, config)
            .await
    }

    /// [`DatabaseNamespace::compact`] in the default namespace.
    pub async fn compact(
        &self,
        index: &str,
        policy: &CompactionPolicy,
    ) -> Result<Option<Manifest>, Error> {
        self.default_namespace().compact(index, policy).await
    }

    /// [`DatabaseNamespace::compact_all`] in the default namespace.
    pub async fn compact_all(
        &self,
        index: &str,
        policy: &CompactionPolicy,
    ) -> Result<Option<Manifest>, Error> {
        self.default_namespace().compact_all(index, policy).await
    }

    /// Deletes old manifests, segment files no retained manifest references, and stale probes.
    ///
    /// Only objects older than `policy.older_than` by the store's clock are touched, which protects
    /// lagging readers and uploads of transactions that have not committed yet.
    pub async fn cleanup(&self, policy: &CleanupPolicy) -> Result<CleanupStats, Error> {
        Ok(self.inner.cleanup(policy).await?)
    }

    /// Takes the lease `name` if it is free, released or expired. Returns `None` while someone
    /// else holds it.
    pub async fn acquire_lease(
        &self,
        name: &str,
        owner: &str,
        ttl: Duration,
    ) -> Result<Option<Lease>, Error> {
        Ok(self.inner.acquire_lease(name, owner, ttl).await?)
    }
}

/// One namespace of a [`Database`]: its transactions, indexes and compaction.
#[derive(Clone, Debug)]
pub struct DatabaseNamespace {
    database: Database,
    name: String,
}

impl DatabaseNamespace {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn database(&self) -> &Database {
        &self.database
    }

    /// A transaction against the latest version, writing to this namespace.
    pub async fn begin(&self) -> Result<Transaction, Error> {
        let mut txn = self.database.begin().await?;
        txn.inner = txn.inner.with_default_namespace(&self.name);
        Ok(txn)
    }

    /// Index names at the latest version, sorted.
    pub async fn index_names(&self) -> Result<Vec<String>, Error> {
        Ok(self.database.latest().await?.index_names(&self.name))
    }

    /// Loads one index of `manifest`; its `max_score` overrides the one in `config`.
    pub async fn open_index(
        &self,
        manifest: &Manifest,
        name: &str,
        config: IndexOptions,
    ) -> Result<Index, Error> {
        let entry = manifest
            .index(&self.name, name)
            .filter(|e| e.kind() == store::COMPLETION)
            .ok_or_else(|| Error::NotFound(format!("index {name} in namespace {}", self.name)))?;
        let segments = self.database.load_segments(&entry.segments).await?;
        Index::new(
            segments,
            IndexOptions {
                max_score: (entry.max_score > 0.0).then_some(entry.max_score),
                ..config
            },
        )
    }

    /// Runs one compaction step on `index` of the latest version; `None` if nothing is due.
    ///
    /// Builds without holding any lock and commits by rebasing over newer segments.
    pub async fn compact(
        &self,
        index: &str,
        policy: &CompactionPolicy,
    ) -> Result<Option<Manifest>, Error> {
        let read = self.database.latest().await?;
        let Some(entry) = read.index(&self.name, index) else {
            return Ok(None);
        };
        if entry.segments.len() < 2 {
            return Ok(None);
        }
        // Each newer document or delete hides at most one older document, so this bounds the
        // hidden fraction without loading anything.
        let refs = &entry.segments;
        let total: u64 = refs.iter().map(|s| s.documents).sum();
        let newer: u64 = refs[1..].iter().map(|s| s.documents + s.deletes).sum();
        let mut full = false;
        if total > 0 && newer as f64 / total as f64 > policy.max_hidden_fraction {
            let all = self.database.load_segments(refs).await?;
            let config = IndexOptions {
                max_score: Some(1.0),
                ..IndexOptions::default()
            };
            let live = Index::new(all, config)?.len();
            full = 1.0 - live as f64 / total as f64 > policy.max_hidden_fraction;
        }
        let tiered = policy.tiered_run(refs);
        full |= tiered.is_none() && refs.len() > policy.max_segments;
        let (start, end, level) = match (full, tiered) {
            (true, _) => (0, refs.len(), BASE_LEVEL),
            (false, Some(run)) => run,
            (false, None) => return Ok(None),
        };
        let started = std::time::Instant::now();
        let segments = self.database.load_segments(&refs[start..end]).await?;
        let merged = merge(&segments, start == 0)?;
        tracing::info!(
            namespace = self.name.as_str(),
            index,
            merged = end - start,
            level,
            full,
            documents = merged.len(),
            ms = started.elapsed().as_millis() as u64,
            "compacting"
        );
        let remove = entry.segments[start..end]
            .iter()
            .map(|s| s.id.clone())
            .collect();
        let mut txn = self.database.transaction(read);
        txn.inner
            .namespace(&self.name)
            .replace(index, remove, upload(merged), level);
        txn.commit().await.map(Some)
    }

    /// Runs compaction steps on `index` until none is due; returns the last new manifest.
    pub async fn compact_all(
        &self,
        index: &str,
        policy: &CompactionPolicy,
    ) -> Result<Option<Manifest>, Error> {
        let mut last = None;
        while let Some(manifest) = self.compact(index, policy).await? {
            last = Some(manifest);
        }
        Ok(last)
    }
}

/// Merges a contiguous run of segments; deletes are kept unless the run starts at the oldest.
fn merge(run: &[Arc<Segment>], oldest: bool) -> Result<Segment, Error> {
    let view = Index::new(
        run.to_vec(),
        IndexOptions {
            max_score: Some(1.0),
            ..IndexOptions::default()
        },
    )?;
    let deletes: Vec<u64> = if oldest {
        Vec::new()
    } else {
        run.iter()
            .flat_map(|s| s.deletes().iter().copied())
            .collect()
    };
    view.merged_segment(deletes, None, 1)
}

/// Changes staged against one manifest and committed together.
///
/// Index operations write to the transaction's namespace, or to another through
/// [`Transaction::namespace`]. On a concurrent commit, appends, drops and metadata rebase onto the
/// newer version (last writer wins per document id); overwrites, and everything in strict mode,
/// fail with [`Error::Conflict`] if an index they touch changed.
pub struct Transaction {
    inner: store::Transaction,
    config: BuildOptions,
    /// What an engine served at the read version, for [`NamespaceTransaction::sync`].
    served: Option<Arc<FxHashMap<String, Namespace>>>,
}

/// Index operations of a [`Transaction`] in one namespace.
pub struct NamespaceTransaction<'a> {
    txn: &'a mut Transaction,
    namespace: String,
}

impl NamespaceTransaction<'_> {
    fn ops(&mut self) -> store::NamespaceTransaction<'_> {
        self.txn.inner.namespace(&self.namespace)
    }

    /// Adds a segment on top of `index`, creating the index if needed.
    pub fn append(&mut self, index: &str, segment: Segment) -> &mut Self {
        self.ops().append(index, upload(segment));
        self
    }

    pub fn append_documents(
        &mut self,
        index: &str,
        documents: impl IntoIterator<Item = Document>,
        deletes: impl IntoIterator<Item = u64>,
    ) -> Result<&mut Self, Error> {
        let config = self.txn.config;
        Ok(self.append(index, Segment::build_with(config, documents, deletes)?))
    }

    /// Replaces all segments of `index` with one.
    pub fn overwrite(&mut self, index: &str, segment: Segment) -> &mut Self {
        self.ops().overwrite(index, upload(segment));
        self
    }

    pub fn drop_index(&mut self, index: &str) -> &mut Self {
        self.ops().drop_index(index);
        self
    }

    /// Makes `ids`, or all of `index` but its hide markers, read as `documents`, writing only what
    /// differs from what the engine served; needs a transaction from [`Replica::begin`].
    pub fn sync(
        &mut self,
        index: &str,
        documents: impl IntoIterator<Item = Document>,
        ids: Option<&[u64]>,
    ) -> Result<&mut Self, Error> {
        let (upserts, deletes) = match self.served(index)? {
            Some(served) => served.changes(documents, ids),
            None => (documents.into_iter().collect(), Vec::new()),
        };
        if upserts.is_empty() && deletes.is_empty() {
            return Ok(self);
        }
        self.append_documents(index, upserts, deletes)
    }

    /// Deletes every served document of `index` not in `keep`, except hide markers.
    pub fn prune(&mut self, index: &str, keep: &[u64]) -> Result<&mut Self, Error> {
        let mut keep: rustc_hash::FxHashSet<u64> = keep.iter().copied().collect();
        let deletes: Vec<u64> = match self.served(index)? {
            Some(served) => {
                keep.extend(served.hidden_ids());
                served.ids().filter(|id| !keep.contains(id)).collect()
            }
            None => Vec::new(),
        };
        if deletes.is_empty() {
            return Ok(self);
        }
        self.append_documents(index, [], deletes)
    }

    /// Hides `ids` from earlier layers with documents without text; deleting them unhides.
    pub fn hide(
        &mut self,
        index: &str,
        ids: impl IntoIterator<Item = u64>,
    ) -> Result<&mut Self, Error> {
        self.append_documents(
            index,
            ids.into_iter().map(|id| Document::new(id, "", 0.0)),
            [],
        )
    }

    /// The served `index` of this namespace, `None` if it has none.
    fn served(&self, index: &str) -> Result<Option<Arc<Index>>, Error> {
        let served = self.txn.served.as_ref().ok_or_else(|| {
            Error::input(
                "sync and prune need a transaction from Engine.begin() (Replica::begin in Rust)",
            )
        })?;
        Ok(served.get(&self.namespace).and_then(|n| n.get(index)))
    }

    /// Pins `index`'s score normalisation. New indexes otherwise estimate it from their first segment.
    pub fn set_max_score(&mut self, index: &str, max_score: f64) -> &mut Self {
        self.ops().set_max_score(index, max_score);
        self
    }

    /// Sets or, with `None`, removes metadata `key` of `index`.
    pub fn set_index_metadata(&mut self, index: &str, key: &str, value: Option<&str>) -> &mut Self {
        self.ops().set_index_metadata(index, key, value);
        self
    }
}

impl Transaction {
    fn here(&mut self) -> NamespaceTransaction<'_> {
        let namespace = self.inner.default_namespace().to_owned();
        NamespaceTransaction {
            txn: self,
            namespace,
        }
    }

    /// Adds a segment on top of `index` in the transaction's namespace, creating it if needed.
    pub fn append(&mut self, index: &str, segment: Segment) -> &mut Self {
        self.here().append(index, segment);
        self
    }

    pub fn append_documents(
        &mut self,
        index: &str,
        documents: impl IntoIterator<Item = Document>,
        deletes: impl IntoIterator<Item = u64>,
    ) -> Result<&mut Self, Error> {
        self.here().append_documents(index, documents, deletes)?;
        Ok(self)
    }

    /// Replaces all segments of `index` with one.
    pub fn overwrite(&mut self, index: &str, segment: Segment) -> &mut Self {
        self.here().overwrite(index, segment);
        self
    }

    pub fn drop_index(&mut self, index: &str) -> &mut Self {
        self.here().drop_index(index);
        self
    }

    /// [`NamespaceTransaction::sync`] in the transaction's namespace.
    pub fn sync(
        &mut self,
        index: &str,
        documents: impl IntoIterator<Item = Document>,
        ids: Option<&[u64]>,
    ) -> Result<&mut Self, Error> {
        self.here().sync(index, documents, ids)?;
        Ok(self)
    }

    /// [`NamespaceTransaction::prune`] in the transaction's namespace.
    pub fn prune(&mut self, index: &str, keep: &[u64]) -> Result<&mut Self, Error> {
        self.here().prune(index, keep)?;
        Ok(self)
    }

    /// [`NamespaceTransaction::hide`] in the transaction's namespace.
    pub fn hide(
        &mut self,
        index: &str,
        ids: impl IntoIterator<Item = u64>,
    ) -> Result<&mut Self, Error> {
        self.here().hide(index, ids)?;
        Ok(self)
    }

    pub fn set_max_score(&mut self, index: &str, max_score: f64) -> &mut Self {
        self.here().set_max_score(index, max_score);
        self
    }

    pub fn set_index_metadata(&mut self, index: &str, key: &str, value: Option<&str>) -> &mut Self {
        self.here().set_index_metadata(index, key, value);
        self
    }
}

impl Transaction {
    /// Whether nothing is staged; committing would still make a new version.
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    pub fn read_version(&self) -> u64 {
        self.inner.read_version()
    }

    /// The namespace index operations on the transaction itself write to.
    pub fn default_namespace(&self) -> &str {
        self.inner.default_namespace()
    }

    /// Index operations in namespace `name`, committed with the rest of this transaction.
    pub fn namespace(&mut self, name: &str) -> NamespaceTransaction<'_> {
        self.inner.namespace(name);
        NamespaceTransaction {
            txn: self,
            namespace: name.to_owned(),
        }
    }

    /// The format-independent transaction, to stage other kinds of segments in the same commit.
    pub fn inner_mut(&mut self) -> &mut store::Transaction {
        &mut self.inner
    }

    /// Fences this commit with a lease `generation`: it fails with [`Error::Conflict`] once a
    /// commit with a higher generation for `key` has landed.
    pub fn fence(&mut self, key: &str, generation: u64) -> &mut Self {
        self.inner.fence(key, generation);
        self
    }

    pub(crate) fn claim(&mut self, key: &str, ids: Vec<String>, keep: Vec<String>) -> &mut Self {
        self.inner.claim(key, ids, keep);
        self
    }

    pub fn set_metadata(&mut self, key: &str, value: Option<&str>) -> &mut Self {
        self.inner.set_metadata(key, value);
        self
    }

    /// Fail instead of rebasing when any touched index changed since the read version.
    pub fn strict(&mut self, strict: bool) -> &mut Self {
        self.inner.strict(strict);
        self
    }

    /// Retries of the create-only manifest write before giving up with [`Error::Conflict`].
    pub fn max_retries(&mut self, retries: usize) -> &mut Self {
        self.inner.max_retries(retries);
        self
    }

    /// Uploads the new segments, then commits the next version with a create-only write.
    pub async fn commit(self) -> Result<Manifest, Error> {
        Ok(self.inner.commit().await?)
    }

    /// Like [`Transaction::commit`], also returning how many manifest writes it took.
    pub async fn commit_with_attempts(self) -> Result<(Manifest, usize), Error> {
        Ok(self.inner.commit_with_attempts().await?)
    }
}

/// Keeps an engine on its replica's latest version from a background thread, until dropped.
pub struct Follower {
    stop: Arc<std::sync::atomic::AtomicBool>,
    status: Arc<std::sync::Mutex<FollowStatus>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct FollowStatus {
    /// When the last background sync finished, in milliseconds since the Unix epoch.
    pub synced_at_ms: Option<u64>,
    /// Its error; the engine keeps serving the version it has.
    pub error: Option<String>,
}

impl Follower {
    pub fn status(&self) -> FollowStatus {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl Drop for Follower {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// A change to one index of an engine namespace; `None` removes it.
type Update = (String, Option<crate::engine::Published>);

/// Keeps an [`Engine`] on the latest version of a database, loading only segments it lacks and
/// switching each namespace to its new indexes in one step, one namespace at a time.
pub struct Replica {
    database: Database,
    config: IndexOptions,
    state: tokio::sync::Mutex<ReplicaState>,
}

#[derive(Default)]
struct ReplicaState {
    version: u64,
    /// Segment ids and max_score of each loaded index, by namespace and name.
    loaded: FxHashMap<(String, String), (Vec<String>, f64)>,
    segments: FxHashMap<String, Arc<Segment>>,
    /// Full-text indexes loaded, by namespace and name.
    #[cfg(feature = "fts")]
    texts: FxHashMap<(String, String), completype_fts::Loaded>,
}

impl Replica {
    /// `config` applies to every index; each index's `max_score` comes from the manifest.
    pub fn new(database: Database, config: IndexOptions) -> Self {
        Self {
            database,
            config,
            state: tokio::sync::Mutex::default(),
        }
    }

    pub async fn version(&self) -> u64 {
        self.state.lock().await.version
    }

    pub fn database(&self) -> &Database {
        &self.database
    }

    /// A strict transaction against the version this replica last published into `engine`, which
    /// `sync` and `prune` compare with.
    pub async fn begin(&self, engine: &Engine) -> Result<Transaction, Error> {
        let state = self.state.lock().await;
        if state.version == 0 && self.database.latest_version().await? > 0 {
            return Err(Error::input(
                "sync the engine before beginning a transaction on it",
            ));
        }
        let manifest = self.database.manifest(state.version).await?;
        let served = engine
            .namespaces()
            .into_iter()
            .filter_map(|name| Some((name.clone(), engine.namespace(&name).ok()?)))
            .collect();
        let mut txn = self.database.transaction(manifest);
        txn.served = Some(Arc::new(served));
        txn.strict(true);
        Ok(txn)
    }

    /// Syncs `engine` every `every` from a background thread, until the returned follower is dropped
    /// or the replica or engine is.
    pub fn follow(self: &Arc<Self>, engine: &Arc<Engine>, every: Duration) -> Follower {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let status = Arc::new(std::sync::Mutex::new(FollowStatus::default()));
        let (replica, engine) = (Arc::downgrade(self), Arc::downgrade(engine));
        let (stopped, recorded) = (stop.clone(), status.clone());
        std::thread::Builder::new()
            .name("completype-sync".into())
            .spawn(move || loop {
                std::thread::sleep(every);
                if stopped.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let (Some(replica), Some(engine)) = (replica.upgrade(), engine.upgrade()) else {
                    break;
                };
                let result = store::block_on(replica.sync(&engine));
                let mut status = recorded.lock().unwrap_or_else(|e| e.into_inner());
                status.synced_at_ms = Some(now_ms());
                status.error = result.err().map(|e| e.to_string());
            })
            .ok();
        Follower { stop, status }
    }

    /// Publishes the latest version into `engine`; returns it if it is new.
    pub async fn sync(&self, engine: &Engine) -> Result<Option<u64>, Error> {
        let mut state = self.state.lock().await;
        let Some(version) = self.database.latest_version_after(state.version).await? else {
            return Ok(None);
        };
        let manifest = self.database.manifest(version).await?;
        let started = std::time::Instant::now();
        let mut downloaded = 0usize;

        // Removals first, so their memory is free before anything new loads.
        let mut removed: BTreeMap<String, Vec<Update>> = BTreeMap::new();
        for (namespace, name) in state.loaded.keys() {
            if manifest
                .index(namespace, name)
                .is_none_or(|e| e.kind() != store::COMPLETION)
            {
                removed
                    .entry(namespace.clone())
                    .or_default()
                    .push((name.clone(), None));
            }
        }
        #[cfg(feature = "fts")]
        for (namespace, name) in state.texts.keys() {
            if manifest
                .index(namespace, name)
                .is_none_or(|e| e.kind() != completype_fts::FTS)
            {
                removed
                    .entry(namespace.clone())
                    .or_default()
                    .push((name.clone(), None));
            }
        }
        for (namespace, updates) in removed {
            for (name, _) in &updates {
                state.loaded.remove(&(namespace.clone(), name.clone()));
                #[cfg(feature = "fts")]
                state.texts.remove(&(namespace.clone(), name.clone()));
            }
            engine.update(&namespace, Some(version), updates);
        }
        release_unreferenced(&mut state);

        // Then one namespace at a time: load, publish, release the replaced segments, so memory
        // never holds more than one namespace twice.
        for (namespace, indexes) in &manifest.namespaces {
            let changed: Vec<(&String, &IndexEntry)> = indexes
                .iter()
                .filter(|(_, entry)| entry.kind() == store::COMPLETION)
                .filter(|(name, entry)| {
                    let key = (namespace.clone(), (*name).clone());
                    !state.loaded.get(&key).is_some_and(|(ids, max_score)| {
                        ids.iter().eq(entry.segments.iter().map(|s| &s.id))
                            && *max_score == entry.max_score
                    })
                })
                .collect();
            #[allow(unused_mut)]
            let mut texts: Vec<Update> = Vec::new();
            #[cfg(feature = "fts")]
            for (name, entry) in indexes {
                if entry.kind() != completype_fts::FTS {
                    continue;
                }
                let key = (namespace.clone(), name.clone());
                let first = !state.texts.contains_key(&key);
                let loaded = state.texts.entry(key).or_default();
                if !first && loaded.is_current(Some(entry)) {
                    continue;
                }
                let settings = completype_fts::Index::from_entry(entry)?;
                let reader = loaded
                    .advance(self.database.inner(), &settings, name, Some(entry))
                    .await?;
                let published = crate::engine::Published::Text(Arc::new(reader));
                texts.push((name.clone(), Some(published)));
            }
            if changed.is_empty() {
                engine.update(namespace, Some(version), texts);
                continue;
            }
            let mut missing: Vec<SegmentRef> = Vec::new();
            for segment in changed.iter().flat_map(|(_, e)| &e.segments) {
                if !state.segments.contains_key(&segment.id)
                    && !missing.iter().any(|m| m.id == segment.id)
                {
                    missing.push(segment.clone());
                }
            }
            downloaded += missing.len();
            for (reference, segment) in missing
                .iter()
                .zip(self.database.load_segments(&missing).await?)
            {
                state.segments.insert(reference.id.clone(), segment);
            }
            let current = engine.namespace(namespace).ok();
            let mut updates = Vec::with_capacity(changed.len());
            let mut carried = Vec::new();
            for (name, entry) in &changed {
                let segments = entry
                    .segments
                    .iter()
                    .map(|s| state.segments[&s.id].clone())
                    .collect();
                // An index created without documents has no score scale yet.
                let config = IndexOptions {
                    max_score: (entry.max_score > 0.0).then_some(entry.max_score),
                    ..self.config.clone()
                };
                let index = Arc::new(Index::new(segments, config)?);
                if self.config.warm_on_load {
                    index.warm();
                }
                if let Some(old) = current.as_ref().and_then(|n| n.get(name)) {
                    carried.push((
                        old.hot_short_queries(self.config.carry_short_queries),
                        index.clone(),
                    ));
                }
                updates.push((
                    (*name).clone(),
                    Some(crate::engine::Published::Completion(index)),
                ));
            }
            updates.extend(texts);
            drop(current);
            engine.update(namespace, Some(version), updates);
            for (name, entry) in &changed {
                let ids = entry.segments.iter().map(|s| s.id.clone()).collect();
                state
                    .loaded
                    .insert((namespace.clone(), (*name).clone()), (ids, entry.max_score));
            }
            release_unreferenced(&mut state);
            // Published first, so readers see the new version while its cache fills.
            if !carried.is_empty() {
                tokio::task::spawn_blocking(move || {
                    for (queries, index) in carried {
                        index.prefill_short_queries(&queries);
                    }
                });
            }
        }

        let keys: Vec<&str> = manifest
            .entries()
            .flat_map(|(_, _, e)| e.segments.iter().map(|s| s.key.as_str()))
            .collect();
        self.database.store().prune_cache(keys)?;
        state.version = version;
        tracing::info!(
            version,
            segments_loaded = downloaded,
            ms = started.elapsed().as_millis() as u64,
            "replica synced"
        );
        Ok(Some(version))
    }
}

/// Drops loaded segments that no current index uses.
fn release_unreferenced(state: &mut ReplicaState) {
    let referenced: std::collections::HashSet<&String> =
        state.loaded.values().flat_map(|(ids, _)| ids).collect();
    state.segments.retain(|id, _| referenced.contains(id));
}
