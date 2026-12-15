//! Object storage behind a URL: a local path, `file://`, `memory://`, `s3://`, `gs://` or `az://`.

use std::path::{Path as FsPath, PathBuf};
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use futures::{StreamExt, TryStreamExt};
use object_store::local::LocalFileSystem;
use object_store::memory::InMemory;
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt, PutMode, PutOptions, PutPayload, TagSet};
use url::Url;

use crate::Error;

/// Log target, kept from when this code lived in completype.
const TARGET: &str = "completype::store";

/// A segment format the store can open from a local file or from downloaded bytes.
pub trait Load: Sized {
    /// Opens a local or cached file, typically memory-mapped.
    fn open(path: &FsPath) -> Result<Self, Error>;
    fn from_bytes(data: Vec<u8>) -> Result<Self, Error>;
    /// Checks a cached copy in full before it is trusted.
    fn verify(&self) -> Result<(), Error>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ObjectInfo {
    pub key: String,
    pub size: u64,
    pub modified_ms: i64,
}

/// Async access to one prefix of an object store. Keys are `/`-separated and relative to it.
#[derive(Clone, Debug)]
pub struct Store {
    inner: Arc<dyn ObjectStore>,
    /// The process `inner` was opened in, and how to reopen a remote store in a forked child.
    pid: u32,
    reopen: Option<Arc<Reopen>>,
    prefix: Path,
    local_root: Option<PathBuf>,
    /// Where remote segments are downloaded to and memory-mapped from, per store URL.
    cache: Option<PathBuf>,
    namespace: String,
    /// Tags on every object written, e.g. to select bucket lifecycle rules.
    tags: TagSet,
    /// Whether the store refuses a second create-only write of one key, once checked.
    create_only: Arc<std::sync::OnceLock<bool>>,
}

impl Store {
    pub async fn open(url: &str) -> Result<Self, Error> {
        Self::open_with(url, Vec::<(String, String)>::new()).await
    }

    /// `options` are `object_store` config keys (e.g. `aws_access_key_id`, `aws_region`,
    /// `aws_endpoint`) and override anything found in the environment or AWS config files.
    pub async fn open_with<K: Into<String>, V: Into<String>>(
        url: &str,
        options: impl IntoIterator<Item = (K, V)>,
    ) -> Result<Self, Error> {
        let options: Vec<(String, String)> = options
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect();
        if !url.contains("://") {
            return Self::local(FsPath::new(url));
        }
        let parsed =
            Url::parse(url).map_err(|e| Error::input(format!("invalid store url {url:?}: {e}")))?;
        let prefix = Path::from_url_path(parsed.path()).map_err(object_store::Error::from)?;
        let (inner, reopen): (Arc<dyn ObjectStore>, _) = match parsed.scheme() {
            "file" => {
                let path = parsed
                    .to_file_path()
                    .map_err(|_| Error::input(format!("invalid file url {url:?}")))?;
                return Self::local(&path);
            }
            "memory" => (Arc::new(InMemory::new()), None),
            _ => (
                remote(&parsed, options.clone()).await?,
                Some(Arc::new(Reopen {
                    url: parsed.clone(),
                    options,
                    current: Mutex::default(),
                })),
            ),
        };
        let namespace = url
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "._-".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        Ok(Self {
            inner,
            pid: std::process::id(),
            reopen,
            prefix,
            local_root: None,
            cache: None,
            namespace,
            tags: TagSet::default(),
            create_only: Arc::default(),
        })
    }

    #[doc(hidden)]
    pub fn from_object_store(inner: Arc<dyn ObjectStore>) -> Self {
        Self {
            inner,
            prefix: Path::default(),
            local_root: None,
            cache: None,
            namespace: "test".into(),
            tags: TagSet::default(),
            pid: std::process::id(),
            reopen: None,
            create_only: Arc::default(),
        }
    }

    fn local(path: &FsPath) -> Result<Self, Error> {
        std::fs::create_dir_all(path)?;
        let root = path.canonicalize()?;
        let inner = Arc::new(LocalFileSystem::new_with_prefix(&root)?);
        Ok(Self {
            inner,
            pid: std::process::id(),
            reopen: None,
            prefix: Path::default(),
            local_root: Some(root),
            cache: None,
            namespace: String::new(),
            tags: TagSet::default(),
            create_only: Arc::default(),
        })
    }

