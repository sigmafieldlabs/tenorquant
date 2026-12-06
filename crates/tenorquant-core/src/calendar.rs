//! Immutable business-day calendars and adjustment conventions.

use std::collections::BTreeSet;

use serde::{Deserialize, Deserializer, Serialize};

use crate::{Date, Error, Result, StrongId, Weekday};

/// The stable identifier of a calendar.
pub type CalendarId = StrongId<CalendarIdTag>;

/// The type tag for [`CalendarId`].
#[derive(Debug)]
pub struct CalendarIdTag;

/// How a date is moved when it is not a business day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum BusinessDayConvention {
    /// Leave the date unchanged.
    Unadjusted,
    /// Move to the next business day.
    Following,
    /// Move forward unless that crosses a month boundary; otherwise move backward.
    ModifiedFollowing,
    /// Move to the previous business day.
    Preceding,
    /// Move backward unless that crosses a month boundary; otherwise move forward.
    ModifiedPreceding,
}

impl Default for BusinessDayConvention {
    fn default() -> Self {
        Self::Unadjusted
    }
}

/// How a fixed-date holiday is observed at a weekend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum WeekendSubstitution {
    /// The holiday remains on its calendar date.
    None,
    /// Saturday and Sunday are observed on the following Monday.
    FollowingMonday,
    /// Saturday is observed on Friday and Sunday on Monday.
    FridayMonday,
    /// Saturday remains unadjusted and Sunday is observed on the following Monday.
    SundayToMonday,
}

/// The ordinal of a weekday within a month.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum NthWeekday {
    /// First occurrence.
    First,
    /// Second occurrence.
    Second,
    /// Third occurrence.
    Third,
    /// Fourth occurrence.
    Fourth,
    /// Last occurrence.
    Last,
}

/// A recurring holiday rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HolidayRule {
    /// A fixed annual date with optional weekend observance.
    Fixed {
        /// Month from 1 to 12.
        month: u32,
        /// Day of month.
        day: u32,
        /// Weekend observance rule.
        substitution: WeekendSubstitution,
    },
    /// Two consecutive fixed dates (such as Christmas and Boxing Day) whose weekend collisions
    /// roll onto the following Monday and Tuesday.
    ConsecutiveFixed {
        /// Month from 1 to 12.
        month: u32,
        /// First day of month.
        first_day: u32,
        /// Immediately following day of month (`first_day + 1`).
        second_day: u32,
    },
    /// An ordinal weekday of a month.
    NthWeekday {
        /// Month from 1 to 12.
        month: u32,
        /// Weekday to find.
        weekday: Weekday,
        /// Its ordinal, including last.
        nth: NthWeekday,
    },
    /// The final weekday of a month.
    LastWeekday {
        /// Month from 1 to 12.
        month: u32,
        /// Weekday to find.
        weekday: Weekday,
    },
    /// The unique occurrence of `weekday` within an inclusive seven-day window `[start_day, end_day]`.
    WeekdayInRange {
        /// Month from 1 to 12.
        month: u32,
        /// First candidate day of month.
        start_day: u32,
        /// Last candidate day of month (`start_day <= end_day` and `end_day - start_day < 7`).
        end_day: u32,
        /// Weekday to find.
        weekday: Weekday,
    },
    /// A date relative to Easter Sunday.
    EasterRelative {
        /// Days before or after Easter Sunday.
        offset_days: i32,
    },
}

/// Inclusive dates for which a generated calendar's holiday data is authoritative.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CalendarCoverage {
    /// First covered date.
    pub start: Date,
    /// Last covered date.
    pub end: Date,
}

impl CalendarCoverage {
    /// Creates an inclusive coverage interval.
    ///
    /// # Errors
    ///
    /// Returns an error when `start` is after `end`.
    pub fn new(start: Date, end: Date) -> Result<Self> {
        if start > end {
            return Err(Error::InvalidCalendar(
                "calendar coverage start must not follow its end".into(),
            ));
        }
        Ok(Self { start, end })
    }

