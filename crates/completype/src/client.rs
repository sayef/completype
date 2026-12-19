//! One entry point: a [`Client`] on a database, and named [`Collection`]s in it.
//!
//! Reads follow the database by themselves, writes commit straight to storage, and collections compact
//! themselves as their settings say. The building blocks underneath stay public for finer control.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustc_hash::FxHashMap;
use serde_json::{json, Value};

use crate::database::{now_ms, validate_name, CompactionPolicy, Database, Manifest, Replica};
use crate::engine::{layered_complete, layered_complete_aliases};
use crate::hybrid::HybridOptions;
use crate::search::{MatchKind, SearchOptions, Suggestion};
use crate::segment::BuildOptions;
use crate::{
    AliasKind, Document, Engine, Error, Index, IndexOptions, MatchDetails, DEFAULT_NAMESPACE,
};
use completype_store::block_on;

#[cfg(feature = "fts")]
mod text;
#[cfg(feature = "fts")]
pub use text::TextCollection;

/// How a client connects and follows its database.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ConnectOptions {
    /// How often reads pick up new versions in the background; `None` syncs only on [`Client::sync`].
    pub sync_every: Option<Duration>,
    /// Caches downloaded segments here and memory-maps them.
    pub cache_dir: Option<PathBuf>,
    /// Storage options, such as credentials or a region, passed to the object store.
    pub storage: Vec<(String, String)>,
    /// Tags on every object written, e.g. to select bucket lifecycle rules.
    pub tags: Vec<(String, String)>,
    pub build: BuildOptions,
    pub index: IndexOptions,
}

impl Default for ConnectOptions {
    fn default() -> Self {
        Self {
            sync_every: Some(Duration::from_secs(5)),
            cache_dir: None,
            storage: Vec::new(),
            tags: Vec::new(),
            build: BuildOptions::default(),
            index: IndexOptions::default(),
        }
    }
}

crate::setters!(ConnectOptions {
    sync_every: Option<Duration>,
    cache_dir: Option<PathBuf>,
    storage: Vec<(String, String)>,
    tags: Vec<(String, String)>,
    build: BuildOptions,
    index: IndexOptions,
});

/// When a collection compacts its segments.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Optimize {
    /// After a write, once `policy` finds a merge due, at most once every `min_interval`.
    Auto {
        policy: CompactionPolicy,
        min_interval: Duration,
    },
    /// Only on [`Collection::optimize`].
    Off,
}

impl Default for Optimize {
    fn default() -> Self {
        Self::Auto {
            policy: CompactionPolicy::default(),
            min_interval: Duration::from_secs(30),
        }
    }
}

impl Optimize {
    /// The policy of an explicit optimize: this one's, or the default when off.
    fn policy(&self) -> CompactionPolicy {
        match self {
            Optimize::Auto { policy, .. } => policy.clone(),
            Optimize::Off => CompactionPolicy::default(),
        }
    }

    fn to_json(&self) -> Value {
        match self {
            Self::Off => json!({"optimize": "off"}),
            Self::Auto {
                policy,
                min_interval,
            } => json!({
                "optimize": "auto",
                "fanout": policy.fanout,
                "max_segments": policy.max_segments,
                "max_hidden_fraction": policy.max_hidden_fraction,
                "min_interval_s": min_interval.as_secs_f64(),
            }),
        }
    }

    fn from_json(value: &Value) -> Self {
        if value["optimize"] == "off" {
            return Self::Off;
        }
        let default = CompactionPolicy::default();
        let number = |key: &str| value[key].as_f64();
        Self::Auto {
            policy: default
                .clone()
                .fanout(number("fanout").map_or(default.fanout, |v| v as usize))
                .max_segments(number("max_segments").map_or(default.max_segments, |v| v as usize))
                .max_hidden_fraction(
                    number("max_hidden_fraction").unwrap_or(default.max_hidden_fraction),
                ),
            min_interval: Duration::from_secs_f64(
                number("min_interval_s").unwrap_or(30.0).max(0.0),
            ),
        }
    }
}

/// What a query asks for, beyond its text.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Query {
    pub limit: usize,
    /// Also match synonyms, ranked below direct matches.
    pub aliases: bool,
    /// Rank synonym matches with direct ones instead, their scores times this weight in (0, 1];
    /// misspelt synonyms join the corrections when the index was built with `alias_typos`.
    pub alias_weight: Option<f64>,
    /// Collections searched on top of this one, later ones overriding earlier ones per document id.
    pub layers: Vec<String>,
    /// Only documents tagged with any of these contexts; empty means all.
    pub contexts: Vec<String>,
    /// Only documents tagged with one context of each group, on top of `contexts`.
    pub context_groups: Vec<Vec<String>>,
    /// Search a layer that does not exist as empty instead of failing.
    pub ignore_missing_layers: bool,
    /// Multipliers for each collection's scores: this one's, then each of `layers`; missing ones are 1.
    pub layer_weights: Vec<f64>,
    /// An embedding of the query, for results ranked by meaning as well as by text.
    pub vector: Option<Vec<f32>>,
    /// Fill each completion's `details`: which words met, at what cost, and the scores before fusion.
    pub explain: bool,
}

