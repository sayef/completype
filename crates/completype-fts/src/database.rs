//! Full-text indexes in a completype-store database, committed beside completion indexes.
//!
//! A segment lists the ids it deletes from older segments, and a newer document hides an older
//! one with its id, so writers only append and concurrent commits rebase without conflict.

use std::sync::{Arc, RwLock};

use completype_store::{
    CompactionPolicy, Database, Error, IndexEntry, Load, Manifest, SegmentData, SegmentRef,
    Transaction, BASE_LEVEL,
};
use rustc_hash::FxHashMap;

use crate::index::merge_segments;
use crate::{Analyzer, Document, Index, Reader, Reordering, Segment, SegmentBuilder, StopWords};

/// The [`completype_store::KIND`] of full-text indexes.
pub const FTS: &str = "fts";
const ANALYZER: &str = "fts.analyzer";
const POSITIONS: &str = "fts.positions";
const STOP_WORDS: &str = "fts.stop_words";
const FIRST_LETTER_TYPOS: &str = "fts.first_letter_typos";
const REORDERING: &str = "fts.reordering";

struct Upload {
    bytes: Vec<u8>,
    documents: u64,
    deletes: u64,
}

impl SegmentData for Upload {
    fn to_bytes(&self) -> Vec<u8> {
        self.bytes.clone()
    }

    fn documents(&self) -> u64 {
        self.documents
    }

    fn deletes(&self) -> u64 {
        self.deletes
    }

    fn kind(&self) -> &str {
        FTS
    }
}

impl Load for Segment {
    fn open(path: &std::path::Path) -> Result<Self, Error> {
        Ok(Segment::open(path)?)
    }

    fn from_bytes(data: Vec<u8>) -> Result<Self, Error> {
        Ok(Segment::from_bytes(data)?)
    }

    /// Opening checks the structure; postings are read unchecked, as for local segments.
    fn verify(&self) -> Result<(), Error> {
        Ok(())
    }
}

/// Additions and deletions for one commit to a database index, staged with [`Batch::stage`].
pub struct Batch {
    settings: Index,
    builder: SegmentBuilder,
    buffered: FxHashMap<String, u32>,
}

impl Index {
    /// An empty batch analysed with these settings.
    pub fn batch(&self) -> Batch {
        Batch {
            settings: self.clone(),
            builder: self.new_builder(false),
            buffered: FxHashMap::default(),
        }
    }
}

impl Batch {
    /// Adds a document, replacing any earlier one with the same id.
    pub fn add(&mut self, id: &str, text: &str) {
        let terms = self.settings.analyzer().terms(text);
        self.add_terms(id, terms.iter().map(String::as_str));
    }

    /// Adds an already analysed document, replacing any earlier one with the same id.
    pub fn add_terms<'a>(&mut self, id: &str, terms: impl IntoIterator<Item = &'a str>) {
        self.drop_buffered(id);
        let doc = self.builder.len() as u32;
        self.builder.add(id, terms);
        self.buffered.insert(id.to_owned(), doc);
    }

    /// Adds a document with named fields, replacing any earlier one with the same id.
    pub fn add_document(&mut self, id: &str, document: &Document) {
        self.drop_buffered(id);
        let doc = self.builder.len() as u32;
        let analyzer = self.settings.analyzer().clone();
        self.builder.add_document(id, document, &analyzer);
        self.buffered.insert(id.to_owned(), doc);
    }

    /// Deletes `id` from the index, and from this batch if it was added before.
    pub fn delete(&mut self, id: &str) {
        self.drop_buffered(id);
        self.builder.delete(id);
    }

    fn drop_buffered(&mut self, id: &str) {
        if let Some(doc) = self.buffered.remove(id) {
            self.builder.drop_document(doc);
        }
    }

    /// Documents added and ids deleted.
    pub fn len(&self) -> usize {
        self.builder.live() + self.builder.deletes()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Adds the batch to `index` of `namespace` as one segment, committed with the rest of `txn`.
    /// Fails if the index holds another format or was written with other analysis settings.
    pub fn stage(self, txn: &mut Transaction, namespace: &str, index: &str) -> Result<(), Error> {
        if let Some(entry) = txn.read().index(namespace, index) {
            self.settings.check_entry(entry, index)?;
        }
        if self.is_empty() {
            return Ok(());
        }
        let (documents, deletes) = (self.builder.live(), self.builder.deletes());
        let bytes = self.builder.finish();
        let spec = self.settings.analyzer().to_string();
        let positions = self.settings.positions().to_string();
        let upload = Upload {
            bytes,
            documents: documents as u64,
            deletes: deletes as u64,
        };
        txn.namespace(namespace)
            .append(index, Arc::new(upload))
            .set_index_metadata(index, ANALYZER, Some(&spec))
            .set_index_metadata(index, POSITIONS, Some(&positions));
        Ok(())
    }
}

