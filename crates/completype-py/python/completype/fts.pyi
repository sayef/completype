"""Full-text search: BM25, filters, stemming and typo tolerance, in a directory or a completype database."""

from collections.abc import Mapping, Sequence
from os import PathLike
from pathlib import Path
from types import TracebackType
from typing import TYPE_CHECKING, Any, Literal, Self

if TYPE_CHECKING:
    from completype import Database, Transaction

LANGUAGES: tuple[str, ...]
"""Languages `Index.open` can stem, by Snowball name."""

Text = str | Mapping[str, str | Sequence[str] | None]
"""A string for the field `text`, or searchable text by field name."""
Keywords = Mapping[str, str | Sequence[str] | None]
"""Exact values to filter on, by field name; a field may hold several."""
Numbers = Mapping[str, int | float | Sequence[int | float] | None]
"""Numbers to filter on, by field name; a field may hold several."""
Stored = bytes | bytearray | str | Any
"""A payload kept with a document: bytes, a string, or a value saved as JSON."""
Fields = Mapping[str, float] | Sequence[str]
"""Text fields to search, with a boost each if a mapping."""

def stop_words(language: str) -> list[str]:
    """The Snowball project's stop words for `language`."""

class Index:
    """A full-text index in a directory or a completype database, written through `Writer` and searched
    through `Reader` snapshots."""
    @staticmethod
    def open(
        path: str | PathLike[str],
        *,
        language: str | None = None,
        keep_accents: bool | None = None,
        stop_words: str | Sequence[str] | None = None,
        reordering: Literal["never", "on_merge", "always"] = "on_merge",
        first_letter_typos: bool = False,
        positions: bool | None = None,
    ) -> Index:
        """Opens the index in `path`, creating it if missing. `language`, `keep_accents` and `positions` default
        to what the index was built with; `stop_words`, a language or a list of words, are left out of queries.
        `positions=True` keeps token positions so quoted phrases match as phrases."""
    @staticmethod
    def in_database(
        database: Database,
        name: str,
        *,
        namespace: str = "default",
        language: str | None = None,
        keep_accents: bool | None = None,
        stop_words: str | Sequence[str] | None = None,
        reordering: Literal["never", "on_merge", "always"] = "on_merge",
        first_letter_typos: bool = False,
        positions: bool | None = None,
    ) -> Index:
        """The index `name` of `namespace` in a completype `Database` on local disk, S3, GCS or Azure, which may
        also hold completion indexes. Settings are as for `open` and must match the index's first commit."""
    @property
    def path(self) -> Path | None:
        """The directory of an index from `open`; `None` for one in a database."""
    def sync(self) -> int | None:
        """Loads the latest version of an index in a database; returns it if it is new. Readers and searches
        use the version last loaded."""
    @property
    def version(self) -> int:
        """The database version last loaded, for an index in a database."""
    def compact(
        self, *, fanout: int | None = None, max_segments: int = 1, max_hidden_fraction: float = 0.0
    ) -> int | None:
        """Merges segments of an index in a database, by default into one; returns the new version, or `None`
        if nothing was due."""
    @property
    def language(self) -> str | None:
        """The stemming language, or `None` when words are not stemmed."""
    def writer(self) -> Writer:
        """The only writer of a directory, which raises `StorageError` while another holds the lock; in a
        database, one of any number of writers."""
    def reader(self) -> Reader:
        """A snapshot of the committed documents: in a database, of the version last loaded, loading the latest
        first if none was."""
    def search(
        self,
        query: str,
        limit: int = 10,
        *,
        fields: Fields | None = None,
        filter: Filter | None = None,
        typos: bool = True,
        stored: bool = True,
    ) -> list[Hit]:
        """`Reader.search` on a snapshot of the latest commit."""

class Writer:
    """Adds and deletes documents until a commit makes them visible. As a context manager it commits on success,
    discards the changes on an exception, and releases the lock."""
    def add(
        self,
        id: str,
        text: Text | None = None,
        *,
        keywords: Keywords | None = None,
        numbers: Numbers | None = None,
        stored: Stored | None = None,
    ) -> None:
        """Adds a document, replacing any with the same id."""
    def delete(self, id: str) -> None:
        """Deletes the document `id`, committed or not; an unknown id is ignored."""
    def commit(self) -> None:
        """Makes the changes so far visible to new readers, atomically."""
    def merge(self) -> None:
        """Merges every committed segment into one, dropping deleted documents."""
    def stage(self, transaction: Transaction) -> None:
        """Moves the changes so far into `transaction`, a completype `Transaction` on the same database, so they
        commit with its other changes. Only for an index in a database."""
    def close(self) -> None:
        """Discards uncommitted changes and releases the lock."""
    def __enter__(self) -> Self: ...
    def __exit__(
        self, exc_type: type[BaseException] | None, exc: BaseException | None, tb: TracebackType | None
    ) -> bool: ...

class Reader:
    """A consistent view of the index at one commit."""
    def search(
        self,
        query: str,
        limit: int = 10,
        *,
        fields: Fields | None = None,
        filter: Filter | None = None,
        typos: bool = True,
        stored: bool = True,
    ) -> list[Hit]:
        """The best `limit` documents for `query` by BM25 within `filter`, in every text field unless `fields`
        names some. A query without terms lists the documents `filter` allows."""
    def get(self, id: str) -> bytes | None:
        """The stored payload of document `id`, or `None` if it has none or does not exist."""
    @property
    def segment_count(self) -> int: ...
    def __len__(self) -> int: ...

class Hit:
    __match_args__ = ("id", "score", "stored")
    id: str
    score: float
    stored: bytes | None
    """The stored payload, unless the search passed `stored=False`."""
    def json(self) -> Any:
        """The stored payload parsed as JSON, or `None` without one."""

class Filter:
    """Which documents a search may return. Combine with `&`, `|` and `~`."""
    @staticmethod
    def keyword(field: str, value: str) -> Filter:
        """Documents whose keyword field `field` holds `value`."""
    @staticmethod
    def keyword_in(field: str, values: Sequence[str]) -> Filter:
        """Documents whose keyword field `field` holds any of `values`."""
    @staticmethod
    def range(
        field: str,
        *,
        gt: int | float | None = None,
        ge: int | float | None = None,
        lt: int | float | None = None,
        le: int | float | None = None,
    ) -> Filter:
        """Documents whose numeric field `field` holds a value within the bounds; no bound means any value."""
    @staticmethod
    def equals(field: str, value: int | float) -> Filter:
        """Documents whose numeric field `field` holds `value`."""
    def __and__(self, other: Filter) -> Filter: ...
    def __or__(self, other: Filter) -> Filter: ...
    def __invert__(self) -> Filter: ...
