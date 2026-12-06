//! Strongly typed, canonical text identifiers.

use std::fmt;
use std::marker::PhantomData;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{Error, Result};

/// Text whose meaning is identified by the zero-sized `Tag` type.
pub struct StrongId<Tag> {
    value: String,
    marker: PhantomData<fn() -> Tag>,
}

impl<Tag> Clone for StrongId<Tag> {
    fn clone(&self) -> Self {
        Self {
            value: self.value.clone(),
            marker: PhantomData,
        }
    }
}

impl<Tag> PartialEq for StrongId<Tag> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<Tag> Eq for StrongId<Tag> {}

impl<Tag> PartialOrd for StrongId<Tag> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl<Tag> Ord for StrongId<Tag> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.value.cmp(&other.value)
    }
}

impl<Tag> std::hash::Hash for StrongId<Tag> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.value.hash(state);
    }
}

impl<Tag> StrongId<Tag> {
    /// Creates an identifier from non-empty text without surrounding whitespace.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidIdentifier`] for empty, whitespace-only, or non-canonical text.
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        if value.is_empty() || value.trim() != value {
            return Err(Error::InvalidIdentifier(value));
        }
        Ok(Self {
            value,
            marker: PhantomData,
        })
    }

    /// Returns the identifier's text.
    pub fn as_str(&self) -> &str {
        &self.value
    }
}

impl<Tag> FromStr for StrongId<Tag> {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        Self::new(value)
    }
}

impl<Tag> fmt::Display for StrongId<Tag> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.value)
    }
}

impl<Tag> fmt::Debug for StrongId<Tag> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("StrongId")
            .field(&self.value)
            .finish()
    }
}

impl<Tag> Serialize for StrongId<Tag> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.value)
    }
}

impl<'de, Tag> Deserialize<'de> for StrongId<Tag> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

#[cfg(feature = "schema")]
impl<Tag> schemars::JsonSchema for StrongId<Tag> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "StrongId".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "minLength": 1,
            "description": "Canonical non-empty identifier text without surrounding whitespace."
        })
    }
}
