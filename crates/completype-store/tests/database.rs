//! A database over a segment format of the caller's own: here, plain text files.

use std::sync::Arc;
use std::time::Duration;

use completype_store::{CleanupPolicy, Database, Error, Load, SegmentData, Store, BASE_LEVEL};

struct Text(String);

impl SegmentData for Text {
    fn to_bytes(&self) -> Vec<u8> {
        self.0.clone().into_bytes()
    }

    fn documents(&self) -> u64 {
        self.0.lines().count() as u64
    }

    fn deletes(&self) -> u64 {
        0
    }
}

impl Load for Text {
    fn open(path: &std::path::Path) -> Result<Self, Error> {
        Ok(Self(std::fs::read_to_string(path)?))
    }

    fn from_bytes(data: Vec<u8>) -> Result<Self, Error> {
        String::from_utf8(data)
            .map(Self)
            .map_err(|e| Error::Corrupt(e.to_string()))
    }

    fn verify(&self) -> Result<(), Error> {
        Ok(())
    }
}

fn text(s: &str) -> Arc<dyn SegmentData> {
    Arc::new(Text(s.to_owned()))
}

async fn texts(database: &Database, namespace: &str, index: &str) -> Vec<String> {
    let manifest = database.latest().await.unwrap();
    let mut out = Vec::new();
    for segment in &manifest.index(namespace, index).unwrap().segments {
        out.push(database.load::<Text>(segment).await.unwrap().0);
    }
    out
}

#[tokio::test]
async fn commits_rebase_and_load_any_segment_format() {
    let dir = tempfile::tempdir().unwrap();
    for url in [
        dir.path().to_string_lossy().into_owned(),
        "memory:///bucket/prefix".to_owned(),
    ] {
        let database = Database::new(Store::open(&url).await.unwrap());
        let mut txn = database.begin().await.unwrap();
        txn.append("notes", text("a\nb"))
            .set_index_metadata("notes", "format", Some("text"));
        txn.namespace("other").append("notes", text("x"));
        let first = txn.commit().await.unwrap();
        assert_eq!(first.version, 1);

        // Two transactions read version 1; the second rebases over the first.
        let (mut a, mut b) = (
            database.transaction(first.clone()),
            database.transaction(first),
        );
        a.append("notes", text("c"));
        b.append("notes", text("d\ne"));
        a.commit().await.unwrap();
        let latest = b.commit().await.unwrap();
        assert_eq!((latest.version, latest.parent), (3, Some(2)));

        let entry = latest.index("default", "notes").unwrap();
        assert_eq!(entry.metadata["format"], "text");
        assert_eq!(entry.segments[0].level, BASE_LEVEL);
        assert_eq!(entry.segments.iter().map(|s| s.documents).sum::<u64>(), 5);
        assert_eq!(
            texts(&database, "default", "notes").await,
            ["a\nb", "c", "d\ne"]
        );
        assert_eq!(texts(&database, "other", "notes").await, ["x"]);
    }
}

#[tokio::test]
async fn replace_merges_a_run_and_overwrite_conflicts_with_a_newer_write() {
    let database = Database::new(Store::open("memory:///db").await.unwrap());
    for s in ["a", "b", "c"] {
        let mut txn = database.begin().await.unwrap();
        txn.append("notes", text(s));
        txn.commit().await.unwrap();
    }
    let read = database.latest().await.unwrap();
    let ids: Vec<String> = read.index("default", "notes").unwrap().segments[1..]
        .iter()
        .map(|s| s.id.clone())
        .collect();
    let mut compact = database.transaction(read.clone());
    compact
        .namespace("default")
        .replace("notes", ids, text("b\nc"), 1);
    compact.commit().await.unwrap();
    assert_eq!(texts(&database, "default", "notes").await, ["a", "b\nc"]);

    let mut overwrite = database.transaction(read);
    overwrite.overwrite("notes", text("z"));
    assert!(overwrite.commit().await.unwrap_err().is_stale());
}

#[tokio::test]
async fn cleanup_removes_what_no_kept_version_references() {
    let dir = tempfile::tempdir().unwrap();
    let database = Database::new(Store::open(dir.path().to_str().unwrap()).await.unwrap());
    for s in ["a", "b"] {
        let mut txn = database.begin().await.unwrap();
        txn.overwrite("notes", text(s));
        txn.commit().await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(20)).await;
    let policy = CleanupPolicy::default()
        .keep_versions(1)
        .older_than(Duration::ZERO);
    let stats = database.cleanup(&policy).await.unwrap();
    assert_eq!((stats.versions_removed, stats.segments_removed), (1, 1));
    assert_eq!(texts(&database, "default", "notes").await, ["b"]);
}
