"""completype: autocompletion, vector and hybrid search, and full-text search for Python."""

from ._async import (
    AsyncClient,
    AsyncClientNamespace,
    AsyncCollection,
    AsyncDatabase,
    AsyncDatabaseNamespace,
    AsyncEngine,
)
from ._errors import (
    CompletypeError,
    ConflictError,
    CorruptionError,
    InvalidInputError,
    LayerNotFoundError,
    NamespaceNotFoundError,
    NotFoundError,
    OutcomeUnknownError,
    StorageError,
)
from ._types import MatchKind
from .completype import (
    AliasSuggestion,
    ChangeSet,
    Client,
    ClientNamespace,
    Collection,
    Database,
    DatabaseNamespace,
    Document,
    Engine,
    HybridSuggestion,
    Index,
    Ingestor,
    Lease,
    Namespace,
    NamespaceChanges,
    NamespaceTransaction,
    Replica,
    Segment,
    SegmentWriter,
    Store,
    Suggestion,
    Transaction,
    __version__,
    key_id,
)

DEFAULT_NAMESPACE = "default"


def connect(url, options=None, cache_dir=None, **build_options) -> Database:
    """Opens the database at `url`: a local path, or an s3://, gs://, az:// or memory:// URL."""
    return Database(url, options, cache_dir, **build_options)


__all__ = [
    "DEFAULT_NAMESPACE",
    "AliasSuggestion",
    "AsyncClient",
    "AsyncClientNamespace",
    "AsyncCollection",
    "AsyncDatabase",
    "AsyncDatabaseNamespace",
    "AsyncEngine",
    "ChangeSet",
    "Client",
    "ClientNamespace",
    "Collection",
    "CompletypeError",
    "ConflictError",
    "CorruptionError",
    "Database",
    "DatabaseNamespace",
    "Document",
    "Engine",
    "HybridSuggestion",
    "Index",
    "Ingestor",
    "InvalidInputError",
    "LayerNotFoundError",
    "Lease",
    "MatchKind",
    "Namespace",
    "NamespaceChanges",
    "NamespaceNotFoundError",
    "NamespaceTransaction",
    "NotFoundError",
    "OutcomeUnknownError",
    "Replica",
    "Segment",
    "SegmentWriter",
    "StorageError",
    "Store",
    "Suggestion",
    "Transaction",
    "__version__",
    "connect",
    "key_id",
]
