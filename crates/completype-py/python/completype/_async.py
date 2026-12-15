"""asyncio API: the same classes and method names, awaited. Storage calls run in worker threads; completions
stay synchronous (sub-millisecond). Constructors do not block: storage opens on the first awaited call."""

import asyncio
import inspect

from .completype import Client, ClientNamespace, Collection, Database, DatabaseNamespace, Engine, TextCollection


class _Lazy:
    """Opens its synchronous counterpart in a worker thread, once, on first use."""

    def __init__(self, opener, *args, **kwargs):
        self._opener, self._args, self._kwargs = opener, args, kwargs
        self._opened = None
        self._lock = None

    async def _get(self):
        if self._opened is None:
            self._lock = self._lock or asyncio.Lock()
            async with self._lock:
                if self._opened is None:
                    self._opened = await asyncio.to_thread(self._opener, *self._args, **self._kwargs)
        return self._opened

    async def _call(self, name, *args, **kwargs):
        target = await self._get()
        return await asyncio.to_thread(getattr(target, name), *args, **kwargs)

    async def open(self):
        """Opens storage now rather than on the first call."""
        await self._get()
        return self

    async def __aenter__(self):
        return await self.open()

    async def __aexit__(self, *exc):
        return None


class AsyncEngine:
    """An `Engine` whose `sync()` is awaitable; completions stay synchronous."""

    def __init__(self, engine: Engine):
        self._engine = engine

    async def sync(self):
        return await asyncio.to_thread(self._engine.sync)

    async def begin(self):
        return await asyncio.to_thread(self._engine.begin)

    async def transact(self, function, attempts=10):
        """As `Engine.transact`; `function` is synchronous and runs in a worker thread."""
        if inspect.iscoroutinefunction(function):
            raise TypeError("transact needs a synchronous function; async ones would stage nothing")
        return await asyncio.to_thread(self._engine.transact, function, attempts)

    def __getattr__(self, name):
        return getattr(self._engine, name)


class AsyncDatabase(_Lazy):
    """A `Database` whose storage operations are awaitable: `AsyncDatabase(url, ...)` takes `connect`'s arguments."""

    def __init__(self, url, options=None, cache_dir=None, **build_options):
        super().__init__(Database, url, options, cache_dir, **build_options)

    @property
    def database(self) -> Database:
        """The synchronous `Database`, once opened."""
        if self._opened is None:
            raise RuntimeError("the database is not open yet; await one of its methods or open() first")
        return self._opened

    def namespace(self, name):
        """Namespace `name`; storage opens on its first awaited call."""
        return AsyncDatabaseNamespace(self, name)

    async def versions(self):
        return await self._call("versions")

    async def namespaces(self, version=None):
        return await self._call("namespaces", version)

    async def latest_version(self):
        return await self._call("latest_version")

    async def index_names(self, version=None):
        return await self._call("index_names", version)

    async def manifest(self, version=None):
        return await self._call("manifest", version)

    async def begin(self, version=None):
        return await self._call("begin", version)

    async def commit(self, transaction):
        return await asyncio.to_thread(transaction.commit)

    async def open_index(self, name, version=None, **options):
        return await self._call("open_index", name, version, **options)

    async def engine(self, **options):
        return AsyncEngine(await self._call("engine", **options))

    async def submit(self, changes):
        return await self._call("submit", changes)

    async def pending_change_sets(self):
        return await self._call("pending_change_sets")

    async def compact(self, index, **policy):
        return await self._call("compact", index, **policy)

    async def cleanup(self, **policy):
        return await self._call("cleanup", **policy)

    async def run_ingestor(self, ingestor):
        """One round of `ingestor.run_once()`."""
        return await asyncio.to_thread(ingestor.run_once)


class AsyncDatabaseNamespace:
    """A `DatabaseNamespace` whose storage operations are awaitable."""

    def __init__(self, database: AsyncDatabase, name: str):
        self._database, self.name = database, name

    async def _namespace(self) -> DatabaseNamespace:
        return (await self._database._get()).namespace(self.name)

    async def _call(self, method, *args, **kwargs):
        namespace = await self._namespace()
        return await asyncio.to_thread(getattr(namespace, method), *args, **kwargs)

    async def index_names(self, version=None):
        return await self._call("index_names", version)

    async def begin(self, version=None):
        return await self._call("begin", version)

    async def open_index(self, name, version=None, **options):
        return await self._call("open_index", name, version, **options)

    async def compact(self, index, **policy):
        return await self._call("compact", index, **policy)

    def __repr__(self):
        return f"AsyncDatabaseNamespace({self.name!r})"