impl Default for Query {
    fn default() -> Self {
        Self {
            limit: 10,
            aliases: false,
            alias_weight: None,
            layers: Vec::new(),
            contexts: Vec::new(),
            context_groups: Vec::new(),
            ignore_missing_layers: false,
            layer_weights: Vec::new(),
            vector: None,
            explain: false,
        }
    }
}

crate::setters!(Query {
    limit: usize,
    aliases: bool,
    alias_weight: Option<f64>,
    layers: Vec<String>,
    contexts: Vec<String>,
    context_groups: Vec<Vec<String>>,
    ignore_missing_layers: bool,
    layer_weights: Vec<f64>,
    vector: Option<Vec<f32>>,
    explain: bool,
});

/// One completion, from whichever collection of the query's layers decided it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Completion {
    pub id: u64,
    pub key: Option<String>,
    pub text: String,
    pub score: f64,
    pub kind: MatchKind,
    /// Byte ranges of `text` that matched the query.
    pub highlights: Vec<std::ops::Range<usize>>,
    /// The collection the completion came from.
    pub collection: String,
    /// Why it matched, when the query asked to `explain`.
    pub details: Option<MatchDetails>,
}

/// A collection's size and freshness.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct CollectionStats {
    /// Live documents in the version this client serves.
    pub documents: usize,
    pub segments: usize,
    /// Size of its segment files.
    pub bytes: u64,
    /// The latest committed version, and when it was committed.
    pub version: u64,
    pub committed_at_ms: u64,
    /// The version this client serves, and when it last checked for a newer one.
    pub synced_version: u64,
    pub synced_at_ms: Option<u64>,
    pub sync_error: Option<String>,
    pub optimize_error: Option<String>,
}

/// A database and the collections in it.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

struct Inner {
    database: Database,
    replica: Replica,
    engine: Engine,
    sync_every: Option<Duration>,
    state: Mutex<State>,
    /// Writes waiting to join the next commit of their namespace.
    groups: Mutex<FxHashMap<String, Group>>,
}

/// Writes of one namespace queued while its commit task runs.
#[derive(Default)]
struct Group {
    queue: Vec<Pending>,
    /// The process whose task commits them; a forked child starts its own.
    committer: Option<u32>,
}

struct Pending {
    collection: String,
    change: Change,
    done: futures::channel::oneshot::Sender<Result<u64, Error>>,
}

/// One write's changes to one collection.
enum Change {
    Completion(Box<crate::Segment>),
    #[cfg(feature = "fts")]
    Text(Box<completype_fts::Batch>),
}

/// The segment format of a collection, and what compacting it needs.
#[derive(Clone)]
enum Format {
    Completion,
    #[cfg(feature = "fts")]
    Text(Box<completype_fts::Index>),
}

/// Most writes folded into one commit.
const MAX_GROUP: usize = 256;

/// Commits the namespace's queued writes, as many as are waiting, one commit at a time.
async fn commit_groups(inner: Arc<Inner>, namespace: String) {
    loop {
        let batch: Vec<Pending> = {
            let mut groups = inner.groups.lock().unwrap_or_else(|e| e.into_inner());
            let group = groups.entry(namespace.clone()).or_default();
            if group.queue.is_empty() {
                group.committer = None;
                return;
            }
            let take = group.queue.len().min(MAX_GROUP);
            group.queue.drain(..take).collect()
        };
        let mut done = Vec::with_capacity(batch.len());
        let result = async {
            let mut txn = inner.database.namespace(&namespace)?.begin().await?;
            for pending in batch {
                match pending.change {
                    Change::Completion(segment) => {
                        txn.append(&pending.collection, *segment);
                    }
                    #[cfg(feature = "fts")]
                    Change::Text(batch) => {
                        batch.stage(txn.inner_mut(), &namespace, &pending.collection)?;
                    }
                }
                done.push(pending.done);
            }
            let version = txn.commit().await?.version;
            inner.sync().await?;
            Ok(version)
        }
        .await;
        for sender in done {
            let _ = sender.send(result.as_ref().copied().map_err(Error::duplicate));
        }
    }
}

#[derive(Default)]
struct State {
    /// The process whose background thread follows the database; a fork starts its own.
    follower: Option<u32>,
    synced_at_ms: Option<u64>,
    sync_error: Option<String>,
    optimizing: FxHashMap<(String, String), Instant>,
    optimize_errors: FxHashMap<(String, String), String>,
}

/// Index metadata key of a collection's settings.
const SETTINGS: &str = "collection";

/// Opens the database at `url`: a local directory, `memory://`, `s3://`, `gs://` or `az://`.
pub async fn connect(url: &str, options: ConnectOptions) -> Result<Client, Error> {
    let mut database = Database::open(url, options.storage)
        .await?
        .with_build_options(options.build)
        .with_tags(options.tags);
    if let Some(dir) = &options.cache_dir {
        database = database.with_cache_dir(dir)?;
    }
    open(database, options.index, options.sync_every).await
}

async fn open(
    database: Database,
    index: IndexOptions,
    sync_every: Option<Duration>,
) -> Result<Client, Error> {
    let inner = Inner {
        replica: Replica::new(database.clone(), index),
        database,
        engine: Engine::new(),
        sync_every,
        state: Mutex::default(),
        groups: Mutex::default(),
    };
    let client = Client {
        inner: Arc::new(inner),
    };
    client.sync().await?;
    Ok(client)
}

