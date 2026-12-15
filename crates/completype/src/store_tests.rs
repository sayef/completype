//! Tests of segment storage and of commits under store faults.

use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use completype_store::testing::ATTEMPTS;
use object_store::memory::InMemory;
use object_store::path::Path;
use object_store::{ObjectStore, PutOptions, PutPayload};

use crate::{BlockingSegmentStore, BlockingStore, Document, Error, Segment, Store};

/// An in-memory store that records the tags each write carries.
#[derive(Debug, Default)]
struct Recording {
    inner: InMemory,
    tags: std::sync::Mutex<Vec<String>>,
}

impl std::fmt::Display for Recording {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Recording")
    }
}

#[async_trait::async_trait]
impl ObjectStore for Recording {
    async fn put_opts(
        &self,
        location: &Path,
        payload: PutPayload,
        opts: PutOptions,
    ) -> object_store::Result<object_store::PutResult> {
        self.tags
            .lock()
            .unwrap()
            .push(opts.tags.encoded().to_owned());
        self.inner.put_opts(location, payload, opts).await
    }

    async fn put_multipart_opts(
        &self,
        location: &Path,
        opts: object_store::PutMultipartOptions,
    ) -> object_store::Result<Box<dyn object_store::MultipartUpload>> {
        self.inner.put_multipart_opts(location, opts).await
    }

    async fn get_opts(
        &self,
        location: &Path,
        options: object_store::GetOptions,
    ) -> object_store::Result<object_store::GetResult> {
        self.inner.get_opts(location, options).await
    }

    fn delete_stream(
        &self,
        locations: futures::stream::BoxStream<'static, object_store::Result<Path>>,
    ) -> futures::stream::BoxStream<'static, object_store::Result<Path>> {
        self.inner.delete_stream(locations)
    }

    fn list(
        &self,
        prefix: Option<&Path>,
    ) -> futures::stream::BoxStream<'static, object_store::Result<object_store::ObjectMeta>> {
        self.inner.list(prefix)
    }

    async fn list_with_delimiter(
        &self,
        prefix: Option<&Path>,
    ) -> object_store::Result<object_store::ListResult> {
        self.inner.list_with_delimiter(prefix).await
    }

    async fn copy_opts(
        &self,
        from: &Path,
        to: &Path,
        options: object_store::CopyOptions,
    ) -> object_store::Result<()> {
        self.inner.copy_opts(from, to, options).await
    }
}

use crate::sim::{Fault, FaultStore};

/// A database whose store passed its create-only check, then faults on the next writes.
async fn faulty(faults: &[Fault]) -> (Arc<FaultStore>, crate::Database) {
    let store = Arc::new(FaultStore::default());
    let database = store.database();
    database.store().check_create_only().await.unwrap();
    store.script(faults);
    (store, database)
}

async fn append(database: &crate::Database, id: u64) -> Result<crate::Manifest, Error> {
    let mut txn = database.begin().await.unwrap();
    txn.append_documents("songs", [Document::new(id, "Rust", 0.5)], [])
        .unwrap();
    txn.commit().await
}

#[tokio::test]
async fn a_commit_whose_write_landed_but_failed_or_conflicted_counts_once() {
    for fault in [Fault::LandThenFail, Fault::LandThenExists] {
        let (_, database) = faulty(&[fault]).await;
        let manifest = append(&database, 1).await.unwrap();
        assert_eq!(manifest.version, 1, "{fault:?}");
        assert_eq!(database.versions().await.unwrap(), [1], "{fault:?}");
        let entry = manifest.index("default", "songs").unwrap();
        assert_eq!(entry.segments.len(), 1, "{fault:?}");
    }
}

#[tokio::test]
async fn a_commit_whose_write_failed_before_landing_is_retried() {
    let (_, database) = faulty(&[Fault::FailBefore, Fault::FailBefore]).await;
    let manifest = append(&database, 1).await.unwrap();
    assert_eq!(database.versions().await.unwrap(), [manifest.version]);
}

