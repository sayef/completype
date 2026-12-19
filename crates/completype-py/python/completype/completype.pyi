from collections.abc import Buffer, Callable, Iterable, Mapping, Sequence
from os import PathLike
from types import TracebackType
from typing import Any, Literal, Self, TypedDict, overload

from ._types import MatchKind
from .fts import Fields, Filter, Hit, Keywords, Numbers, Reader, Stored, Text

__version__: str

Id = int | str
"""A document id: an int, or a string key."""
FusionKind = Literal["rrf", "weighted", "lexical_first"]
Vector = Buffer | Sequence[float]
"""An embedding: a 1-D float32 array or a list of floats."""
Vectors = Buffer | Sequence[Sequence[float]]
"""One embedding row per document: a float32 array of shape (n, dim), or lists."""

class DocumentDict(TypedDict, total=False):
    id: Id
    text: str
    popularity: float
    synonyms: Sequence[str]
    abbreviations: Sequence[str]
    contexts: Sequence[str]
    vector: Vector
    fields: Mapping[str, str]

Documents = Iterable[DocumentDict | Document] | Any
"""Dicts, `Document`s, or a pandas, polars or pyarrow table with those columns."""

class CompletypeError(Exception): ...
class ConflictError(CompletypeError): ...
class CorruptionError(CompletypeError): ...
class NotFoundError(CompletypeError, LookupError): ...
class NamespaceNotFoundError(NotFoundError):
    name: str
    available: list[str]

class LayerNotFoundError(NotFoundError):
    name: str
    namespace: str
    version: int
    available: list[str]

class InvalidInputError(CompletypeError, ValueError): ...
class StorageError(CompletypeError, OSError): ...
class OutcomeUnknownError(StorageError): ...

def key_id(key: str) -> int: ...
class Document:
    def __init__(
        self,
        id: Id,
        text: str,
        popularity: float = 0.0,
        *,
        synonyms: Sequence[str] = ...,
        abbreviations: Sequence[str] = ...,
        contexts: Sequence[str] = ...,
        vector: Vector | None = None,
        fields: Mapping[str, str] = ...,
    ) -> None: ...
    @property
    def id(self) -> Id: ...
    @property
    def text(self) -> str: ...
    @property
    def popularity(self) -> float: ...
    @property
    def synonyms(self) -> list[str]: ...
    @property
    def abbreviations(self) -> list[str]: ...
    @property
    def contexts(self) -> list[str]: ...
    @property
    def fields(self) -> dict[str, str]:
        """Stored with the document and returned with it, never searched."""
    def to_dict(self) -> DocumentDict: ...

class Suggestion:
    __match_args__ = ("id", "text", "score", "kind", "layer")
    id: Id
    text: str
    score: float
    kind: MatchKind
    highlights: list[tuple[int, int]]
    """`(start, end)` character offsets of `text` that matched the query."""
    layer: str | None
    details: MatchDetails | None
    """Why it matched, when `Collection.complete` was asked to `explain`."""

class WordMatch:
    """One query word and the word of the matched text it met, if any."""
    query: str
    word: str | None
    edits: int
    prefix: bool
    """Whether the query word met only the start of `word`."""

class MatchDetails:
    """How a completion's text met the query."""
    matched: str
    """The text compared: the document's text, or the alias that matched."""
    words: list[WordMatch]
    unmatched: list[str]
    """Words of `matched` that no query word met."""
    lexical_score: float | None
    semantic_score: float | None
    @property
    def edits(self) -> int: ...

class HybridSuggestion:
    __match_args__ = ("id", "text", "score", "kind", "layer")
    id: Id
    text: str
    score: float
    kind: MatchKind
    lexical_score: float | None
    semantic_score: float | None
    highlights: list[tuple[int, int]]
    layer: str | None

class AliasSuggestion:
    __match_args__ = ("id", "text", "score", "layer")
    id: Id
    text: str
    score: float
    layer: str | None

