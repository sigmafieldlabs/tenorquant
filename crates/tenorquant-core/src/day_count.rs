//! Day-count fractions with explicit schedule and calendar context.

use serde::{Deserialize, Serialize};

use crate::{Calendar, Date, Error, Result, Schedule, is_leap_year};

/// Optional context required by schedule- and calendar-dependent day counts.
#[derive(Debug, Clone, Copy, Default)]
pub struct DayCountContext<'a> {
    /// The notional regular schedule used by Act/Act ICMA.
    pub schedule: Option<&'a Schedule>,
    /// The business calendar used by Bus/252.
    pub calendar: Option<&'a Calendar>,
}

/// A supported accrual day-count convention.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DayCount {
    /// Actual days divided by 360.
    #[serde(rename = "act_360")]
    Act360,
    /// Actual days divided by 365, fixed.
    #[serde(rename = "act_365_f")]
    Act365F,
    /// Actual days divided by 366 when the period contains 29 February, otherwise 365.
    #[serde(rename = "act_365_l")]
    Act365L,
    /// Actual/actual, split at calendar-year boundaries.
    ActActIsda,
    /// Actual/actual using the notional regular ICMA reference periods.
    ActActIcma,
    /// US 30/360 bond basis.
    Thirty360BondBasis,
    /// 30E/360 with both day-of-month values capped at 30.
    ThirtyE360,
    /// Eurobond 30E/360 with both day-of-month values capped at 30, including February month end.
    Thirty360Eurobond,
    /// 30E/360 ISDA, including February month-end treatment.
    ThirtyE360Isda,
    /// One whole year per accrual period.
    OneOne,
    /// Business days divided by 252.
    Bus252,
}

impl DayCount {
    /// Computes the signed year fraction from `start` to `end` without a termination-date exception.
    ///
    /// # Errors
    ///
    /// Returns an error when ICMA schedule or Bus/252 calendar context is missing or inconsistent.
    pub fn year_fraction(
        self,
        start: Date,
        end: Date,
        context: DayCountContext<'_>,
    ) -> Result<f64> {
        self.year_fraction_with_termination(start, end, None, context)
    }

    /// Computes the signed year fraction with an explicit contractual termination date.
    ///
    /// Under 30E/360 ISDA, February month-end dates are normally capped at 30, but `end` is left
    /// unchanged when it equals `termination_date` and is February month end. Eurobond and other
    /// day counts do not use that exception.
    ///
    /// # Errors
    ///
    /// Returns an error when ICMA schedule or Bus/252 calendar context is missing or inconsistent.
    pub fn year_fraction_with_termination(
        self,
        start: Date,
        end: Date,
        termination_date: Option<Date>,
        context: DayCountContext<'_>,
    ) -> Result<f64> {
        if start == end {
            return Ok(0.0);
        }
        if end < start {
            return Ok(-self.year_fraction_with_termination(
                end,
                start,
                termination_date,
                context,
            )?);
        }
        let days = f64::from(start.days_until(end));
        match self {
            Self::Act360 => Ok(days / 360.0),
            Self::Act365F => Ok(days / 365.0),
            Self::Act365L => {
                let denominator = if contains_leap_day(start, end)? {
                    366.0
                } else {
                    365.0
                };
                Ok(days / denominator)
            }
            Self::ActActIsda => actual_actual_isda(start, end),
            Self::ActActIcma => actual_actual_icma(start, end, context.schedule),
            Self::Thirty360BondBasis => {
                Ok(f64::from(thirty_360(start, end, true, false, termination_date)?) / 360.0)
            }
            Self::ThirtyE360 | Self::Thirty360Eurobond => {
                Ok(f64::from(thirty_360(start, end, false, false, termination_date)?) / 360.0)
            }
            Self::ThirtyE360Isda => {
                Ok(f64::from(thirty_360(start, end, false, true, termination_date)?) / 360.0)
            }
            Self::OneOne => Ok(1.0),
            Self::Bus252 => {
                let calendar = context
                    .calendar
                    .ok_or_else(|| Error::InvalidDayCount("Bus/252 requires a calendar".into()))?;
                Ok(f64::from(calendar.business_days_between(start, end)?) / 252.0)
            }
        }
    }
}

fn actual_actual_isda(start: Date, end: Date) -> Result<f64> {
    if start.year() == end.year() {
        return Ok(f64::from(start.days_until(end)) / days_in_year(start.year()));
    }
    let next_year = Date::from_ymd(start.year() + 1, 1, 1)?;
    let end_year = Date::from_ymd(end.year(), 1, 1)?;
    let first = f64::from(start.days_until(next_year)) / days_in_year(start.year());
    let middle = end.year() - start.year() - 1;
    let last = f64::from(end_year.days_until(end)) / days_in_year(end.year());
    Ok(first + f64::from(middle) + last)
}

fn actual_actual_icma(start: Date, end: Date, schedule: Option<&Schedule>) -> Result<f64> {
    let schedule = schedule
        .ok_or_else(|| Error::InvalidDayCount("Act/Act ICMA requires a schedule".into()))?;
    let mut fraction = 0.0;
    let mut covered = false;
    for period in schedule.periods() {
        let period_start = period.unadjusted_start.max(start);
        let period_end = period.unadjusted_end.min(end);
        if period_start >= period_end {
            continue;
        }
        covered = true;
        let reference_days = period.reference_start.days_until(period.reference_end);
        if reference_days <= 0 {
            return Err(Error::InvalidDayCount(
                "an ICMA reference period is not positive".into(),
            ));
        }
        let days = period_start.days_until(period_end);
        fraction +=
            f64::from(days) / (f64::from(reference_days) * schedule.frequency().periods_per_year());
    }
    if covered {
        Ok(fraction)
    } else {
        Err(Error::InvalidDayCount(
            "the requested period does not overlap the ICMA schedule".into(),
        ))
    }
}

fn thirty_360(
    start: Date,
    end: Date,
    bond_basis: bool,
    isda: bool,
    termination_date: Option<Date>,
) -> Result<i32> {
    let (_, start_month, mut start_day) = start.ymd();
    let (_, end_month, mut end_day) = end.ymd();
    if bond_basis {
        start_day = start_day.min(30);
        if start_day == 30 {
            end_day = end_day.min(30);
        }
    } else if isda {
        if is_february_end(start)? || start_day == 31 {
            start_day = 30;
        }
        if (is_february_end(end)? && termination_date != Some(end)) || end_day == 31 {
            end_day = 30;
        }
    } else {
        start_day = start_day.min(30);
        end_day = end_day.min(30);
    }
    let years = end.year() - start.year();
    let months = i32::try_from(end_month).map_err(|_| Error::DateOutOfRange)?
        - i32::try_from(start_month).map_err(|_| Error::DateOutOfRange)?;
    let days = i32::try_from(end_day).map_err(|_| Error::DateOutOfRange)?
        - i32::try_from(start_day).map_err(|_| Error::DateOutOfRange)?;
    Ok(360 * years + 30 * months + days)
}

fn is_february_end(date: Date) -> Result<bool> {
    Ok(date.month() == 2 && date.day() == date.end_of_month()?.day())
}

fn contains_leap_day(start: Date, end: Date) -> Result<bool> {
    for year in start.year()..=end.year() {
        if is_leap_year(year) {
            let leap = Date::from_ymd(year, 2, 29)?;
            if start < leap && leap <= end {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn days_in_year(year: i32) -> f64 {
    if is_leap_year(year) { 366.0 } else { 365.0 }
}
