//! Errors returned by rates conventions.

/// A rates reference-data or convention error.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A foundational operation failed.
    #[error(transparent)]
    Core(#[from] tenorquant_core::Error),
    /// A data operation failed.
    #[error(transparent)]
    Data(#[from] tenorquant_data::Error),
    /// Rates JSON was malformed or inconsistent.
    #[error("rates JSON error: {0}")]
    Json(String),
    /// A convention was invalid.
    #[error("invalid rates convention: {0}")]
    InvalidConvention(String),
}

/// The result of a rates operation.
pub type Result<T> = std::result::Result<T, Error>;