class SegmentWriter:
    """Writes segment files into `directory`, a new one whenever building would exceed `memory_budget` bytes."""
    def __init__(
        self,
        directory: str | PathLike[str],
        *,
        memory_budget: int = ...,
        min_word_chars: int = 3,
        max_edit_distance: int = 2,
        fuzzy_prefix_chars: int = 7,
        vector_bits: int = 4,
        compact_keys: bool = False,
        build_threads: int = 1,
        fold: Literal["none", "accents"] = "none",
        alias_typos: bool = False,
        initialisms: bool = False,
    ) -> None: ...
    def add(self, documents: DocumentDict | Document | Documents) -> None: ...
    def finish(self) -> list[Segment]: ...

class Segment:
    @staticmethod
    def build(
        documents: Documents,
        deletes: Sequence[Id] = ...,
        vectors: Vectors | None = None,
        *,
        min_word_chars: int = 3,
        max_edit_distance: int = 2,
        fuzzy_prefix_chars: int = 7,
        vector_bits: int = 4,
        compact_keys: bool = False,
        build_threads: int = 1,
        fold: Literal["none", "accents"] = "none",
        alias_typos: bool = False,
        initialisms: bool = False,
        path: str | PathLike[str] | None = None,
    ) -> Segment: ...
    @property
    def vector_dim(self) -> int | None: ...
    @property
    def size_bytes(self) -> int: ...
    @staticmethod
    def open(path: str | PathLike[str]) -> Segment: ...
    @staticmethod
    def from_bytes(data: bytes) -> Segment: ...
    def verify(self) -> None: ...
    def to_bytes(self) -> bytes: ...
    def save(self, path: str | PathLike[str]) -> None: ...
    def documents(self) -> list[Document]: ...
    def ids(self) -> list[int]: ...
    def deletes(self) -> list[int]: ...
    def __len__(self) -> int: ...

class Index:
    def __init__(
        self,
        segments: Sequence[Segment],
        *,
        max_score: float | None = None,
        popularity_weight: float = 0.4,
        short_query_chars: int = 3,
        short_query_limit: int = 100,
        short_query_cache_entries: int = 10_000,
        vector_threads: int = 1,
    ) -> None: ...
    @staticmethod
    def from_documents(
        documents: Documents,
        vectors: Vectors | None = None,
        *,
        max_score: float | None = None,
        popularity_weight: float = 0.4,
        min_word_chars: int = 3,
        max_edit_distance: int = 2,
        fuzzy_prefix_chars: int = 7,
        vector_bits: int = 4,
        build_threads: int = 1,
        fold: Literal["none", "accents"] = "none",
        alias_typos: bool = False,
        initialisms: bool = False,
    ) -> Index: ...
    def complete(
        self, query: str, limit: int = 10, *, contexts: Sequence[str] | None = None,
        context_groups: Sequence[Sequence[str]] | None = None, alias_weight: float | None = None,
    ) -> list[Suggestion]: ...
    def complete_aliases(
        self, query: str, limit: int = 10, *, contexts: Sequence[str] | None = None,
        context_groups: Sequence[Sequence[str]] | None = None,
    ) -> list[AliasSuggestion]: ...
    def vector_search(
        self, vector: Vector, limit: int = 10, *, contexts: Sequence[str] | None = None,
        context_groups: Sequence[Sequence[str]] | None = None,
    ) -> list[Suggestion]: ...
    def hybrid_search(
        self,
        text: str,
        vector: Vector,
        limit: int = 10,
        *,
        fusion: FusionKind = "rrf",
        rrf_k: float = 60.0,
        semantic_weight: float = 0.5,
        candidates: int | None = None,
        contexts: Sequence[str] | None = None,
        context_groups: Sequence[Sequence[str]] | None = None,
    ) -> list[HybridSuggestion]: ...
    def get(self, id: Id) -> Document | None: ...
    def ids(self) -> list[int]:
        """The numeric ids of the live documents, sorted; a keyed document's is `key_id(key)`."""
    def compact(self, path: str | PathLike[str] | None = None, build_threads: int = 1) -> Segment: ...
    def segments(self) -> list[Segment]: ...
    @property
    def vector_dim(self) -> int | None: ...
    @property
    def max_score(self) -> float: ...
    def __len__(self) -> int: ...