impl Inner {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn sync(&self) -> Result<Option<u64>, Error> {
        let result = self.replica.sync(&self.engine).await;
        let mut state = self.state();
        state.synced_at_ms = Some(now_ms());
        state.sync_error = result.as_ref().err().map(ToString::to_string);
        result
    }

    /// Starts this process's background sync, once.
    fn follow(self: &Arc<Self>) {
        let Some(every) = self.sync_every else {
            return;
        };
        let pid = std::process::id();
        {
            let mut state = self.state();
            if state.follower == Some(pid) {
                return;
            }
            state.follower = Some(pid);
        }
        let weak = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("completype-sync".into())
            .spawn(move || loop {
                std::thread::sleep(every);
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                // A failed sync keeps serving the version it has; the error shows in `stats`.
                let _ = block_on(inner.sync());
            })
            .ok();
    }

    /// Queues `change` for the namespace's next commit; returns the version it landed in.
    async fn enqueue(
        self: &Arc<Self>,
        namespace: &str,
        collection: &str,
        change: Change,
    ) -> Result<u64, Error> {
        validate_name("namespace", namespace)?;
        let (sender, receiver) = futures::channel::oneshot::channel();
        let start = {
            let mut groups = self.groups.lock().unwrap_or_else(|e| e.into_inner());
            let group = groups.entry(namespace.to_owned()).or_default();
            group.queue.push(Pending {
                collection: collection.to_owned(),
                change,
                done: sender,
            });
            let pid = std::process::id();
            group.committer.replace(pid) != Some(pid)
        };
        if start {
            // Spawned, so a caller that stops waiting cannot strand the writes queued behind it.
            completype_store::spawn(commit_groups(self.clone(), namespace.to_owned()));
        }
        receiver
            .await
            .map_err(|_| Error::Conflict("the commit task stopped".into()))?
    }

    /// Compacts a collection until nothing is due; returns the new version if anything was merged.
    async fn compact(
        &self,
        key: &(String, String),
        format: &Format,
        policy: &CompactionPolicy,
    ) -> Result<Option<u64>, Error> {
        let compacted = match format {
            Format::Completion => {
                let namespace = self.database.namespace(&key.0)?;
                namespace.compact_all(&key.1, policy).await?
            }
            #[cfg(feature = "fts")]
            Format::Text(settings) => {
                settings
                    .compact_all(self.database.inner(), &key.0, &key.1, policy)
                    .await?
            }
        };
        if compacted.is_some() {
            self.sync().await?;
        }
        Ok(compacted.map(|m| m.version))
    }

    /// Compacts in the background when `optimize` says one is due.
    fn optimize_soon(self: &Arc<Self>, key: (String, String), format: Format, optimize: &Optimize) {
        let Optimize::Auto {
            policy,
            min_interval,
        } = optimize
        else {
            return;
        };
        {
            let mut state = self.state();
            if state
                .optimizing
                .get(&key)
                .is_some_and(|at| at.elapsed() < *min_interval)
            {
                return;
            }
            state.optimizing.insert(key.clone(), Instant::now());
        }
        let (inner, policy) = (self.clone(), policy.clone());
        std::thread::Builder::new()
            .name("completype-optimize".into())
            .spawn(move || {
                let result = block_on(inner.compact(&key, &format, &policy));
                let mut state = inner.state();
                match result {
                    Ok(_) => state.optimize_errors.remove(&key),
                    Err(e) => state.optimize_errors.insert(key, e.to_string()),
                };
            })
            .ok();
    }
}

/// Whether this build serves indexes of `kind` as collections.
fn served(kind: &str) -> bool {
    #[cfg(feature = "fts")]
    if kind == completype_fts::FTS {
        return true;
    }
    kind == completype_store::COMPLETION
}

/// Collections of `namespace`, of every kind this build serves, sorted.
fn collection_names(manifest: &Manifest, namespace: &str) -> Vec<String> {
    manifest
        .index_names(namespace)
        .into_iter()
        .filter(|n| {
            manifest
                .index(namespace, n)
                .is_some_and(|e| served(e.kind()))
        })
        .collect()
}

/// The collection's settings, from its index metadata.
fn optimize_of(entry: &crate::database::IndexEntry) -> Optimize {
    let parse = |raw: &str| Optimize::from_json(&serde_json::from_str(raw).unwrap_or(Value::Null));
    entry
        .metadata
        .get(SETTINGS)
        .map_or_else(Optimize::default, |raw| parse(raw))
}

/// A completion collection's settings, if the collection exists.
fn settings(manifest: &Manifest, namespace: &str, name: &str) -> Option<Optimize> {
    manifest
        .index(namespace, name)
        .filter(|e| e.kind() == completype_store::COMPLETION)
        .map(optimize_of)
}

impl Client {
    /// Loads the latest version now; returns it if it is new.
    pub async fn sync(&self) -> Result<Option<u64>, Error> {
        self.inner.sync().await
    }

    /// The database underneath, for transactions, leases and other lower-level work.
    pub fn database(&self) -> &Database {
        &self.inner.database
    }

