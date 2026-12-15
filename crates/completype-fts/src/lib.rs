//! Full-text search with exact BM25 top-k over compressed, memory-mapped segments.
//!
//! An [`Index`] is a directory; a [`Writer`] commits atomically and a [`Reader`] searches a snapshot.
//! With the `store` feature, an index can live in a completype-store database instead of a directory.
//!
//! ```
//! use completype_fts::Index;
//!
//! # fn main() -> std::io::Result<()> {
//! # let dir = std::env::temp_dir().join(format!("completype-fts-doc-{}", std::process::id()));
//! let index = Index::open(&dir)?;
//! let mut writer = index.writer()?;
//! writer.add("1", "Restaurant reviews in Zürich");
//! writer.add("2", "A recipe for sourdough bread");
//! writer.commit()?;
//!
//! let hits = index.reader()?.search("resturant zurich", 10);
//! assert_eq!(hits[0].id, "1");
//! # drop(writer);
//! # std::fs::remove_dir_all(&dir)?;
//! # Ok(())
//! # }
//! ```

mod analyzer;
mod build;
#[cfg(feature = "store")]
mod database;
mod document;
mod format;
mod fuzzy;
mod index;
mod language;
mod norm;
mod phrase;
mod positions;
mod query;
mod reorder;
mod search;
mod segment;
mod stored;

pub use analyzer::Analyzer;
pub use build::SegmentBuilder;
#[cfg(feature = "store")]
pub use database::{Batch, Loaded, Replica, FTS};
pub use document::{Document, Number, DEFAULT_FIELD};
pub use index::{Index, Reader, Reordering, SearchHit, Writer};
pub use language::{Language, StopWords};
pub use query::{Filter, Query};
pub use search::{Hit, Searcher, Stats};
pub use segment::Segment;
