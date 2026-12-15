# Full-text search

`completype.fts` searches whole documents rather than completing a query: exact BM25 over named text
fields, keyword and numeric filters, stored payloads, stemming, stop words, typo tolerance and phrases. It
wraps the [`completype-fts`](https://crates.io/crates/completype-fts) crate, which Rust uses directly, and
keeps an index in a local directory or, [beside completion indexes](#in-a-database), in a completype
database on local disk, S3, GCS or Azure. The segment format is versioned, and older segments keep opening.

## A first index

```python
from completype import fts

index = fts.Index.open("./songs-fts", language="english", stop_words="english")
with index.writer() as w:
    w.add(
        "bohemian",
        {"title": "Bohemian Rhapsody", "artist": "Queen", "about": "A mock opera and a confession"},
        keywords={"genre": ["rock", "opera"]},
        numbers={"year": 1975},
        stored={"title": "Bohemian Rhapsody", "artist": "Queen"},
    )
    w.add(
        "dancing",
        {"title": "Dancing Queen", "artist": "ABBA", "about": "Dancing on a Friday night"},
        keywords={"genre": ["pop", "disco"]},
        numbers={"year": 1976},
        stored={"title": "Dancing Queen", "artist": "ABBA"},
    )
    w.add(
        "dark",
        {"title": "Dancing in the Dark", "artist": "Bruce Springsteen", "about": "Restless nights"},
        keywords={"genre": ["rock"]},
        numbers={"year": 1984},
        stored={"title": "Dancing in the Dark", "artist": "Bruce Springsteen"},
    )

for hit in index.search("queen dances", fields={"title": 3.0, "artist": 2.0, "about": 1.0}):
    print(hit.id, round(hit.score, 3), hit.json())
```

```text
dancing 5.771 {'title': 'Dancing Queen', 'artist': 'ABBA'}
bohemian 2.185 {'title': 'Bohemian Rhapsody', 'artist': 'Queen'}
dark 1.171 {'title': 'Dancing in the Dark', 'artist': 'Bruce Springsteen'}
```

`dances` matches `dancing` through the English stemmer. Leaving out `fields` searches every text field with
boost 1.

## Documents

`Writer.add(id, text, *, keywords, numbers, stored)` declares each field's kind by the argument it is in:

| Argument | Holds | Used for |
|---|---|---|
| `text` | a string for the field `text`, or `{field: text}` | searching, scored by BM25 |
| `keywords` | `{field: value or [values]}`, strings only | `Filter.keyword`, `Filter.keyword_in` |
| `numbers` | `{field: number or [numbers]}`, ints or floats | `Filter.range`, `Filter.equals` |
| `stored` | bytes, a string, or any value saved as JSON | returned as `Hit.stored`, `Hit.json()` |

Types are never guessed: a string in `text` is searched, a string in `keywords` is matched exactly, and a
value of the wrong kind raises `InvalidInputError`. Adding an id again replaces the document.

A writer holds the index's lock. Changes become visible to new searches when it commits: on leaving the
`with` block, or at `w.commit()`. An exception in the block discards them. `w.delete(id)` removes a
document, and `w.merge()` merges every segment into one.

## Filters

```python
print([h.id for h in index.search("dancing", filter=fts.Filter.keyword("genre", "rock"))])
print([h.id for h in index.search("dancing", filter=fts.Filter.range("year", lt=1980))])
rock_not_1975 = fts.Filter.keyword("genre", "rock") & ~fts.Filter.equals("year", 1975)
print([h.id for h in index.search("", filter=rock_not_1975)])
```

```text
['dark']
['dancing']
['dark']
```

`Filter.range` takes `gt`, `ge`, `lt` and `le`. Combine filters with `&`, `|` and `~`. A query without
terms lists the documents the filter allows, with score 0.

## Analysis

- **Typos.** A rare query term also matches the closest much more common indexed spelling, so
  `index.search("springstein")` finds `dark`. `typos=False` turns it off.
- **Stemming.** `language` is one of `fts.LANGUAGES`. The index records its analyzer at the first
  commit and reopens with it; opening it with a different `language` or `keep_accents` raises
  `InvalidInputError`.
- **Stop words.** `stop_words="english"` takes the Snowball list, `fts.stop_words("english")` returns it,
  and a list of words works too. They are left out of queries, never out of the index, and a query of
  nothing but stop words keeps them.

## Phrases

Phrases need token positions, chosen when the index is created; `Index.open(path, positions=True)` keeps
them, and a reopened index adopts its setting.

```python
index = fts.Index.open("./cities-fts", positions=True)
with index.writer() as w:
    w.add("a", "new york pizza")
    w.add("b", "new and old york pizza")

print([h.id for h in index.search('"new york"')])
print([h.id for h in index.search('"new york"~2')])
print([h.id for h in index.search('"new york" pizza')])
```

```text
['a']
['a', 'b']
['a', 'b']
```

A quoted phrase is one more clause of the query, scored like Lucene's: `~2` allows two moves, and a looser
match scores less. Other words still match on their own, so `"new york" pizza` also finds `b`, ranked below
`a`. Phrase words keep stop words and are never spelling-corrected. Without positions, quoted words are
searched as plain words, so quotes typed into a search box never empty the results. Positions add about half
to an index of short texts and double one of long texts.

## Snapshots

`index.search` reads the latest commit each time. For many searches, take a snapshot with
`reader = index.reader()` and call `reader.search(...)`; `reader.get(id)` returns a stored payload and
`len(reader)` counts the documents. Searches and commits release the GIL, so threads search in parallel.

## In a database

A full-text collection keeps an index in a completype database, on local disk or in a bucket, beside
completion collections. It is a [collection](collections.md) like any other: the same client, namespaces,
writes, syncing and optimizing. `kind="full_text"` creates one, with the analysis settings of `Index.open`,
which stay fixed from then on.

```python
import completype
from completype import fts

client = completype.Client("s3://my-bucket/catalog")
entities = client.get_or_create_collection("entities")
statements = client.get_or_create_collection("statements", kind="full_text", language="english", positions=True)

entities.add([{"id": "ada", "text": "Ada Lovelace", "popularity": 0.9}])
statements.add([
    {"id": "s1", "text": {"body": "Ada Lovelace wrote the first program"}, "keywords": {"source": "wiki"}},
    {"id": "s2", "text": {"body": "Ada Lovelace was born in London"}, "stored": {"year": 1815}},
])
hits = statements.search("first program", filter=fts.Filter.keyword("source", "wiki"))
```

- **Writes.** `add` takes dicts with `id` and the `text`, `keywords`, `numbers` and `stored` of
  `Writer.add`; `delete` takes ids. Writes to one namespace share commits with each other and with
  completion collections, and any number of processes write at once.
- **Reads.** `search`, `get` and `reader()` use the version the client last synced, which it keeps current
  in the background, as for completion collections.
- **Reopening.** `client.text_collection(name)` opens an existing one with the settings it was created
  with; `client.collection(name)` opens only completion collections.
- **Optimizing.** As for any collection, `optimize="auto"` merges segments after writes, and
  `optimize()` merges now.

## Rust

```sh
cargo add completype-fts                     # indexes in a directory
cargo add completype --features fts          # full-text collections in a database
```

```rust
use completype_fts::{Analyzer, Document, Filter, Index, Language, Query};

let index = Index::open("./songs-fts")?.with_analyzer(Analyzer::default().stem(Language::English));
let mut writer = index.writer()?;
writer.add_document(
    "dancing",
    &Document::new()
        .text("title", "Dancing Queen")
        .text("artist", "ABBA")
        .keyword("genre", "pop")
        .number("year", 1976)
        .stored(r#"{"title":"Dancing Queen"}"#),
);
writer.commit()?;

let reader = index.reader()?;
let query = Query::new("queen dances")
    .field("title", 3.0)
    .field("artist", 1.0)
    .filter(Filter::range("year", ..1980.0))
    .limit(10);
let hits = reader.query(&query);
let payloads = reader.documents(&hits);
```

`Index::with_stop_words`, `with_positions` and `with_reordering` set the other options; the
[API reference](https://docs.rs/completype-fts) lists them.

In a database, a full-text collection takes an `Index::new()` holding its settings:

```rust
use completype::fts::{Analyzer, Document, Index, Language, Query};
use completype::{connect, ConnectOptions, Optimize};

let client = connect("s3://my-bucket/catalog", ConnectOptions::default()).await?;
let settings = Index::new().with_analyzer(Analyzer::default().stem(Language::English));
let statements = client
    .get_or_create_text_collection("statements", settings, Optimize::default())
    .await?;
statements
    .add([("s1", Document::new().text("body", "Ada Lovelace wrote the first program"))])
    .await?;
let hits = statements.query(&Query::new("first program").limit(10));
```

## Performance

On seven BEIR corpora, results equal tantivy's and Lucene's BM25, and typos cost far less than in either:
with synthetic typos, Quora keeps nDCG@10 0.740 against tantivy's 0.644. Merged segments search faster than
tantivy at p50, p95 and p99 on every corpus; phrase queries are still slower than tantivy's at the median.
[Benchmarks](../benchmarks.md#full-text-search) has the tables and methods.
