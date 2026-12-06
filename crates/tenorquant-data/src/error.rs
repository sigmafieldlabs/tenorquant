//! Errors returned by reference-data and market-data operations.

/// A data-model, validation, or text-format error.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A foundational value or calculation failed.
    #[error(transparent)]
    Core(#[from] tenorquant_core::Error),
    /// A requested key or value was absent.
    #[error("missing data: {0}")]
    MissingData(String),
    /// Input did not satisfy the data model.
    #[error("invalid data: {0}")]
    InvalidData(String),
    /// JSON could not be decoded or encoded.
    #[error("JSON error: {0}")]
    Json(String),
    /// CSV could not be decoded or encoded.
    #[error("CSV error: {0}")]
    Csv(String),
}

/// The result of a data operation.
pub type Result<T> = std::result::Result<T, Error>;
