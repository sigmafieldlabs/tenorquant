//! Civil dates in the proleptic Gregorian calendar.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{Error, Result};

/// A day of the week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Weekday {
    /// Monday.
    Monday,
    /// Tuesday.
    Tuesday,
    /// Wednesday.
    Wednesday,
    /// Thursday.
    Thursday,
    /// Friday.
    Friday,
    /// Saturday.
    Saturday,
    /// Sunday.
    Sunday,
}

impl Weekday {
    /// Every weekday, Monday first.
    pub const ALL: [Self; 7] = [
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];

    /// The zero-based position, Monday through Sunday.
    pub fn index(self) -> usize {
        self as usize
    }
}

/// A calendar date stored as days since 1970-01-01.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Date(i32);

const MIN_DAYS: i32 = -719_162;
const MAX_DAYS: i32 = 2_932_896;

impl Date {
    /// The earliest supported date, 0001-01-01.
    pub const MIN: Self = Self(MIN_DAYS);
    /// The latest supported date, 9999-12-31.
    pub const MAX: Self = Self(MAX_DAYS);
    /// Unix epoch day zero, 1970-01-01.
    pub const EPOCH: Self = Self(0);

    /// Creates a date from a year, month (1–12), and day of month.
    ///
    /// # Errors
    ///
    /// Returns an error for an impossible or out-of-range civil date.
    pub fn from_ymd(year: i32, month: u32, day: u32) -> Result<Self> {
        if !(1..=9999).contains(&year) {
            return Err(Error::InvalidDate(format!(
                "year {year} is outside 1 to 9999"
            )));
        }
        let last = days_in_month(year, month)?;
        if day == 0 || day > last {
            return Err(Error::InvalidDate(format!(
                "{year:04}-{month:02} has {last} days, so day {day} does not exist"
            )));
        }
        Ok(Self(days_from_civil(year, month, day)))
    }

    /// Creates a date from its serial day number.
    ///
    /// # Errors
    ///
    /// Returns [`Error::DateOutOfRange`] when the number is unsupported.
    pub fn from_days_since_epoch(days: i32) -> Result<Self> {
        if (MIN_DAYS..=MAX_DAYS).contains(&days) {
            Ok(Self(days))
        } else {
            Err(Error::DateOutOfRange)
        }
    }

    /// Returns the serial day number.
    pub fn days_since_epoch(self) -> i32 {
        self.0
    }

    /// Returns year, month, and day of month.
    pub fn ymd(self) -> (i32, u32, u32) {
        civil_from_days(self.0)
    }

    /// Returns the year.
    pub fn year(self) -> i32 {
        self.ymd().0
    }

    /// Returns the month from 1 to 12.
    pub fn month(self) -> u32 {
        self.ymd().1
    }

    /// Returns the day of month.
    pub fn day(self) -> u32 {
        self.ymd().2
    }

    /// Returns the weekday.
    ///
    /// # Errors
    ///
    /// Returns an error if the internal serial date cannot map to a weekday.
    pub fn weekday(self) -> Result<Weekday> {
        self.weekday_checked()
    }

    /// Returns the weekday, or an error if the internal index is invalid.
    pub fn weekday_checked(self) -> Result<Weekday> {
        let index = (self.0 + 3).rem_euclid(7) as usize;
        Weekday::ALL
            .get(index)
            .copied()
            .ok_or_else(|| Error::InvalidDate("weekday index is outside 0 to 6".into()))
    }

    /// Returns the number of days from `self` to `other`.
    pub fn days_until(self, other: Self) -> i32 {
        other.0 - self.0
    }

    /// Adds calendar days with checked range handling.
    ///
    /// # Errors
    ///
    /// Returns [`Error::DateOutOfRange`] on overflow or an unsupported result.
    pub fn add_days(self, days: i32) -> Result<Self> {
        let total = self.0.checked_add(days).ok_or(Error::DateOutOfRange)?;
        Self::from_days_since_epoch(total)
    }

    /// Adds months and clamps the day to the destination month end.
    ///
    /// # Errors
    ///
    /// Returns an error when the result is outside the supported range.
    pub fn add_months(self, months: i32) -> Result<Self> {
        let (year, month, day) = self.ymd();
        let index = i64::from(year) * 12 + i64::from(month) - 1 + i64::from(months);
        let new_year = i32::try_from(index.div_euclid(12)).map_err(|_| Error::DateOutOfRange)?;
        let new_month = (index.rem_euclid(12) + 1) as u32;
        if !(1..=9999).contains(&new_year) {
            return Err(Error::DateOutOfRange);
        }
        Self::from_ymd(
            new_year,
            new_month,
            day.min(days_in_month(new_year, new_month)?),
        )
    }

    /// Returns the final day of this date's month.
    ///
    /// # Errors
    ///
    /// Propagates an invalid internal civil date.
    pub fn end_of_month(self) -> Result<Self> {
        let (year, month, _) = self.ymd();
        Self::from_ymd(year, month, days_in_month(year, month)?)
    }