    /// This process's client: a forked child reopens a remote store, whose connections and
    /// credential refreshes belong to the parent's threads.
    async fn client(&self) -> Result<Arc<dyn ObjectStore>, Error> {
        match &self.reopen {
            Some(reopen) if std::process::id() != self.pid => reopen.client().await,
            _ => Ok(self.inner.clone()),
        }
    }

    fn path(&self, key: &str) -> Path {
        let key = key.trim_matches('/');
        match (self.prefix.as_ref().is_empty(), key.is_empty()) {
            (true, _) => Path::from(key),
            (false, true) => self.prefix.clone(),
            (false, false) => Path::from(format!("{}/{key}", self.prefix)),
        }
    }

    pub async fn get(&self, key: &str) -> Result<Vec<u8>, Error> {
        let client = self.client().await?;
        let path = self.path(key);
        let bytes = retry(|| async { client.get(&path).await?.bytes().await }).await?;
        Ok(bytes.to_vec())
    }

    /// Tags every object this store writes from now on; S3 and Azure keep them, other stores ignore them.
    pub fn with_tags<K: AsRef<str>, V: AsRef<str>>(
        mut self,
        tags: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        let mut set = TagSet::default();
        for (key, value) in tags {
            set.push(key.as_ref(), value.as_ref());
        }
        self.tags = set;
        self
    }

    /// The tags written with every object, URL-encoded as S3 takes them.
    pub fn tags(&self) -> &str {
        self.tags.encoded()
    }

    pub async fn put(&self, key: &str, data: Vec<u8>) -> Result<(), Error> {
        let options = PutOptions {
            tags: self.tags.clone(),
            ..PutOptions::default()
        };
        let client = self.client().await?;
        let (path, payload) = (self.path(key), PutPayload::from(data));
        retry(|| client.put_opts(&path, payload.clone(), options.clone())).await?;
        Ok(())
    }

