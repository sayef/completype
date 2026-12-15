# FAQ

## What does "serverless" mean here?

The same as for [LanceDB](https://github.com/lancedb/lancedb): there is no completype server. The engine is a
library in your process, and the database is a set of files in a bucket or directory. Your application is
still deployed however you like, on containers, VMs or functions; completype adds no extra service to it.

## How does completype differ from Elasticsearch, OpenSearch, Typesense or Meilisearch?

Those are search servers for documents with many fields, filters and facets: you run and scale a cluster,
and every query crosses the network. completype is serverless and built for autocompletion: it runs inside
your process, and ranks the match kinds a completion box needs (abbreviations, spelling correction, word
decomposition) together with popularity. Many applications use both: a search server for the results
page, completype for the box.

## Can it search whole documents too?

Yes: [`completype-fts`](guides/full-text-search.md), `completype.fts` in Python, is an
embedded full-text engine with exact BM25, weighted fields, keyword and numeric filters, stored payloads,
typo tolerance, stemming, stop words and phrases. It returns the same BM25 results as tantivy and Lucene,
keeps more of its relevance with typos, and searches faster than tantivy once its segments are merged
([benchmarks](benchmarks.md#full-text-search)). It has no facet counts or sorting by a field yet. Its
indexes live in a local directory, or as full-text collections in the same database as completion
collections, on local disk or in a bucket.

## How do several writers avoid conflicts without a server?

Through the store. Commits create the next manifest create-only, so exactly one writer wins each version
and the others rebase and retry. For high write rates, processes can submit change sets to an
[inbox](guides/writers.md), and a single `Ingestor` elected by an expiring lease commits them in order.
Every commit carries the lease generation as a fencing token, so an ingestor that lost its lease cannot
commit.

## How does it differ from an FST or trie library?

[`fst`](https://crates.io/crates/fst) and [marisa-trie](https://github.com/s-yata/marisa-trie) are
excellent key dictionaries, and completype uses the same ideas internally. On top of them it adds scoring,
typo tolerance, abbreviations, semantic search, updates without rebuilding, and storage.

## Which languages does it support?

Text is normalised with Unicode lowercasing and split on Unicode whitespace, so any language written with
spaces works as it is. For scripts written without spaces, such as Chinese and Japanese, pass text
segmented into words to get infix matching.

## How large can an index be?

A segment is memory-mapped and costs roughly 100 bytes per short title, plus about 136 bytes per 256-d
vector at 4 bits. Hundreds of thousands to a few million documents per index fit comfortably on one
machine.

## How fresh are completions after an update?

A change is visible once it is committed and a serving engine has synced. Engines sync every `sync_every`
seconds (5 by default), so a transaction appears within a few seconds. Through an inbox, add the time the
ingestor takes to commit it: with one-second rounds, about a second more.

## Is the on-disk format stable?

completype is young. The format is versioned and checked on load, but it and the API may still change before
1.0. Segments of an older format are rejected rather than misread, and must be rebuilt.

## Why the name?

*completype* is "complete" and "type" run together, said "complete-type": it completes what people
type. Its wordmark shows the name being completed as you type it.

## Non-features

completype does autocompletion, vector and hybrid search, and full-text search. It deliberately does not include:

- a server or HTTP API; it is serverless by design, so expose it through your own API if you need one (see
  the [FastAPI example](https://github.com/sayef/completype/tree/main/examples/fastapi));
- facet counts or sorting by a field; completion filters by [contexts](guides/completion.md#contexts), and
  full-text search by keyword and numeric filters;
- multi-field schemas for completion; each document has one text, plus aliases and an optional embedding;
- built-in embedding models; bring vectors from any model;
- sharding across machines; one index is expected to fit on one machine, memory-mapped.