class Namespace:
    """One version of one namespace; every search through it sees that version."""
    @property
    def name(self) -> str: ...
    @property
    def version(self) -> int: ...
    def get(self, name: str) -> Index | None: ...
    def names(self) -> list[str]: ...
    def complete(
        self,
        query: str,
        layers: Sequence[str],
        limit: int = 10,
        *,
        contexts: Sequence[str] | None = None,
        context_groups: Sequence[Sequence[str]] | None = None,
        ignore_missing_layers: bool = False,
        layer_weights: Sequence[float] | None = None,
    ) -> list[Suggestion]:
        """Later layers override earlier ones per document id; a missing layer raises `LayerNotFoundError`."""
    def complete_aliases(
        self,
        query: str,
        layers: Sequence[str],
        limit: int = 10,
        *,
        contexts: Sequence[str] | None = None,
        context_groups: Sequence[Sequence[str]] | None = None,
        ignore_missing_layers: bool = False,
        layer_weights: Sequence[float] | None = None,
    ) -> list[AliasSuggestion]: ...
    def vector_search(
        self,
        vector: Vector,
        layers: Sequence[str],
        limit: int = 10,
        *,
        contexts: Sequence[str] | None = None,
        context_groups: Sequence[Sequence[str]] | None = None,
        ignore_missing_layers: bool = False,
        layer_weights: Sequence[float] | None = None,
    ) -> list[Suggestion]: ...
    def hybrid_search(
        self,
        text: str,
        vector: Vector,
        layers: Sequence[str],
        limit: int = 10,
        *,
        fusion: FusionKind = "rrf",
        rrf_k: float = 60.0,
        semantic_weight: float = 0.5,
        candidates: int | None = None,
        contexts: Sequence[str] | None = None,
        context_groups: Sequence[Sequence[str]] | None = None,
        ignore_missing_layers: bool = False,
        layer_weights: Sequence[float] | None = None,
    ) -> list[HybridSuggestion]: ...

class Engine:
    def __init__(self, overfetch: int = 2) -> None: ...
    def publish(self, updates: Mapping[str, Index | None], *, namespace: str = "default") -> None: ...
    def sync(self) -> int | None:
        """Loads the database's latest version now; only for engines from `Database.engine()`."""
    @property
    def sync_status(self) -> dict[str, Any] | None:
        """The background sync's last run: `synced_at` and `error`; `None` before it has run."""
    @property
    def version(self) -> int | None: ...
    def begin(self) -> Transaction:
        """A strict transaction against the version this engine serves; `sync` and `prune` compare with it."""
    def transact(self, function: Callable[[Transaction], object], attempts: int = 10) -> dict[str, Any] | None:
        """Syncs, runs `function` with `begin()`'s transaction and commits, again on a stale index; None if nothing staged."""
    def namespace(self, name: str) -> Namespace:
        """The current version of namespace `name`; `NamespaceNotFoundError` if there is none."""
    def namespaces(self) -> list[str]: ...
    def get(self, name: str) -> Index | None: ...
    def names(self) -> list[str]: ...
    def complete(
        self,
        query: str,
        layers: Sequence[str],
        limit: int = 10,
        *,
        contexts: Sequence[str] | None = None,
        context_groups: Sequence[Sequence[str]] | None = None,
        ignore_missing_layers: bool = False,
        layer_weights: Sequence[float] | None = None,
    ) -> list[Suggestion]:
        """`Namespace.complete` in the default namespace."""
    def complete_aliases(
        self,
        query: str,
        layers: Sequence[str],
        limit: int = 10,
        *,
        contexts: Sequence[str] | None = None,
        context_groups: Sequence[Sequence[str]] | None = None,
        ignore_missing_layers: bool = False,
        layer_weights: Sequence[float] | None = None,
    ) -> list[AliasSuggestion]: ...
    def vector_search(
        self,
        vector: Vector,
        layers: Sequence[str],
        limit: int = 10,
        *,
        contexts: Sequence[str] | None = None,
        context_groups: Sequence[Sequence[str]] | None = None,
        ignore_missing_layers: bool = False,
        layer_weights: Sequence[float] | None = None,
    ) -> list[Suggestion]: ...
    def hybrid_search(
        self,
        text: str,
        vector: Vector,
        layers: Sequence[str],
        limit: int = 10,
        *,
        fusion: FusionKind = "rrf",
        rrf_k: float = 60.0,
        semantic_weight: float = 0.5,
        candidates: int | None = None,
        contexts: Sequence[str] | None = None,
        context_groups: Sequence[Sequence[str]] | None = None,
        ignore_missing_layers: bool = False,
        layer_weights: Sequence[float] | None = None,
    ) -> list[HybridSuggestion]: ...