impl Index {
    /// Index metadata recording every setting, so [`Index::from_entry`] restores them.
    pub fn metadata(&self) -> Vec<(&'static str, String)> {
        let reordering = match self.reorder {
            Reordering::Never => "never",
            Reordering::OnMerge => "on_merge",
            Reordering::Always => "always",
        };
        let mut out = vec![
            (completype_store::KIND, FTS.to_owned()),
            (ANALYZER, self.analyzer().to_string()),
            (POSITIONS, self.positions().to_string()),
            (FIRST_LETTER_TYPOS, self.first_letter_typos.to_string()),
            (REORDERING, reordering.to_owned()),
        ];
        if let Some(words) = &self.stop_words {
            out.push((STOP_WORDS, words.words().join("\n")));
        }
        out
    }

    /// The settings `entry` records, with defaults for any it lacks.
    pub fn from_entry(entry: &IndexEntry) -> Result<Index, Error> {
        let get = |key: &str| entry.metadata.get(key).map(String::as_str);
        let mut index = Index::new();
        if let Some(spec) = get(ANALYZER) {
            let analyzer = Analyzer::from_spec(spec)
                .ok_or_else(|| Error::Corrupt(format!("unknown analyzer: {spec}")))?;
            index = index.with_analyzer(analyzer);
        }
        index = index
            .with_positions(get(POSITIONS) == Some("true"))
            .with_first_letter_typos(get(FIRST_LETTER_TYPOS) == Some("true"))
            .with_reordering(match get(REORDERING) {
                Some("never") => Reordering::Never,
                Some("always") => Reordering::Always,
                _ => Reordering::OnMerge,
            });
        if let Some(words) = get(STOP_WORDS) {
            index = index.with_stop_words(StopWords::new(words.lines()));
        }
        Ok(index)
    }

    /// A reader with no documents, searched as these settings search.
    pub fn empty_reader(&self) -> Reader {
        self.assemble(Vec::new())
    }

    /// Fails unless `entry` is a full-text index analysed as these settings analyse.
    fn check_entry(&self, entry: &IndexEntry, name: &str) -> Result<(), Error> {
        if entry.segments.is_empty() && entry.kind() == completype_store::COMPLETION {
            return Ok(());
        }
        if entry.kind() != FTS {
            return Err(Error::InvalidInput(format!(
                "index {name} holds {} segments, not {FTS}",
                entry.kind()
            )));
        }
        if let Some(spec) = entry.metadata.get(ANALYZER) {
            let indexed = Analyzer::from_spec(spec)
                .ok_or_else(|| Error::Corrupt(format!("unknown analyzer: {spec}")))?;
            if indexed != *self.analyzer() {
                return Err(Error::InvalidInput(format!(
                    "{name} was indexed with analyzer {indexed}, not {}",
                    self.analyzer()
                )));
            }
        }
        if let Some(positions) = entry.metadata.get(POSITIONS) {
            if (positions == "true") != self.positions() {
                return Err(Error::InvalidInput(format!(
                    "{name} was indexed with positions {positions}"
                )));
            }
        }
        Ok(())
    }