    /// Whether `date` lies inside the covered interval.
    pub fn contains(self, date: Date) -> bool {
        self.start <= date && date <= self.end
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
enum JoinKind {
    UnionHolidays,
    IntersectionHolidays,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
struct JointCalendar {
    kind: JoinKind,
    calendars: Vec<Calendar>,
}

/// An immutable calendar built from weekend rules, recurring holidays, and explicit exceptions.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Calendar {
    id: CalendarId,
    weekend: BTreeSet<Weekday>,
    rules: Vec<HolidayRule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rules_from_year: Option<i32>,
    additions: BTreeSet<Date>,
    removals: BTreeSet<Date>,
    joint: Option<JointCalendar>,
    #[serde(skip_serializing_if = "Option::is_none")]
    coverage: Option<CalendarCoverage>,
}

#[derive(Deserialize)]
struct CalendarFields {
    id: CalendarId,
    weekend: BTreeSet<Weekday>,
    rules: Vec<HolidayRule>,
    #[serde(default)]
    rules_from_year: Option<i32>,
    additions: BTreeSet<Date>,
    removals: BTreeSet<Date>,
    joint: Option<JointCalendar>,
    #[serde(default)]
    coverage: Option<CalendarCoverage>,
}

impl<'de> Deserialize<'de> for Calendar {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let fields = CalendarFields::deserialize(deserializer)?;
        let calendar = Self {
            id: fields.id,
            weekend: fields.weekend,
            rules: fields.rules,
            rules_from_year: fields.rules_from_year,
            additions: fields.additions,
            removals: fields.removals,
            joint: fields.joint,
            coverage: fields.coverage,
        };
        calendar.validate().map_err(serde::de::Error::custom)?;
        Ok(calendar)
    }
}

impl Calendar {
    /// Creates a rule-based calendar with no recurring or explicit holidays.
    ///
    /// # Errors
    ///
    /// Returns an error if every weekday is marked as a weekend day.
    pub fn new(id: CalendarId, weekend: impl IntoIterator<Item = Weekday>) -> Result<Self> {
        let calendar = Self {
            id,
            weekend: weekend.into_iter().collect(),
            rules: Vec::new(),
            rules_from_year: None,
            additions: BTreeSet::new(),
            removals: BTreeSet::new(),
            joint: None,
            coverage: None,
        };
        calendar.validate()?;
        Ok(calendar)
    }

    /// Creates a weekends-only Saturday/Sunday calendar.
    ///
    /// # Errors
    ///
    /// Propagates calendar validation errors.
    pub fn weekends_only(id: CalendarId) -> Result<Self> {
        Self::new(id, [Weekday::Saturday, Weekday::Sunday])
    }

    /// Creates a calendar that is open only on days on which every component is open.
    ///
    /// This is the union of component holidays and is normally used for joint settlement.
    pub fn union_holidays(id: CalendarId, calendars: Vec<Self>) -> Self {
        Self::joint(id, JoinKind::UnionHolidays, calendars)
    }

    /// Creates a calendar that is open when at least one component is open.
    ///
    /// This is the intersection of component holidays.
    pub fn intersection_holidays(id: CalendarId, calendars: Vec<Self>) -> Self {
        Self::joint(id, JoinKind::IntersectionHolidays, calendars)
    }

    fn joint(id: CalendarId, kind: JoinKind, calendars: Vec<Self>) -> Self {
        Self {
            id,
            weekend: BTreeSet::new(),
            rules: Vec::new(),
            rules_from_year: None,
            additions: BTreeSet::new(),
            removals: BTreeSet::new(),
            joint: Some(JointCalendar { kind, calendars }),
            coverage: None,
        }
    }

    /// Returns the calendar identifier.
    pub fn id(&self) -> &CalendarId {
        &self.id
    }

    /// Returns authoritative holiday-data coverage, when declared directly on this calendar.
    pub fn coverage(&self) -> Option<CalendarCoverage> {
        self.coverage
    }

