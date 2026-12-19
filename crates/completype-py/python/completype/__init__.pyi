from collections.abc import Mapping
from os import PathLike
from typing import Any, Literal

from ._async import (
    AsyncClient as AsyncClient,
    AsyncClientNamespace as AsyncClientNamespace,
    AsyncCollection as AsyncCollection,
    AsyncDatabase as AsyncDatabase,
    AsyncDatabaseNamespace as AsyncDatabaseNamespace,
    AsyncEngine as AsyncEngine,
    AsyncTextCollection as AsyncTextCollection,
)
from ._types import MatchKind as MatchKind
from .completype import *  # noqa: F403
from .completype import Database

DEFAULT_NAMESPACE: str

def connect(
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
) -> Database: ...
