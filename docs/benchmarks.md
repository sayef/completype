# Benchmarks

completype compared with tantivy, Typesense and Meilisearch as autocompletion engines, on five corpora:
124,440 Hacker News story titles ranked by points; all 7,235,024 English Wikipedia articles ranked by a month
of pageviews; all 40,393,216 MusicBrainz recordings, with their MBIDs as ids, ranked by ListenBrainz
listens; 39,588,974 Amazon search terms from AmazonQAC, ranked by searches and scored on 20,000 prefixes real
users typed; and 41,666,206 Open Library works with their first author, ranked by readers. Every engine indexes the same documents and answers the same queries. To reproduce,
see [`bench/README.md`](https://github.com/sayef/completype/blob/main/bench/README.md), which describes every
measurement and setting in detail. [Full-text search](#full-text-search) compares `completype-fts` with
tantivy, Lucene, Meilisearch and Typesense on seven BEIR corpora.

## Summary

Each bar is how many times better completype is than the best other engine on that measure and corpus.

<!-- chart:summary -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/summary-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/summary-narrow-light.svg" width="400" height="1912"><img src="../assets/charts/summary-light.svg" alt="Bar chart, logarithmic axis centred on 1×: how many times better completype is than the best other engine, 35 measures over five corpora. completype is ahead on 32 and behind on 3: Index time on MusicBrainz, 1.04× slower than tantivy; Index time on Open Library, 1.76× slower than tantivy; Index size on Hacker News, 1.07× larger than tantivy." width="760" height="1352" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/summary-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/summary-narrow-dark.svg" width="400" height="1912"><img src="../assets/charts/summary-dark.svg" alt="Bar chart, logarithmic axis centred on 1×: how many times better completype is than the best other engine, 35 measures over five corpora. completype is ahead on 32 and behind on 3: Index time on MusicBrainz, 1.04× slower than tantivy; Index time on Open Library, 1.76× slower than tantivy; Index size on Hacker News, 1.07× larger than tantivy." width="760" height="1352" loading="lazy"></picture></a>
</figure>

<!-- /chart:summary -->

- **Ranking.** completype puts the wanted title highest of the engines tested on every corpus and target set,
  typed cleanly and with a typo, with one exception: uniformly drawn Amazon search terms typed with a typo,
  where Meilisearch leads (0.343 against 0.332). With real English misspellings on HN, its MRR is 0.854
  against 0.789 for the next engine. On the prefixes Amazon's users really typed, completype finds the term they
  then searched in its top 10 for 28.5% of them, against 25.2% for Meilisearch, 23.8% for tantivy and 17.3%
  for Typesense; 74% of those terms appear in the corpus at all.
- **Latency and throughput.** In process, completype answers at the median in 0.1 to 0.2 ms on HN, 0.3 to
  1.0 ms on Wikipedia and 1.5 to 5.3 ms on the corpora of about 40 million titles. Its p99 is the lowest of
  every query set but four: one- and two-edit typos on Wikipedia, where Meilisearch's is up to 1.6 ms lower,
  and one-edit typos and multi-word queries on AmazonQAC, where tantivy's is lower. With 8
  threads it serves from 914 queries per second on Open Library to 40,000 on HN, 7 to 30 times tantivy and 7
  to 11 times the fastest server. The servers' round trips include about 1 ms of localhost HTTP, so this
  comparison favours completype.
- **Indexing.** completype indexes Wikipedia in 25.6 s against 29.9 s for tantivy and Amazon's search terms in
  81 s against 164 s, each time writing segments under a 256 MB budget and compacting them into one inside
  the timed build. Its index is the smallest on every corpus above HN (MusicBrainz: 3.1 GB, against 5.9 GB
  for tantivy and 39.5 GB for Meilisearch), and it indexes with less memory than tantivy everywhere except
  MusicBrainz.
- **Where others lead.** tantivy indexes MusicBrainz (306 s against 317 s) and Open Library (198 s against
  350 s) faster, indexes MusicBrainz with less memory (333 MB against 547 MB), and keeps less memory
  resident after opening and after queries; on HN it opens faster and is slightly smaller. See
  [where the bytes go](#where-the-bytes-go) and the [caveats](#caveats).
- **Full-text search.** `completype-fts` returns the same BM25 results as tantivy and Lucene, keeps most of
  its relevance with typos where they lose it (Quora with synthetic typos: nDCG@10 0.740 against 0.644), and
  with merged segments searches faster than tantivy at every percentile on every corpus. tantivy's phrase
  queries are faster at the median.

## Capabilities

What each engine offers for autocompletion, as configured here and as documented by each project. The
numbers below should be read against it: an engine that does less work per query, or stores less, is
smaller and faster for that reason.

| | completype | tantivy | Typesense | Meilisearch |
|---|---|---|---|---|
| Runs as | a library in your process, with an optional database on object storage | a library in your process | a server | a server |
| Returns the suggestion's text | yes, with highlight ranges | if the field is stored (it is here); snippets on request | yes, with highlights | yes, with highlights |
| Your own ids | integers or strings such as UUIDs, returned as given | any stored field | string `id` | string or integer primary key |
| Duplicate titles | kept apart, ties broken by id | kept apart | kept apart | kept apart |
| Matching | whole-title prefix, word prefix anywhere, abbreviations, typos | terms, prefixes and fuzzy terms, combined by the application | words, the last as a prefix, typos | words, the last as a prefix, typos |
| Typo handling | delete variants precomputed at build, verified at query time | a Levenshtein automaton per query | at query time | Levenshtein automata at query time |
| Autocomplete ranking | built in: match kind, popularity, length | written by the application (emulated here) | ranking rules and sort fields | ranking rules and sort fields |
| Filters | context tags | queries and facets | `filter_by` | filters |
| Synonyms and abbreviations | per-document aliases | through custom tokenisers | synonyms | synonyms |
| Vector and hybrid search | yes, quantised | no | yes | yes |
| Updates | immutable segments, deltas and override layers | segments with deletes | live API | live API |
| Identical results however the index is segmented | yes, tested | not documented | not documented | not documented |

All engines in this benchmark store and return each result's title. Both corpora use integer ids; string
ids add their bytes to completype's key column.

## Setup

| | |
|---|---|
| Date | 2026-10-02 to 2026-10-04 |
| Machine | Apple M1 Pro, 10 cores, 16 GiB RAM, macOS 26.7, Python 3.13.7 |
| Engines | completype 0.1.0; tantivy-py 0.26.2; Typesense 30.2; Meilisearch 1.54.2 (official release binaries) |
| Hacker News | 124,440 deduplicated HN story titles, points as popularity |
| Wikipedia | 7,235,024 English articles that are not redirects, August 2026 user pageviews as popularity |
| MusicBrainz | 40,393,216 recordings as "name – artist", their MBIDs as ids, all-time ListenBrainz listens as popularity |
| AmazonQAC | 39,588,974 distinct Amazon search terms, their number of searches as popularity; 20,000 typed prefixes with the term then searched |
| Open Library | 41,666,206 works as "title – first author", their reading-log entries and ratings as popularity |
| Queries | Limit 10; the fixed-seed samples in [`bench/`](https://github.com/sayef/completype/tree/main/bench) (`samples.json` and `samples-<corpus>.json`, with `samples-<corpus>-misspelled.json` for the real misspellings) |

Each competitor uses the recommended way to rank by popularity: Typesense with `score` as
`default_sorting_field`, Meilisearch with the custom ranking rule `score:desc` after the default rules.
On HN, two variants give popularity more weight: Typesense `buckets`
(`sort_by=_text_match(buckets: 10):desc,score:desc`) and Meilisearch `popfirst` (`score:desc` right after
`words` and `typo`). tantivy has no autocomplete mode, so the harness emulates one: complete words as
terms, the last word as a prefix, and a fuzzy pass with Meilisearch's typo thresholds when fewer than 10
documents match. Its title is a stored field, read with each hit, as for the other engines. tantivy and
completype both index under a 256 MB writer budget. completype uses default options, with popularity
`log1p(score) / log1p(max score)`.

Memory is the footprint the operating system charges: for completype and tantivy, the growth of a fresh
process after opening the index and its first query, and after 5,000 prefix queries; peak memory while
indexing is the build's own peak above the loaded documents, as the kernel records it (its peak footprint
since a reset just before the build), so no short spike is missed. For the servers it is the server
process after indexing and after all queries, and its kernel-recorded peak while indexing. Open or restart to first hit
is the time from opening the index, or restarting the server, to the first answered query.

## Hacker News

Results on HN titles fetched from Meilisearch's public benchmark bucket.

!!! note "Dataset licence: not available"
    The Hacker News titles come from the official HN API and carry no explicit licence. They are not
    redistributed with completype; the harness downloads them at run time for measurement only.

### Indexing, size and memory

<!-- chart:hn-index -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/hn-index-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/hn-index-narrow-light.svg" width="400" height="534"><img src="../assets/charts/hn-index-light.svg" alt="Small multiples for Hacker News, each with its own axis: index time, index size and peak memory while indexing for completype, tantivy, Typesense, Meilisearch; lower is better." width="760" height="358" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/hn-index-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/hn-index-narrow-dark.svg" width="400" height="534"><img src="../assets/charts/hn-index-dark.svg" alt="Small multiples for Hacker News, each with its own axis: index time, index size and peak memory while indexing for completype, tantivy, Typesense, Meilisearch; lower is better." width="760" height="358" loading="lazy"></picture></a>
</figure>

<!-- /chart:hn-index -->

??? note "Data"

    <!-- begin hn-index -->
    | Engine | Index time | Peak memory while indexing | On disk | Memory after open or index | Memory after queries | Open or restart to first hit |
    |---|---|---|---|---|---|---|
    | completype | **292.0 ms** | **59 MB** | 11 MB | 4 MB | 10 MB | 13 ms |
    | tantivy | 1.13 s | 90 MB | **10 MB** | **1 MB** | **5 MB** | **4.5 ms** |
    | Typesense | 3.84 s | 265 MB | 39 MB | 237 MB | 243 MB | 3.33 s |
    | Typesense, buckets | 3.82 s | 234 MB | 40 MB | 241 MB | 245 MB | 3.33 s |
    | Meilisearch | 2.11 s | 1000 MB | 136 MB | 326 MB | 220 MB | 232 ms |
    | Meilisearch, popfirst | 2.07 s | 983 MB | 136 MB | 316 MB | 219 MB | 232 ms |

    With 8 build threads, it takes 289.5 ms. With UUID strings as ids instead of integers, its index is 13 MB and takes 660.7 ms to build.
    <!-- end hn-index -->

The corpus fits in one segment under completype's writer budget, so there is nothing to compact.

### Growing the corpus

Seeded, nested subsets of the corpus.

<!-- begin hn-scale -->
| Engine | Documents | Index time | Peak memory while indexing | On disk |
|---|---|---|---|---|
| completype | 25,000 | 78.8 ms | 27 MB | 3 MB |
| completype | 50,000 | 132.8 ms | 46 MB | 5 MB |
| completype | 124,440 | 297.1 ms | 59 MB | 11 MB |
| tantivy | 25,000 | 616.8 ms | 69 MB | 2 MB |
| tantivy | 50,000 | 725.8 ms | 77 MB | 4 MB |
| tantivy | 124,440 | 1.03 s | 90 MB | 10 MB |
| Typesense | 25,000 | 761.1 ms | 128 MB | 7 MB |
| Typesense | 50,000 | 1.55 s | 168 MB | 15 MB |
| Typesense | 124,440 | 3.91 s | 241 MB | 39 MB |
| Meilisearch | 25,000 | 557.3 ms | 695 MB | 29 MB |
| Meilisearch | 50,000 | 940.6 ms | 942 MB | 54 MB |
| Meilisearch | 124,440 | 2.06 s | 987 MB | 136 MB |
<!-- end hn-scale -->

### Where the bytes go

completype's 10.6 MB segment, by section:

| Section | Size | Purpose | tantivy |
|---|---|---|---|
| Title texts | 3.7 MB | the original titles, FSST-compressed, for suggestions and for title-prefix lookups | its document store, compressed in blocks |
| Spelling variants | 3.0 MB | SymSpell delete variants, Elias-Fano coded, so a typo costs lookups instead of an automaton | none: it runs a Levenshtein automaton over its term dictionary per query |
| Words | 2.9 MB | the sorted word texts, delta-coded postings, frequencies | its term dictionary and postings |
| Columns | 0.5 MB | ids, popularity, text lengths | a bit-packed score column |
| Title order | 0.4 MB | documents sorted by lowercased title, for whole-title prefix matches such as "show hn: ru" | none: it indexes words only |

### Latency

Single client, limit 10, in milliseconds. In-process time for completype and tantivy; for the servers, the
round trip over localhost HTTP and the time the engine reports (whole milliseconds only).

<!-- chart:hn-latency -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/hn-latency-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/hn-latency-narrow-light.svg" width="400" height="702"><img src="../assets/charts/hn-latency-light.svg" alt="Range plots, one per query set on Hacker News: p50 and p99 latency in milliseconds, on a logarithmic axis, for completype, tantivy, Typesense, Meilisearch." width="760" height="682" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/hn-latency-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/hn-latency-narrow-dark.svg" width="400" height="702"><img src="../assets/charts/hn-latency-dark.svg" alt="Range plots, one per query set on Hacker News: p50 and p99 latency in milliseconds, on a logarithmic axis, for completype, tantivy, Typesense, Meilisearch." width="760" height="682" loading="lazy"></picture></a>
</figure>

<!-- /chart:hn-latency -->

??? note "Data"

    <!-- begin hn-latency -->
    | Set | Engine | p50 | p90 | p99 | Engine-reported p50 | Engine-reported p99 |
    |---|---|---|---|---|---|---|
    | Prefixes as typed (23,292) | completype | **0.15** | **0.38** | **0.62** | - | - |
    |  | tantivy | 0.42 | 1.40 | 2.72 | - | - |
    |  | Typesense | 1.36 | 8.91 | 40.93 | 0 | 40 |
    |  | Typesense, buckets | 1.40 | 8.96 | 40.43 | 0 | 39 |
    |  | Meilisearch | 1.39 | 1.92 | 2.42 | 0 | 1 |
    |  | Meilisearch, popfirst | 1.48 | 2.05 | 2.62 | 0 | 1 |
    | One-edit typos (1,000) | completype | **0.18** | **0.44** | **0.86** | - | - |
    |  | tantivy | 0.22 | 0.68 | 2.12 | - | - |
    |  | Typesense | 1.08 | 2.17 | 8.74 | 0 | 8 |
    |  | Typesense, buckets | 1.12 | 2.20 | 8.74 | 0 | 8 |
    |  | Meilisearch | 1.16 | 1.48 | 1.88 | 0 | 1 |
    |  | Meilisearch, popfirst | 1.27 | 1.61 | 2.07 | 0 | 1 |
    | Two-edit typos (1,000) | completype | **0.16** | **0.54** | **1.03** | - | - |
    |  | tantivy | 0.51 | 0.71 | 1.47 | - | - |
    |  | Typesense | 1.25 | 2.38 | 8.26 | 0 | 7 |
    |  | Typesense, buckets | 1.29 | 2.47 | 8.28 | 0 | 7 |
    |  | Meilisearch | 1.20 | 1.49 | 1.84 | 0 | 1 |
    |  | Meilisearch, popfirst | 1.30 | 1.63 | 2.31 | 0 | 1 |
    | Multi-word (2,000) | completype | **0.12** | **0.24** | **0.43** | - | - |
    |  | tantivy | 0.23 | 0.73 | 1.75 | - | - |
    |  | Typesense | 0.95 | 2.85 | 14.52 | 0 | 13 |
    |  | Typesense, buckets | 0.97 | 2.90 | 13.34 | 0 | 12 |
    |  | Meilisearch | 1.33 | 1.67 | 2.17 | 0 | 1 |
    |  | Meilisearch, popfirst | 1.43 | 1.82 | 2.46 | 0 | 1 |
    <!-- end hn-latency -->

### Throughput

8 closed-loop clients for 10 seconds on the prefix set: threads in one process for completype and tantivy,
client processes over HTTP for the servers.

<!-- chart:hn-throughput -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/hn-throughput-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/hn-throughput-narrow-light.svg" width="400" height="222"><img src="../assets/charts/hn-throughput-light.svg" alt="Bar chart for Hacker News: queries per second with 8 clients on the prefix set; higher is better." width="760" height="202" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/hn-throughput-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/hn-throughput-narrow-dark.svg" width="400" height="222"><img src="../assets/charts/hn-throughput-dark.svg" alt="Bar chart for Hacker News: queries per second with 8 clients on the prefix set; higher is better." width="760" height="202" loading="lazy"></picture></a>
</figure>

<!-- /chart:hn-throughput -->

??? note "Data"

    <!-- begin hn-throughput -->
    | Engine | Queries per second |
    |---|---|
    | completype | **40,016** |
    | tantivy | 5,541 |
    | Typesense | 1,768 |
    | Typesense, buckets | 1,679 |
    | Meilisearch | 4,024 |
    | Meilisearch, popfirst | 3,826 |
    <!-- end hn-throughput -->

### Quality

Each target title is typed one character at a time, and the target's rank in the top 10 is recorded after
every keystroke. MRR is the reciprocal rank averaged over all prefixes; S@k after L characters is the share
of targets in the top k; keystrokes to top 5 is the mean number of characters typed before the target
appears in the top 5. Popular targets are 500 titles drawn in proportion to their score; uniform targets
are 300 drawn uniformly. The typo'd variants have one edit in the first word of 5 or more letters.
Misspelled targets are 500 titles drawn by score among those holding a word from Wikipedia's list of common
English misspellings, typed with that word misspelt as people really misspell it.

#### Popular targets

<!-- chart:hn-quality-popular -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/hn-quality-popular-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/hn-quality-popular-narrow-light.svg" width="400" height="378"><img src="../assets/charts/hn-quality-popular-light.svg" alt="Bar charts for Hacker News, popular targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="202" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/hn-quality-popular-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/hn-quality-popular-narrow-dark.svg" width="400" height="378"><img src="../assets/charts/hn-quality-popular-dark.svg" alt="Bar charts for Hacker News, popular targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="202" loading="lazy"></picture></a>
</figure>

<!-- /chart:hn-quality-popular -->

??? note "Data"

    <!-- begin hn-quality-popular -->
    | Engine | MRR | S@1, 3 chars | S@1, 5 chars | S@5, 5 chars | S@1, 8 chars | Keystrokes to top 5 | MRR, typo | S@1, 5 chars, typo | S@1, 8 chars, typo | Reached top 1, typo |
    |---|---|---|---|---|---|---|---|---|---|---|
    | completype | **0.862** | **0.204** | **0.411** | **0.681** | **0.665** | **4.9** | **0.843** | **0.375** | **0.596** | **1.000** |
    | tantivy | 0.804 | 0.094 | 0.230 | 0.437 | 0.460 | 7.0 | 0.734 | 0.197 | 0.352 | 0.959 |
    | Typesense | 0.784 | 0.066 | 0.192 | 0.375 | 0.456 | 6.9 | 0.772 | 0.158 | 0.393 | 0.998 |
    | Typesense, buckets | 0.787 | 0.084 | 0.202 | 0.387 | 0.462 | 6.8 | 0.774 | 0.168 | 0.402 | 0.996 |
    | Meilisearch | 0.846 | 0.152 | 0.383 | 0.627 | 0.653 | 5.2 | 0.804 | 0.348 | 0.590 | 0.969 |
    | Meilisearch, popfirst | 0.789 | 0.086 | 0.210 | 0.411 | 0.418 | 7.1 | 0.746 | 0.182 | 0.355 | 0.953 |
    <!-- end hn-quality-popular -->

#### Uniform targets

<!-- chart:hn-quality-uniform -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/hn-quality-uniform-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/hn-quality-uniform-narrow-light.svg" width="400" height="378"><img src="../assets/charts/hn-quality-uniform-light.svg" alt="Bar charts for Hacker News, uniform targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="202" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/hn-quality-uniform-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/hn-quality-uniform-narrow-dark.svg" width="400" height="378"><img src="../assets/charts/hn-quality-uniform-dark.svg" alt="Bar charts for Hacker News, uniform targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="202" loading="lazy"></picture></a>
</figure>

<!-- /chart:hn-quality-uniform -->

??? note "Data"

    <!-- begin hn-quality-uniform -->
    | Engine | MRR | S@1, 3 chars | S@1, 5 chars | S@5, 5 chars | S@1, 8 chars | Keystrokes to top 5 | MRR, typo | S@1, 5 chars, typo | S@1, 8 chars, typo | Reached top 1, typo |
    |---|---|---|---|---|---|---|---|---|---|---|
    | completype | **0.804** | 0.027 | **0.184** | **0.338** | **0.465** | **7.5** | **0.780** | 0.138 | 0.349 | 0.993 |
    | tantivy | 0.737 | 0.007 | 0.077 | 0.137 | 0.231 | 10.1 | 0.683 | 0.070 | 0.188 | 0.943 |
    | Typesense | 0.755 | 0.017 | 0.084 | 0.157 | 0.278 | 9.5 | 0.744 | 0.077 | 0.208 | **0.997** |
    | Typesense, buckets | 0.754 | 0.017 | 0.087 | 0.157 | 0.268 | 9.6 | 0.743 | 0.081 | 0.201 | **0.997** |
    | Meilisearch | 0.798 | **0.030** | 0.181 | 0.331 | 0.438 | 7.6 | 0.762 | **0.144** | **0.369** | 0.950 |
    | Meilisearch, popfirst | 0.731 | 0.013 | 0.070 | 0.134 | 0.214 | 10.2 | 0.699 | 0.064 | 0.185 | 0.936 |
    <!-- end hn-quality-uniform -->

#### Misspelled targets

<!-- chart:hn-quality-misspelled -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/hn-quality-misspelled-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/hn-quality-misspelled-narrow-light.svg" width="400" height="378"><img src="../assets/charts/hn-quality-misspelled-light.svg" alt="Bar charts for Hacker News, real misspellings: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="202" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/hn-quality-misspelled-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/hn-quality-misspelled-narrow-dark.svg" width="400" height="378"><img src="../assets/charts/hn-quality-misspelled-dark.svg" alt="Bar charts for Hacker News, real misspellings: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="202" loading="lazy"></picture></a>
</figure>

<!-- /chart:hn-quality-misspelled -->

??? note "Data"

    <!-- begin hn-quality-misspelled -->
    | Engine | MRR | S@1, 3 chars | S@1, 5 chars | S@5, 5 chars | S@1, 8 chars | Keystrokes to top 5 | MRR, typo | S@1, 5 chars, typo | S@1, 8 chars, typo | Reached top 1, typo |
    |---|---|---|---|---|---|---|---|---|---|---|
    | completype | **0.872** | **0.156** | **0.374** | **0.610** | **0.630** | **5.4** | **0.854** | **0.352** | **0.610** | **1.000** |
    | tantivy | 0.817 | 0.060 | 0.172 | 0.358 | 0.394 | 7.4 | 0.609 | 0.164 | 0.354 | 0.844 |
    | Typesense | 0.807 | 0.048 | 0.168 | 0.350 | 0.396 | 7.3 | 0.789 | 0.160 | 0.384 | 0.990 |
    | Typesense, buckets | 0.809 | 0.054 | 0.172 | 0.358 | 0.408 | 7.3 | 0.787 | 0.164 | 0.390 | 0.984 |
    | Meilisearch | 0.811 | 0.058 | 0.160 | 0.358 | 0.364 | 7.5 | 0.688 | 0.152 | 0.328 | 0.838 |
    | Meilisearch, popfirst | 0.811 | 0.058 | 0.160 | 0.358 | 0.364 | 7.5 | 0.688 | 0.152 | 0.328 | 0.838 |
    <!-- end hn-quality-misspelled -->

All metrics, including S@10 and characters saved, are in
[`bench/results/hn/results.md`](https://github.com/sayef/completype/blob/main/bench/results/hn/results.md).

## Wikipedia

Every English Wikipedia article that is not a redirect, from the 2026-09-01 dump, with its views by users
in August 2026 as its popularity.

!!! note "Dataset licence"
    Article titles are © Wikipedia contributors under CC BY-SA 4.0; the pageview counts are CC0. The
    harness downloads both at run time.

### Indexing, size and memory

<!-- chart:wiki-index -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/wiki-index-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/wiki-index-narrow-light.svg" width="400" height="534"><img src="../assets/charts/wiki-index-light.svg" alt="Small multiples for Wikipedia, each with its own axis: index time, index size and peak memory while indexing for completype, tantivy, Typesense, Meilisearch; lower is better." width="760" height="358" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/wiki-index-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/wiki-index-narrow-dark.svg" width="400" height="534"><img src="../assets/charts/wiki-index-dark.svg" alt="Small multiples for Wikipedia, each with its own axis: index time, index size and peak memory while indexing for completype, tantivy, Typesense, Meilisearch; lower is better." width="760" height="358" loading="lazy"></picture></a>
</figure>

<!-- /chart:wiki-index -->

??? note "Data"

    <!-- begin wiki-index -->
    | Engine | Index time | Peak memory while indexing | On disk | Memory after open or index | Memory after queries | Open or restart to first hit |
    |---|---|---|---|---|---|---|
    | completype | 25.60 s | 286 MB | **338 MB** | 24 MB | 68 MB | **30 ms** |
    | completype, 9 segments, not compacted | **14.36 s** | **250 MB** | 430 MB | 44 MB | 50 MB | 117 ms |
    | tantivy | 29.89 s | 347 MB | 357 MB | **2 MB** | **25 MB** | 44 ms |
    | Typesense | 200.42 s | 1010 MB | 1224 MB | 1017 MB | 908 MB | 9.69 s |
    | Meilisearch | 50.31 s | 3450 MB | 4934 MB | 2003 MB | 1966 MB | 234 ms |

    completype's index time covers writing 9 segments (14.96 s) and compacting them into one. With 8 build threads, it takes 18.58 s. With UUID strings as ids instead of integers, its index is 485 MB and takes 51.15 s to build.
    <!-- end wiki-index -->

The second completype row keeps the writer's segments as they are, without compacting them. An index of
several segments ranks exactly like one, so its quality is the same, but each query visits every
segment.

### Growing the corpus

Seeded, nested subsets of the corpus. Above 256 MB of documents completype writes several segments, and its
index time includes compacting them.

<!-- begin wiki-scale -->
| Engine | Documents | Index time | Peak memory while indexing | On disk |
|---|---|---|---|---|
| completype | 1,000,000 | 3.32 s | 206 MB | 61 MB |
| completype | 2,000,000 | 6.75 s | 220 MB | 111 MB |
| completype | 4,000,000 | 14.22 s | 252 MB | 202 MB |
| tantivy | 1,000,000 | 5.72 s | 179 MB | 49 MB |
| tantivy | 2,000,000 | 10.65 s | 285 MB | 93 MB |
| tantivy | 4,000,000 | 17.08 s | 341 MB | 204 MB |
| Typesense | 1,000,000 | 25.26 s | 449 MB | 190 MB |
| Typesense | 2,000,000 | 51.18 s | 570 MB | 487 MB |
| Typesense | 4,000,000 | 108.09 s | 765 MB | 928 MB |
| Meilisearch | 1,000,000 | 7.82 s | 1986 MB | 739 MB |
| Meilisearch | 2,000,000 | 13.40 s | 2180 MB | 1176 MB |
| Meilisearch | 4,000,000 | 26.41 s | 2776 MB | 2468 MB |
<!-- end wiki-scale -->

### Where the bytes go

completype's 337 MB index, by section:

| Section | Size | Purpose | tantivy |
|---|---|---|---|
| Title texts | 101 MB | the original titles, FSST-compressed, also read back as title keys | its document store, compressed in blocks |
| Spelling variants | 99 MB | delete variants of 1.6M groups of words sharing their first 7 chars, Elias-Fano coded | none |
| Words | 80 MB | 2.2M word texts with sampled keys, postings in blocks of 128 gaps, frequencies | its term dictionary and postings |
| Columns | 32 MB | ids in linear-fit blocks, popularity as 16-bit codes, text lengths | a bit-packed score column |
| Title order | 24 MB | documents sorted by lowercased title, with every 64th key sampled | none |

### Latency

<!-- chart:wiki-latency -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/wiki-latency-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/wiki-latency-narrow-light.svg" width="400" height="702"><img src="../assets/charts/wiki-latency-light.svg" alt="Range plots, one per query set on Wikipedia: p50 and p99 latency in milliseconds, on a logarithmic axis, for completype, tantivy, Typesense, Meilisearch." width="760" height="682" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/wiki-latency-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/wiki-latency-narrow-dark.svg" width="400" height="702"><img src="../assets/charts/wiki-latency-dark.svg" alt="Range plots, one per query set on Wikipedia: p50 and p99 latency in milliseconds, on a logarithmic axis, for completype, tantivy, Typesense, Meilisearch." width="760" height="682" loading="lazy"></picture></a>
</figure>

<!-- /chart:wiki-latency -->

??? note "Data"

    <!-- begin wiki-latency -->
    | Set | Engine | p50 | p90 | p99 | Engine-reported p50 | Engine-reported p99 |
    |---|---|---|---|---|---|---|
    | Prefixes as typed (10,100) | completype | **0.29** | **1.96** | **5.65** | - | - |
    |  | completype, 9 segments, not compacted | 0.80 | 5.63 | 16.77 | - | - |
    |  | tantivy | 4.36 | 36.85 | 98.37 | - | - |
    |  | Typesense | 3.62 | 40.92 | 757.19 | 2 | 756 |
    |  | Meilisearch | 4.37 | 8.13 | 16.06 | 3 | 15 |
    | One-edit typos (1,000) | completype | **1.01** | **4.89** | 8.11 | - | - |
    |  | completype, 9 segments, not compacted | 3.27 | 15.92 | 25.82 | - | - |
    |  | tantivy | 4.57 | 16.90 | 30.69 | - | - |
    |  | Typesense | 2.06 | 8.42 | 103.50 | 1 | 102 |
    |  | Meilisearch | 3.77 | 5.64 | **7.97** | 3 | 7 |
    | Two-edit typos (1,000) | completype | **0.87** | 6.11 | 9.97 | - | - |
    |  | completype, 9 segments, not compacted | 2.88 | 20.65 | 32.59 | - | - |
    |  | tantivy | 12.21 | 18.26 | 29.16 | - | - |
    |  | Typesense | 3.92 | 10.28 | 36.47 | 3 | 35 |
    |  | Meilisearch | 3.86 | **5.62** | **8.33** | 3 | 7 |
    | Multi-word (2,000) | completype | **0.63** | **1.70** | **3.31** | - | - |
    |  | completype, 9 segments, not compacted | 1.96 | 4.87 | 7.93 | - | - |
    |  | tantivy | 4.36 | 18.04 | 60.01 | - | - |
    |  | Typesense | 1.98 | 11.03 | 90.55 | 1 | 89 |
    |  | Meilisearch | 4.91 | 7.46 | 13.97 | 4 | 13 |
    <!-- end wiki-latency -->

### Throughput

<!-- chart:wiki-throughput -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/wiki-throughput-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/wiki-throughput-narrow-light.svg" width="400" height="222"><img src="../assets/charts/wiki-throughput-light.svg" alt="Bar chart for Wikipedia: queries per second with 8 clients on the prefix set; higher is better." width="760" height="202" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/wiki-throughput-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/wiki-throughput-narrow-dark.svg" width="400" height="222"><img src="../assets/charts/wiki-throughput-dark.svg" alt="Bar chart for Wikipedia: queries per second with 8 clients on the prefix set; higher is better." width="760" height="202" loading="lazy"></picture></a>
</figure>

<!-- /chart:wiki-throughput -->

??? note "Data"

    <!-- begin wiki-throughput -->
    | Engine | Queries per second |
    |---|---|
    | completype | **9,536** |
    | completype, 9 segments, not compacted | 2,930 |
    | tantivy | 323 |
    | Typesense | 192 |
    | Meilisearch | 1,082 |
    <!-- end wiki-throughput -->

### Quality

#### Popular targets

<!-- chart:wiki-quality-popular -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/wiki-quality-popular-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/wiki-quality-popular-narrow-light.svg" width="400" height="378"><img src="../assets/charts/wiki-quality-popular-light.svg" alt="Bar charts for Wikipedia, popular targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="202" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/wiki-quality-popular-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/wiki-quality-popular-narrow-dark.svg" width="400" height="378"><img src="../assets/charts/wiki-quality-popular-dark.svg" alt="Bar charts for Wikipedia, popular targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="202" loading="lazy"></picture></a>
</figure>

<!-- /chart:wiki-quality-popular -->

??? note "Data"

    <!-- begin wiki-quality-popular -->
    | Engine | MRR | S@1, 3 chars | S@1, 5 chars | S@5, 5 chars | S@1, 8 chars | Keystrokes to top 5 | MRR, typo | S@1, 5 chars, typo | S@1, 8 chars, typo | Reached top 1, typo |
    |---|---|---|---|---|---|---|---|---|---|---|
    | completype | **0.595** | 0.046 | **0.259** | **0.463** | **0.597** | **6.3** | **0.527** | **0.167** | **0.448** | **0.965** |
    | tantivy | 0.567 | **0.058** | 0.232 | 0.401 | 0.532 | 7.0 | 0.463 | 0.139 | 0.370 | 0.875 |
    | Typesense | 0.477 | 0.002 | 0.088 | 0.277 | 0.414 | 7.9 | 0.364 | 0.046 | 0.255 | 0.860 |
    | Meilisearch | 0.541 | 0.002 | 0.140 | 0.403 | 0.511 | 6.8 | 0.479 | 0.108 | 0.400 | 0.896 |
    <!-- end wiki-quality-popular -->

#### Uniform targets

<!-- chart:wiki-quality-uniform -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/wiki-quality-uniform-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/wiki-quality-uniform-narrow-light.svg" width="400" height="378"><img src="../assets/charts/wiki-quality-uniform-light.svg" alt="Bar charts for Wikipedia, uniform targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="202" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/wiki-quality-uniform-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/wiki-quality-uniform-narrow-dark.svg" width="400" height="378"><img src="../assets/charts/wiki-quality-uniform-dark.svg" alt="Bar charts for Wikipedia, uniform targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="202" loading="lazy"></picture></a>
</figure>

<!-- /chart:wiki-quality-uniform -->

??? note "Data"

    <!-- begin wiki-quality-uniform -->
    | Engine | MRR | S@1, 3 chars | S@1, 5 chars | S@5, 5 chars | S@1, 8 chars | Keystrokes to top 5 | MRR, typo | S@1, 5 chars, typo | S@1, 8 chars, typo | Reached top 1, typo |
    |---|---|---|---|---|---|---|---|---|---|---|
    | completype | **0.488** | **0.003** | **0.097** | **0.171** | **0.292** | **9.4** | **0.436** | **0.044** | 0.170 | **0.935** |
    | tantivy | 0.444 | 0.000 | 0.050 | 0.117 | 0.246 | 10.1 | 0.385 | 0.025 | 0.133 | 0.847 |
    | Typesense | 0.440 | 0.000 | 0.044 | 0.107 | 0.239 | 10.4 | 0.336 | 0.018 | 0.110 | 0.862 |
    | Meilisearch | 0.480 | **0.003** | 0.077 | 0.164 | 0.278 | 9.5 | 0.430 | 0.033 | **0.182** | 0.895 |
    <!-- end wiki-quality-uniform -->

All metrics are in
[`bench/results/wiki/results.md`](https://github.com/sayef/completype/blob/main/bench/results/wiki/results.md).

## MusicBrainz

Every recording in the MusicBrainz database of 2026-09-30, titled "name – artist credit", with its MBID as
its id, so every engine stores and returns a UUID string. Its popularity is the listens it received among
ListenBrainz users' all-time top recordings (the statistics dump of 2026-09-15); 4.9 million recordings have
some.

!!! note "Dataset licence"
    MusicBrainz core data and the ListenBrainz statistics are CC0. The harness downloads both at run time.

### Indexing, size and memory

<!-- chart:music-index -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/music-index-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/music-index-narrow-light.svg" width="400" height="448"><img src="../assets/charts/music-index-light.svg" alt="Small multiples for MusicBrainz, each with its own axis: index time, index size and peak memory while indexing for completype, tantivy, Meilisearch; lower is better." width="760" height="314" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/music-index-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/music-index-narrow-dark.svg" width="400" height="448"><img src="../assets/charts/music-index-dark.svg" alt="Small multiples for MusicBrainz, each with its own axis: index time, index size and peak memory while indexing for completype, tantivy, Meilisearch; lower is better." width="760" height="314" loading="lazy"></picture></a>
</figure>

<!-- /chart:music-index -->

??? note "Data"

    <!-- begin music-index -->
    | Engine | Index time | Peak memory while indexing | On disk | Memory after open or index | Memory after queries | Open or restart to first hit |
    |---|---|---|---|---|---|---|
    | completype | 317.41 s | 547 MB | **3139 MB** | 68 MB | 98 MB | **85 ms** |
    | tantivy | **306.16 s** | **333 MB** | 5938 MB | **3 MB** | **13 MB** | 138 ms |
    | Meilisearch | 1244.32 s | 8207 MB | 39528 MB | 2427 MB | 2434 MB | 236 ms |

    completype's index time covers writing 113 segments (196.73 s) and compacting them into one. With 8 build threads, it takes 299.71 s.
    <!-- end music-index -->

Typesense did not finish this corpus: after indexing for over three hours it did not answer again, twice.

### Growing the corpus

<!-- begin music-scale -->
| Engine | Documents | Index time | Peak memory while indexing | On disk |
|---|---|---|---|---|
| completype | 4,000,000 | 30.59 s | 216 MB | 368 MB |
| completype | 16,000,000 | 129.60 s | 287 MB | 1311 MB |
| tantivy | 4,000,000 | 32.04 s | 332 MB | 692 MB |
| tantivy | 16,000,000 | 150.33 s | 440 MB | 2421 MB |
| Meilisearch | 4,000,000 | 65.12 s | 3798 MB | 5627 MB |
| Meilisearch | 16,000,000 | 272.55 s | 5467 MB | 16924 MB |
<!-- end music-scale -->

### Where the bytes go

completype's 3.1 GB index, by section:

| Section | Size | Purpose |
|---|---|---|
| Title texts | 1,133 MB | the "name – artist" texts, FSST-compressed |
| Keys | 646 MB | the MBIDs, 16 bytes each |
| Words | 533 MB | word texts with sampled keys, postings, frequencies |
| Columns | 366 MB | ids (hashes of the keys), popularity, text lengths |
| Spelling variants | 287 MB | delete variants of groups of words sharing their first 7 chars |
| Title order | 165 MB | documents sorted by lowercased title, with the most popular under each block |

### Latency

<!-- chart:music-latency -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/music-latency-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/music-latency-narrow-light.svg" width="400" height="606"><img src="../assets/charts/music-latency-light.svg" alt="Range plots, one per query set on MusicBrainz: p50 and p99 latency in milliseconds, on a logarithmic axis, for completype, tantivy, Meilisearch." width="760" height="586" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/music-latency-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/music-latency-narrow-dark.svg" width="400" height="606"><img src="../assets/charts/music-latency-dark.svg" alt="Range plots, one per query set on MusicBrainz: p50 and p99 latency in milliseconds, on a logarithmic axis, for completype, tantivy, Meilisearch." width="760" height="586" loading="lazy"></picture></a>
</figure>

<!-- /chart:music-latency -->

??? note "Data"

    <!-- begin music-latency -->
    | Set | Engine | p50 | p90 | p99 | Engine-reported p50 | Engine-reported p99 |
    |---|---|---|---|---|---|---|
    | Prefixes as typed (17,924) | completype | **2.07** | **10.44** | **43.61** | - | - |
    |  | tantivy | 54.71 | 211.69 | 429.21 | - | - |
    |  | Meilisearch | 21.65 | 44.05 | 108.88 | 20 | 107 |
    | One-edit typos (1,000) | completype | **2.94** | **12.56** | **48.16** | - | - |
    |  | tantivy | 38.05 | 112.42 | 185.52 | - | - |
    |  | Meilisearch | 16.28 | 32.48 | 55.79 | 15 | 54 |
    | Two-edit typos (1,000) | completype | **2.99** | **12.33** | **27.47** | - | - |
    |  | tantivy | 90.55 | 120.86 | 183.23 | - | - |
    |  | Meilisearch | 16.20 | 28.67 | 53.04 | 15 | 52 |
    | Multi-word (2,000) | completype | **1.55** | **7.21** | **48.74** | - | - |
    |  | tantivy | 9.08 | 100.40 | 182.09 | - | - |
    |  | Meilisearch | 18.85 | 36.50 | 65.52 | 17 | 64 |
    <!-- end music-latency -->

### Throughput

<!-- chart:music-throughput -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/music-throughput-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/music-throughput-narrow-light.svg" width="400" height="180"><img src="../assets/charts/music-throughput-light.svg" alt="Bar chart for MusicBrainz: queries per second with 8 clients on the prefix set; higher is better." width="760" height="180" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/music-throughput-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/music-throughput-narrow-dark.svg" width="400" height="180"><img src="../assets/charts/music-throughput-dark.svg" alt="Bar chart for MusicBrainz: queries per second with 8 clients on the prefix set; higher is better." width="760" height="180" loading="lazy"></picture></a>
</figure>

<!-- /chart:music-throughput -->

??? note "Data"

    <!-- begin music-throughput -->
    | Engine | Queries per second |
    |---|---|
    | completype | **1,355** |
    | tantivy | 97 |
    | Meilisearch | 180 |
    <!-- end music-throughput -->

### Quality

#### Popular targets

<!-- chart:music-quality-popular -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/music-quality-popular-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/music-quality-popular-narrow-light.svg" width="400" height="314"><img src="../assets/charts/music-quality-popular-light.svg" alt="Bar charts for MusicBrainz, popular targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="180" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/music-quality-popular-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/music-quality-popular-narrow-dark.svg" width="400" height="314"><img src="../assets/charts/music-quality-popular-dark.svg" alt="Bar charts for MusicBrainz, popular targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="180" loading="lazy"></picture></a>
</figure>

<!-- /chart:music-quality-popular -->

??? note "Data"

    <!-- begin music-quality-popular -->
    | Engine | MRR | S@1, 3 chars | S@1, 5 chars | S@5, 5 chars | S@1, 8 chars | Keystrokes to top 5 | MRR, typo | S@1, 5 chars, typo | S@1, 8 chars, typo | Reached top 1, typo |
    |---|---|---|---|---|---|---|---|---|---|---|
    | completype | **0.762** | **0.152** | **0.314** | **0.498** | **0.546** | **6.2** | **0.713** | **0.197** | **0.415** | **0.998** |
    | tantivy | 0.712 | 0.130 | 0.242 | 0.418 | 0.426 | 7.3 | 0.626 | 0.137 | 0.288 | 0.956 |
    | Meilisearch | 0.701 | 0.060 | 0.204 | 0.368 | 0.438 | 7.2 | 0.656 | 0.137 | 0.341 | 0.960 |
    <!-- end music-quality-popular -->

#### Uniform targets

<!-- chart:music-quality-uniform -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/music-quality-uniform-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/music-quality-uniform-narrow-light.svg" width="400" height="314"><img src="../assets/charts/music-quality-uniform-light.svg" alt="Bar charts for MusicBrainz, uniform targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="180" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/music-quality-uniform-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/music-quality-uniform-narrow-dark.svg" width="400" height="314"><img src="../assets/charts/music-quality-uniform-dark.svg" alt="Bar charts for MusicBrainz, uniform targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="180" loading="lazy"></picture></a>
</figure>

<!-- /chart:music-quality-uniform -->

??? note "Data"

    <!-- begin music-quality-uniform -->
    | Engine | MRR | S@1, 3 chars | S@1, 5 chars | S@5, 5 chars | S@1, 8 chars | Keystrokes to top 5 | MRR, typo | S@1, 5 chars, typo | S@1, 8 chars, typo | Reached top 1, typo |
    |---|---|---|---|---|---|---|---|---|---|---|
    | completype | **0.513** | 0.007 | **0.043** | 0.077 | 0.133 | **12.7** | **0.475** | **0.018** | 0.080 | **0.757** |
    | tantivy | 0.457 | 0.007 | 0.030 | 0.053 | 0.090 | 14.7 | 0.400 | 0.004 | 0.047 | 0.681 |
    | Meilisearch | 0.507 | **0.010** | 0.040 | **0.100** | **0.147** | 13.0 | 0.462 | 0.007 | **0.101** | 0.717 |
    <!-- end music-quality-uniform -->

All metrics are in
[`bench/results/music/results.md`](https://github.com/sayef/completype/blob/main/bench/results/music/results.md).

## AmazonQAC

The distinct search terms of [AmazonQAC](https://huggingface.co/datasets/amazon/AmazonQAC), 395 million
query autocompletion sessions on Amazon in September 2023, each term with its number of searches as its
popularity. Its test set holds 20,000 prefixes users typed in October 2023, each with the term they then
searched: real typing, with its typos, and not synthetic samples.

!!! note "Dataset licence"
    AmazonQAC is published under CDLA-Permissive-2.0. The harness reads it at run time.

### Indexing, size and memory

<!-- chart:qac-index -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/qac-index-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/qac-index-narrow-light.svg" width="400" height="534"><img src="../assets/charts/qac-index-light.svg" alt="Small multiples for AmazonQAC, each with its own axis: index time, index size and peak memory while indexing for completype, tantivy, Typesense, Meilisearch; lower is better." width="760" height="358" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/qac-index-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/qac-index-narrow-dark.svg" width="400" height="534"><img src="../assets/charts/qac-index-dark.svg" alt="Small multiples for AmazonQAC, each with its own axis: index time, index size and peak memory while indexing for completype, tantivy, Typesense, Meilisearch; lower is better." width="760" height="358" loading="lazy"></picture></a>
</figure>

<!-- /chart:qac-index -->

??? note "Data"

    <!-- begin qac-index -->
    | Engine | Index time | Peak memory while indexing | On disk | Memory after open or index | Memory after queries | Open or restart to first hit |
    |---|---|---|---|---|---|---|
    | completype | **80.68 s** | **315 MB** | **1117 MB** | 50 MB | **121 MB** | **34 ms** |
    | tantivy | 163.86 s | 499 MB | 1319 MB | **13 MB** | 125 MB | 264 ms |
    | Typesense | 1187.29 s | 3127 MB | 4750 MB | 3090 MB | 3547 MB | 431.66 s |
    | Meilisearch | 231.03 s | 6899 MB | 20298 MB | 2412 MB | 2372 MB | 242 ms |

    completype's index time covers writing 48 segments (49.62 s) and compacting them into one. With 8 build threads, it takes 64.62 s. With UUID strings as ids instead of integers, its index is 1998 MB and takes 229.38 s to build.
    <!-- end qac-index -->

### Prefixes users typed

Each test prefix is searched once, and the term the user then searched is looked for in the top 10, as in
the AmazonQAC paper: S@k is the share of prefixes with that term in the top k, MRR@10 its mean reciprocal
rank. 26% of the searched terms never occur in training, so no engine can reach more than 0.740.

<!-- chart:qac-labelled -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/qac-labelled-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/qac-labelled-narrow-light.svg" width="400" height="378"><img src="../assets/charts/qac-labelled-light.svg" alt="Bar charts for AmazonQAC: the share of real typed prefixes whose searched term came first and in the top 10; higher is better." width="760" height="202" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/qac-labelled-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/qac-labelled-narrow-dark.svg" width="400" height="378"><img src="../assets/charts/qac-labelled-dark.svg" alt="Bar charts for AmazonQAC: the share of real typed prefixes whose searched term came first and in the top 10; higher is better." width="760" height="202" loading="lazy"></picture></a>
</figure>

<!-- /chart:qac-labelled -->

??? note "Data"

    <!-- begin qac-labelled -->
    | Engine | S@1 | S@10 | MRR@10 |
    |---|---|---|---|
    | completype | **0.132** | **0.285** | **0.180** |
    | tantivy | 0.104 | 0.238 | 0.144 |
    | Typesense | 0.066 | 0.173 | 0.099 |
    | Meilisearch | 0.099 | 0.252 | 0.147 |
    <!-- end qac-labelled -->

### Latency

<!-- chart:qac-latency -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/qac-latency-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/qac-latency-narrow-light.svg" width="400" height="702"><img src="../assets/charts/qac-latency-light.svg" alt="Range plots, one per query set on AmazonQAC: p50 and p99 latency in milliseconds, on a logarithmic axis, for completype, tantivy, Typesense, Meilisearch." width="760" height="682" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/qac-latency-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/qac-latency-narrow-dark.svg" width="400" height="702"><img src="../assets/charts/qac-latency-dark.svg" alt="Range plots, one per query set on AmazonQAC: p50 and p99 latency in milliseconds, on a logarithmic axis, for completype, tantivy, Typesense, Meilisearch." width="760" height="682" loading="lazy"></picture></a>
</figure>

<!-- /chart:qac-latency -->

??? note "Data"

    <!-- begin qac-latency -->
    | Set | Engine | p50 | p90 | p99 | Engine-reported p50 | Engine-reported p99 |
    |---|---|---|---|---|---|---|
    | Prefixes as typed (11,301) | completype | **0.82** | **6.96** | **23.06** | - | - |
    |  | tantivy | 6.23 | 50.67 | 207.55 | - | - |
    |  | Typesense | 11.70 | 122.78 | 596.28 | 10 | 594 |
    |  | Meilisearch | 13.95 | 28.14 | 48.13 | 13 | 47 |
    | One-edit typos (1,000) | completype | **2.90** | **10.85** | 34.24 | - | - |
    |  | tantivy | 5.56 | 11.81 | **25.20** | - | - |
    |  | Typesense | 4.38 | 27.77 | 169.10 | 3 | 168 |
    |  | Meilisearch | 12.80 | 24.96 | 40.38 | 11 | 39 |
    | Two-edit typos (1,000) | completype | **1.61** | **7.24** | **25.53** | - | - |
    |  | tantivy | 6.44 | 11.57 | 29.37 | - | - |
    |  | Typesense | 6.39 | 24.75 | 107.82 | 5 | 106 |
    |  | Meilisearch | 13.08 | 25.36 | 35.15 | 12 | 34 |
    | Multi-word (2,000) | completype | **2.29** | **8.34** | 34.09 | - | - |
    |  | tantivy | 4.01 | 11.57 | **26.17** | - | - |
    |  | Typesense | 5.57 | 25.00 | 109.16 | 4 | 108 |
    |  | Meilisearch | 18.21 | 32.60 | 52.19 | 17 | 51 |
    <!-- end qac-latency -->

### Throughput

<!-- chart:qac-throughput -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/qac-throughput-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/qac-throughput-narrow-light.svg" width="400" height="222"><img src="../assets/charts/qac-throughput-light.svg" alt="Bar chart for AmazonQAC: queries per second with 8 clients on the prefix set; higher is better." width="760" height="202" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/qac-throughput-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/qac-throughput-narrow-dark.svg" width="400" height="222"><img src="../assets/charts/qac-throughput-dark.svg" alt="Bar chart for AmazonQAC: queries per second with 8 clients on the prefix set; higher is better." width="760" height="202" loading="lazy"></picture></a>
</figure>

<!-- /chart:qac-throughput -->

??? note "Data"

    <!-- begin qac-throughput -->
    | Engine | Queries per second |
    |---|---|
    | completype | **2,623** |
    | tantivy | 262 |
    | Typesense | 159 |
    | Meilisearch | 237 |
    <!-- end qac-throughput -->

### Typing the terms

#### Popular targets

<!-- chart:qac-quality-popular -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/qac-quality-popular-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/qac-quality-popular-narrow-light.svg" width="400" height="378"><img src="../assets/charts/qac-quality-popular-light.svg" alt="Bar charts for AmazonQAC, popular targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="202" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/qac-quality-popular-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/qac-quality-popular-narrow-dark.svg" width="400" height="378"><img src="../assets/charts/qac-quality-popular-dark.svg" alt="Bar charts for AmazonQAC, popular targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="202" loading="lazy"></picture></a>
</figure>

<!-- /chart:qac-quality-popular -->

??? note "Data"

    <!-- begin qac-quality-popular -->
    | Engine | MRR | S@1, 3 chars | S@1, 5 chars | S@5, 5 chars | S@1, 8 chars | Keystrokes to top 5 | MRR, typo | S@1, 5 chars, typo | S@1, 8 chars, typo | Reached top 1, typo |
    |---|---|---|---|---|---|---|---|---|---|---|
    | completype | **0.468** | 0.034 | 0.096 | **0.272** | **0.275** | **9.0** | **0.408** | **0.064** | **0.188** | **0.914** |
    | tantivy | 0.403 | **0.042** | **0.102** | 0.220 | 0.209 | 10.1 | 0.322 | 0.042 | 0.140 | 0.616 |
    | Typesense | 0.297 | 0.004 | 0.035 | 0.150 | 0.097 | 11.0 | 0.205 | 0.017 | 0.055 | 0.759 |
    | Meilisearch | 0.400 | 0.004 | 0.041 | 0.209 | 0.180 | 9.5 | 0.357 | 0.028 | 0.125 | 0.789 |
    <!-- end qac-quality-popular -->

#### Uniform targets

<!-- chart:qac-quality-uniform -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/qac-quality-uniform-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/qac-quality-uniform-narrow-light.svg" width="400" height="378"><img src="../assets/charts/qac-quality-uniform-light.svg" alt="Bar charts for AmazonQAC, uniform targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="202" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/qac-quality-uniform-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/qac-quality-uniform-narrow-dark.svg" width="400" height="378"><img src="../assets/charts/qac-quality-uniform-dark.svg" alt="Bar charts for AmazonQAC, uniform targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="202" loading="lazy"></picture></a>
</figure>

<!-- /chart:qac-quality-uniform -->

??? note "Data"

    <!-- begin qac-quality-uniform -->
    | Engine | MRR | S@1, 3 chars | S@1, 5 chars | S@5, 5 chars | S@1, 8 chars | Keystrokes to top 5 | MRR, typo | S@1, 5 chars, typo | S@1, 8 chars, typo | Reached top 1, typo |
    |---|---|---|---|---|---|---|---|---|---|---|
    | completype | **0.376** | **0.000** | **0.013** | 0.043 | 0.074 | **13.1** | 0.332 | **0.007** | 0.038 | **0.914** |
    | tantivy | 0.275 | **0.000** | 0.007 | 0.040 | 0.037 | 14.7 | 0.234 | 0.000 | 0.031 | 0.555 |
    | Typesense | 0.299 | **0.000** | 0.010 | 0.040 | 0.051 | 14.7 | 0.221 | 0.003 | 0.028 | 0.784 |
    | Meilisearch | 0.375 | **0.000** | **0.013** | **0.053** | **0.078** | **13.1** | **0.343** | **0.007** | **0.052** | 0.863 |
    <!-- end qac-quality-uniform -->

All metrics are in
[`bench/results/qac/results.md`](https://github.com/sayef/completype/blob/main/bench/results/qac/results.md).

## Open Library

Every work in the Open Library dump of 2026-09-30 that has a title, titled "title – first author" where an
author is known, with the number in its key as its id. Its popularity is the number of reading-log entries
and ratings it has (the reading-log and ratings dumps of the same date); 3.3 million of the 41.7 million
works have some.

!!! note "Dataset licence"
    The Open Library dumps are CC0. The harness downloads them at run time, checked against archive.org's
    SHA-1 sums.

### Indexing, size and memory

<!-- chart:books-index -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/books-index-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/books-index-narrow-light.svg" width="400" height="382"><img src="../assets/charts/books-index-light.svg" alt="Small multiples for Open Library, each with its own axis: index time, index size and peak memory while indexing for completype, tantivy; lower is better." width="760" height="270" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/books-index-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/books-index-narrow-dark.svg" width="400" height="382"><img src="../assets/charts/books-index-dark.svg" alt="Small multiples for Open Library, each with its own axis: index time, index size and peak memory while indexing for completype, tantivy; lower is better." width="760" height="270" loading="lazy"></picture></a>
</figure>

<!-- /chart:books-index -->

??? note "Data"

    <!-- begin books-index -->
    | Engine | Index time | Peak memory while indexing | On disk | Memory after open or index | Memory after queries | Open or restart to first hit |
    |---|---|---|---|---|---|---|
    | completype | 349.71 s | **238 MB** | **3235 MB** | 48 MB | 72 MB | **122 ms** |
    | completype, 93 segments, not compacted | **168.82 s** | 315 MB | 5705 MB | 78 MB | 110 MB | 3.28 s |
    | tantivy | 198.22 s | 329 MB | 4033 MB | **5 MB** | **20 MB** | 241 ms |

    completype's index time covers writing 93 segments (177.85 s) and compacting them into one. With 8 build threads, it takes 275.56 s. With UUID strings as ids instead of integers, its index is 4102 MB and takes 531.56 s to build.
    <!-- end books-index -->

Typesense and Meilisearch have no row: Meilisearch passed the 10 GB memory limit while indexing, and
Typesense indexed in about an hour but a search answered with an error after 10 hours of queries, before the
harness counted such answers. The real misspellings are measured for completype and tantivy only.

### Growing the corpus

<!-- begin books-scale -->
| Engine | Documents | Index time | Peak memory while indexing | On disk |
|---|---|---|---|---|
| completype | 4,000,000 | 30.19 s | 316 MB | 400 MB |
| completype | 16,000,000 | 136.46 s | 377 MB | 1363 MB |
| tantivy | 4,000,000 | 20.76 s | 338 MB | 396 MB |
| tantivy | 16,000,000 | 92.23 s | 336 MB | 1512 MB |
<!-- end books-scale -->

### Latency

<!-- chart:books-latency -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/books-latency-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/books-latency-narrow-light.svg" width="400" height="490"><img src="../assets/charts/books-latency-light.svg" alt="Range plots, one per query set on Open Library: p50 and p99 latency in milliseconds, on a logarithmic axis, for completype, tantivy." width="760" height="490" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/books-latency-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/books-latency-narrow-dark.svg" width="400" height="490"><img src="../assets/charts/books-latency-dark.svg" alt="Range plots, one per query set on Open Library: p50 and p99 latency in milliseconds, on a logarithmic axis, for completype, tantivy." width="760" height="490" loading="lazy"></picture></a>
</figure>

<!-- /chart:books-latency -->

??? note "Data"

    <!-- begin books-latency -->
    | Set | Engine | p50 | p90 | p99 | Engine-reported p50 | Engine-reported p99 |
    |---|---|---|---|---|---|---|
    | Prefixes as typed (27,869) | completype | **3.96** | **14.87** | **43.57** | - | - |
    |  | completype, 93 segments, not compacted | 51.98 | 159.53 | 351.32 | - | - |
    |  | tantivy | 143.02 | 508.52 | 1084.49 | - | - |
    | One-edit typos (1,000) | completype | **5.33** | **16.57** | **54.65** | - | - |
    |  | completype, 93 segments, not compacted | 49.86 | 182.19 | 313.15 | - | - |
    |  | tantivy | 67.52 | 167.85 | 529.91 | - | - |
    | Two-edit typos (1,000) | completype | **4.47** | **19.02** | **41.91** | - | - |
    |  | completype, 93 segments, not compacted | 48.82 | 223.47 | 419.05 | - | - |
    |  | tantivy | 117.46 | 211.97 | 426.55 | - | - |
    | Multi-word (2,000) | completype | **2.35** | **8.07** | **52.84** | - | - |
    |  | completype, 93 segments, not compacted | 22.12 | 61.11 | 103.48 | - | - |
    |  | tantivy | 24.64 | 169.17 | 435.56 | - | - |
    <!-- end books-latency -->

### Throughput

<!-- chart:books-throughput -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/books-throughput-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/books-throughput-narrow-light.svg" width="400" height="158"><img src="../assets/charts/books-throughput-light.svg" alt="Bar chart for Open Library: queries per second with 8 clients on the prefix set; higher is better." width="760" height="158" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/books-throughput-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/books-throughput-narrow-dark.svg" width="400" height="158"><img src="../assets/charts/books-throughput-dark.svg" alt="Bar chart for Open Library: queries per second with 8 clients on the prefix set; higher is better." width="760" height="158" loading="lazy"></picture></a>
</figure>

<!-- /chart:books-throughput -->

??? note "Data"

    <!-- begin books-throughput -->
    | Engine | Queries per second |
    |---|---|
    | completype | **914** |
    | completype, 93 segments, not compacted | 114 |
    | tantivy | 50 |
    <!-- end books-throughput -->

### Quality

#### Popular targets

<!-- chart:books-quality-popular -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/books-quality-popular-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/books-quality-popular-narrow-light.svg" width="400" height="270"><img src="../assets/charts/books-quality-popular-light.svg" alt="Bar charts for Open Library, popular targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="158" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/books-quality-popular-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/books-quality-popular-narrow-dark.svg" width="400" height="270"><img src="../assets/charts/books-quality-popular-dark.svg" alt="Bar charts for Open Library, popular targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="158" loading="lazy"></picture></a>
</figure>

<!-- /chart:books-quality-popular -->

??? note "Data"

    <!-- begin books-quality-popular -->
    | Engine | MRR | S@1, 3 chars | S@1, 5 chars | S@5, 5 chars | S@1, 8 chars | Keystrokes to top 5 | MRR, typo | S@1, 5 chars, typo | S@1, 8 chars, typo | Reached top 1, typo |
    |---|---|---|---|---|---|---|---|---|---|---|
    | completype | **0.759** | **0.080** | **0.196** | **0.322** | **0.422** | **8.3** | **0.736** | **0.138** | **0.364** | **0.964** |
    | tantivy | 0.704 | 0.044 | 0.132 | 0.216 | 0.298 | 10.2 | 0.642 | 0.099 | 0.231 | 0.901 |
    <!-- end books-quality-popular -->

#### Uniform targets

<!-- chart:books-quality-uniform -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/books-quality-uniform-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/books-quality-uniform-narrow-light.svg" width="400" height="270"><img src="../assets/charts/books-quality-uniform-light.svg" alt="Bar charts for Open Library, uniform targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="158" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/books-quality-uniform-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/books-quality-uniform-narrow-dark.svg" width="400" height="270"><img src="../assets/charts/books-quality-uniform-dark.svg" alt="Bar charts for Open Library, uniform targets: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="158" loading="lazy"></picture></a>
</figure>

<!-- /chart:books-quality-uniform -->

??? note "Data"

    <!-- begin books-quality-uniform -->
    | Engine | MRR | S@1, 3 chars | S@1, 5 chars | S@5, 5 chars | S@1, 8 chars | Keystrokes to top 5 | MRR, typo | S@1, 5 chars, typo | S@1, 8 chars, typo | Reached top 1, typo |
    |---|---|---|---|---|---|---|---|---|---|---|
    | completype | **0.662** | 0.007 | **0.033** | **0.063** | **0.143** | **13.5** | **0.637** | **0.010** | **0.076** | **0.913** |
    | tantivy | 0.606 | **0.010** | 0.010 | 0.023 | 0.053 | 16.2 | 0.536 | 0.000 | 0.021 | 0.851 |
    <!-- end books-quality-uniform -->

#### Misspelled targets

<!-- chart:books-quality-misspelled -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/books-quality-misspelled-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/books-quality-misspelled-narrow-light.svg" width="400" height="270"><img src="../assets/charts/books-quality-misspelled-light.svg" alt="Bar charts for Open Library, real misspellings: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="158" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/books-quality-misspelled-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/books-quality-misspelled-narrow-dark.svg" width="400" height="270"><img src="../assets/charts/books-quality-misspelled-dark.svg" alt="Bar charts for Open Library, real misspellings: mean reciprocal rank of the wanted title over its prefixes, typed cleanly and with a typo; higher is better." width="760" height="158" loading="lazy"></picture></a>
</figure>

<!-- /chart:books-quality-misspelled -->

??? note "Data"

    <!-- begin books-quality-misspelled -->
    | Engine | MRR | S@1, 3 chars | S@1, 5 chars | S@5, 5 chars | S@1, 8 chars | Keystrokes to top 5 | MRR, typo | S@1, 5 chars, typo | S@1, 8 chars, typo | Reached top 1, typo |
    |---|---|---|---|---|---|---|---|---|---|---|
    | completype | **0.654** | **0.012** | **0.042** | **0.084** | **0.108** | **15.8** | **0.622** | **0.040** | **0.086** | **0.908** |
    | tantivy | 0.594 | 0.008 | 0.022 | 0.050 | 0.068 | 19.4 | 0.480 | 0.020 | 0.042 | 0.780 |
    <!-- end books-quality-misspelled -->

All metrics are in
[`bench/results/books/results.md`](https://github.com/sayef/completype/blob/main/bench/results/books/results.md).

## A synthetic corpus

A synthetic corpus of 200,000 documents (1 to 4 words from a 30,000-word vocabulary, Zipf-distributed), on
one core of an Apple M1 Pro. Reproduce with
`cargo run --release -p completype --example bench -- 200000 --vectors`.

| Step | Result |
|---|---|
| Build a segment | 188 ms, 5.6 MB |
| Open a segment (memory-mapped) | 0.2 ms |
| Build a delta segment of 1,000 upserts | 3.7 ms |

| Query, limit 10 | p50 | p99 |
|---|---|---|
| Every prefix of 2,000 titles, as typed (33,744 queries) | 0.08 ms | 2.6 ms |
| The same, with the short-query cache (default) | 0.05 ms | 0.51 ms |
| The same, over a base plus a delta segment | 0.12 ms | 3.4 ms |
| One-edit typos | 0.21 ms | 1.1 ms |
| Vector search, 256-d, 4-bit | 1.1 ms | 1.2 ms |
| Hybrid search (RRF) | 1.3 ms | 3.7 ms |

The vector rows come from the same run with `--vectors`, whose segment is 32.8 MB.

One- and two-character prefixes, which match large parts of the corpus, dominate the tail. The short-query
cache serves them, and replicas carry its hottest entries across index versions.

## Full-text search

`completype-fts` against tantivy 0.27.0, Lucene 10.6.0, Meilisearch 1.57.0 and Typesense 30.2 on seven BEIR
corpora, on a Linux Xeon Silver 4112, measured on 25 and 26 November 2026. "Reordered" segments are laid out
by recursive graph bisection, which the index does when it merges segments. The harnesses and raw results
are in [`research/completype-fts`](https://github.com/sayef/completype/tree/main/research/completype-fts).

### Query latency in process

Both engines get the same terms and run BM25 disjunctions on one thread, warm, over up to 256 test queries.
Every completype-fts result was checked against exhaustive BM25 scoring. tantivy is merged into one segment,
its fastest layout. p50 / p99 in milliseconds.

<!-- chart:fts-latency -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/fts-latency-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/fts-latency-narrow-light.svg" width="400" height="976"><img src="../assets/charts/fts-latency-light.svg" alt="Range plots, one per BEIR corpus: p50 and p99 latency in milliseconds for the top 10, in process on one thread, for completype-fts with and without reordered segments and for tantivy." width="760" height="976" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/fts-latency-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/fts-latency-narrow-dark.svg" width="400" height="976"><img src="../assets/charts/fts-latency-dark.svg" alt="Range plots, one per BEIR corpus: p50 and p99 latency in milliseconds for the top 10, in process on one thread, for completype-fts with and without reordered segments and for tantivy." width="760" height="976" loading="lazy"></picture></a>
</figure>

<!-- /chart:fts-latency -->

??? note "Data"

    | Dataset | Documents | k | completype-fts | reordered | tantivy |
    |---|---:|---:|---:|---:|---:|
    | SciFact | 5,183 | 10 | 0.061 / 0.191 | **0.053 / 0.187** | 0.163 / 0.768 |
    | | | 100 | 0.109 / 0.264 | **0.098 / 0.248** | 0.329 / 1.254 |
    | NFCorpus | 3,633 | 10 | **0.011** / 0.046 | 0.011 / 0.047 | 0.018 / 0.123 |
    | | | 100 | **0.029** / 0.088 | 0.029 / **0.087** | 0.043 / 0.233 |
    | FiQA | 57,638 | 10 | 0.470 / 1.528 | **0.374 / 1.415** | 1.054 / 5.519 |
    | | | 100 | 0.675 / 1.901 | **0.573 / 1.797** | 1.824 / 8.062 |
    | TREC-COVID | 171,332 | 10 | 1.366 / 4.974 | **0.911 / 3.683** | 2.599 / 14.438 |
    | | | 100 | 1.920 / 6.049 | **1.353 / 4.545** | 4.761 / 24.108 |
    | Quora | 522,931 | 10 | 0.757 / 7.636 | **0.417 / 4.833** | 1.186 / 16.171 |
    | | | 100 | 1.806 / 8.475 | **0.883 / 6.119** | 3.085 / 24.416 |
    | Natural Questions | 2,681,468 | 10 | 4.18 / 30.31 | **3.21 / 21.41** | 5.34 / 31.82 |
    | | | 100 | 7.72 / 37.13 | **6.16 / 29.03** | 10.25 / 49.69 |
    | DBpedia | 4,635,922 | 10 | 2.91 / 26.68 | **1.88 / 13.56** | 2.19 / 32.06 |
    | | | 100 | 4.55 / 35.35 | **2.47 / 19.86** | 3.96 / 51.03 |

Reordered segments lead tantivy at p50, p95 and p99 on every corpus and cutoff; unordered ones everywhere
but the DBpedia median.

### Relevance with and without typos

Every engine received the same text and up to 1,000 test queries per set. nDCG@10; the real-typo column
gives the score on the same queries typed cleanly in brackets. Latency is for clean queries and includes
each adapter's round trip: completype-fts over a pipe, tantivy through its Python binding, Lucene over a
Java pipe, Meilisearch and Typesense over loopback HTTP with default ranking.

<!-- chart:fts-relevance -->

<figure class="cp-chart">
<a class="cp-chart__light" href="../assets/charts/fts-relevance-light.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/fts-relevance-narrow-light.svg" width="400" height="856"><img src="../assets/charts/fts-relevance-light.svg" alt="Dumbbells, one per BEIR corpus: nDCG@10 on clean queries (dot) and on the same queries with synthetic typos (ring), for completype-fts, tantivy, Typesense and Meilisearch." width="760" height="836" loading="lazy"></picture></a>
<a class="cp-chart__dark" href="../assets/charts/fts-relevance-dark.svg" title="Open the chart on its own: hover a mark for its exact value"><picture><source media="(max-width: 40em)" srcset="../assets/charts/fts-relevance-narrow-dark.svg" width="400" height="856"><img src="../assets/charts/fts-relevance-dark.svg" alt="Dumbbells, one per BEIR corpus: nDCG@10 on clean queries (dot) and on the same queries with synthetic typos (ring), for completype-fts, tantivy, Typesense and Meilisearch." width="760" height="836" loading="lazy"></picture></a>
</figure>

<!-- /chart:fts-relevance -->

??? note "Data"

    | Dataset | Engine | Clean | Synthetic typos | Real typos (clean) | p50 / p99 ms | Index MiB |
    |---|---|---:|---:|---:|---:|---:|
    | SciFact | **completype-fts** | **0.665** | **0.666** | **0.677** (0.673) | 0.34 / 3.37 | 1.8 |
    | | tantivy | 0.661 | 0.648 | 0.673 (0.667) | 0.36 / 0.52 | 1.5 |
    | | Lucene | 0.661 | 0.648 | 0.673 (0.667) | 2.39 / 8.78 | 2.5 |
    | | Meilisearch | 0.376 | 0.372 | 0.364 (0.368) | 13.67 / 71.59 | 228.0 |
    | | Typesense | 0.320 | 0.326 | 0.329 (0.317) | 42.06 / 151.02 | 22.3 |
    | NFCorpus | **completype-fts** | **0.316** | **0.307** | **0.276** (0.276) | 0.15 / 0.53 | 1.3 |
    | | tantivy | 0.309 | 0.163 | 0.240 (0.267) | 0.19 / 0.34 | 1.1 |
    | | Lucene | 0.309 | 0.163 | 0.240 (0.267) | 1.09 / 7.44 | 1.9 |
    | | Meilisearch | 0.255 | 0.242 | 0.150 (0.153) | 7.55 / 62.93 | 91.0 |
    | | Typesense | 0.205 | 0.205 | 0.115 (0.122) | 2.21 / 29.63 | 22.0 |
    | FiQA | **completype-fts** | **0.238** | **0.234** | **0.245** (0.245) | 0.77 / 4.50 | 10.3 |
    | | tantivy | 0.237 | 0.202 | 0.232 (0.245) | 1.40 / 4.81 | 8.9 |
    | | Lucene | 0.237 | 0.202 | 0.232 (0.245) | 3.11 / 12.13 | 15.8 |
    | | Meilisearch | 0.063 | 0.059 | 0.048 (0.061) | 68.91 / 166.97 | 414.6 |
    | | Typesense | 0.041 | 0.042 | 0.040 (0.038) | 72.05 / 771.59 | 141.7 |
    | TREC-COVID | **completype-fts** | **0.570** | **0.568** | 0.581 (0.578) | 1.90 / 5.78 | 37.9 |
    | | tantivy | 0.570 | 0.514 | **0.590** (0.578) | 4.04 / 10.05 | 32.1 |
    | | Lucene | 0.570 | 0.514 | 0.590 (0.578) | 6.74 / 24.73 | 56.8 |
    | | Meilisearch | 0.175 | 0.171 | 0.144 (0.167) | 49.48 / 133.82 | 2295.3 |
    | | Typesense | 0.109 | 0.107 | 0.109 (0.092) | 197.56 / 1313.48 | 450.8 |
    | Quora | **completype-fts** | **0.751** | **0.740** | **0.740** (0.752) | 2.00 / 8.96 | 21.7 |
    | | completype-fts, reordered | 0.751 | 0.740 | 0.741 (0.752) | 1.10 / 6.08 | 19.3 |
    | | tantivy | 0.751 | 0.644 | 0.705 (0.752) | 5.19 / 13.81 | 19.0 |
    | | Lucene | 0.751 | 0.644 | 0.705 (0.752) | 2.73 / 11.27 | 15.6 |
    | | Meilisearch | 0.267 | 0.252 | 0.175 (0.268) | 61.20 / 82.73 | 988.8 |
    | | Typesense | 0.257 | 0.257 | 0.255 (0.255) | 53.09 / 502.03 | 108.4 |

- Clean relevance equals tantivy and Lucene, which score the same BM25.
- With typos, completype-fts keeps most of its clean score where the BM25 engines drop.
- TREC-COVID with real misspellings is its one loss, 0.581 against 0.590: a correction occasionally replaces
  a correct rare term. With stemming and English stop words it scores 0.612 there.
- Meilisearch and Typesense rank these long, question-style queries poorly with default settings, and their
  indexes are 10 to 60 times larger; they target short as-you-type queries, which the autocomplete
  benchmarks above compare.

### Phrases

Two- and three-word phrases cut from random documents of each corpus, on an index with positions, top 10, one
thread, warm. p50 / p99 in milliseconds.

| Dataset | completype-fts | tantivy |
|---|---:|---:|
| TREC-COVID | 0.205 / 37.3 | 0.167 / 32.8 |
| Quora | 0.149 / 2.77 | 0.058 / 11.7 |
| Natural Questions | 1.06 / 59.4 | 0.582 / 301 |

Both return the same number of matches. tantivy is faster at the median, by 1.2 to 2.6 times; completype-fts
is faster at p99 on Quora and Natural Questions. Positions add about half to a segment of short texts and
double one of long texts, and term queries on an index with positions run as fast as without.

### Not measured yet

Natural Questions and DBpedia end to end, multi-threaded throughput, and searches over many concurrent
readers.

## Caveats

- **In-process against network.** completype and tantivy run inside the benchmark process; Typesense and
  Meilisearch answer over localhost HTTP, which adds about 1 ms per query and client-side work. This
  favours completype and tantivy in the latency and throughput tables. The engine-reported server times
  exclude the network but are rounded to whole milliseconds.
- **Typo'd typing on the long tail.** On Wikipedia Meilisearch ranks a uniformly drawn target first
  slightly more often once the misspelt word is complete (at 8 characters, 18% against 16%), though
  completype's typo MRR is higher.
- **Resident memory against tantivy.** completype keeps more of its index resident after opening than
  tantivy, and on HN its segment is slightly larger: it stores precomputed spelling variants that tantivy
  replaces with an automaton per query.
- **tantivy's merges.** tantivy merges segments in the background, so its size varies between runs.
- **Rows from different days.** The servers and tantivy were measured on 2026-10-02 and 2026-10-03 (their build
  peaks again on 2026-10-03, by the kernel); completype was measured again on 2026-10-04, after its last changes.
- **Servers at 40 million documents.** Typesense did not finish MusicBrainz on this machine; on Open Library it
  indexed, then a search answered with an error after 10 hours of queries and the run was lost (the harness
  now counts such answers). Meilisearch passed the 10 GB memory limit while indexing Open Library.
- **Searches that hang.** A server search with no answer within 30 s counts as finding nothing, and the
  results record how many there were. Typesense once stopped answering a query on Wikipedia and ignored
  shutdown, which is why the limit exists.
- **Recommended settings, not tuning.** Each engine runs with the configuration its documentation
  recommends for popularity ranking. Other settings trade clean against typo'd quality differently, as
  the HN variants show.
- **Mostly synthetic queries.** Apart from AmazonQAC's typed prefixes and the real English misspellings,
  typos are random edits, and the quality metrics count only the target's rank.
- **One laptop, not a quiet server.** Timings move by tens of percent between runs and machines, and these
  were taken on a laptop that was also doing other work, so some rows ran under contention. Index times,
  latencies and throughput are indicative; ranks, sizes and kernel-measured memory are not affected. A
  rerun on a dedicated Linux machine is planned.
- **tantivy is emulated.** Its quality reflects the harness's autocomplete adapter as much as tantivy.
