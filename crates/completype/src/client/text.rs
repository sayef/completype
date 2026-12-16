//! Full-text collections: documents ranked by BM25, kept beside completion collections.

use std::sync::Arc;

use completype_fts::{Document, Index as Settings, Query, Reader, SearchHit, FTS};

use super::{
    collection_names, optimize_of, validate_name, Change, Client, ClientNamespace, Error, Format,
    Inner, Optimize, SETTINGS,
};

/// Named documents to search by full text: add, delete and query them.
#[derive(Clone)]
pub struct TextCollection {
    inner: Arc<Inner>,
    namespace: String,
    name: String,
    optimize: Optimize,
    settings: Settings,
}

impl ClientNamespace {
    /// An existing full-text collection.
    pub async fn text_collection(&self, name: &str) -> Result<TextCollection, Error> {
        let manifest = self.inner.database.latest().await?;
        match manifest.index(&self.name, name) {
            Some(entry) if entry.kind() == FTS => {
                Ok(self.text_handle(name, optimize_of(entry), Settings::from_entry(entry)?))
            }
            Some(_) => Err(Error::input(format!(
                "collection {name} is not a full-text collection; open it with collection"
            ))),
            None => Err(Error::LayerNotFound {
                namespace: self.name.clone(),
                version: manifest.version,
                name: name.to_owned(),
                available: collection_names(&manifest, &self.name),
            }),
        }
    }

    /// A new full-text collection analysed and searched with `settings`, which stay fixed; an
    /// error if a collection of that name exists.
    pub async fn create_text_collection(
        &self,
        name: &str,
        settings: Settings,
        optimize: Optimize,
    ) -> Result<TextCollection, Error> {
        self.check_absent(name).await?;
        validate_name("collection", name)?;
        let mut txn = self.inner.database.namespace(&self.name)?.begin().await?;
        txn.set_index_metadata(name, SETTINGS, Some(&optimize.to_json().to_string()));
        for (key, value) in settings.metadata() {
            txn.set_index_metadata(name, key, Some(&value));
        }
        txn.commit().await?;
        self.inner.sync().await?;
        Ok(self.text_handle(name, optimize, settings))
    }

    /// The full-text collection of that name, created with these settings if it does not exist
    /// yet; an existing one keeps its own.
    pub async fn get_or_create_text_collection(
        &self,
        name: &str,
        settings: Settings,
        optimize: Optimize,
    ) -> Result<TextCollection, Error> {
        let exists = self
            .inner
            .database
            .latest()
            .await?
            .index(&self.name, name)
            .is_some();
        if exists {
            self.text_collection(name).await
        } else {
            self.create_text_collection(name, settings, optimize).await
        }
    }

    fn text_handle(&self, name: &str, optimize: Optimize, settings: Settings) -> TextCollection {
        TextCollection {
            inner: self.inner.clone(),
            namespace: self.name.clone(),
            name: name.to_owned(),
            optimize,
            settings,
        }
    }
}

impl Client {
    /// An existing full-text collection of the default namespace.
    pub async fn text_collection(&self, name: &str) -> Result<TextCollection, Error> {
        self.default_namespace().text_collection(name).await
    }

    /// A new full-text collection in the default namespace.
    pub async fn create_text_collection(
        &self,
        name: &str,
        settings: Settings,
        optimize: Optimize,
    ) -> Result<TextCollection, Error> {
        self.default_namespace()
            .create_text_collection(name, settings, optimize)
            .await
    }

    /// The full-text collection of that name in the default namespace, created if missing.
    pub async fn get_or_create_text_collection(
        &self,
        name: &str,
        settings: Settings,
        optimize: Optimize,
    ) -> Result<TextCollection, Error> {
        self.default_namespace()
            .get_or_create_text_collection(name, settings, optimize)
            .await
    }
}

impl TextCollection {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    pub fn optimize_setting(&self) -> &Optimize {
        &self.optimize
    }

    /// The analysis and search settings, as recorded when the collection was created.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    fn key(&self) -> (String, String) {
        (self.namespace.clone(), self.name.clone())
    }

    /// Adds documents by id, replacing any with the same id; durable on return, and visible to
    /// this client. Writes to one namespace that arrive while it commits share the next commit.
    pub async fn add<I: AsRef<str>>(
        &self,
        documents: impl IntoIterator<Item = (I, Document)>,
    ) -> Result<u64, Error> {
        let mut batch = self.settings.batch();
        for (id, document) in documents {
            batch.add_document(id.as_ref(), &document);
        }
        self.write(batch).await
    }

    /// Deletes documents by id; ids that are not present are ignored.
    pub async fn delete<I: AsRef<str>>(
        &self,
        ids: impl IntoIterator<Item = I>,
    ) -> Result<u64, Error> {
        let mut batch = self.settings.batch();
        for id in ids {
            batch.delete(id.as_ref());
        }
        self.write(batch).await
    }

    async fn write(&self, batch: completype_fts::Batch) -> Result<u64, Error> {
        let version = self
            .inner
            .enqueue(&self.namespace, &self.name, Change::Text(Box::new(batch)))
            .await?;
        let format = Format::Text(Box::new(self.settings.clone()));
        self.inner.optimize_soon(self.key(), format, &self.optimize);
        Ok(version)
    }

    /// The documents as this client last synced them, empty before the first write is synced.
    pub fn reader(&self) -> Arc<Reader> {
        self.inner.follow();
        self.inner
            .engine
            .namespace(&self.namespace)
            .ok()
            .and_then(|ns| ns.text(&self.name))
            .unwrap_or_else(|| Arc::new(self.settings.empty_reader()))
    }

    /// The best documents for `query`, best first.
    pub fn query(&self, query: &Query) -> Vec<SearchHit> {
        self.reader().query(query)
    }

    /// Compacts now, whatever the setting; returns the new version if anything was merged.
    pub async fn optimize(&self) -> Result<Option<u64>, Error> {
        let format = Format::Text(Box::new(self.settings.clone()));
        self.inner
            .compact(&self.key(), &format, &self.optimize.policy())
            .await
    }

    /// Size and freshness, from the latest version and this client's view of it.
    pub async fn stats(&self) -> Result<super::CollectionStats, Error> {
        let documents = self.reader().len();
        super::stats(&self.inner, &self.namespace, &self.name, documents).await
    }
}