class Store:
    def __init__(
        self,
        url: str,
        options: Mapping[str, str] | None = None,
        cache_dir: str | PathLike[str] | None = None,
        *,
        tags: Mapping[str, str] | None = None,
    ) -> None: ...
    def prune_cache(self, keep: Sequence[str]) -> int: ...
    def get(self, key: str) -> bytes: ...
    def put(self, key: str, data: bytes) -> None: ...
    def put_if_absent(self, key: str, data: bytes) -> bool: ...
    def delete(self, key: str) -> None: ...
    def list(self, prefix: str = "") -> list[str]: ...
    def put_segment(self, key: str, segment: Segment) -> None: ...
    def get_segment(self, key: str) -> Segment: ...

class NamespaceTransaction:
    """The index operations of a `Transaction` in one namespace."""
    @property
    def name(self) -> str: ...
    def append(
        self, index: str, documents: Documents, deletes: Sequence[Id] = ..., vectors: Vectors | None = None
    ) -> None: ...
    def overwrite(self, index: str, documents: Documents, vectors: Vectors | None = None) -> None: ...
    def drop_index(self, index: str) -> None: ...
    def set_max_score(self, index: str, max_score: float) -> None: ...
    def sync(self, index: str, documents: Documents, ids: Sequence[Id] | None = None) -> None:
        """Makes `ids`, or all of `index` but its hide markers, read as `documents`; needs `Engine.begin()`."""
    def prune(self, index: str, keep: Sequence[Id]) -> None:
        """Deletes every document of `index` not in `keep`, except hide markers; needs `Engine.begin()`."""
    def hide(self, index: str, ids: Sequence[Id]) -> None:
        """Hides `ids` from the layers before `index`; deleting them shows the earlier versions again."""

class Transaction:
    """As a context manager, commits on success and discards its changes on an exception."""
    @property
    def read_version(self) -> int: ...
    def namespace(self, name: str) -> NamespaceTransaction: ...
    def append(
        self, index: str, documents: Documents, deletes: Sequence[Id] = ..., vectors: Vectors | None = None
    ) -> None: ...
    def overwrite(self, index: str, documents: Documents, vectors: Vectors | None = None) -> None: ...
    def drop_index(self, index: str) -> None: ...
    def set_max_score(self, index: str, max_score: float) -> None: ...
    def set_metadata(self, key: str, value: str | None) -> None: ...
    def sync(self, index: str, documents: Documents, ids: Sequence[Id] | None = None) -> None:
        """Makes `ids`, or all of `index` but its hide markers, read as `documents`; needs `Engine.begin()`."""
    def prune(self, index: str, keep: Sequence[Id]) -> None:
        """Deletes every document of `index` not in `keep`, except hide markers; needs `Engine.begin()`."""
    def hide(self, index: str, ids: Sequence[Id]) -> None:
        """Hides `ids` from the layers before `index`; deleting them shows the earlier versions again."""
    def is_empty(self) -> bool:
        """Whether nothing is staged; committing would still make a new version."""
    def strict(self, strict: bool = True) -> None: ...
    def max_retries(self, retries: int) -> None: ...
    def commit(self) -> dict[str, Any]: ...
    def __enter__(self) -> Self: ...
    def __exit__(
        self, exc_type: type[BaseException] | None, exc: BaseException | None, tb: TracebackType | None
    ) -> bool: ...

class Lease:
    @property
    def generation(self) -> int: ...
    def renew(self, ttl_seconds: float) -> bool: ...
    def release(self) -> None: ...