    /// Returns the third Wednesday of a month, the quarterly IMM weekday.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid month.
    pub fn third_wednesday(year: i32, month: u32) -> Result<Self> {
        Self::nth_weekday(year, month, Weekday::Wednesday, 3)
    }

    /// Returns the `nth` weekday of a month (1–5).
    ///
    /// # Errors
    ///
    /// Returns an error when the month, ordinal, or resulting date is invalid.
    pub fn nth_weekday(year: i32, month: u32, weekday: Weekday, nth: u32) -> Result<Self> {
        if !(1..=5).contains(&nth) {
            return Err(Error::InvalidDate(format!(
                "weekday ordinal {nth} is outside 1 to 5"
            )));
        }
        let first = Self::from_ymd(year, month, 1)?;
        let offset = (7 + weekday.index() - first.weekday_checked()?.index()) % 7;
        let day = 1 + u32::try_from(offset).map_err(|_| Error::DateOutOfRange)? + (nth - 1) * 7;
        Self::from_ymd(year, month, day)
    }

    /// Returns the final `weekday` of a month.
    ///
    /// # Errors
    ///
    /// Propagates invalid-date errors.
    pub fn last_weekday(year: i32, month: u32, weekday: Weekday) -> Result<Self> {
        let last = Self::from_ymd(year, month, days_in_month(year, month)?)?;
        let offset = (7 + last.weekday_checked()?.index() - weekday.index()) % 7;
        last.add_days(-i32::try_from(offset).map_err(|_| Error::DateOutOfRange)?)
    }

    /// Returns the first quarterly IMM date strictly after this date.
    ///
    /// # Errors
    ///
    /// Propagates date arithmetic errors.
    pub fn next_imm(self) -> Result<Self> {
        for month_offset in 0..12 {
            let candidate_month = self.add_months(month_offset)?;
            let (year, month, _) = candidate_month.ymd();
            if matches!(month, 3 | 6 | 9 | 12) {
                let imm = Self::third_wednesday(year, month)?;
                if imm > self {
                    return Ok(imm);
                }
            }
        }
        Err(Error::DateOutOfRange)
    }

    /// Returns Easter Sunday using the Gregorian computus.
    ///
    /// # Errors
    ///
    /// Propagates invalid-year errors.
    pub fn easter_sunday(year: i32) -> Result<Self> {
        let a = year.rem_euclid(19);
        let b = year / 100;
        let c = year % 100;
        let d = b / 4;
        let e = b % 4;
        let f = (b + 8) / 25;
        let g = (b - f + 1) / 3;
        let h = (19 * a + b - d - g + 15).rem_euclid(30);
        let i = c / 4;
        let k = c % 4;
        let l = (32 + 2 * e + 2 * i - h - k).rem_euclid(7);
        let m = (a + 11 * h + 22 * l) / 451;
        let month = (h + l - 7 * m + 114) / 31;
        let day = (h + l - 7 * m + 114) % 31 + 1;
        Self::from_ymd(
            year,
            u32::try_from(month).map_err(|_| Error::DateOutOfRange)?,
            u32::try_from(day).map_err(|_| Error::DateOutOfRange)?,
        )
    }
}

/// Whether a Gregorian year is a leap year.
pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Returns the number of days in a month.
///
/// # Errors
///
/// Returns an error when `month` is outside 1–12.
pub fn days_in_month(year: i32, month: u32) -> Result<u32> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Ok(31),
        4 | 6 | 9 | 11 => Ok(30),
        2 if is_leap_year(year) => Ok(29),
        2 => Ok(28),
        _ => Err(Error::InvalidDate(format!(
            "month {month} is outside 1 to 12"
        ))),
    }
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i32 {
    let adjusted_year = if month <= 2 { year - 1 } else { year };
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    let month_prime = month as i32 + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + day as i32 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(days: i32) -> (i32, u32, u32) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    let year = year_of_era + era * 400 + i32::from(month <= 2);
    (year, month as u32, day as u32)
}

impl fmt::Display for Date {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = self.ymd();
        write!(formatter, "{year:04}-{month:02}-{day:02}")
    }
}

impl fmt::Debug for Date {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("Date")
            .field(&self.to_string())
            .finish()
    }
}

impl FromStr for Date {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        let bytes = value.as_bytes();
        let well_formed = bytes.len() == 10
            && bytes.get(4) == Some(&b'-')
            && bytes.get(7) == Some(&b'-')
            && bytes
                .iter()
                .enumerate()
                .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit());
        if !well_formed {
            return Err(Error::InvalidDate(format!(
                "{value:?} is not in the form YYYY-MM-DD"
            )));
        }
        let number = |start: usize, end: usize| -> Result<u32> {
            let slice = value
                .get(start..end)
                .ok_or_else(|| Error::InvalidDate(value.into()))?;
            slice
                .parse::<u32>()
                .map_err(|_| Error::InvalidDate(value.into()))
        };
        Self::from_ymd(number(0, 4)? as i32, number(5, 7)?, number(8, 10)?)
    }
}

impl Serialize for Date {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Date {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        value.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for Date {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Date".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "format": "date",
            "description": "A proleptic Gregorian date in ISO 8601 YYYY-MM-DD form."
        })
    }
}