    /// Collections of namespace `name`. Does no I/O.
    pub fn namespace(&self, name: &str) -> Result<ClientNamespace, Error> {
        validate_name("namespace", name)?;
        Ok(ClientNamespace {
            inner: self.inner.clone(),
            name: name.to_owned(),
        })
    }

    fn default_namespace(&self) -> ClientNamespace {
        ClientNamespace {
            inner: self.inner.clone(),
            name: DEFAULT_NAMESPACE.to_owned(),
        }
    }

    /// Names of the collections in the default namespace, sorted.
    pub async fn collections(&self) -> Result<Vec<String>, Error> {
        self.default_namespace().collections().await
    }

    /// An existing collection of the default namespace.
    pub async fn collection(&self, name: &str) -> Result<Collection, Error> {
        self.default_namespace().collection(name).await
    }

    /// A new collection in the default namespace; an error if one of that name exists.
    pub async fn create_collection(
        &self,
        name: &str,
        optimize: Optimize,
    ) -> Result<Collection, Error> {
        self.default_namespace()
            .create_collection(name, optimize)
            .await
    }

    /// The collection of that name, created with `optimize` if it does not exist yet.
    pub async fn get_or_create_collection(
        &self,
        name: &str,
        optimize: Optimize,
    ) -> Result<Collection, Error> {
        self.default_namespace()
            .get_or_create_collection(name, optimize)
            .await
    }

    /// Deletes a collection of the default namespace and its settings.
    pub async fn drop_collection(&self, name: &str) -> Result<(), Error> {
        self.default_namespace().drop_collection(name).await
    }
}

/// The collections of one namespace.
#[derive(Clone)]
pub struct ClientNamespace {
    inner: Arc<Inner>,
    name: String,
}

impl ClientNamespace {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Names of the collections, sorted.
    pub async fn collections(&self) -> Result<Vec<String>, Error> {
        let manifest = self.inner.database.latest().await?;
        Ok(collection_names(&manifest, &self.name))
    }

    /// An existing collection.
    pub async fn collection(&self, name: &str) -> Result<Collection, Error> {
        let manifest = self.inner.database.latest().await?;
        match settings(&manifest, &self.name, name) {
            Some(optimize) => Ok(self.handle(name, optimize)),
            None if manifest.index(&self.name, name).is_some() => Err(other_kind(name)),
            None => Err(Error::LayerNotFound {
                namespace: self.name.clone(),
                version: manifest.version,
                name: name.to_owned(),
                available: collection_names(&manifest, &self.name),
            }),
        }
    }

    /// A new collection; an error if one of that name exists.
    pub async fn create_collection(
        &self,
        name: &str,
        optimize: Optimize,
    ) -> Result<Collection, Error> {
        self.check_absent(name).await?;
        self.save_settings(name, &optimize).await?;
        Ok(self.handle(name, optimize))
    }

    /// Fails if any index of that name exists, of whatever kind.
    async fn check_absent(&self, name: &str) -> Result<(), Error> {
        if self
            .inner
            .database
            .latest()
            .await?
            .index(&self.name, name)
            .is_some()
        {
            return Err(Error::input(format!(
                "collection {name} already exists in namespace {}",
                self.name
            )));
        }
        Ok(())
    }

    /// The collection of that name, created with `optimize` if it does not exist yet.
    pub async fn get_or_create_collection(
        &self,
        name: &str,
        optimize: Optimize,
    ) -> Result<Collection, Error> {
        let manifest = self.inner.database.latest().await?;
        match settings(&manifest, &self.name, name) {
            Some(existing) => Ok(self.handle(name, existing)),
            None if manifest.index(&self.name, name).is_some() => Err(other_kind(name)),
            None => {
                self.save_settings(name, &optimize).await?;
                Ok(self.handle(name, optimize))
            }
        }
    }

    /// Deletes a collection and its settings.
    pub async fn drop_collection(&self, name: &str) -> Result<(), Error> {
        let mut txn = self.inner.database.namespace(&self.name)?.begin().await?;
        txn.drop_index(name);
        txn.commit().await?;
        self.inner.sync().await?;
        Ok(())
    }

    async fn save_settings(&self, name: &str, optimize: &Optimize) -> Result<(), Error> {
        let mut txn = self.inner.database.namespace(&self.name)?.begin().await?;
        txn.set_index_metadata(name, SETTINGS, Some(&optimize.to_json().to_string()));
        txn.commit().await?;
        self.inner.sync().await?;
        Ok(())
    }

    fn handle(&self, name: &str, optimize: Optimize) -> Collection {
        Collection {
            inner: self.inner.clone(),
            namespace: self.name.clone(),
            name: name.to_owned(),
            optimize,
        }
    }
}

/// Named documents to complete: add, delete and query them.
#[derive(Clone)]
pub struct Collection {
    inner: Arc<Inner>,
    namespace: String,
    name: String,
    optimize: Optimize,
}

impl Collection {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    fn key(&self) -> (String, String) {
        (self.namespace.clone(), self.name.clone())
    }

    pub fn optimize_setting(&self) -> &Optimize {
        &self.optimize
    }

    /// Adds documents, replacing any with the same id; durable on return, and visible to this client.
    /// Writes to one namespace that arrive while it commits share the next commit.
    pub async fn add(&self, documents: impl IntoIterator<Item = Document>) -> Result<u64, Error> {
        self.write(documents, std::iter::empty()).await
    }