class DatabaseNamespace:
    """One namespace of a `Database`: its transactions, indexes and compaction."""
    @property
    def name(self) -> str: ...
    def index_names(self, version: int | None = None) -> list[str]: ...
    def begin(self, version: int | None = None) -> Transaction: ...
    def open_index(
        self,
        name: str,
        version: int | None = None,
        *,
        max_score: float | None = None,
        popularity_weight: float = 0.4,
        short_query_chars: int = 3,
        short_query_limit: int = 100,
        short_query_cache_entries: int = 10_000,
        vector_threads: int = 1,
    ) -> Index: ...
    def compact(
        self,
        index: str,
        *,
        fanout: int = 4,
        max_segments: int = 16,
        max_hidden_fraction: float = 0.25,
        until_done: bool = False,
    ) -> int | None: ...

class Database:
    def __init__(
        self,
        url: str,
        options: Mapping[str, str] | None = None,
        cache_dir: str | PathLike[str] | None = None,
        *,
        tags: Mapping[str, str] | None = None,
        min_word_chars: int = 3,
        max_edit_distance: int = 2,
        fuzzy_prefix_chars: int = 7,
        vector_bits: int = 4,
        compact_keys: bool = False,
        build_threads: int = 1,
        fold: Literal["none", "accents"] = "none",
        alias_typos: bool = False,
        initialisms: bool = False,
    ) -> None: ...
    def namespace(self, name: str) -> DatabaseNamespace:
        """Namespace `name`: 1 to 128 letters, digits, '.', '_' or '-'. Does no I/O."""
    def namespaces(self, version: int | None = None) -> list[str]: ...
    def versions(self) -> list[int]: ...
    def latest_version(self) -> int: ...
    def index_names(self, version: int | None = None) -> list[str]:
        """Indexes of the default namespace."""
    def manifest(self, version: int | None = None) -> dict[str, Any]: ...
    def begin(self, version: int | None = None) -> Transaction: ...
    def open_index(
        self,
        name: str,
        version: int | None = None,
        *,
        max_score: float | None = None,
        popularity_weight: float = 0.4,
        short_query_chars: int = 3,
        short_query_limit: int = 100,
        short_query_cache_entries: int = 10_000,
        vector_threads: int = 1,
    ) -> Index: ...
    def engine(
        self,
        *,
        sync_every: float | None = 5.0,
        overfetch: int = 2,
        popularity_weight: float = 0.4,
        short_query_chars: int = 3,
        short_query_limit: int = 100,
        short_query_cache_entries: int = 10_000,
        vector_threads: int = 1,
    ) -> Engine: ...
    def compact(
        self,
        index: str,
        *,
        fanout: int = 4,
        max_segments: int = 16,
        max_hidden_fraction: float = 0.25,
        until_done: bool = False,
    ) -> int | None: ...
    def cleanup(self, *, keep_versions: int = 10, older_than_seconds: float = 3600.0) -> dict[str, int]: ...
    def acquire_lease(self, name: str, owner: str, ttl_seconds: float) -> Lease | None: ...
    def submit(self, changes: ChangeSet) -> str: ...
    def pending_change_sets(self) -> int: ...

class NamespaceChanges:
    """The changes of a `ChangeSet` in one namespace."""
    @property
    def name(self) -> str: ...
    def upsert(self, index: str, documents: Documents, vectors: Vectors | None = None) -> None: ...
    def delete(self, index: str, ids: Sequence[Id]) -> None: ...

class ChangeSet:
    def __init__(self) -> None: ...
    def namespace(self, name: str) -> NamespaceChanges: ...
    def upsert(self, index: str, documents: Documents, vectors: Vectors | None = None) -> None: ...
    def delete(self, index: str, ids: Sequence[Id]) -> None: ...

class Ingestor:
    def __init__(
        self,
        database: Database,
        owner: str,
        *,
        lease_ttl_seconds: float = 30.0,
        max_change_sets: int = 1000,
        compact: bool = True,
    ) -> None: ...
    @property
    def is_active(self) -> bool: ...
    def run_once(self) -> dict[str, Any]: ...
    def release(self) -> None: ...