    /// Writes only if `key` does not exist yet, atomically (S3 `If-None-Match: *`). Returns
    /// whether it wrote.
    pub async fn put_if_absent(&self, key: &str, data: Vec<u8>) -> Result<bool, Error> {
        let options = PutOptions {
            mode: PutMode::Create,
            tags: self.tags.clone(),
            ..PutOptions::default()
        };
        match self
            .client()
            .await?
            .put_opts(&self.path(key), PutPayload::from(data), options)
            .await
        {
            Ok(_) => Ok(true),
            Err(object_store::Error::AlreadyExists { .. }) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Like [`Store::put_if_absent`], but an existing object holding exactly `data` counts as
    /// written: the client retries a timed-out request, which then finds its own first attempt.
    /// Only for data no other writer can produce.
    #[doc(hidden)]
    pub async fn put_unique_if_absent(&self, key: &str, data: Vec<u8>) -> Result<bool, Error> {
        if self.put_if_absent(key, data.clone()).await? {
            return Ok(true);
        }
        match self.get(key).await {
            Ok(found) => Ok(found == data),
            Err(Error::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Fails unless the store refuses a second create-only write of one key, as every commit,
    /// lease and change set relies on. Checked once per store.
    #[doc(hidden)]
    pub async fn check_create_only(&self) -> Result<(), Error> {
        if self.create_only.get().is_none() {
            let key = format!("_probe/{}", uuid::Uuid::new_v4().simple());
            let first = self.put_unique_if_absent(&key, b"first".to_vec()).await?;
            let second = self.put_if_absent(&key, b"second".to_vec()).await?;
            let _ = self.delete(&key).await;
            let _ = self.create_only.set(first && !second);
        }
        if self.create_only.get() == Some(&true) {
            Ok(())
        } else {
            Err(Error::input(
                "the store does not enforce create-only writes (If-None-Match), so concurrent \
                 writers could overwrite each other; completype does not write to it",
            ))
        }
    }

    pub async fn delete(&self, key: &str) -> Result<(), Error> {
        let client = self.client().await?;
        let path = self.path(key);
        retry(|| client.delete(&path)).await?;
        Ok(())
    }

    /// Deletes many keys, in bulk requests where the store supports them (S3: 1,000 per call).
    /// Missing keys are not an error.
    pub async fn delete_many(&self, keys: impl IntoIterator<Item = &str>) -> Result<(), Error> {
        let paths: Vec<object_store::Result<Path>> =
            keys.into_iter().map(|k| Ok(self.path(k))).collect();
        let results = self
            .client()
            .await?
            .delete_stream(futures::stream::iter(paths).boxed());
        let outcomes: Vec<object_store::Result<Path>> = results.collect().await;
        for outcome in outcomes {
            match outcome {
                Ok(_) | Err(object_store::Error::NotFound { .. }) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    /// Keys under `prefix`, sorted.
    pub async fn list(&self, prefix: &str) -> Result<Vec<String>, Error> {
        Ok(self
            .list_objects(prefix)
            .await?
            .into_iter()
            .map(|o| o.key)
            .collect())
    }

    /// Keys under `prefix` with their size and modification time, sorted by key.
    pub async fn list_objects(&self, prefix: &str) -> Result<Vec<ObjectInfo>, Error> {
        let client = self.client().await?;
        let path = self.path(prefix);
        self.collect(|| client.list(Some(&path))).await
    }

    /// Like [`Store::list_objects`], but only keys sorting after `after`.
    pub async fn list_objects_after(
        &self,
        prefix: &str,
        after: &str,
    ) -> Result<Vec<ObjectInfo>, Error> {
        let client = self.client().await?;
        let (path, after) = (self.path(prefix), self.path(after));
        self.collect(|| client.list_with_offset(Some(&path), &after))
            .await
    }

    async fn collect(
        &self,
        listing: impl Fn() -> futures::stream::BoxStream<
            'static,
            object_store::Result<object_store::ObjectMeta>,
        >,
    ) -> Result<Vec<ObjectInfo>, Error> {
        let metas: Vec<_> = retry(|| listing().try_collect::<Vec<_>>()).await?;
        let prefix = self.prefix.as_ref();
        // Keys not strictly under the prefix, such as a console-created folder marker, are skipped.
        let relative = |location: &str| match prefix {
            "" => Some(location.to_owned()),
            _ => location
                .strip_prefix(prefix)?
                .strip_prefix('/')
                .map(str::to_owned),
        };
        let mut objects: Vec<ObjectInfo> = metas
            .into_iter()
            .filter_map(|m| {
                Some(ObjectInfo {
                    key: relative(m.location.as_ref())?,
                    size: m.size,
                    modified_ms: m.last_modified.timestamp_millis(),
                })
            })
            .collect();
        objects.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(objects)
    }

    /// The store's own clock, read from the timestamp of a probe object, so age checks do not
    /// depend on this machine's clock.
    pub async fn now_ms(&self) -> Result<i64, Error> {
        let key = format!("_clock/{}", uuid::Uuid::new_v4().simple());
        self.put(&key, Vec::new()).await?;
        let client = self.client().await?;
        let path = self.path(&key);
        let modified = retry(|| client.head(&path))
            .await?
            .last_modified
            .timestamp_millis();
        self.delete(&key).await?;
        Ok(modified)
    }

    /// Caches remote segments in `dir`, so they are memory-mapped rather than held in memory.
    /// Has no effect on local stores.
    pub fn with_cache_dir(mut self, dir: impl AsRef<FsPath>) -> Result<Self, Error> {
        if self.local_root.is_none() {
            let dir = dir.as_ref().join(&self.namespace);
            std::fs::create_dir_all(&dir)?;
            self.cache = Some(dir.canonicalize()?);
        }
        Ok(self)
    }

    /// Loads a segment. Local and cached files are memory-mapped rather than read.
    pub async fn load<T: Load>(&self, key: &str) -> Result<T, Error> {
        if let Some(root) = &self.local_root {
            let path = root.join(self.path(key).as_ref());
            if !path.is_file() {
                return Err(Error::NotFound(key.to_owned()));
            }
            return T::open(&path);
        }
        let Some(cache) = &self.cache else {
            return T::from_bytes(self.get(key).await?);
        };
        let client = self.client().await?;
        let path = self.path(key);
        let meta = retry(|| client.head(&path)).await?;
        let tag: String = meta
            .e_tag
            .as_deref()
            .unwrap_or("none")
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        self.cached_segment(cache, key, &tag, None).await
    }

    /// Like [`Store::load`] for a key that is never overwritten, so a cached copy is used
    /// without asking the store. `size`, if known, must match the cached file.
    pub async fn load_immutable<T: Load>(&self, key: &str, size: Option<u64>) -> Result<T, Error> {
        match &self.cache {
            Some(cache) if self.local_root.is_none() => {
                self.cached_segment(cache, key, "immutable", size).await
            }
            _ => self.load(key).await,
        }
    }

    async fn cached_segment<T: Load>(
        &self,
        cache: &FsPath,
        key: &str,
        tag: &str,
        size: Option<u64>,
    ) -> Result<T, Error> {
        let location = self.path(key);
        let path = cache.join(format!("{}.{tag}", key.trim_matches('/')));
        if path.is_file() {
            let size_ok = size.is_none_or(|s| std::fs::metadata(&path).is_ok_and(|m| m.len() == s));
            match T::open(&path).and_then(|s| s.verify().map(|()| s)) {
                Ok(segment) if size_ok => return Ok(segment),
                _ => std::fs::remove_file(&path)?,
            }
        }
        std::fs::create_dir_all(path.parent().unwrap_or(cache))?;
        let partial = path.with_extension(format!("{}.partial", uuid::Uuid::new_v4().simple()));
        let download = async {
            let mut file = std::fs::File::create(&partial)?;
            let mut stream = self.client().await?.get(&location).await?.into_stream();
            while let Some(chunk) = stream.try_next().await? {
                std::io::Write::write_all(&mut file, &chunk)?;
            }
            file.sync_all()?;
            std::fs::rename(&partial, &path)?;
            Ok::<_, Error>(())
        };
        if let Err(e) = download.await {
            let _ = std::fs::remove_file(&partial);
            return Err(e);
        }
        let segment = T::open(&path)?;
        segment.verify()?;
        Ok(segment)
    }

    /// Deletes cached files except those of `keep`; returns how many it deleted. Mapped files
    /// stay readable after deletion on Unix.
    pub fn prune_cache<'a>(&self, keep: impl IntoIterator<Item = &'a str>) -> Result<usize, Error> {
        let Some(cache) = &self.cache else {
            return Ok(0);
        };
        let keep: std::collections::HashSet<String> = keep
            .into_iter()
            .map(|k| k.trim_matches('/').to_owned())
            .collect();
        let mut removed = 0;
        let mut dirs = vec![cache.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir)? {
                let path = entry?.path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                let relative = path
                    .strip_prefix(cache)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                let key = relative
                    .rsplit_once('.')
                    .map_or(relative.as_str(), |(k, _)| k);
                if relative.ends_with(".partial") || !keep.contains(key) {
                    std::fs::remove_file(&path)?;
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }
}

/// Runs a future to completion on completype's internal runtime. Do not call from async code.
/// Attempts of a read, listing, delete or plain write before its error is returned.
pub const ATTEMPTS: usize = 5;

/// Whether `error` may pass on a retry: anything but a missing object or a definite answer.
fn transient(error: &object_store::Error) -> bool {
    !matches!(
        error,
        object_store::Error::NotFound { .. }
            | object_store::Error::AlreadyExists { .. }
            | object_store::Error::Precondition { .. }
            | object_store::Error::NotModified { .. }
            | object_store::Error::PermissionDenied { .. }
            | object_store::Error::Unauthenticated { .. }
            | object_store::Error::NotSupported { .. }
            | object_store::Error::NotImplemented { .. }
            | object_store::Error::InvalidPath { .. }
            | object_store::Error::UnknownConfigurationKey { .. }
    )
}

/// Runs a request again after transient errors. Never used for create-only writes, whose
/// outcome after an error the caller must read back instead.
async fn retry<T, F, Fut>(mut request: F) -> object_store::Result<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = object_store::Result<T>>,
{
    let mut attempt = 0;
    loop {
        match request().await {
            Err(e) if transient(&e) && attempt + 1 < ATTEMPTS => {
                attempt += 1;
                tracing::debug!(target: TARGET, attempt, error = %e, "retrying a store request");
                backoff(attempt).await;
            }
            result => return result,
        }
    }
}

/// A random draw below `n`; seeded when a simulation runs on this thread.
fn jitter(n: u64) -> u64 {
    if let Some(drawn) = JITTER.with(|j| j.get().map(|state| splitmix(j, state) % n.max(1))) {
        return drawn;
    }
    (uuid::Uuid::new_v4().as_u128() % u128::from(n)) as u64
}

thread_local! {
    static JITTER: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

fn splitmix(cell: &std::cell::Cell<Option<u64>>, state: u64) -> u64 {
    let state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    cell.set(Some(state));
    let mut z = state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Seeds backoff jitter on this thread, so a simulation replays the same requests; `None` unseeds.
pub fn set_jitter(seed: Option<u64>) {
    JITTER.with(|j| j.set(seed));
}

/// Exponential backoff with full jitter, from 10 ms up to 1 s.
#[doc(hidden)]
pub async fn backoff(attempt: usize) {
    let cap = (10u64 << attempt.min(7)).min(1000);
    tokio::time::sleep(std::time::Duration::from_millis(jitter(cap + 1))).await;
}

pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    runtime().block_on(future)
}

/// Runs `future` on the library's own runtime.
#[doc(hidden)]
pub fn spawn<F>(future: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    runtime().spawn(future);
}

/// This process's runtime. A forked child starts its own, as the parent's threads are gone; the
/// parent's copy is leaked, since dropping it would wait for them.
fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: AtomicPtr<tokio::runtime::Runtime> = AtomicPtr::new(std::ptr::null_mut());
    static OWNER: AtomicU32 = AtomicU32::new(0);
    static START: Mutex<()> = Mutex::new(());
    let pid = std::process::id();
    let current = || {
        let runtime = RUNTIME.load(Ordering::Acquire);
        // SAFETY: runtimes are never freed, so a stored pointer stays valid.
        (OWNER.load(Ordering::Acquire) == pid && !runtime.is_null()).then(|| unsafe { &*runtime })
    };
    if let Some(runtime) = current() {
        return runtime;
    }
    let _start = START.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(runtime) = current() {
        return runtime;
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("completype-store")
        .enable_all()
        .build()
        .expect("failed to start the storage runtime");
    RUNTIME.store(Box::into_raw(Box::new(runtime)), Ordering::Release);
    OWNER.store(pid, Ordering::Release);
    current().expect("the runtime was just stored")
}

/// [`Store`] for synchronous callers, run on an internal runtime. Do not call from async code.
#[derive(Clone, Debug)]
pub struct BlockingStore(Store);

impl BlockingStore {
    pub fn open(url: &str) -> Result<Self, Error> {
        runtime().block_on(Store::open(url)).map(Self)
    }

    pub fn open_with<K: Into<String>, V: Into<String>>(
        url: &str,
        options: impl IntoIterator<Item = (K, V)>,
    ) -> Result<Self, Error> {
        runtime().block_on(Store::open_with(url, options)).map(Self)
    }

    pub fn get(&self, key: &str) -> Result<Vec<u8>, Error> {
        runtime().block_on(self.0.get(key))
    }

    pub fn put(&self, key: &str, data: Vec<u8>) -> Result<(), Error> {
        runtime().block_on(self.0.put(key, data))
    }

    pub fn put_if_absent(&self, key: &str, data: Vec<u8>) -> Result<bool, Error> {
        runtime().block_on(self.0.put_if_absent(key, data))
    }

    pub fn delete(&self, key: &str) -> Result<(), Error> {
        runtime().block_on(self.0.delete(key))
    }

    pub fn list(&self, prefix: &str) -> Result<Vec<String>, Error> {
        runtime().block_on(self.0.list(prefix))
    }

    pub fn load<T: Load>(&self, key: &str) -> Result<T, Error> {
        runtime().block_on(self.0.load(key))
    }

    pub fn with_cache_dir(self, dir: impl AsRef<FsPath>) -> Result<Self, Error> {
        self.0.with_cache_dir(dir).map(Self)
    }

    pub fn with_tags<K: AsRef<str>, V: AsRef<str>>(
        self,
        tags: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        Self(self.0.with_tags(tags))
    }

    pub fn prune_cache<'a>(&self, keep: impl IntoIterator<Item = &'a str>) -> Result<usize, Error> {
        self.0.prune_cache(keep)
    }

    pub fn load_immutable<T: Load>(&self, key: &str, size: Option<u64>) -> Result<T, Error> {
        runtime().block_on(self.0.load_immutable(key, size))
    }

    pub fn inner(&self) -> &Store {
        &self.0
    }
}

async fn remote(url: &Url, options: Vec<(String, String)>) -> Result<Arc<dyn ObjectStore>, Error> {
    Ok(match url.scheme() {
        #[cfg(feature = "aws")]
        "s3" | "s3a" => s3::build(url, options).await?,
        _ => object_store::parse_url_opts(url, options)?.0.into(),
    })
}

/// A remote store's settings, to open it again in a forked child.
#[derive(Debug)]
struct Reopen {
    url: Url,
    options: Vec<(String, String)>,
    current: Mutex<Option<(u32, Arc<dyn ObjectStore>)>>,
}

impl Reopen {
    async fn client(&self) -> Result<Arc<dyn ObjectStore>, Error> {
        let pid = std::process::id();
        let current = || self.current.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, client)) = current().as_ref().filter(|(owner, _)| *owner == pid) {
            return Ok(client.clone());
        }
        let client = remote(&self.url, self.options.clone()).await?;
        *current() = Some((pid, client.clone()));
        Ok(client)
    }
}

#[cfg(feature = "aws")]
mod s3 {
    use std::sync::Arc;

    use object_store::aws::{AmazonS3Builder, AmazonS3ConfigKey};
    use object_store::ObjectStore;
    use url::Url;

    use crate::Error;

    pub(super) async fn build(
        url: &Url,
        options: Vec<(String, String)>,
    ) -> Result<Arc<dyn ObjectStore>, Error> {
        let mut builder = AmazonS3Builder::from_env().with_url(url.as_str());
        for (key, value) in options {
            builder = builder.with_config(key.parse()?, value);
        }
        // Explicit or environment keys win; otherwise the AWS SDK chain resolves them like boto3.
        #[cfg(feature = "aws-credentials")]
        if builder
            .get_config_value(&AmazonS3ConfigKey::AccessKeyId)
            .is_none()
        {
            builder = sdk::attach(builder).await?;
        }
        if builder
            .get_config_value(&AmazonS3ConfigKey::Region)
            .is_none()
        {
            let bucket = url.host_str().unwrap_or_default();
            let region =
                object_store::aws::resolve_bucket_region(bucket, &Default::default()).await?;
            builder = builder.with_region(region);
        }
        Ok(Arc::new(builder.build()?))
    }

    #[cfg(feature = "aws-credentials")]
    mod sdk {
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, SystemTime};

        use aws_config::BehaviorVersion;
        use aws_credential_types::provider::{ProvideCredentials, SharedCredentialsProvider};
        use object_store::aws::{AmazonS3Builder, AmazonS3ConfigKey, AwsCredential};
        use object_store::CredentialProvider;

        use crate::Error;

        /// Adds the AWS SDK default credential chain, and its region if none is configured.
        pub(super) async fn attach(mut builder: AmazonS3Builder) -> Result<AmazonS3Builder, Error> {
            let config = aws_config::defaults(BehaviorVersion::latest()).load().await;
            if let Some(provider) = config.credentials_provider() {
                builder = builder.with_credentials(Arc::new(SdkCredentials {
                    provider,
                    cached: Mutex::default(),
                }));
            }
            if let (None, Some(region)) = (
                builder.get_config_value(&AmazonS3ConfigKey::Region),
                config.region(),
            ) {
                builder = builder.with_region(region.to_string());
            }
            Ok(builder)
        }

        type Cached = Option<(Arc<AwsCredential>, Option<SystemTime>)>;

        #[derive(Debug)]
        struct SdkCredentials {
            provider: SharedCredentialsProvider,
            cached: Mutex<Cached>,
        }

        #[async_trait::async_trait]
        impl CredentialProvider for SdkCredentials {
            type Credential = AwsCredential;

            async fn get_credential(&self) -> object_store::Result<Arc<AwsCredential>> {
                let fresh_until = SystemTime::now() + Duration::from_secs(300);
                if let Some((credential, expiry)) =
                    &*self.cached.lock().unwrap_or_else(|e| e.into_inner())
                {
                    if expiry.is_none_or(|e| e > fresh_until) {
                        return Ok(credential.clone());
                    }
                }
                let resolved = self.provider.provide_credentials().await.map_err(|e| {
                    object_store::Error::Generic {
                        store: "S3",
                        source: Box::new(e),
                    }
                })?;
                let credential = Arc::new(AwsCredential {
                    key_id: resolved.access_key_id().to_owned(),
                    secret_key: resolved.secret_access_key().to_owned(),
                    token: resolved.session_token().map(str::to_owned),
                });
                *self.cached.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some((credential.clone(), resolved.expiry()));
                Ok(credential)
            }
        }
    }
}
