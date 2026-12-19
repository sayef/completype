use std::sync::Arc;

use completype::{BuildOptions, Document, Fold, Index, IndexOptions, MatchKind, Segment};

fn docs() -> Vec<Document> {
    vec![
        Document::new(1, "Café Crème", 0.9).with_abbreviation("ÇC"),
        Document::new(2, "Straße der Pariser Kommune", 0.5),
        Document::new(3, "Łódź Fabryczna", 0.6).with_synonym("Lodz Central"),
        Document::new(4, "ﬁnancial Ｔｉｍｅｓ", 0.4),
        Document::new(5, "Cafeteria", 0.1),
    ]
}

fn folded() -> Index {
    let build = BuildOptions::default().fold(Fold::Accents);
    Index::from_documents_with(docs(), build, IndexOptions::default()).unwrap()
}

fn ids(index: &Index, query: &str) -> Vec<u64> {
    index.complete(query, 10).iter().map(|s| s.id).collect()
}

#[test]
fn accents_and_compatibility_forms_match_both_ways() {
    let index = folded();
    assert_eq!(ids(&index, "cafe creme"), [1]);
    assert_eq!(ids(&index, "CAFÉ CRÈME"), [1]);
    assert_eq!(ids(&index, "strasse"), [2]);
    assert_eq!(ids(&index, "lodz"), [3]);
    assert_eq!(ids(&index, "financial times"), [4]);
    assert_eq!(ids(&index, "cc"), [1]);
    let lodz = index.complete_aliases("lodz c", 5);
    assert_eq!(lodz.len(), 1);
}

#[test]
fn typos_are_corrected_after_folding() {
    let index = folded();
    let hits = index.complete("fabrycna", 5);
    assert_eq!(hits[0].id, 3);
    assert_eq!(hits[0].kind, MatchKind::Fuzzy);
}

#[test]
fn highlights_cover_the_original_characters() {
    let index = folded();
    let hit = &index.complete("cafe cre", 1)[0];
    let marked: Vec<&str> = hit
        .highlights
        .iter()
        .map(|r| &hit.text[r.clone()])
        .collect();
    assert_eq!(marked, ["Café", "Crè"]);
    let hit = &index.complete("strass", 1)[0];
    assert_eq!(&hit.text[hit.highlights[0].clone()], "Straß");
}

#[test]
fn without_folding_accents_still_matter() {
    let index = Index::from_documents(docs()).unwrap();
    assert!(!ids(&index, "lodz").contains(&3));
    assert_eq!(ids(&index, "łódź"), [3]);
}

#[test]
fn folded_segments_round_trip_and_unfolded_ones_keep_their_format() {
    let build = BuildOptions::default().fold(Fold::Accents);
    let folded = Segment::build_with(build, docs(), []).unwrap();
    let bytes = folded.to_bytes();
    assert_eq!(u64::from_le_bytes(bytes[8..16].try_into().unwrap()), 23);
    let read = Segment::from_bytes(bytes).unwrap();
    assert_eq!(read.config().fold, Fold::Accents);
    read.verify().unwrap();

    let plain = Segment::build(docs(), []).unwrap().to_bytes();
    assert_eq!(u64::from_le_bytes(plain[8..16].try_into().unwrap()), 21);
}

#[test]
fn folded_and_unfolded_segments_cannot_share_an_index() {
    let folded = Segment::build_with(BuildOptions::default().fold(Fold::Accents), docs(), []);
    let plain = Segment::build(docs(), []);
    let Err(err) = Index::new(
        vec![Arc::new(folded.unwrap()), Arc::new(plain.unwrap())],
        IndexOptions::default(),
    ) else {
        panic!("mixed folding accepted");
    };
    assert!(err.to_string().contains("folding"), "{err}");
}