class Replica:
    def __init__(
        self,
        database: Database,
        engine: Engine,
        *,
        popularity_weight: float = 0.4,
        short_query_chars: int = 3,
        short_query_limit: int = 100,
        short_query_cache_entries: int = 10_000,
        vector_threads: int = 1,
    ) -> None: ...
    @property
    def version(self) -> int: ...
    def sync(self) -> int | None: ...

OptimizeKind = Literal["auto", "off"]

class CollectionStats(TypedDict):
    documents: int
    segments: int
    bytes: int
    version: int
    committed_at: float
    synced_version: int
    synced_at: float | None
    sync_error: str | None
    optimize_error: str | None

class Collection:
    @property
    def name(self) -> str: ...
    @property
    def namespace(self) -> str: ...
    def add(self, documents: Documents, vectors: Vectors | None = None) -> int:
        """Adds documents, replacing any with the same id; durable on return. Returns the new version."""
    def delete(self, ids: Sequence[Id]) -> int: ...
    def complete(
        self,
        query: str,
        limit: int = 10,
        *,
        aliases: bool = False,
        alias_weight: float | None = None,
        layers: Sequence[str] | None = None,
        contexts: Sequence[str] | None = None,
        context_groups: Sequence[Sequence[str]] | None = None,
        vector: Vector | None = None,
        ignore_missing_layers: bool = False,
        layer_weights: Sequence[float] | None = None,
        explain: bool = False,
    ) -> list[Suggestion]:
        """Completions, best first; `Suggestion.layer` is the collection each came from."""
    def optimize(self) -> int | None: ...
    def stats(self) -> CollectionStats: ...

class TextDocument(TypedDict, total=False):
    """A document for `TextCollection.add`; only `id` is required."""

    id: str
    text: Text
    keywords: Keywords
    numbers: Numbers
    stored: Stored

class TextCollection:
    """Named documents ranked by BM25, from `create_collection(kind="full_text")`: add, delete and search them."""
    @property
    def name(self) -> str: ...
    @property
    def namespace(self) -> str: ...
    @property
    def language(self) -> str | None:
        """The stemming language, or `None` when words are not stemmed."""
    def add(self, documents: Iterable[TextDocument]) -> int:
        """Adds documents, replacing any with the same id; durable on return. Returns the new version."""
    def delete(self, ids: Sequence[str]) -> int: ...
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
        """`fts.Reader.search` on the version this client last synced."""
    def get(self, id: str) -> bytes | None:
        """The stored payload of document `id`, or `None` if it has none or does not exist."""
    def reader(self) -> Reader:
        """A snapshot of the version this client last synced."""
    def optimize(self) -> int | None: ...
    def stats(self) -> CollectionStats: ...

class ClientNamespace:
    """The collections of one namespace."""
    @property
    def name(self) -> str: ...
    def collections(self) -> list[str]: ...
    def collection(self, name: str) -> Collection:
        """An existing completion collection."""
    def text_collection(self, name: str) -> TextCollection:
        """An existing full-text collection."""
    @overload
    def create_collection(
        self,
        name: str,
        *,
        kind: Literal["completion"] = "completion",
        optimize: OptimizeKind = "auto",
        fanout: int = 4,
        max_segments: int = 16,
        max_hidden_fraction: float = 0.25,
        min_interval: float = 30.0,
    ) -> Collection:
        """A new collection. `kind="full_text"` makes a `TextCollection`, analysed as `language`, `keep_accents`,
        `stop_words`, `reordering`, `first_letter_typos` and `positions` say (see `fts.Index.open`), fixed from
        then on."""
    @overload
    def create_collection(
        self,
        name: str,
        *,
        kind: Literal["full_text"],
        optimize: OptimizeKind = "auto",
        fanout: int = 4,
        max_segments: int = 16,
        max_hidden_fraction: float = 0.25,
        min_interval: float = 30.0,
        language: str | None = None,
        keep_accents: bool | None = None,
        stop_words: str | Sequence[str] | None = None,
        reordering: Literal["never", "on_merge", "always"] = "on_merge",
        first_letter_typos: bool = False,
        positions: bool | None = None,
    ) -> TextCollection: ...
    @overload
    def get_or_create_collection(
        self,
        name: str,
        *,
        kind: Literal["completion"] = "completion",
        optimize: OptimizeKind = "auto",
        fanout: int = 4,
        max_segments: int = 16,
        max_hidden_fraction: float = 0.25,
        min_interval: float = 30.0,
    ) -> Collection: ...
    @overload
    def get_or_create_collection(
        self,
        name: str,
        *,
        kind: Literal["full_text"],
        optimize: OptimizeKind = "auto",
        fanout: int = 4,
        max_segments: int = 16,
        max_hidden_fraction: float = 0.25,
        min_interval: float = 30.0,
        language: str | None = None,
        keep_accents: bool | None = None,
        stop_words: str | Sequence[str] | None = None,
        reordering: Literal["never", "on_merge", "always"] = "on_merge",
        first_letter_typos: bool = False,
        positions: bool | None = None,
    ) -> TextCollection: ...
    def drop_collection(self, name: str) -> None: ...
    def __getitem__(self, name: str) -> Collection: ...

