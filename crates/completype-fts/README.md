# completype-fts

Embedded full-text search with exact BM25 top-k, typo tolerance and memory-mapped segments. A library, not a
server: an index is a directory, or lives in a [completype-store](https://crates.io/crates/completype-store)
database on local disk, S3, GCS or Azure, and is searched inside your process.

```sh
cargo add completype-fts
```

The segment format is versioned, and older segments keep opening. For full-text collections in a database,
beside completion collections, use completype with its `fts` feature. This crate's `store` feature has the
building blocks underneath: `Index::batch`, `Batch::stage`, `Index::load`, `Index::compact` and `Replica`.

```rust
use completype_fts::Index;

let index = Index::open("my-index")?;
let mut writer = index.writer()?;
writer.add("1", "Restaurant reviews in Zürich");
writer.add("2", "A recipe for sourdough bread");
writer.commit()?;

let reader = index.reader()?;
let hits = reader.search("resturant zurich", 10); // corrects the typo
assert_eq!(hits[0].id, "1");
```

Documents with fields, filters and stored payloads:

```rust
use completype_fts::{Document, Filter, Query};

writer.add_document(
    "sku-1",
    &Document::new()
        .text("title", "Apple iPhone 15")
        .text("description", "A phone with a 6.1 inch display")
        .keyword("brand", "apple")
        .keyword("tags", "phone")
        .keyword("tags", "5g")
        .number("price", 799.0)
        .number("stock", 12)
        .stored(r#"{"name":"iPhone 15"}"#),
);
writer.commit()?;

let reader = index.reader()?;
let query = Query::new("iphone")
    .field("title", 3.0)
    .field("description", 1.0)
    .filter(Filter::keyword_in("brand", ["apple", "samsung"]).and(Filter::range("price", ..1000.0)))
    .limit(20);
let hits = reader.query(&query);
let payloads = reader.documents(&hits);
```

Stemming and stop words, both off by default:

```rust
use completype_fts::{Analyzer, Index, Language, StopWords};

let index = Index::open("my-index")?
    .with_analyzer(Analyzer::default().stem(Language::English))
    .with_stop_words(StopWords::snowball(Language::English).unwrap().with(["etc"]));
```

Phrases, which need positions, chosen when the index is created:

```rust
let index = Index::open("my-index")?.with_positions(true);
// ...
let hits = reader.query(&Query::new(r#""new york" pizza"#));
let hits = reader.query(&Query::new("pizza").phrase_slop("new york", 2));
```

## What it does

- **Exact BM25.** Results equal scoring every matching document (Lucene's one-byte document lengths, `k1 = 1.2`, `b = 0.75`), ties in document order. Pruning never changes a result.
- **Best-first windows.** Postings are stored in 128-document windows with a score bound each. A query scores windows in descending bound order and stops once no remaining window can enter the top k.
- **Fields and boosts.** A document has named text fields, each with its own postings, lengths and statistics. A query term scores `boost × BM25` in every field it searches, summed (Lucene's `most_fields`), so each field is one more weighted term to the same exact pruning. `Writer::add` and `Reader::search` use the single field `text` and search every field.
- **Filters.** Keyword fields (exact values, several per document) and numeric fields (`i64` or `f64`) filter with `keyword`, `keyword_in`, `range`, `equals`, `and`, `or` and `not`. A filter becomes a bitset per segment before scoring and joins the deletions, so results stay exact; windows with no allowed document are skipped. A query without terms lists the documents its filter allows.
- **Stored documents.** An optional payload per document (bytes, such as JSON), zstd-compressed in blocks; `Reader::document` and `Reader::documents` fetch them.
- **Document reordering.** Merged segments place documents that share terms in the same windows (recursive graph bisection), which tightens the bounds and shrinks the index; commits stay quick. `with_reordering` chooses `Never`, `OnMerge` (default) or `Always`.
- **Compact, memory-mapped segments.** Single postings live in the term dictionary, windows hold a presence mask or offsets and bit-packed term frequencies.
- **Index lifecycle.** One writer adds, replaces and deletes documents by id and commits atomically; readers are snapshots; small segments merge automatically, `Writer::merge` merges everything. Fields, filter values and payloads follow their documents through merges and reordering.
- **Typo tolerance.** `Reader::search` and `Reader::query` also match the closest much more common indexed spelling of a rare query term, looked up in all fields together (adjacent transpositions count as one edit, the first letter is kept unless `with_first_letter_typos(true)`). `Reader::search_exact` and `Query::exact` skip it.
- **Analysis.** Unicode words, lowercase, accents folded, CJK characters as single terms. One analyzer per index, used for every field.
- **Stemming.** `Analyzer::stem` reduces words to their Snowball stem (35 languages, via `frostem`) at index and query time, before folding accents. The index records its analyzer at the first commit, `Index::open` adopts it, and a reader or writer with a different one is refused.
- **Stop words.** `Index::with_stop_words` leaves words out of queries, never out of the index; a query of nothing but stop words keeps them all. `StopWords::snowball` gives the Snowball project's list for 17 languages (BSD-3-Clause, see `stopwords/LICENSE`). A typo corrected to a stop word is dropped too.

- **Phrases.** `Index::with_positions(true)` keeps every token's position, per field, in sections of their own aligned with the postings windows, so other queries never read them. A quoted phrase (`"new york"`, or `"new york"~2` with Lucene's slop) or `Query::phrase` is one more clause, scored like Lucene: BM25 of the phrase frequency, with the IDFs of its words summed; a sloppy match counts `1 / (1 + distance)`. Its window bound is the smallest bound of its words, since a phrase occurs no more often than its rarest word, so results stay exact. Phrase words keep stop words, are stemmed like everything else and are never spelling-corrected. Repeated values of one field are 100 positions apart, so phrases do not join them. A phrase alone is matched in document order, led by its rarest word, which the others reach through skip entries every 16 windows. Positions are recorded in the manifest at the first commit; they add about half to a segment of short texts and double one of long texts. Without positions `Reader::query` searches a phrase's words as plain terms, so quotes typed into a search box never empty the results; `Reader::try_query` refuses phrases there. Version 4 segments, from before positions, still open.

## Performance

On BEIR, results equal tantivy's and Lucene's BM25 exactly, and typos cost far less: with synthetic typos,
Quora keeps nDCG@10 0.740 against tantivy's 0.644, and NFCorpus 0.307 against 0.163. In process, with
reordered segments, it leads tantivy at p50, p95 and p99 on all seven corpora at top 10 and top 100, for
example 0.42 ms against 1.19 ms at the median on Quora. Phrase queries are slower than tantivy's at the
median. Methods, every table and the raw results are in
[Benchmarks](https://completype.pages.dev/benchmarks/#full-text-search).

## Not yet

Facet counts, sorting by a field, per-field analyzers.

## Python

Bindings ship in the `completype` wheel as `completype.fts`; see the
[full-text search guide](https://completype.pages.dev/guides/full-text-search/).
