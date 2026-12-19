use std::sync::Arc;

use completype::{BuildOptions, Document, Index, IndexOptions, MatchKind, SearchOptions, Segment};

fn docs() -> Vec<Document> {
    vec![
        Document::new(1, "Wireless earbuds", 0.5).with_synonym("Bluetooth headphones"),
        Document::new(2, "Bluetooth speaker", 0.5),
        Document::new(3, "Mohammed Ali", 0.5).with_synonym("Cassius Clay"),
        Document::new(4, "Garden hose", 0.5).with_abbreviation("GH"),
    ]
}

fn index(alias_typos: bool) -> Index {
    let build = BuildOptions::default().alias_typos(alias_typos);
    Index::from_documents_with(docs(), build, IndexOptions::default()).unwrap()
}

fn hits(index: &Index, query: &str, weight: Option<f64>) -> Vec<(u64, MatchKind)> {
    let mut options = SearchOptions::new(10);
    if let Some(w) = weight {
        options = options.alias_weight(w);
    }
    index
        .complete_with(query, &options)
        .iter()
        .map(|s| (s.id, s.kind))
        .collect()
}

#[test]
fn without_a_weight_synonyms_stay_out_of_completions() {
    let index = index(true);
    assert_eq!(hits(&index, "bluetooth", None), [(2, MatchKind::Prefix)]);
    assert!(hits(&index, "cassius", None).is_empty());
}

#[test]
fn weighted_synonyms_rank_beside_texts() {
    let index = index(false);
    let full = hits(&index, "bluetooth", Some(1.0));
    assert_eq!(full.len(), 2);
    assert!(full.contains(&(1, MatchKind::Synonym)));
    assert_eq!(
        hits(&index, "cassius clay", Some(0.8)),
        [(3, MatchKind::Synonym)]
    );

    let score = |w: f64| {
        let options = SearchOptions::new(10).alias_weight(w);
        index
            .complete_with("bluetooth", &options)
            .into_iter()
            .find(|s| s.id == 1)
            .unwrap()
            .score
    };
    assert!((score(0.5) * 2.0 - score(1.0)).abs() < 1e-9);
    assert_eq!(
        hits(&index, "bluetooth", Some(0.5))[0],
        (2, MatchKind::Prefix)
    );
}

#[test]
fn misspelt_synonyms_are_corrected_only_when_built_for_it() {
    let typos = index(true);
    assert_eq!(
        hits(&typos, "casius cla", Some(0.8)),
        [(3, MatchKind::FuzzySynonym)]
    );
    assert_eq!(
        hits(&typos, "blutooth headph", Some(0.8)),
        [(1, MatchKind::FuzzySynonym)]
    );
    assert!(hits(&index(false), "casius cla", Some(0.8)).is_empty());
}

#[test]
fn a_direct_match_ranks_above_a_corrected_synonym() {
    let docs = vec![
        Document::new(1, "Kasius", 0.1),
        Document::new(2, "Boxer", 0.9).with_synonym("Cassius"),
    ];
    let build = BuildOptions::default().alias_typos(true);
    let index = Index::from_documents_with(docs, build, IndexOptions::default()).unwrap();
    let found = hits(&index, "kasius", Some(1.0));
    assert_eq!(found[0], (1, MatchKind::Exact));
    assert_eq!(found[1], (2, MatchKind::FuzzySynonym));
}

#[test]
fn a_document_found_both_ways_appears_once() {
    let docs = vec![Document::new(1, "Bluetooth headset", 0.5).with_synonym("Bluetooth earpiece")];
    let index = Index::from_documents(docs).unwrap();
    assert_eq!(
        hits(&index, "bluetooth", Some(1.0)),
        [(1, MatchKind::Prefix)]
    );
}

#[test]
fn abbreviations_keep_their_ranking() {
    let index = index(true);
    assert_eq!(hits(&index, "gh", Some(0.5)), hits(&index, "gh", None));
}

#[test]
fn deleted_synonyms_no_longer_correct_typos() {
    let build = BuildOptions::default().alias_typos(true);
    let segments = vec![
        Arc::new(Segment::build_with(build, docs(), []).unwrap()),
        Arc::new(Segment::build_with(build, [], [3]).unwrap()),
    ];
    let index = Index::new(segments, IndexOptions::default()).unwrap();
    assert!(hits(&index, "casius cla", Some(0.8)).is_empty());
    assert_eq!(index.compact().unwrap().len(), 3);
}

#[test]
fn alias_typo_segments_round_trip_and_cannot_mix() {
    let build = BuildOptions::default().alias_typos(true);
    let segment = Segment::build_with(build, docs(), []).unwrap();
    let bytes = segment.to_bytes();
    assert_eq!(u64::from_le_bytes(bytes[8..16].try_into().unwrap()), 23);
    let read = Segment::from_bytes(bytes).unwrap();
    assert!(read.config().alias_typos);
    read.verify().unwrap();

    let plain = Segment::build(docs(), []).unwrap();
    let Err(err) = Index::new(
        vec![Arc::new(read), Arc::new(plain)],
        IndexOptions::default(),
    ) else {
        panic!("mixed alias typos accepted");
    };
    assert!(err.to_string().contains("alias typos"), "{err}");
}

#[test]
fn invalid_weights_are_clamped() {
    let index = index(false);
    assert_eq!(
        hits(&index, "bluetooth", Some(f64::NAN)),
        [(2, MatchKind::Prefix)]
    );
    assert_eq!(
        hits(&index, "bluetooth", Some(7.0)),
        hits(&index, "bluetooth", Some(1.0))
    );
}
