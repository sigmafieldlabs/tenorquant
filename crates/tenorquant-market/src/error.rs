//! Structured market, curve, and calibration errors.

/// An error returned by a market or calibration operation.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A foundational operation failed.
    #[error(transparent)]
    Core(#[from] tenorquant_core::Error),
    /// A reference-data or snapshot operation failed.
    #[error(transparent)]
    Data(#[from] tenorquant_data::Error),
    /// A requested object or input was absent.
    #[error("missing data: {0}")]
    MissingData(String),
    /// Several required objects or inputs were absent.
    #[error("missing requirements: {0:?}")]
    MissingRequirements(Vec<String>),
    /// A market object was requested with the wrong kind.
    #[error("market object type mismatch: {0}")]
    TypeMismatch(String),
    /// A curve or solver specification was invalid.
    #[error("invalid market specification: {0}")]
    InvalidSpecification(String),
    /// Snapshot and reference-data versions differ.
    #[error("reference-data version mismatch: snapshot={snapshot}, catalogue={catalogue}")]
    VersionMismatch {
        /// Snapshot version.
        snapshot: String,
        /// Catalogue version.
        catalogue: String,
    },
    /// A numerical method did not converge.
    #[error("calibration did not converge: {0}")]
    NotConverged(String),
}

/// The result of a market or calibration operation.
pub type Result<T> = std::result::Result<T, Error>;