    /// Deletes documents by id; ids that are not present are ignored.
    pub async fn delete(&self, ids: impl IntoIterator<Item = u64>) -> Result<u64, Error> {
        self.write(std::iter::empty(), ids).await
    }

    async fn write(
        &self,
        documents: impl IntoIterator<Item = Document>,
        deletes: impl IntoIterator<Item = u64>,
    ) -> Result<u64, Error> {
        let segment =
            crate::Segment::build_with(self.inner.database.build_options(), documents, deletes)?;
        let version = self
            .inner
            .enqueue(
                &self.namespace,
                &self.name,
                Change::Completion(Box::new(segment)),
            )
            .await?;
        self.inner
            .optimize_soon(self.key(), Format::Completion, &self.optimize);
        Ok(version)
    }

    /// Compacts now, whatever the setting; returns the new version if anything was merged.
    pub async fn optimize(&self) -> Result<Option<u64>, Error> {
        self.inner
            .compact(&self.key(), &Format::Completion, &self.optimize.policy())
            .await
    }

    /// Completions for `text`, best first.
    pub fn complete(&self, text: &str, query: &Query) -> Result<Vec<Completion>, Error> {
        self.inner.follow();
        let names: Vec<&str> = std::iter::once(self.name.as_str())
            .chain(query.layers.iter().map(String::as_str))
            .collect();
        let name = |layer: usize| names.get(layer).copied().unwrap_or_default().to_owned();
        let namespace = self.inner.engine.namespace(&self.namespace).ok();
        let held: Vec<Option<Arc<Index>>> = names
            .iter()
            .map(|n| namespace.as_ref().and_then(|ns| ns.get(n)))
            .collect();
        crate::search::validate_layer_weights(&query.layer_weights, names.len())?;
        if query
            .alias_weight
            .is_some_and(|w| !(w.is_finite() && w > 0.0 && w <= 1.0))
        {
            return Err(Error::input("alias_weight must be in (0, 1]"));
        }
        // The collection itself is empty until its first write is synced; other layers must exist.
        if !query.ignore_missing_layers {
            if let Some(missing) = (1..names.len()).find(|&i| held[i].is_none()) {
                return Err(Error::LayerNotFound {
                    namespace: self.namespace.clone(),
                    version: namespace.as_ref().map_or(0, |n| n.version()),
                    name: names[missing].to_owned(),
                    available: namespace.as_ref().map(|n| n.names()).unwrap_or_default(),
                });
            }
        }
        let layers: Vec<Option<&Index>> = held.iter().map(|i| i.as_deref()).collect();
        let mut search = SearchOptions::new(query.limit)
            .contexts(query.contexts.iter().cloned())
            .context_groups(query.context_groups.iter().cloned())
            .layer_weights(query.layer_weights.iter().copied());
        if let Some(weight) = query.alias_weight {
            search = search.alias_weight(weight);
        }
        let overfetch = self.inner.engine.overfetch();
        let mut fused: FxHashMap<u64, (Option<f64>, Option<f64>)> = FxHashMap::default();
        let mut out: Vec<Completion> = match &query.vector {
            Some(vector) => {
                let mut options = HybridOptions::default()
                    .contexts(query.contexts.iter().cloned())
                    .context_groups(query.context_groups.iter().cloned())
                    .layer_weights(query.layer_weights.iter().copied());
                options.alias_weight = query.alias_weight;
                crate::engine::layered_hybrid_search(
                    &layers,
                    text,
                    vector,
                    query.limit,
                    &options,
                    overfetch,
                )?
                .into_iter()
                .inspect(|h| {
                    fused.insert(h.id, (h.lexical_score, h.semantic_score));
                })
                .map(|h| Completion {
                    id: h.id,
                    key: h.key,
                    text: h.text,
                    score: h.score,
                    kind: h.kind,
                    highlights: h.highlights,
                    collection: name(h.layer),
                    details: None,
                })
                .collect()
            }
            None => layered_complete(&layers, text, &search, overfetch)
                .into_iter()
                .map(|h| completion(h.suggestion, name(h.layer)))
                .collect(),
        };
        if query.aliases && query.alias_weight.is_none() && out.len() < query.limit {
            let floor = out.iter().map(|c| c.score).fold(f64::INFINITY, f64::min);
            let aliases = layered_complete_aliases(&layers, text, &search, overfetch);
            let top = aliases.first().map_or(0.0, |a| a.suggestion.score);
            // Synonyms rank below every direct match, keeping their order, as typo corrections do.
            let scale = if floor.is_finite() && top > 0.0 {
                (floor * 0.95 / top).min(1.0)
            } else {
                1.0
            };
            for a in aliases {
                if out.len() >= query.limit {
                    break;
                }
                if out.iter().any(|c| c.id == a.suggestion.id) {
                    continue;
                }
                out.push(Completion {
                    id: a.suggestion.id,
                    key: a.suggestion.key,
                    text: a.suggestion.text,
                    score: a.suggestion.score * scale,
                    kind: MatchKind::Synonym,
                    highlights: Vec::new(),
                    collection: name(a.layer),
                    details: None,
                });
            }
        }
        if query.explain {
            for c in &mut out {
                let layer = names.iter().position(|n| *n == c.collection);
                let index = layer.and_then(|l| layers[l]);
                let (lexical, semantic) = match query.vector {
                    Some(_) => fused.get(&c.id).copied().unwrap_or_default(),
                    None => (Some(c.score), None),
                };
                c.details = index.map(|index| details(index, c, text, lexical, semantic));
            }
        }
        Ok(out)
    }

