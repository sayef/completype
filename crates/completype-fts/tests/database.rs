//! Full-text indexes in a completype-store database.

use std::collections::BTreeSet;

use completype_fts::{Analyzer, Document, Index, Language, Query, Reader, Replica};
use completype_store::{CompactionPolicy, Database, Store};

fn ids(reader: &Reader, text: &str) -> BTreeSet<String> {
    reader
        .query(&Query::new(text))
        .into_iter()
        .map(|h| h.id)
        .collect()
}

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

async fn database() -> Database {
    Database::new(Store::open("memory:///db").await.unwrap())
}

/// Commits one batch of `(id, text)` additions, `None` text meaning a delete.
async fn commit(database: &Database, settings: &Index, changes: &[(&str, Option<&str>)]) {
    let mut batch = settings.batch();
    for (id, text) in changes {
        match text {
            Some(text) => batch.add_document(id, &Document::new().text("body", *text)),
            None => batch.delete(id),
        }
    }
    let mut txn = database.begin().await.unwrap();
    batch.stage(&mut txn, "default", "statements").unwrap();
    txn.commit().await.unwrap();
}

async fn read(database: &Database, settings: &Index) -> Reader {
    let latest = database.latest().await.unwrap();
    settings
        .load(database, &latest, "default", "statements")
        .await
        .unwrap()
}

#[tokio::test]
async fn upserts_and_deletes_across_commits_hide_older_documents() {
    let database = database().await;
    let settings = Index::new();
    commit(
        &database,
        &settings,
        &[("a", Some("red apples")), ("b", Some("green pears"))],
    )
    .await;
    commit(
        &database,
        &settings,
        &[("a", Some("ripe plums")), ("b", None)],
    )
    .await;
    let reader = read(&database, &settings).await;
    assert_eq!(reader.len(), 1);
    assert!(ids(&reader, "apples").is_empty());
    assert!(ids(&reader, "pears").is_empty());
    assert_eq!(ids(&reader, "plums"), set(&["a"]));

    let entry = database
        .latest()
        .await
        .unwrap()
        .index("default", "statements")
        .cloned()
        .unwrap();
    assert_eq!(entry.kind(), "fts");
    assert_eq!(entry.segments.len(), 2);
    assert_eq!(
        (entry.segments[1].documents, entry.segments[1].deletes),
        (1, 1)
    );
}

#[tokio::test]
async fn concurrent_batches_rebase_without_conflict() {
    let database = database().await;
    let settings = Index::new();
    commit(&database, &settings, &[("a", Some("one"))]).await;
    let read_version = database.latest().await.unwrap();
    let mut first = database.transaction(read_version.clone());
    let mut second = database.transaction(read_version);
    let mut batch = settings.batch();
    batch.add("b", "two");
    batch.stage(&mut first, "default", "statements").unwrap();
    let mut batch = settings.batch();
    batch.add("c", "three");
    batch.delete("a");
    batch.stage(&mut second, "default", "statements").unwrap();
    first.commit().await.unwrap();
    second.commit().await.unwrap();
    let reader = read(&database, &settings).await;
    assert_eq!(ids(&reader, "one two three"), set(&["b", "c"]));
}

#[tokio::test]
async fn a_replica_follows_appends_and_compactions() {
    let database = database().await;
    let settings = Index::new();
    let replica = Replica::new(database.clone(), settings.clone(), "default", "statements");
    assert_eq!(replica.sync().await.unwrap(), None);
    assert!(replica.reader().is_empty());

    commit(
        &database,
        &settings,
        &[("a", Some("alpha")), ("b", Some("beta"))],
    )
    .await;
    assert_eq!(replica.sync().await.unwrap(), Some(1));
    commit(&database, &settings, &[("a", None), ("c", Some("gamma"))]).await;
    assert_eq!(replica.sync().await.unwrap(), Some(2));
    assert_eq!(replica.sync().await.unwrap(), None);
    let before = replica.reader();
    assert_eq!(ids(&before, "alpha beta gamma"), set(&["b", "c"]));

    let policy = CompactionPolicy::default().max_hidden_fraction(0.0);
    let compacted = settings
        .compact_all(&database, "default", "statements", &policy)
        .await
        .unwrap();
    assert!(compacted.is_some());
    replica.sync().await.unwrap();
    let after = replica.reader();
    assert_eq!(after.segment_count(), 1);
    assert_eq!(ids(&after, "alpha beta gamma"), set(&["b", "c"]));
    // A reader taken before keeps its version.
    assert_eq!(before.segment_count(), 2);
}

