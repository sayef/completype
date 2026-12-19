use std::sync::Arc;

use completype::{BuildOptions, Document, Index, IndexOptions, MatchKind, Segment};

fn docs() -> Vec<Document> {
    vec![
        Document::new(1, "International Business Machines", 0.5),
        Document::new(2, "United States of America", 0.5),
        Document::new(3, "Bank of America", 0.5),
        Document::new(4, "Boa Vista", 0.5),
        Document::new(5, "Board of Admirals", 0.5).with_abbreviation("BOA"),
    ]
}

fn index(initialisms: bool) -> Index {
    let build = BuildOptions::default().initialisms(initialisms);
    Index::from_documents_with(docs(), build, IndexOptions::default()).unwrap()
}

fn hits(index: &Index, query: &str) -> Vec<(u64, MatchKind)> {
    index
        .complete(query, 10)
        .iter()
        .map(|s| (s.id, s.kind))
        .collect()
}

#[test]
fn initialisms_match_whole_and_without_dots() {
    let index = index(true);
    assert_eq!(hits(&index, "ibm"), [(1, MatchKind::Initialism)]);
    assert_eq!(hits(&index, "IBM"), [(1, MatchKind::Initialism)]);
    assert_eq!(hits(&index, "U.S.A."), [(2, MatchKind::Initialism)]);
    assert_eq!(hits(&index, "usoa")[0], (2, MatchKind::Initialism));
    assert!(!hits(&index, "ib").contains(&(1, MatchKind::Initialism)));
}

#[test]
fn texts_and_explicit_abbreviations_rank_first() {
    let found = hits(&index(true), "boa");
    assert_eq!(
        found,
        [
            (4, MatchKind::Prefix),
            (5, MatchKind::Abbreviation),
            (3, MatchKind::Initialism),
        ]
    );
}

#[test]
fn initialisms_need_the_build_option() {
    assert!(hits(&index(false), "ibm").is_empty());
}

#[test]
fn initialism_segments_round_trip_and_cannot_mix() {
    let build = BuildOptions::default().initialisms(true);
    let segment = Segment::build_with(build, docs(), []).unwrap();
    let bytes = segment.to_bytes();
    assert_eq!(u64::from_le_bytes(bytes[8..16].try_into().unwrap()), 23);
    let read = Segment::from_bytes(bytes).unwrap();
    assert!(read.config().initialisms);

    let plain = Segment::build(docs(), []).unwrap();
    let mixed = Index::new(
        vec![Arc::new(read), Arc::new(plain)],
        IndexOptions::default(),
    );
    assert!(mixed.is_err());
}

#[test]
fn deleted_documents_lose_their_initialisms() {
    let build = BuildOptions::default().initialisms(true);
    let segments = vec![
        Arc::new(Segment::build_with(build, docs(), []).unwrap()),
        Arc::new(Segment::build_with(build, [], [1]).unwrap()),
    ];
    let index = Index::new(segments, IndexOptions::default()).unwrap();
    assert!(hits(&index, "ibm").is_empty());
    let merged = Index::new(
        vec![Arc::new(index.compact().unwrap())],
        IndexOptions::default(),
    );
    assert!(hits(&merged.unwrap(), "ibm").is_empty());
}