    /// Returns effective authoritative coverage, intersecting component coverages on joint
    /// calendars when present.
    pub fn effective_coverage(&self) -> Option<CalendarCoverage> {
        if let Some(joint) = &self.joint {
            let mut combined: Option<CalendarCoverage> = None;
            for component in &joint.calendars {
                if let Some(cov) = component.effective_coverage() {
                    combined = Some(match combined {
                        None => cov,
                        Some(prev) => {
                            let start = prev.start.max(cov.start);
                            let end = prev.end.min(cov.end);
                            CalendarCoverage { start, end }
                        }
                    });
                }
            }
            return combined;
        }
        self.coverage
    }

    /// Whether statutory recurrence rules back this calendar beyond generated exception ranges.
    pub fn has_recurring_rules(&self) -> bool {
        if let Some(joint) = &self.joint {
            return !joint.calendars.is_empty()
                && joint.calendars.iter().all(Self::has_recurring_rules);
        }
        !self.rules.is_empty()
    }

    /// Declares inclusive authoritative holiday-data coverage.
    ///
    /// # Errors
    ///
    /// Returns an error for a joint calendar; coverage belongs to concrete generated calendars.
    pub fn with_coverage(mut self, coverage: CalendarCoverage) -> Result<Self> {
        self.ensure_rule_calendar()?;
        self.coverage = Some(coverage);
        Ok(self)
    }

    /// Checks `date` against declared coverage, including every component of a joint calendar.
    ///
    /// # Errors
    ///
    /// Returns an error naming the calendar and its inclusive coverage interval when `date` is
    /// outside it.
    pub fn validate_coverage(&self, date: Date) -> Result<()> {
        if let Some(joint) = &self.joint {
            for component in &joint.calendars {
                component.validate_coverage(date)?;
            }
            return Ok(());
        }
        if let Some(coverage) = self.coverage
            && !coverage.contains(date)
        {
            return Err(Error::InvalidCalendar(format!(
                "date {date} is outside calendar {} coverage {} to {}",
                self.id, coverage.start, coverage.end
            )));
        }
        Ok(())
    }

    pub(crate) fn collect_out_of_coverage<'a>(
        &'a self,
        date: Date,
        out: &mut Vec<(&'a CalendarId, CalendarCoverage, bool)>,
    ) {
        if let Some(joint) = &self.joint {
            for component in &joint.calendars {
                component.collect_out_of_coverage(date, out);
            }
            return;
        }
        if let Some(coverage) = self.coverage
            && !coverage.contains(date)
        {
            let rules_active = !self.rules.is_empty()
                && self
                    .rules_from_year
                    .is_none_or(|start| date.year() >= start);
            out.push((&self.id, coverage, rules_active));
        }
    }

    /// First year on which recurring statutory rules apply, when bounded.
    pub fn rules_from_year(&self) -> Option<i32> {
        self.rules_from_year
    }

    /// Restricts recurring statutory rules to years `>= year` so modern legislative holiday schedules
    /// extend forward indefinitely without altering pre-enactment historical eras.
    ///
    /// # Errors
    ///
    /// Returns an error when called on a joint calendar.
    pub fn with_rules_from_year(mut self, year: i32) -> Result<Self> {
        self.ensure_rule_calendar()?;
        self.rules_from_year = Some(year);
        Ok(self)
    }

    /// Returns recurring holiday rules.
    pub fn rules(&self) -> &[HolidayRule] {
        &self.rules
    }

    /// Returns explicit holiday additions in date order.
    pub fn additions(&self) -> &BTreeSet<Date> {
        &self.additions
    }

    /// Returns explicit rule-holiday removals in date order.
    pub fn removals(&self) -> &BTreeSet<Date> {
        &self.removals
    }

    /// Returns a new calendar with `rule` appended.
    ///
    /// # Errors
    ///
    /// Returns an error when called on a joint calendar or if `rule` is invalid.
    pub fn with_rule(mut self, rule: HolidayRule) -> Result<Self> {
        self.ensure_rule_calendar()?;
        validate_rule(&rule)?;
        self.rules.push(rule);
        Ok(self)
    }

