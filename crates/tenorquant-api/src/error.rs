//! Front-door errors and multi-issue input validation reports.

use std::fmt;

use serde::{Deserialize, Serialize};

/// One field- or row-addressed validation issue collected before calculation begins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct ValidationIssue {
    /// Dotted or indexed location of the invalid input, such as `quotes[1].value`.
    pub path: String,
    /// Human-readable explanation of why the input was rejected.
    pub message: String,
}

impl ValidationIssue {
    /// Creates a validation issue for `path` with `message`.
    pub fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for ValidationIssue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.path, self.message)
    }
}

/// Ordered collection of validation issues accumulated across a front-door request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ValidationReport {
    issues: Vec<ValidationIssue>,
}

impl ValidationReport {
    /// Creates an empty validation report.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends one issue at `path`.
    pub fn push(&mut self, path: impl Into<String>, message: impl Into<String>) {
        self.issues.push(ValidationIssue::new(path, message));
    }

    /// Appends all issues from `other` in order.
    pub fn extend(&mut self, other: Self) {
        self.issues.extend(other.issues);
    }

    /// Returns all accumulated issues in deterministic order.
    pub fn issues(&self) -> &[ValidationIssue] {
        &self.issues
    }

    /// Whether no validation issues were recorded.
    pub fn is_empty(&self) -> bool {
        self.issues.is_empty()
    }

    /// Number of recorded validation issues.
    pub fn len(&self) -> usize {
        self.issues.len()
    }

    /// Returns `Ok(value)` when empty or `Err(Error::Validation(self))` otherwise.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] when one or more issues were recorded.
    pub fn into_result<T>(self, value: T) -> Result<T> {
        if self.issues.is_empty() {
            Ok(value)
        } else {
            Err(Error::Validation(self))
        }
    }
}

impl fmt::Display for ValidationReport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "validation failed with {} issue(s)",
            self.issues.len()
        )?;
        for issue in &self.issues {
            write!(formatter, "; {issue}")?;
        }
        Ok(())
    }
}

/// Unified error type returned by TenorQuant front-door workflows.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// One or more structural, convention, or quote-requirement validation issues.
    #[error("{0}")]
    Validation(ValidationReport),
    /// Core numerical, date, schedule, or identifier error.
    #[error(transparent)]
    Core(#[from] tenorquant_core::Error),
    /// Reference-data, snapshot, CSV, or JSON format error.
    #[error(transparent)]
    Data(#[from] tenorquant_data::Error),
    /// Calibration, curve, FX, or pricing error.
    #[error(transparent)]
    Market(#[from] tenorquant_market::Error),
    /// Interest-rate convention or document error.
    #[error(transparent)]
    Rates(#[from] tenorquant_rates::Error),
}

impl From<ValidationReport> for Error {
    fn from(report: ValidationReport) -> Self {
        Self::Validation(report)
    }
}

/// Convenience result alias for TenorQuant front-door workflows.
pub type Result<T> = std::result::Result<T, Error>;