    /// Size and freshness, from the latest version and this client's view of it.
    pub async fn stats(&self) -> Result<CollectionStats, Error> {
        let documents = self
            .inner
            .engine
            .namespace(&self.namespace)
            .ok()
            .and_then(|n| n.get(&self.name))
            .map_or(0, |i| i.len());
        stats(&self.inner, &self.namespace, &self.name, documents).await
    }
}

/// A collection's stats, given the live documents this client serves.
async fn stats(
    inner: &Inner,
    namespace: &str,
    name: &str,
    documents: usize,
) -> Result<CollectionStats, Error> {
    let manifest = inner.database.latest().await?;
    let segments = manifest
        .index(namespace, name)
        .map_or(&[][..], |e| e.segments.as_slice());
    let synced_version = inner.replica.version().await;
    let state = inner.state();
    Ok(CollectionStats {
        documents,
        segments: segments.len(),
        bytes: segments.iter().map(|s| s.bytes).sum(),
        version: manifest.version,
        committed_at_ms: manifest.timestamp_ms,
        synced_version,
        synced_at_ms: state.synced_at_ms,
        sync_error: state.sync_error.clone(),
        optimize_error: state
            .optimize_errors
            .get(&(namespace.to_owned(), name.to_owned()))
            .cloned(),
    })
}

/// The error for opening a collection as a kind it is not.
fn other_kind(name: &str) -> Error {
    Error::input(format!(
        "collection {name} holds another kind of index; full-text collections open with text_collection"
    ))
}

fn completion(s: Suggestion, collection: String) -> Completion {
    Completion {
        id: s.id,
        key: s.key,
        text: s.text,
        score: s.score,
        kind: s.kind,
        highlights: s.highlights,
        collection,
        details: None,
    }
}

