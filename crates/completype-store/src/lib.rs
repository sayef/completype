//! Versioned storage of immutable segment files under one object-store prefix: a local path,
//! `file://`, `memory://`, `s3://`, `gs://` or `az://`. Commits are create-only manifest writes,
//! so any number of serverless writers and readers share a database without a server.
//!
//! The segment format belongs to the caller: [`SegmentData`] uploads one and [`Load`] opens one.

/// Chainable setters named after the fields of a non-exhaustive options struct.
macro_rules! setters {
    ($ty:ident { $($field:ident: $t:ty),* $(,)? }) => {
        impl $ty {
            $(
                pub fn $field(mut self, value: $t) -> Self {
                    self.$field = value;
                    self
                }
            )*
        }
    };
}

mod database;
mod store;

pub use database::{
    claimed, now_ms, validate_name, CleanupPolicy, CleanupStats, CompactionPolicy, Database,
    IndexEntry, Indexes, Lease, Manifest, NamespaceTransaction, SegmentData, SegmentRef,
    Transaction, BASE_LEVEL, COMPLETION, KIND,
};
pub use store::{backoff, block_on, spawn, BlockingStore, Load, ObjectInfo, Store};

#[doc(hidden)]
pub mod testing {
    pub use crate::store::{set_jitter, ATTEMPTS};
}

#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    Io(std::io::Error),
    /// Stored data failed its checksum or structural validation.
    Corrupt(String),
    InvalidInput(String),
    NotFound(String),
    /// A concurrent commit changed what this transaction depends on.
    Conflict(String),
    /// A commit's write failed in a way that leaves unknown whether it landed, and reading it back
    /// kept failing. The database is consistent either way; read it to find out.
    OutcomeUnknown(String),
    Store(object_store::Error),
}

/// In the message of a conflict a retry against a newer version can resolve.
pub const CHANGED_SINCE: &str = "changed since version";

impl Error {
    /// Whether a strict commit failed because an index it touches changed since its read version.
    pub fn is_stale(&self) -> bool {
        matches!(self, Self::Conflict(m) if m.contains(CHANGED_SINCE))
    }

    pub(crate) fn input(message: impl Into<String>) -> Self {
        Self::InvalidInput(message.into())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io error: {e}"),
            Self::Corrupt(m) => write!(f, "corrupt data: {m}"),
            Self::InvalidInput(m) => write!(f, "invalid input: {m}"),
            Self::NotFound(key) => write!(f, "not found: {key}"),
            Self::Conflict(m) => write!(f, "commit conflict: {m}"),
            Self::OutcomeUnknown(m) => write!(f, "commit outcome unknown: {m}"),
            Self::Store(e) => write!(f, "store error: {e}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Store(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<object_store::Error> for Error {
    fn from(e: object_store::Error) -> Self {
        match e {
            object_store::Error::NotFound { path, .. } => Self::NotFound(path),
            e => Self::Store(e),
        }
    }
}
