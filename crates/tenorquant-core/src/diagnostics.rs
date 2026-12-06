//! Explicit operational logging and deterministic calculation diagnostics.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{Result, StrongId};

/// The severity of a diagnostic returned with a calculation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Information that does not prevent use of the result.
    Info,
    /// A condition the caller should review.
    Warning,
    /// A condition that prevented a valid result.
    Error,
}

/// The threshold for operational log messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    /// Detailed development information.
    Debug,
    /// Normal operational information.
    Info,
    /// A potentially problematic condition.
    Warning,
    /// An operational failure.
    Error,
}

/// The stable code of a diagnostic kind.
pub type DiagnosticCode = StrongId<DiagnosticCodeTag>;

/// The type tag for [`DiagnosticCode`].
#[derive(Debug)]
pub struct DiagnosticCodeTag;

/// One finding returned as part of a calculation result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Diagnostic {
    /// The finding's severity.
    pub severity: Severity,
    /// Its stable, machine-readable code.
    pub code: DiagnosticCode,
    /// A plain-language explanation.
    pub message: String,
    /// Optional field, instrument, or market-object context.
    pub context: Option<String>,
}

impl Diagnostic {
    /// Creates a diagnostic.
    pub fn new(
        severity: Severity,
        code: DiagnosticCode,
        message: impl Into<String>,
        context: Option<String>,
    ) -> Self {
        Self {
            severity,
            code,
            message: message.into(),
            context,
        }
    }
}

/// Diagnostics in the order in which they were raised.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Diagnostics {
    entries: Vec<Diagnostic>,
}

impl Diagnostics {
    /// Creates an empty collection.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends one finding.
    pub fn add(&mut self, diagnostic: Diagnostic) {
        self.entries.push(diagnostic);
    }

    /// Appends all findings from `other` in their existing order.
    pub fn append(&mut self, other: &Self) {
        self.entries.extend(other.entries.iter().cloned());
    }

    /// Returns the findings in insertion order.
    pub fn entries(&self) -> &[Diagnostic] {
        &self.entries
    }

    /// Whether no findings were recorded.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether any finding is an error.
    pub fn has_errors(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.severity == Severity::Error)
    }

    /// Whether any finding is a warning.
    pub fn has_warnings(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.severity == Severity::Warning)
    }
}

type LogSink = dyn Fn(LogLevel, &str) + Send + Sync;

/// A caller-provided operational logger. The default logger is silent.
#[derive(Clone, Default)]
pub struct Logger {
    sink: Option<Arc<LogSink>>,
    threshold: Option<LogLevel>,
}

impl Logger {
    /// Creates a logger that sends messages at or above `threshold` to `sink`.
    pub fn with_sink(
        threshold: LogLevel,
        sink: impl Fn(LogLevel, &str) + Send + Sync + 'static,
    ) -> Self {
        Self {
            sink: Some(Arc::new(sink)),
            threshold: Some(threshold),
        }
    }

    /// Whether a message at `level` would be sent.
    pub fn enabled(&self, level: LogLevel) -> bool {
        self.sink.is_some() && self.threshold.is_some_and(|threshold| level >= threshold)
    }

    /// Sends a message when its level passes the configured threshold.
    pub fn log(&self, level: LogLevel, message: &str) {
        if self.enabled(level)
            && let Some(sink) = &self.sink
        {
            sink(level, message);
        }
    }
}

/// Creates a diagnostic code from canonical text.
///
/// # Errors
///
/// Propagates invalid-identifier errors.
pub fn diagnostic_code(value: &str) -> Result<DiagnosticCode> {
    DiagnosticCode::new(value)
}