    /// A reader over `index` of `namespace` at `manifest`; a missing index reads as empty.
    pub async fn load(
        &self,
        database: &Database,
        manifest: &Manifest,
        namespace: &str,
        index: &str,
    ) -> Result<Reader, Error> {
        let Some(entry) = manifest.index(namespace, index) else {
            return Ok(self.assemble(Vec::new()));
        };
        self.check_entry(entry, index)?;
        let segments = load_all(database, &entry.segments).await?;
        let masks = masks(&segments, 0, Vec::new());
        Ok(self.assemble(segments.into_iter().zip(masks).collect()))
    }

    /// Runs one compaction step on `index` of `namespace` at the latest version; `None` if
    /// nothing is due. Commits by rebasing over newer segments.
    pub async fn compact(
        &self,
        database: &Database,
        namespace: &str,
        index: &str,
        policy: &CompactionPolicy,
    ) -> Result<Option<Manifest>, Error> {
        let read = database.latest().await?;
        let Some(entry) = read.index(namespace, index) else {
            return Ok(None);
        };
        self.check_entry(entry, index)?;
        let refs = &entry.segments;
        if refs.len() < 2 {
            return Ok(None);
        }
        // Each newer document or delete hides at most one older document.
        let total: u64 = refs.iter().map(|s| s.documents).sum();
        let newer: u64 = refs[1..].iter().map(|s| s.documents + s.deletes).sum();
        let mut full = false;
        if total > 0 && newer as f64 / total as f64 > policy.max_hidden_fraction {
            let all = load_all(database, refs).await?;
            let hidden: u64 = masks(&all, 0, Vec::new())
                .iter()
                .flatten()
                .map(|m| m.iter().map(|w| u64::from(w.count_ones())).sum::<u64>())
                .sum();
            full = hidden as f64 / total as f64 > policy.max_hidden_fraction;
        }
        let tiered = policy.tiered_run(refs);
        full |= tiered.is_none() && refs.len() > policy.max_segments;
        let (start, end, level) = match (full, tiered) {
            (true, _) => (0, refs.len(), BASE_LEVEL),
            (false, Some(run)) => run,
            (false, None) => return Ok(None),
        };
        let run = load_all(database, &refs[start..end]).await?;
        let mut builder = self.new_builder(true);
        // Deletes of documents older than the run must outlive it.
        if start > 0 {
            for segment in &run {
                for id in segment.tombstones() {
                    builder.delete(id);
                }
            }
        }
        let deletes = builder.deletes();
        let sources: Vec<_> = run
            .iter()
            .cloned()
            .zip(masks(&run, 0, Vec::new()))
            .collect();
        let bytes = merge_segments(&sources, builder);
        let merged = Segment::from_bytes(bytes.clone())?;
        let upload = Upload {
            bytes,
            documents: merged.len() as u64,
            deletes: deletes as u64,
        };
        let remove = refs[start..end].iter().map(|s| s.id.clone()).collect();
        let mut txn = database.transaction(read);
        txn.namespace(namespace)
            .replace(index, remove, Arc::new(upload), level);
        txn.commit().await.map(Some)
    }

    /// Runs compaction steps until none is due; returns the last new manifest.
    pub async fn compact_all(
        &self,
        database: &Database,
        namespace: &str,
        index: &str,
        policy: &CompactionPolicy,
    ) -> Result<Option<Manifest>, Error> {
        let mut last = None;
        while let Some(manifest) = self.compact(database, namespace, index, policy).await? {
            last = Some(manifest);
        }
        Ok(last)
    }
}

async fn load_all(database: &Database, refs: &[SegmentRef]) -> Result<Vec<Segment>, Error> {
    let loads = refs.iter().map(|r| database.load::<Segment>(r));
    futures::future::try_join_all(loads).await
}