class AsyncCollection:
    """A `Collection` whose writes and storage calls are awaitable; `complete` stays synchronous."""

    def __init__(self, collection: Collection):
        self._collection = collection

    @property
    def name(self) -> str:
        return self._collection.name

    @property
    def namespace(self) -> str:
        return self._collection.namespace

    async def add(self, documents, vectors=None):
        return await asyncio.to_thread(self._collection.add, documents, vectors)

    async def delete(self, ids):
        return await asyncio.to_thread(self._collection.delete, ids)

    async def optimize(self):
        return await asyncio.to_thread(self._collection.optimize)

    async def stats(self):
        return await asyncio.to_thread(self._collection.stats)

    def complete(self, query, limit=10, **options):
        return self._collection.complete(query, limit, **options)

    def __repr__(self):
        return f"Async{self._collection!r}"


class AsyncTextCollection:
    """A `TextCollection` whose writes and storage calls are awaitable; searches stay synchronous."""

    def __init__(self, collection: TextCollection):
        self._collection = collection

    @property
    def name(self) -> str:
        return self._collection.name

    @property
    def namespace(self) -> str:
        return self._collection.namespace

    async def add(self, documents):
        return await asyncio.to_thread(self._collection.add, documents)

    async def delete(self, ids):
        return await asyncio.to_thread(self._collection.delete, ids)

    async def optimize(self):
        return await asyncio.to_thread(self._collection.optimize)

    async def stats(self):
        return await asyncio.to_thread(self._collection.stats)

    def search(self, query, limit=10, **options):
        return self._collection.search(query, limit, **options)

    def get(self, id):
        return self._collection.get(id)

    def reader(self):
        return self._collection.reader()

    def __repr__(self):
        return f"Async{self._collection!r}"


def _wrap(collection):
    if isinstance(collection, TextCollection):
        return AsyncTextCollection(collection)
    return AsyncCollection(collection)


class AsyncClient(_Lazy):
    """A `Client` whose storage calls are awaitable: `AsyncClient(url, ...)` takes `Client`'s arguments."""

    def __init__(self, url="memory://", **options):
        super().__init__(Client, url, **options)

    @property
    def client(self) -> Client:
        """The synchronous `Client`, once opened."""
        if self._opened is None:
            raise RuntimeError("the client is not open yet; await one of its methods or open() first")
        return self._opened

    def namespace(self, name):
        """The collections of namespace `name`; storage opens on its first awaited call."""
        return AsyncClientNamespace(self, name)

    async def collections(self):
        return await self._call("collections")

    async def collection(self, name):
        return AsyncCollection(await self._call("collection", name))

    async def text_collection(self, name):
        return AsyncTextCollection(await self._call("text_collection", name))

    async def create_collection(self, name, **settings):
        return _wrap(await self._call("create_collection", name, **settings))

    async def get_or_create_collection(self, name, **settings):
        return _wrap(await self._call("get_or_create_collection", name, **settings))

    async def drop_collection(self, name):
        return await self._call("drop_collection", name)

    async def sync(self):
        return await self._call("sync")


class AsyncClientNamespace:
    """A `ClientNamespace` whose storage calls are awaitable."""

    def __init__(self, client: AsyncClient, name: str):
        self._client, self.name = client, name

    async def _call(self, method, *args, **kwargs):
        namespace: ClientNamespace = (await self._client._get()).namespace(self.name)
        return await asyncio.to_thread(getattr(namespace, method), *args, **kwargs)

    async def collections(self):
        return await self._call("collections")

    async def collection(self, name):
        return AsyncCollection(await self._call("collection", name))

    async def text_collection(self, name):
        return AsyncTextCollection(await self._call("text_collection", name))

    async def create_collection(self, name, **settings):
        return _wrap(await self._call("create_collection", name, **settings))

    async def get_or_create_collection(self, name, **settings):
        return _wrap(await self._call("get_or_create_collection", name, **settings))

    async def drop_collection(self, name):
        return await self._call("drop_collection", name)

    def __repr__(self):
        return f"AsyncClientNamespace({self.name!r})"
