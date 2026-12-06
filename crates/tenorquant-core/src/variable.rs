//! Independent-variable identifiers used by differentiated values.

use std::fmt;

use crate::{Error, Result};

/// The stable identifier of an independent variable in a derivative calculation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VariableId(String);

impl VariableId {
    /// Creates an identifier from non-empty text without surrounding whitespace.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidIdentifier`] when `value` is empty, whitespace-only, or has leading
    /// or trailing whitespace.
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        if value.is_empty() || value.trim() != value {
            return Err(Error::InvalidIdentifier(value));
        }
        Ok(Self(value))
    }

    /// Returns the identifier's text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for VariableId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}