#[tokio::test]
async fn a_tiered_merge_keeps_deletes_of_older_segments() {
    let database = database().await;
    let settings = Index::new();
    commit(
        &database,
        &settings,
        &[("a", Some("kept base")), ("b", Some("base"))],
    )
    .await;
    commit(&database, &settings, &[("a", None)]).await;
    commit(&database, &settings, &[("c", Some("newer"))]).await;
    let policy = CompactionPolicy::default()
        .fanout(2)
        .max_hidden_fraction(1.0);
    let manifest = settings
        .compact(&database, "default", "statements", &policy)
        .await
        .unwrap()
        .unwrap();
    let segments = &manifest.index("default", "statements").unwrap().segments;
    assert_eq!(segments.len(), 2);
    assert_eq!(segments[1].deletes, 1);
    let reader = read(&database, &settings).await;
    assert_eq!(ids(&reader, "kept base newer"), set(&["b", "c"]));
}

#[tokio::test]
async fn analysis_settings_are_fixed_by_the_first_commit() {
    let database = database().await;
    commit(&database, &Index::new(), &[("a", Some("running"))]).await;
    let stemmed = Index::new().with_analyzer(Analyzer::default().stem(Language::English));
    let latest = database.latest().await.unwrap();
    assert!(stemmed
        .load(&database, &latest, "default", "statements")
        .await
        .is_err());
    let mut txn = database.begin().await.unwrap();
    assert!(stemmed
        .batch()
        .stage(&mut txn, "default", "statements")
        .is_err());
}

#[tokio::test]
async fn completion_and_full_text_indexes_share_a_database() {
    let store = Store::open("memory:///shared").await.unwrap();
    let completion = completype::Database::new(store);
    let settings = Index::new();

    // One transaction commits both kinds.
    let mut txn = completion.begin().await.unwrap();
    txn.append_documents("entities", [completype::Document::new(1, "Rust", 0.5)], [])
        .unwrap();
    let mut batch = settings.batch();
    batch.add("s1", "Rust is a systems language");
    batch
        .stage(txn.inner_mut(), "default", "statements")
        .unwrap();
    let manifest = txn.commit().await.unwrap();
    assert_eq!(manifest.version, 1);

    // Completion replicas and collections ignore the full-text index.
    let engine = completype::Engine::new();
    let replica = completype::Replica::new(completion.clone(), Default::default());
    replica.sync(&engine).await.unwrap();
    let namespace = engine.namespace("default").unwrap();
    assert!(namespace.get("entities").is_some());
    assert!(namespace.get("statements").is_none());
    assert!(completion
        .open_index(&manifest, "statements", Default::default())
        .await
        .is_err());

    // Neither format can be appended to the other's index.
    let mut txn = completion.begin().await.unwrap();
    txn.append_documents("statements", [completype::Document::new(2, "Go", 0.5)], [])
        .unwrap();
    assert!(txn.commit().await.is_err());
    let mut txn = completion.begin().await.unwrap();
    let mut batch = settings.batch();
    batch.add("s2", "Go");
    assert!(batch.stage(txn.inner_mut(), "default", "entities").is_err());

    let reader = settings
        .load(completion.inner(), &manifest, "default", "statements")
        .await
        .unwrap();
    assert_eq!(ids(&reader, "systems"), set(&["s1"]));
}
