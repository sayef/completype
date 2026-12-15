# completype-store

Versioned, serverless storage of immutable segment files on local disk, S3, GCS or Azure. It is the
storage layer of [completype](https://crates.io/crates/completype) (autocompletion) and
[completype-fts](https://crates.io/crates/completype-fts) (full-text search), and works with any
segment format that implements `SegmentData` and `Load`.

A database is a prefix in an object store. Each commit uploads new segment files, then writes the
next manifest with a create-only write, so concurrent writers never overwrite each other and
readers always see a consistent version. The layout follows
[Lance](https://github.com/lancedb/lance).

```sh
cargo add completype-store --features aws-credentials
```

- `Store`: one prefix of a local path, `file://`, `memory://`, `s3://`, `gs://` or `az://`, with
  retries and an optional disk cache that memory-maps downloaded segments.
- `Database` and `Transaction`: named indexes in named namespaces, committed optimistically with
  rebase on conflict.
- `Database::cleanup` and `Lease`: removal of unreferenced files, and advisory locks with fencing.

See the [architecture notes](https://completype.pages.dev/architecture/) for the commit protocol.