#[tokio::test]
async fn a_commit_that_cannot_be_read_back_reports_its_outcome_unknown() {
    let (faulty, database) = faulty(&[Fault::LandThenFail]).await;
    let mut txn = database.begin().await.unwrap();
    txn.append_documents("songs", [Document::new(1, "Rust", 0.5)], [])
        .unwrap();
    faulty
        .failing_reads
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let error = txn.commit().await.unwrap_err();
    assert!(matches!(error, Error::OutcomeUnknown(_)), "{error}");
}

#[tokio::test]
async fn leases_and_change_sets_whose_write_landed_but_conflicted_succeed() {
    let (_, database) = faulty(&[Fault::LandThenExists, Fault::LandThenExists]).await;
    let lease = database
        .acquire_lease("ingestor", "me", std::time::Duration::from_secs(60))
        .await
        .unwrap();
    assert!(lease.is_some());
    let mut changes = crate::ChangeSet::new();
    changes.upsert("songs", [Document::new(2, "Go", 0.5)]);
    database.submit(changes).await.unwrap();
}

#[tokio::test]
async fn reads_that_fail_now_and_then_are_retried() {
    let (store, database) = faulty(&[]).await;
    append(&database, 1).await.unwrap();
    store
        .read_faults
        .store(ATTEMPTS - 1, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(database.latest().await.unwrap().version, 1);
}

#[tokio::test]
async fn a_store_that_ignores_create_only_writes_is_not_written_to() {
    let store = Arc::new(FaultStore::default());
    store
        .ignore_create
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let database = store.database();
    let error = append(&database, 1).await.unwrap_err();
    assert!(error.to_string().contains("create-only"), "{error}");
    let lease = database
        .acquire_lease("ingestor", "me", std::time::Duration::from_secs(60))
        .await;
    assert!(lease.is_err());
    assert!(database.versions().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_lease_expires_by_the_store_clock_not_the_holder_clock() {
    let (_, database) = faulty(&[]).await;
    let key = "_locks/ingestor/00000000000000000001.json";
    // Written by a holder whose clock runs an hour fast.
    let fast = crate::database::now_ms() + 3_600_000;
    let record = |ttl: &str| {
        format!(r#"{{"owner":"fast","expires_at_ms":{fast},"released":false{ttl}}}"#).into_bytes()
    };
    database
        .store()
        .put(key, record(r#","ttl_ms":1"#))
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let taken = database
        .acquire_lease("ingestor", "me", std::time::Duration::from_secs(60))
        .await
        .unwrap();
    assert_eq!(taken.map(|l| l.generation()), Some(2));

    // A lease written before ttl_ms keeps its holder's expiry.
    let key = "_locks/legacy/00000000000000000001.json";
    database.store().put(key, record("")).await.unwrap();
    let held = database
        .acquire_lease("legacy", "me", std::time::Duration::from_secs(60))
        .await
        .unwrap();
    assert!(held.is_none());
}

#[tokio::test]
async fn every_write_carries_the_tags() {
    let recording = Arc::new(Recording::default());
    let store = Store::from_object_store(recording.clone()).with_tags([
        ("LifecycleRule", "KeepForever"),
        ("team", "search & ranking"),
    ]);
    assert_eq!(
        store.tags(),
        "LifecycleRule=KeepForever&team=search+%26+ranking"
    );

    let database = crate::Database::new(store);
    let mut txn = database.begin().await.unwrap();
    txn.append_documents("songs", [Document::new(1, "Rust", 0.5)], [])
        .unwrap();
    txn.commit().await.unwrap();
    let mut changes = crate::ChangeSet::new();
    changes.upsert("songs", [Document::new(2, "Go", 0.5)]);
    database.submit(changes).await.unwrap();
    database
        .acquire_lease("ingestor", "me", std::time::Duration::from_secs(60))
        .await
        .unwrap();

    let written = recording.tags.lock().unwrap().clone();
    // A segment, a version, a change set and a lease.
    assert!(written.len() >= 4, "{written:?}");
    assert!(written
        .iter()
        .all(|t| t == "LifecycleRule=KeepForever&team=search+%26+ranking"));
}

#[test]
fn local_and_memory_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("index").to_string_lossy().into_owned();
    let file_url = format!("file://{}", dir.path().join("other").display());
    for url in [local.as_str(), file_url.as_str(), "memory:///base/prefix"] {
        let store = BlockingStore::open(url).unwrap();
        let segment = Segment::build([Document::new(1, "Rust", 0.5)], [7]).unwrap();
        store.put_segment("segments/a.seg", &segment).unwrap();
        let loaded = store.get_segment("segments/a.seg").unwrap();
        assert_eq!(
            loaded.documents().collect::<Vec<_>>(),
            segment.documents().collect::<Vec<_>>()
        );
        assert!(store
            .put_if_absent("_versions/1.json", b"{}".to_vec())
            .unwrap());
        assert!(!store
            .put_if_absent("_versions/1.json", b"{}".to_vec())
            .unwrap());
        assert_eq!(
            store.list("").unwrap(),
            ["_versions/1.json", "segments/a.seg"]
        );
        assert_eq!(store.list("segments").unwrap(), ["segments/a.seg"]);
        store.delete("segments/a.seg").unwrap();
        assert!(matches!(
            store.get_segment("segments/a.seg"),
            Err(Error::NotFound(_))
        ));
    }
}

#[test]
fn caches_remote_segments_by_etag() {
    let dir = tempfile::tempdir().unwrap();
    let store = BlockingStore::open("memory:///bucket/prefix")
        .unwrap()
        .with_cache_dir(dir.path())
        .unwrap();
    let v1 = Segment::build([Document::new(1, "Rust", 0.5)], []).unwrap();
    let v2 = Segment::build([Document::new(2, "Python", 0.5)], []).unwrap();
    store.put_segment("segments/a.seg", &v1).unwrap();
    assert_eq!(
        store
            .get_segment("segments/a.seg")
            .unwrap()
            .ids()
            .collect::<Vec<_>>(),
        [1]
    );
    let cached = || walk(dir.path());
    assert_eq!(cached().len(), 1);
    assert_eq!(
        store
            .get_segment("segments/a.seg")
            .unwrap()
            .ids()
            .collect::<Vec<_>>(),
        [1]
    );
    store.put_segment("segments/a.seg", &v2).unwrap();
    assert_eq!(
        store
            .get_segment("segments/a.seg")
            .unwrap()
            .ids()
            .collect::<Vec<_>>(),
        [2]
    );
    assert_eq!(cached().len(), 2);
    store.put_segment("segments/b.seg", &v1).unwrap();
    store.get_segment("segments/b.seg").unwrap();
    assert_eq!(store.prune_cache(["segments/b.seg"]).unwrap(), 2);
    assert_eq!(cached().len(), 1);

    // Immutable keys skip the etag check, and a cached copy of the wrong size is replaced.
    store.put_segment("segments/c.seg", &v1).unwrap();
    assert_eq!(
        store
            .get_immutable_segment("segments/c.seg", None)
            .unwrap()
            .ids()
            .collect::<Vec<_>>(),
        [1]
    );
    store.put_segment("segments/c.seg", &v2).unwrap();
    assert_eq!(
        store
            .get_immutable_segment("segments/c.seg", None)
            .unwrap()
            .ids()
            .collect::<Vec<_>>(),
        [1]
    );
    let size = Some(v2.size_bytes() as u64 + 1);
    store.put_segment("segments/c.seg", &v2).unwrap();
    assert!(store.get_immutable_segment("segments/c.seg", size).is_ok());
}

fn walk(dir: &FsPath) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(walk(&path))
        } else {
            out.push(path)
        }
    }
    out
}
