//! Typed command errors.
//!
//! Every Tauri command returns `Result<T, FolioError>`. The error
//! serializes as `{ "kind": string, "message": string }` so the frontend
//! can branch on the stable `kind` (e.g. `save_note`'s `not_found` parks
//! the typed text; `conflict` offers reload/overwrite) instead of
//! matching on message text. The `message` keeps the exact user-facing
//! wording the app has always shown.

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum FolioError {
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    InvalidName(String),
    #[error("{0}")]
    NameExists(String),
    #[error("{0}")]
    TooLarge(String),
    #[error("{0}")]
    Partial(String),
    #[error("{0}")]
    Corrupt(String),
    #[error("{0}")]
    Io(String),
    #[error("{0}")]
    Internal(String),
}

impl FolioError {
    /// The stable machine-readable kind sent to the frontend.
    pub fn kind(&self) -> &'static str {
        match self {
            FolioError::NotFound(_) => "not_found",
            FolioError::Conflict(_) => "conflict",
            FolioError::InvalidName(_) => "invalid_name",
            FolioError::NameExists(_) => "name_exists",
            FolioError::TooLarge(_) => "too_large",
            FolioError::Partial(_) => "partial",
            FolioError::Corrupt(_) => "corrupt",
            FolioError::Io(_) => "io",
            FolioError::Internal(_) => "internal",
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        FolioError::NotFound(message.into())
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        FolioError::Conflict(message.into())
    }

    pub fn invalid_name(message: impl Into<String>) -> Self {
        FolioError::InvalidName(message.into())
    }

    pub fn name_exists(message: impl Into<String>) -> Self {
        FolioError::NameExists(message.into())
    }

    pub fn too_large(message: impl Into<String>) -> Self {
        FolioError::TooLarge(message.into())
    }

    pub fn partial(message: impl Into<String>) -> Self {
        FolioError::Partial(message.into())
    }

    pub fn corrupt(message: impl Into<String>) -> Self {
        FolioError::Corrupt(message.into())
    }

    pub fn io(message: impl Into<String>) -> Self {
        FolioError::Io(message.into())
    }

    pub fn internal(message: impl Into<String>) -> Self {
        FolioError::Internal(message.into())
    }
}

impl Serialize for FolioError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("FolioError", 2)?;
        state.serialize_field("kind", self.kind())?;
        state.serialize_field("message", &self.to_string())?;
        state.end()
    }
}

/// Internal helpers (atomic writes, registry writes) report plain string
/// errors; those are IO-flavored by construction ("cannot write …", OS
/// error text), so they cross into commands as `io`.
impl From<String> for FolioError {
    fn from(message: String) -> Self {
        FolioError::Io(message)
    }
}

impl From<std::io::Error> for FolioError {
    fn from(error: std::io::Error) -> Self {
        FolioError::Io(error.to_string())
    }
}

impl From<serde_json::Error> for FolioError {
    fn from(error: serde_json::Error) -> Self {
        FolioError::Internal(error.to_string())
    }
}