/// How `c` met `query`: against the alias that found it, or else against its text.
fn details(
    index: &Index,
    c: &Completion,
    query: &str,
    lexical_score: Option<f64>,
    semantic_score: Option<f64>,
) -> MatchDetails {
    let wanted = index.norm(crate::text::strip(query));
    let alias = |kind: AliasKind, fits: &dyn Fn(&str) -> bool| {
        index.document(c.id).and_then(|doc| {
            doc.aliases
                .into_iter()
                .filter(|a| a.kind == kind && fits(&index.norm(&a.text)))
                .min_by_key(|a| a.text.len())
                .map(|a| a.text)
        })
    };
    let max_edits = index.segment_config.max_edit_distance as usize;
    let fold = index.segment_config.fold;
    let matched = match c.kind {
        MatchKind::Synonym => alias(AliasKind::Synonym, &|a| a.starts_with(&wanted)),
        MatchKind::Abbreviation => alias(AliasKind::Abbreviation, &|a| a == wanted),
        // The synonym the query meets best: most words met, then fewest edits.
        MatchKind::FuzzySynonym => index.document(c.id).and_then(|doc| {
            doc.aliases
                .into_iter()
                .filter(|a| a.kind == AliasKind::Synonym)
                .min_by_key(|a| {
                    let (words, _) = crate::explain::explain(&a.text, query, max_edits, fold);
                    let missed = words.iter().filter(|w| w.word.is_none()).count();
                    let edits: usize = words.iter().map(|w| usize::from(w.edits)).sum();
                    (missed, edits, a.text.len())
                })
                .map(|a| a.text)
        }),
        _ => None,
    }
    .unwrap_or_else(|| c.text.clone());
    let (words, unmatched) = crate::explain::explain(&matched, query, max_edits, fold);
    MatchDetails {
        matched,
        words,
        unmatched,
        lexical_score,
        semantic_score,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docs() -> Vec<Document> {
        vec![
            Document::keyed("ps5", "PlayStation 5 Console", 0.9).with_abbreviation("PS5"),
            Document::keyed("psvr", "PlayStation VR2", 0.4),
            Document::keyed("anc", "Wireless Noise Cancelling Headphones", 0.7)
                .with_synonym("bluetooth headphones"),
        ]
    }

    fn keys(hits: &[Completion]) -> Vec<&str> {
        hits.iter()
            .map(|c| c.key.as_deref().unwrap_or_default())
            .collect()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_writes_share_commits_and_each_lands() {
        // Each request takes 5 ms, so writes queue while a commit runs, as on a remote store.
        let store = std::sync::Arc::new(crate::sim::FaultStore::default());
        store
            .latency_ms
            .store(5, std::sync::atomic::Ordering::SeqCst);
        let client = open(store.database(), IndexOptions::default(), None)
            .await
            .unwrap();
        let songs = client
            .get_or_create_collection("songs", Optimize::Off)
            .await
            .unwrap();
        let albums = client
            .get_or_create_collection("albums", Optimize::Off)
            .await
            .unwrap();
        let before = client.inner.database.latest().await.unwrap().version;
        let writes = (0..32u64).map(|id| {
            let collection = if id % 2 == 0 {
                songs.clone()
            } else {
                albums.clone()
            };
            async move {
                let version = collection
                    .add([Document::new(id, format!("title {id}"), 0.5)])
                    .await
                    .unwrap();
                (id, version)
            }
        });
        let written = futures::future::join_all(writes).await;
        let commits = client.inner.database.latest().await.unwrap().version - before;
        assert!(commits < 32, "{commits} commits for 32 writes");
        for (id, version) in written {
            let manifest = client.inner.database.manifest(version).await.unwrap();
            let name = if id % 2 == 0 { "songs" } else { "albums" };
            let index = client
                .inner
                .database
                .open_index(&manifest, name, IndexOptions::default())
                .await
                .unwrap();
            assert!(
                index.documents().any(|d| d.id == id),
                "{id} missing at {version}"
            );
        }
    }

    #[tokio::test]
    async fn collections_add_complete_delete_and_stats() {
        let client = connect("memory://", ConnectOptions::default().sync_every(None))
            .await
            .unwrap();
        let products = client
            .get_or_create_collection("products", Optimize::Off)
            .await
            .unwrap();
        assert_eq!(client.collections().await.unwrap(), ["products"]);
        products.add(docs()).await.unwrap();
        let hits = products.complete("play", &Query::default()).unwrap();
        assert_eq!(keys(&hits), ["ps5", "psvr"]);
        assert_eq!(hits[0].collection, "products");

        products.delete([crate::key_id("psvr")]).await.unwrap();
        assert_eq!(
            keys(&products.complete("play", &Query::default()).unwrap()),
            ["ps5"]
        );

        let plain = products.complete("bluetooth", &Query::default()).unwrap();
        assert!(plain.is_empty());
        let synonyms = products
            .complete("bluetooth", &Query::default().aliases(true))
            .unwrap();
        assert_eq!(keys(&synonyms), ["anc"]);
        assert_eq!(synonyms[0].kind, MatchKind::Synonym);

        let stats = products.stats().await.unwrap();
        assert_eq!(stats.documents, 2);
        assert_eq!(stats.segments, 2);
        assert_eq!(stats.synced_version, stats.version);
        products.optimize().await.unwrap();
        assert_eq!(products.stats().await.unwrap().segments, 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn readers_follow_and_writers_optimize_by_themselves() {
        let dir = tempfile::tempdir().unwrap();
        let url = dir.path().to_str().unwrap();
        let writer = connect(url, ConnectOptions::default().sync_every(None))
            .await
            .unwrap();
        let auto = Optimize::Auto {
            policy: CompactionPolicy::default().fanout(2),
            min_interval: Duration::ZERO,
        };
        let written = writer.create_collection("products", auto).await.unwrap();
        let reader = connect(
            url,
            ConnectOptions::default().sync_every(Some(Duration::from_millis(20))),
        )
        .await
        .unwrap();
        let read = reader.collection("products").await.unwrap();
        assert!(read.complete("play", &Query::default()).unwrap().is_empty());

        for doc in docs() {
            written.add([doc]).await.unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while read.complete("play", &Query::default()).unwrap().len() < 2 {
            assert!(Instant::now() < deadline, "the reader never caught up");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        while written.stats().await.unwrap().segments > 2 {
            assert!(Instant::now() < deadline, "the writer never compacted");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn layers_override_and_settings_persist() {
        let client = connect("memory://", ConnectOptions::default().sync_every(None))
            .await
            .unwrap();
        let shared = client
            .create_collection("shared", Optimize::default())
            .await
            .unwrap();
        shared.add(docs()).await.unwrap();
        let acme = client
            .create_collection("acme", Optimize::Off)
            .await
            .unwrap();
        acme.add([Document::keyed("psvr", "PlayStation VR2 Bundle", 0.4)])
            .await
            .unwrap();
        let hits = shared
            .complete("play", &Query::default().layers(vec!["acme".into()]))
            .unwrap();
        assert_eq!(hits[1].text, "PlayStation VR2 Bundle");
        assert_eq!(hits[1].collection, "acme");

        assert!(client
            .create_collection("acme", Optimize::default())
            .await
            .is_err());
        assert!(matches!(
            client.collection("acme").await.unwrap().optimize_setting(),
            Optimize::Off
        ));
        assert!(client.collection("missing").await.is_err());
        client.drop_collection("acme").await.unwrap();
        assert_eq!(client.collections().await.unwrap(), ["shared"]);
    }

    #[tokio::test]
    async fn explain_names_the_words_that_met_and_the_ones_left_over() {
        let unit = |head: &[f32]| -> Vec<f32> { head.iter().copied().chain([0.0; 6]).collect() };
        let client = connect("memory://", ConnectOptions::default().sync_every(None))
            .await
            .unwrap();
        let orgs = client
            .get_or_create_collection("orgs", Optimize::Off)
            .await
            .unwrap();
        orgs.add([
            Document::keyed("novo", "Novo Nordisk", 0.5).with_vector(unit(&[1.0, 0.0])),
            Document::keyed("fund", "Novo Nordisk Foundation", 0.5).with_vector(unit(&[0.8, 0.6])),
            Document::keyed("bnp", "Bangladesh Nationalist Party", 0.5)
                .with_abbreviation("BNP")
                .with_synonym("Jatiyatabadi Dal"),
        ])
        .await
        .unwrap();

        let hits = orgs
            .complete("novo nordisk", &Query::default().explain(true))
            .unwrap();
        assert_eq!(keys(&hits), ["novo", "fund"]);
        let details: Vec<&MatchDetails> =
            hits.iter().map(|c| c.details.as_ref().unwrap()).collect();
        assert!(details[0].unmatched.is_empty() && details[0].all_words_matched());
        assert_eq!(details[1].unmatched, ["Foundation"]);
        assert_eq!(details[1].lexical_score, Some(hits[1].score));
        assert!(orgs.complete("novo", &Query::default()).unwrap()[0]
            .details
            .is_none());

        let typo = orgs
            .complete("nordsk", &Query::default().explain(true))
            .unwrap();
        let words = &typo[0].details.as_ref().unwrap().words;
        assert_eq!(words[0].word.as_deref(), Some("Nordisk"));
        assert_eq!(words[0].edits, 1);

        let abbreviation = orgs
            .complete("bnp", &Query::default().explain(true))
            .unwrap();
        assert_eq!(abbreviation[0].kind, MatchKind::Abbreviation);
        assert_eq!(abbreviation[0].details.as_ref().unwrap().matched, "BNP");
        let synonym = orgs
            .complete("jatiya", &Query::default().aliases(true).explain(true))
            .unwrap();
        let details = synonym[0].details.as_ref().unwrap();
        assert_eq!(details.matched, "Jatiyatabadi Dal");
        assert_eq!(details.unmatched, ["Dal"]);

        let hybrid = orgs
            .complete(
                "novo",
                &Query::default()
                    .vector(Some(unit(&[0.8, 0.6])))
                    .explain(true),
            )
            .unwrap();
        for c in &hybrid {
            let details = c.details.as_ref().unwrap();
            assert!(details.lexical_score.is_some() && details.semantic_score.is_some());
        }
    }

    #[tokio::test]
    async fn weighted_aliases_rank_with_texts_and_explain_the_synonym() {
        let options = ConnectOptions::default()
            .sync_every(None)
            .build(BuildOptions::default().alias_typos(true));
        let client = connect("memory://", options).await.unwrap();
        let orgs = client
            .get_or_create_collection("orgs", Optimize::Off)
            .await
            .unwrap();
        orgs.add([
            Document::keyed("bnp", "Bangladesh Nationalist Party", 0.5)
                .with_synonym("Jatiyatabadi Dal"),
            Document::keyed("jp", "Jatiya Party", 0.5),
        ])
        .await
        .unwrap();
        let weighted = Query::default().alias_weight(Some(0.9)).explain(true);
        let hits = orgs.complete("jatiyatabdi", &weighted).unwrap();
        assert_eq!(keys(&hits), ["bnp"]);
        assert_eq!(hits[0].kind, MatchKind::FuzzySynonym);
        let details = hits[0].details.as_ref().unwrap();
        assert_eq!(details.matched, "Jatiyatabadi Dal");
        assert_eq!(details.edits(), 1);
        for bad in [0.0, 1.5, f64::NAN] {
            let query = Query::default().alias_weight(Some(bad));
            assert!(orgs.complete("jatiya", &query).is_err());
        }
    }

    #[tokio::test]
    async fn context_groups_each_need_one_of_their_contexts() {
        let client = connect("memory://", ConnectOptions::default().sync_every(None))
            .await
            .unwrap();
        let names = client
            .get_or_create_collection("names", Optimize::Off)
            .await
            .unwrap();
        let doc = |key: &str, text: &str, tags: &[&str]| {
            tags.iter()
                .fold(Document::keyed(key, text, 0.5), |d, t| d.with_context(*t))
        };
        names
            .add([
                doc("p1", "Kader Person", &["type=person", "coll=a"]),
                doc("p2", "Kader Other", &["type=person", "coll=b"]),
                doc("o1", "Kader Org", &["type=org", "coll=a"]),
            ])
            .await
            .unwrap();
        let found = |query: Query| {
            let mut found: Vec<String> = names
                .complete("kader", &query)
                .unwrap()
                .into_iter()
                .filter_map(|c| c.key)
                .collect();
            found.sort();
            found
        };
        assert_eq!(
            found(Query::default().contexts(vec!["coll=a".into()])),
            ["o1", "p1"]
        );
        let groups = |g: &[&[&str]]| -> Vec<Vec<String>> {
            g.iter()
                .map(|l| l.iter().map(|s| s.to_string()).collect())
                .collect()
        };
        assert_eq!(
            found(Query::default().context_groups(groups(&[&["type=person"], &["coll=a"]]))),
            ["p1"]
        );
        assert_eq!(
            found(
                Query::default().context_groups(groups(&[&["type=person"], &["coll=a", "coll=b"]]))
            ),
            ["p1", "p2"]
        );
        assert_eq!(
            found(
                Query::default()
                    .contexts(vec!["coll=b".into()])
                    .context_groups(groups(&[&["type=org"]]))
            ),
            Vec::<String>::new()
        );
        assert_eq!(
            found(Query::default().context_groups(groups(&[&[]]))).len(),
            3
        );
    }
}
