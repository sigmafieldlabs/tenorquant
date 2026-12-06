//! Currency codes without embedded reference-data facts.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{Error, Result};

/// A three-letter currency or market-currency code, such as USD or CNH.
///
/// This type checks only the code's form. Recognised currencies, minor units, and other facts live
/// in versioned reference data.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Currency {
    code: [u8; 3],
}

impl Currency {
    /// Creates a currency code from exactly three upper-case ASCII letters.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidCurrency`] when the text has another form.
    pub fn new(code: &str) -> Result<Self> {
        match code.as_bytes() {
            &[first, second, third]
                if [first, second, third].iter().all(u8::is_ascii_uppercase) =>
            {
                Ok(Self {
                    code: [first, second, third],
                })
            }
            _ => Err(Error::InvalidCurrency(code.to_owned())),
        }
    }

    /// Returns the three-letter code.
    pub fn code(self) -> String {
        String::from_utf8_lossy(&self.code).into_owned()
    }
}

impl FromStr for Currency {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        Self::new(value)
    }
}

impl fmt::Display for Currency {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.code())
    }
}

impl fmt::Debug for Currency {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("Currency")
            .field(&self.code())
            .finish()
    }
}

impl Serialize for Currency {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.code())
    }
}

impl<'de> Deserialize<'de> for Currency {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::new(&value).map_err(serde::de::Error::custom)
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for Currency {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Currency".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "pattern": "^[A-Z]{3}$",
            "description": "A three-letter currency or market-currency code."
        })
    }
}