    /// Returns a new calendar with an explicit holiday or ad hoc closure added.
    ///
    /// # Errors
    ///
    /// Returns an error when called on a joint calendar.
    pub fn with_holiday(mut self, date: Date) -> Result<Self> {
        self.ensure_rule_calendar()?;
        self.additions.insert(date);
        self.removals.remove(&date);
        Ok(self)
    }

    /// Returns a new calendar with a rule-generated holiday removed on one date.
    ///
    /// Weekend rules are unaffected.
    ///
    /// # Errors
    ///
    /// Returns an error when called on a joint calendar.
    pub fn without_holiday(mut self, date: Date) -> Result<Self> {
        self.ensure_rule_calendar()?;
        self.removals.insert(date);
        self.additions.remove(&date);
        Ok(self)
    }

    /// Returns rule-generated and explicit holidays for `year`, excluding explicit removals.
    ///
    /// Cross-year weekend substitutions (such as Saturday January 1 observed on Friday
    /// December 31 of the preceding year) are evaluated across `[year - 1, year, year + 1]` and
    /// filtered to `year`. For a joint calendar this returns the union or intersection of
    /// component rule holidays; weekend days are evaluated separately by
    /// [`Calendar::is_business_day`].
    ///
    /// # Errors
    ///
    /// Propagates invalid holiday rules and date arithmetic errors.
    pub fn holidays_for_year(&self, year: i32) -> Result<BTreeSet<Date>> {
        if let Some(joint) = &self.joint {
            let mut iter = joint.calendars.iter();
            let Some(first) = iter.next() else {
                return Ok(BTreeSet::new());
            };
            let mut holidays = first.holidays_for_year(year)?;
            for calendar in iter {
                let other = calendar.holidays_for_year(year)?;
                holidays = match joint.kind {
                    JoinKind::UnionHolidays => holidays.union(&other).copied().collect(),
                    JoinKind::IntersectionHolidays => {
                        holidays.intersection(&other).copied().collect()
                    }
                };
            }
            return Ok(holidays);
        }
        let mut holidays: BTreeSet<Date> = self
            .additions
            .iter()
            .copied()
            .filter(|d| d.year() == year)
            .collect();
        let rules_active = self.rules_from_year.is_none_or(|start| year >= start);
        if rules_active {
            for candidate_year in [year.saturating_sub(1), year, year.saturating_add(1)] {
                if self
                    .rules_from_year
                    .is_some_and(|start| candidate_year < start)
                    || Date::from_ymd(candidate_year, 1, 1).is_err()
                {
                    continue;
                }
                for rule in &self.rules {
                    for generated in rule_dates(rule, candidate_year)? {
                        if generated.year() == year {
                            holidays.insert(generated);
                        }
                    }
                }
            }
        }
        for removed in &self.removals {
            holidays.remove(removed);
        }
        Ok(holidays)
    }

