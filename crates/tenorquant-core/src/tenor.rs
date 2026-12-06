//! Standard tenor notation and calendar-month arithmetic.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{Date, Error, Result};

/// A standard duration or named settlement/IMM tenor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tenor {
    /// A number of calendar days.
    Days(i32),
    /// A number of seven-day weeks.
    Weeks(i32),
    /// A number of calendar months.
    Months(i32),
    /// A number of twelve-month years.
    Years(i32),
    /// Overnight; settlement details belong to market reference data.
    Overnight,
    /// Tom/next; settlement details belong to market reference data.
    TomorrowNext,
    /// Spot/next; settlement details belong to market reference data.
    SpotNext,
    /// A positive number of quarterly IMM steps.
    Imm(u32),
}

impl Tenor {
    /// Adds a duration to `date`.
    ///
    /// # Errors
    ///
    /// Returns an error for date overflow, a zero IMM count, or ON/TN/SN, whose business-day and
    /// spot-lag meaning must come from an explicit market convention.
    pub fn add_to(self, date: Date) -> Result<Date> {
        match self {
            Self::Days(days) => date.add_days(days),
            Self::Weeks(weeks) => {
                let days = weeks.checked_mul(7).ok_or(Error::DateOutOfRange)?;
                date.add_days(days)
            }
            Self::Months(months) => date.add_months(months),
            Self::Years(years) => {
                let months = years.checked_mul(12).ok_or(Error::DateOutOfRange)?;
                date.add_months(months)
            }
            Self::Imm(count) => {
                if count == 0 {
                    return Err(Error::InvalidTenor("IMM count must be positive".into()));
                }
                let mut result = date.next_imm()?;
                for _ in 1..count {
                    result = result.next_imm()?;
                }
                Ok(result)
            }
            Self::Overnight | Self::TomorrowNext | Self::SpotNext => Err(Error::InvalidTenor(
                format!("{self} requires a calendar and spot-lag convention"),
            )),
        }
    }
}

impl fmt::Display for Tenor {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Days(value) => write!(formatter, "{value}D"),
            Self::Weeks(value) => write!(formatter, "{value}W"),
            Self::Months(value) => write!(formatter, "{value}M"),
            Self::Years(value) => write!(formatter, "{value}Y"),
            Self::Overnight => formatter.write_str("ON"),
            Self::TomorrowNext => formatter.write_str("TN"),
            Self::SpotNext => formatter.write_str("SN"),
            Self::Imm(value) => write!(formatter, "IMM{value}"),
        }
    }
}

impl FromStr for Tenor {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        match value {
            "ON" => return Ok(Self::Overnight),
            "TN" => return Ok(Self::TomorrowNext),
            "SN" => return Ok(Self::SpotNext),
            _ => {}
        }
        if let Some(count) = value.strip_prefix("IMM") {
            let count = count
                .parse::<u32>()
                .map_err(|_| Error::InvalidTenor(value.into()))?;
            if count == 0 {
                return Err(Error::InvalidTenor(value.into()));
            }
            return Ok(Self::Imm(count));
        }
        let split = value
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .ok_or_else(|| Error::InvalidTenor(value.into()))?;
        let (number, unit) = value.split_at(split);
        let count = number
            .parse::<i32>()
            .map_err(|_| Error::InvalidTenor(value.into()))?;
        match unit {
            "D" => Ok(Self::Days(count)),
            "W" => Ok(Self::Weeks(count)),
            "M" => Ok(Self::Months(count)),
            "Y" => Ok(Self::Years(count)),
            _ => Err(Error::InvalidTenor(value.into())),
        }
    }
}

impl Serialize for Tenor {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Tenor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        value.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for Tenor {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Tenor".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "description": "A tenor such as 5D, 2W, 6M, 5Y, ON, TN, SN, or IMM2."
        })
    }
}
