#![cfg(feature = "fts")]

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use completype::fts::{Analyzer, Document as Text, Index as Settings, Language, Query, Reader};
use completype::{
    connect, CompactionPolicy, ConnectOptions, Database, Document, Engine, Optimize, Replica, Store,
};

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

fn text(body: &str) -> Text {
    Text::new().text("body", body)
}

fn manual() -> ConnectOptions {
    ConnectOptions::default().sync_every(None)
}

#[tokio::test]
async fn one_transaction_commits_both_kinds_and_a_replica_serves_both() {
    let completion = Database::new(Store::open("memory:///shared").await.unwrap());
    let settings = Settings::new();

    let mut txn = completion.begin().await.unwrap();
    txn.append_documents("entities", [Document::new(1, "Rust", 0.5)], [])
        .unwrap();
    let mut batch = settings.batch();
    batch.add("s1", "Rust is a systems language");
    batch
        .stage(txn.inner_mut(), "default", "statements")
        .unwrap();
    let manifest = txn.commit().await.unwrap();
    assert_eq!(manifest.version, 1);

    let engine = Engine::new();
    let replica = Replica::new(completion.clone(), Default::default());
    replica.sync(&engine).await.unwrap();
    let namespace = engine.namespace("default").unwrap();
    assert!(namespace.get("entities").is_some());
    assert!(namespace.get("statements").is_none());
    assert_eq!(namespace.text_names(), ["statements"]);
    assert_eq!(
        ids(&namespace.text("statements").unwrap(), "systems"),
        set(&["s1"])
    );
    assert!(completion
        .open_index(&manifest, "statements", Default::default())
        .await
        .is_err());

    // Neither format can be appended to the other's index.
    let mut txn = completion.begin().await.unwrap();
    txn.append_documents("statements", [Document::new(2, "Go", 0.5)], [])
        .unwrap();
    assert!(txn.commit().await.is_err());
    let mut txn = completion.begin().await.unwrap();
    let mut batch = settings.batch();
    batch.add("s2", "Go");
    assert!(batch.stage(txn.inner_mut(), "default", "entities").is_err());

    // Appends reuse loaded segments; dropping the index unpublishes it.
    let mut txn = completion.begin().await.unwrap();
    let mut batch = settings.batch();
    batch.add("s2", "Go is a systems language too");
    batch.delete("s1");
    batch
        .stage(txn.inner_mut(), "default", "statements")
        .unwrap();
    txn.commit().await.unwrap();
    replica.sync(&engine).await.unwrap();
    let reader = engine
        .namespace("default")
        .unwrap()
        .text("statements")
        .unwrap();
    assert_eq!(ids(&reader, "systems"), set(&["s2"]));
    let mut txn = completion.begin().await.unwrap();
    txn.drop_index("statements");
    txn.commit().await.unwrap();
    replica.sync(&engine).await.unwrap();
    assert!(engine
        .namespace("default")
        .unwrap()
        .text("statements")
        .is_none());
}

#[tokio::test]
async fn text_collections_add_search_delete_and_optimize() {
    let client = connect("memory://", manual()).await.unwrap();
    let entities = client
        .create_collection("entities", Optimize::Off)
        .await
        .unwrap();
    let english = Settings::new().with_analyzer(Analyzer::default().stem(Language::English));
    let statements = client
        .create_text_collection("statements", english, Optimize::Off)
        .await
        .unwrap();
    assert_eq!(
        client.collections().await.unwrap(),
        ["entities", "statements"]
    );
    assert!(statements.reader().is_empty());

    let (a, b) = tokio::join!(
        entities.add([Document::new(1, "Ada Lovelace", 0.9)]),
        statements.add([
            ("s1", text("Ada Lovelace was running the analytical engine")),
            ("s2", text("Charles Babbage designed it")),
        ]),
    );
    a.unwrap();
    b.unwrap();
    assert_eq!(ids(&statements.reader(), "runs"), set(&["s1"]));
    assert_eq!(
        entities.complete("ada", &Default::default()).unwrap()[0].id,
        1
    );

    statements.delete(["s2"]).await.unwrap();
    statements
        .add([("s1", text("Ada Lovelace wrote the first program"))])
        .await
        .unwrap();
    assert!(ids(&statements.reader(), "babbage").is_empty());
    assert_eq!(ids(&statements.reader(), "program"), set(&["s1"]));
    let stats = statements.stats().await.unwrap();
    assert_eq!((stats.documents, stats.segments), (1, 3));
    statements.optimize().await.unwrap();
    let stats = statements.stats().await.unwrap();
    assert_eq!((stats.documents, stats.segments), (1, 1));

    // Each kind opens only as itself, and names stay unique across kinds.
    assert!(client.collection("statements").await.is_err());
    assert!(client.text_collection("entities").await.is_err());
    assert!(client
        .create_collection("statements", Optimize::Off)
        .await
        .is_err());
    client.drop_collection("statements").await.unwrap();
    assert_eq!(client.collections().await.unwrap(), ["entities"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_persist_and_readers_follow_by_themselves() {
    let dir = tempfile::tempdir().unwrap();
    let url = dir.path().to_str().unwrap();
    let writer = connect(url, manual()).await.unwrap();
    let settings = Settings::new()
        .with_analyzer(Analyzer::default().stem(Language::English))
        .with_positions(true)
        .with_stop_words(completype::fts::StopWords::new(["the"]));
    let auto = Optimize::Auto {
        policy: CompactionPolicy::default().fanout(2),
        min_interval: Duration::ZERO,
    };
    let written = writer
        .get_or_create_text_collection("statements", settings.clone(), auto)
        .await
        .unwrap();

    let reader = connect(
        url,
        ConnectOptions::default().sync_every(Some(Duration::from_millis(20))),
    )
    .await
    .unwrap();
    let read = reader
        .get_or_create_text_collection("statements", Settings::new(), Optimize::Off)
        .await
        .unwrap();
    assert_eq!(read.settings().analyzer(), settings.analyzer());
    assert!(read.settings().positions());

    for i in 0..4 {
        written
            .add([(
                format!("s{i}"),
                text(&format!("statement number {i} running")),
            )])
            .await
            .unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while ids(&read.reader(), "run").len() < 4 {
        assert!(Instant::now() < deadline, "the reader never caught up");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Four writes leave four segments; how far they merge depends on when each compaction ran.
    while written.stats().await.unwrap().segments > 3 {
        assert!(Instant::now() < deadline, "the writer never compacted");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(ids(&read.reader(), "\"statement number 2\""), set(&["s2"]));
}