    /// Whether `date` is a business day under this calendar.
    ///
    /// # Errors
    ///
    /// Propagates invalid-date and holiday-rule errors.
    pub fn is_business_day(&self, date: Date) -> Result<bool> {
        if let Some(joint) = &self.joint {
            return match joint.kind {
                JoinKind::UnionHolidays => {
                    for calendar in &joint.calendars {
                        if !calendar.is_business_day(date)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
                JoinKind::IntersectionHolidays => {
                    for calendar in &joint.calendars {
                        if calendar.is_business_day(date)? {
                            return Ok(true);
                        }
                    }
                    Ok(false)
                }
            };
        }
        if self.weekend.contains(&date.weekday()?) {
            return Ok(false);
        }
        if self.additions.contains(&date) {
            return Ok(false);
        }
        if self.removals.contains(&date) {
            return Ok(true);
        }
        Ok(!self.holidays_for_year(date.year())?.contains(&date))
    }

    /// Moves `date` according to `convention`.
    ///
    /// # Errors
    ///
    /// Propagates date and calendar errors.
    pub fn adjust(&self, date: Date, convention: BusinessDayConvention) -> Result<Date> {
        if self.is_business_day(date)? {
            return Ok(date);
        }
        match convention {
            BusinessDayConvention::Unadjusted => Ok(date),
            BusinessDayConvention::Following => self.next_business_day(date),
            BusinessDayConvention::Preceding => self.previous_business_day(date),
            BusinessDayConvention::ModifiedFollowing => {
                let following = self.next_business_day(date)?;
                if following.month() == date.month() {
                    Ok(following)
                } else {
                    self.previous_business_day(date)
                }
            }
            BusinessDayConvention::ModifiedPreceding => {
                let preceding = self.previous_business_day(date)?;
                if preceding.month() == date.month() {
                    Ok(preceding)
                } else {
                    self.next_business_day(date)
                }
            }
        }
    }

    /// Returns the first business day strictly after `date`.
    ///
    /// # Errors
    ///
    /// Propagates date and calendar errors.
    pub fn next_business_day(&self, date: Date) -> Result<Date> {
        self.step(date, 1)
    }

    /// Returns the last business day strictly before `date`.
    ///
    /// # Errors
    ///
    /// Propagates date and calendar errors.
    pub fn previous_business_day(&self, date: Date) -> Result<Date> {
        self.step(date, -1)
    }

    /// Adds a number of business days, counting from `date` even if it is not a business day.
    ///
    /// # Errors
    ///
    /// Propagates date and calendar errors.
    pub fn add_business_days(&self, date: Date, count: i32) -> Result<Date> {
        let direction = count.signum();
        let mut current = date;
        for _ in 0..count.unsigned_abs() {
            current = self.step(current, direction)?;
        }
        Ok(current)
    }

    /// Counts business days `d` with `start < d <= end`, negated when `end` precedes `start`.
    ///
    /// # Errors
    ///
    /// Propagates date and calendar errors.
    pub fn business_days_between(&self, start: Date, end: Date) -> Result<i32> {
        if end < start {
            return Ok(-self.business_days_between(end, start)?);
        }
        let mut current = start;
        let mut count = 0_i32;
        while current < end {
            current = current.add_days(1)?;
            if self.is_business_day(current)? {
                count = count.checked_add(1).ok_or(Error::DateOutOfRange)?;
            }
        }
        Ok(count)
    }

    fn step(&self, date: Date, direction: i32) -> Result<Date> {
        let mut current = date;
        loop {
            current = current.add_days(direction)?;
            if self.is_business_day(current)? {
                return Ok(current);
            }
        }
    }

    fn ensure_rule_calendar(&self) -> Result<()> {
        if self.joint.is_some() {
            Err(Error::InvalidCalendar(
                "rules and exceptions belong to component calendars, not a joint calendar".into(),
            ))
        } else {
            Ok(())
        }
    }

    fn validate(&self) -> Result<()> {
        if self.weekend.len() == 7 {
            return Err(Error::InvalidCalendar(
                "every day of the week cannot be a weekend day".into(),
            ));
        }
        if let Some(joint) = &self.joint
            && joint.calendars.is_empty()
        {
            return Err(Error::InvalidCalendar(
                "a joint calendar needs at least one component".into(),
            ));
        }
        for rule in &self.rules {
            validate_rule(rule)?;
        }
        Ok(())
    }
}

fn validate_rule(rule: &HolidayRule) -> Result<()> {
    match rule {
        HolidayRule::Fixed { month, day, .. } => {
            if !(1..=12).contains(month) || !(1..=31).contains(day) {
                return Err(Error::InvalidCalendar(format!(
                    "fixed holiday rule {month}/{day} is out of range"
                )));
            }
            Ok(())
        }
        HolidayRule::ConsecutiveFixed {
            month,
            first_day,
            second_day,
        } => {
            if !(1..=12).contains(month)
                || !(1..=30).contains(first_day)
                || *second_day != first_day + 1
            {
                return Err(Error::InvalidCalendar(format!(
                    "consecutive fixed holiday rule {month}/{first_day}-{second_day} requires adjacent days"
                )));
            }
            Ok(())
        }
        HolidayRule::NthWeekday { month, .. } | HolidayRule::LastWeekday { month, .. } => {
            if !(1..=12).contains(month) {
                return Err(Error::InvalidCalendar(format!(
                    "weekday holiday rule month {month} is out of range"
                )));
            }
            Ok(())
        }
        HolidayRule::WeekdayInRange {
            month,
            start_day,
            end_day,
            ..
        } => {
            if !(1..=12).contains(month)
                || *start_day == 0
                || *start_day > *end_day
                || *end_day > 31
                || *end_day - *start_day >= 7
            {
                return Err(Error::InvalidCalendar(format!(
                    "weekday-in-range holiday rule {month}/{start_day}..={end_day} must span at most seven valid days"
                )));
            }
            Ok(())
        }
        HolidayRule::EasterRelative { offset_days } => {
            if !(-120..=120).contains(offset_days) {
                return Err(Error::InvalidCalendar(format!(
                    "Easter offset {offset_days} is outside [-120, 120]"
                )));
            }
            Ok(())
        }
    }
}

fn rule_dates(rule: &HolidayRule, year: i32) -> Result<Vec<Date>> {
    match rule {
        HolidayRule::Fixed {
            month,
            day,
            substitution,
        } => {
            let date = Date::from_ymd(year, *month, *day)?;
            let observed = match substitution {
                WeekendSubstitution::None => date,
                WeekendSubstitution::FollowingMonday => match date.weekday()? {
                    Weekday::Saturday => date.add_days(2)?,
                    Weekday::Sunday => date.add_days(1)?,
                    _ => date,
                },
                WeekendSubstitution::FridayMonday => match date.weekday()? {
                    Weekday::Saturday => date.add_days(-1)?,
                    Weekday::Sunday => date.add_days(1)?,
                    _ => date,
                },
                WeekendSubstitution::SundayToMonday => match date.weekday()? {
                    Weekday::Sunday => date.add_days(1)?,
                    _ => date,
                },
            };
            Ok(vec![observed])
        }
        HolidayRule::ConsecutiveFixed {
            month,
            first_day,
            second_day,
        } => {
            let first = Date::from_ymd(year, *month, *first_day)?;
            let second = Date::from_ymd(year, *month, *second_day)?;
            match first.weekday()? {
                Weekday::Friday => Ok(vec![first, first.add_days(3)?]),
                Weekday::Saturday => Ok(vec![first.add_days(2)?, first.add_days(3)?]),
                Weekday::Sunday => Ok(vec![second, second.add_days(1)?]),
                _ => Ok(vec![first, second]),
            }
        }
        HolidayRule::NthWeekday {
            month,
            weekday,
            nth,
        } => {
            let date = match nth {
                NthWeekday::First => Date::nth_weekday(year, *month, *weekday, 1)?,
                NthWeekday::Second => Date::nth_weekday(year, *month, *weekday, 2)?,
                NthWeekday::Third => Date::nth_weekday(year, *month, *weekday, 3)?,
                NthWeekday::Fourth => Date::nth_weekday(year, *month, *weekday, 4)?,
                NthWeekday::Last => Date::last_weekday(year, *month, *weekday)?,
            };
            Ok(vec![date])
        }
        HolidayRule::LastWeekday { month, weekday } => {
            Ok(vec![Date::last_weekday(year, *month, *weekday)?])
        }
        HolidayRule::WeekdayInRange {
            month,
            start_day,
            end_day,
            weekday,
        } => {
            for candidate_day in *start_day..=*end_day {
                let candidate = Date::from_ymd(year, *month, candidate_day)?;
                if candidate.weekday()? == *weekday {
                    return Ok(vec![candidate]);
                }
            }
            Err(Error::InvalidCalendar(format!(
                "no {weekday:?} found in {year}-{month:02}-{start_day:02}..={end_day:02}"
            )))
        }
        HolidayRule::EasterRelative { offset_days } => {
            Ok(vec![Date::easter_sunday(year)?.add_days(*offset_days)?])
        }
    }
}