/// Deleted documents of each segment, oldest first: those whose id a newer segment holds or
/// deletes. Segments before `from` already have theirs in `known`.
fn masks(
    segments: &[Segment],
    from: usize,
    mut known: Vec<Option<Vec<u64>>>,
) -> Vec<Option<Vec<u64>>> {
    known.resize(segments.len(), None);
    for (newer, segment) in segments.iter().enumerate().skip(from.max(1)) {
        let ids = (0..segment.len() as u32).map(|doc| segment.id(doc).to_owned());
        for id in ids.chain(segment.tombstones()) {
            for (older, mask) in segments[..newer].iter().zip(known.iter_mut()) {
                if let Some(doc) = older.doc(&id) {
                    let bits = mask.get_or_insert_with(|| vec![0; older.len().div_ceil(64)]);
                    bits[doc as usize / 64] |= 1 << (doc % 64);
                }
            }
        }
    }
    known
}

/// The segments of one full-text index as last loaded, advanced from one version to the next.
#[derive(Clone, Default)]
pub struct Loaded {
    ids: Vec<String>,
    segments: Vec<Segment>,
    masks: Vec<Option<Vec<u64>>>,
}

impl Loaded {
    /// Whether `entry` holds exactly the segments loaded.
    pub fn is_current(&self, entry: Option<&IndexEntry>) -> bool {
        let refs = entry.map_or(&[][..], |e| e.segments.as_slice());
        self.ids.iter().eq(refs.iter().map(|r| &r.id))
    }

    /// Loads `entry` (`None` for a missing index) as named `index`, downloading only segments not
    /// loaded yet, and returns its reader.
    pub async fn advance(
        &mut self,
        database: &Database,
        settings: &Index,
        index: &str,
        entry: Option<&IndexEntry>,
    ) -> Result<Reader, Error> {
        let refs: &[SegmentRef] = match entry {
            Some(entry) => {
                settings.check_entry(entry, index)?;
                &entry.segments
            }
            None => &[],
        };
        let ids: Vec<String> = refs.iter().map(|r| r.id.clone()).collect();
        if ids != self.ids {
            // Appended segments only add deletes to older ones; anything else starts over.
            let kept = if ids.starts_with(&self.ids) {
                self.ids.len()
            } else {
                0
            };
            let mut segments: Vec<Segment> = self.segments[..kept].to_vec();
            segments.extend(load_all(database, &refs[kept..]).await?);
            let known = self.masks[..kept].to_vec();
            let masks = masks(&segments, kept, known);
            *self = Loaded {
                ids,
                segments,
                masks,
            };
        }
        Ok(settings.assemble(
            self.segments
                .iter()
                .cloned()
                .zip(self.masks.iter().cloned())
                .collect(),
        ))
    }
}

/// Keeps a [`Reader`] on the latest version of one full-text index, loading only new segments.
pub struct Replica {
    database: Database,
    settings: Index,
    namespace: String,
    index: String,
    state: tokio::sync::Mutex<(u64, Loaded)>,
    current: RwLock<Arc<Reader>>,
}

impl Replica {
    /// Reads `index` of `namespace` with `settings`; empty until the first [`Replica::sync`].
    pub fn new(database: Database, settings: Index, namespace: &str, index: &str) -> Self {
        let empty = Arc::new(settings.assemble(Vec::new()));
        Self {
            database,
            settings,
            namespace: namespace.to_owned(),
            index: index.to_owned(),
            state: tokio::sync::Mutex::default(),
            current: RwLock::new(empty),
        }
    }

    /// The reader of the version last synced.
    pub fn reader(&self) -> Arc<Reader> {
        self.current
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub async fn version(&self) -> u64 {
        self.state.lock().await.0
    }

    /// Loads the latest version; returns it if it is new.
    pub async fn sync(&self) -> Result<Option<u64>, Error> {
        let mut state = self.state.lock().await;
        let Some(version) = self.database.latest_version_after(state.0).await? else {
            return Ok(None);
        };
        let manifest = self.database.manifest(version).await?;
        let entry = manifest.index(&self.namespace, &self.index);
        if !state.1.is_current(entry) || state.0 == 0 {
            let reader = state
                .1
                .advance(&self.database, &self.settings, &self.index, entry)
                .await?;
            *self.current.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(reader);
        }
        state.0 = version;
        Ok(Some(version))
    }
}