class Client:
    def __init__(
        self,
        url: str = "memory://",
        *,
        sync_every: float | None = 5.0,
        cache_dir: str | PathLike[str] | None = None,
        options: Mapping[str, str] | None = None,
        tags: Mapping[str, str] | None = None,
        min_word_chars: int = 3,
        max_edit_distance: int = 2,
        fuzzy_prefix_chars: int = 7,
        vector_bits: int = 4,
        compact_keys: bool = False,
        build_threads: int = 1,
        fold: Literal["none", "accents"] = "none",
        alias_typos: bool = False,
        initialisms: bool = False,
    ) -> None: ...
    def namespace(self, name: str) -> ClientNamespace: ...
    def collections(self) -> list[str]: ...
    def collection(self, name: str) -> Collection:
        """An existing completion collection."""
    def text_collection(self, name: str) -> TextCollection:
        """An existing full-text collection."""
    @overload
    def create_collection(
        self,
        name: str,
        *,
        kind: Literal["completion"] = "completion",
        optimize: OptimizeKind = "auto",
        fanout: int = 4,
        max_segments: int = 16,
        max_hidden_fraction: float = 0.25,
        min_interval: float = 30.0,
    ) -> Collection:
        """A new collection. `kind="full_text"` makes a `TextCollection`, analysed as `language`, `keep_accents`,
        `stop_words`, `reordering`, `first_letter_typos` and `positions` say (see `fts.Index.open`), fixed from
        then on."""
    @overload
    def create_collection(
        self,
        name: str,
        *,
        kind: Literal["full_text"],
        optimize: OptimizeKind = "auto",
        fanout: int = 4,
        max_segments: int = 16,
        max_hidden_fraction: float = 0.25,
        min_interval: float = 30.0,
        language: str | None = None,
        keep_accents: bool | None = None,
        stop_words: str | Sequence[str] | None = None,
        reordering: Literal["never", "on_merge", "always"] = "on_merge",
        first_letter_typos: bool = False,
        positions: bool | None = None,
    ) -> TextCollection: ...
    @overload
    def get_or_create_collection(
        self,
        name: str,
        *,
        kind: Literal["completion"] = "completion",
        optimize: OptimizeKind = "auto",
        fanout: int = 4,
        max_segments: int = 16,
        max_hidden_fraction: float = 0.25,
        min_interval: float = 30.0,
    ) -> Collection: ...
    @overload
    def get_or_create_collection(
        self,
        name: str,
        *,
        kind: Literal["full_text"],
        optimize: OptimizeKind = "auto",
        fanout: int = 4,
        max_segments: int = 16,
        max_hidden_fraction: float = 0.25,
        min_interval: float = 30.0,
        language: str | None = None,
        keep_accents: bool | None = None,
        stop_words: str | Sequence[str] | None = None,
        reordering: Literal["never", "on_merge", "always"] = "on_merge",
        first_letter_typos: bool = False,
        positions: bool | None = None,
    ) -> TextCollection: ...
    def drop_collection(self, name: str) -> None: ...
    def sync(self) -> int | None: ...
    @property
    def database(self) -> Database: ...
    def __getitem__(self, name: str) -> Collection: ...
