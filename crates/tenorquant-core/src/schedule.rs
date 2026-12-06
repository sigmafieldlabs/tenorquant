//! Deterministic schedule generation with explicit roll and stub conventions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    BusinessDayConvention, Calendar, CalendarId, Date, Diagnostic, DiagnosticCode, Diagnostics,
    Error, Result, Severity, days_in_month,
};

/// The interval between regular schedule dates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Frequency {
    /// One calendar day.
    Daily,
    /// One week.
    Weekly,
    /// One calendar month.
    Monthly,
    /// Three calendar months.
    Quarterly,
    /// Six calendar months.
    SemiAnnual,
    /// Twelve calendar months.
    Annual,
}

impl Frequency {
    /// The number of regular periods in one year.
    pub fn periods_per_year(self) -> f64 {
        match self {
            Self::Daily => 365.0,
            Self::Weekly => 52.0,
            Self::Monthly => 12.0,
            Self::Quarterly => 4.0,
            Self::SemiAnnual => 2.0,
            Self::Annual => 1.0,
        }
    }

    fn months(self) -> Option<i32> {
        match self {
            Self::Daily | Self::Weekly => None,
            Self::Monthly => Some(1),
            Self::Quarterly => Some(3),
            Self::SemiAnnual => Some(6),
            Self::Annual => Some(12),
        }
    }
}

/// The day on which regular schedule dates roll.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RollConvention {
    /// No special roll, for daily and weekly schedules.
    None,
    /// A day of month from 1 to 31, clamped when necessary.
    Day(u32),
    /// The day of month of the effective date for forward generation or termination date for
    /// backward generation.
    EffectiveDay,
    /// The last day of each month.
    EndOfMonth,
    /// Quarterly third-Wednesday IMM dates.
    Imm,
}

/// Whether generation starts from termination or effective date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GenerationDirection {
    /// Backward from termination, placing any stub at the front.
    Backward,
    /// Forward from effective date, placing any stub at the back.
    Forward,
}

/// How an irregular first or last period is handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum StubConvention {
    /// Require regular periods throughout.
    None,
    /// Merge the irregular part into a short front or back stub.
    Short,
    /// Merge two regular intervals into a long front or back stub.
    Long,
}

/// Complete inputs to schedule generation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduleSpec {
    /// Unadjusted effective date.
    pub effective_date: Date,
    /// Unadjusted termination date.
    pub termination_date: Date,
    /// Regular period frequency.
    pub frequency: Frequency,
    /// Regular roll rule.
    pub roll: RollConvention,
    /// Accrual-date adjustment convention.
    pub business_day_convention: BusinessDayConvention,
    /// Identifier required of the accrual calendar argument.
    pub accrual_calendar: CalendarId,
    /// Identifier required of the payment calendar argument.
    pub payment_calendar: CalendarId,
    /// Business days after each adjusted accrual end before payment; must not be negative.
    pub payment_lag: i32,
    /// Business-day offset from each adjusted accrual start; may be negative.
    pub fixing_offset: i32,
    /// Generation direction and therefore stub location.
    pub generation: GenerationDirection,
    /// Stub rule used when dates do not align with regular periods.
    pub stub: StubConvention,
}

/// Independent accrual, payment, and fixing business-day conventions.
///
/// This is the explicit-convention schedule API. [`ScheduleConventions::legacy`] preserves the
/// original schedule behavior: the specification controls accrual dates, while payments and
/// fixings use following adjustment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScheduleConventions {
    /// Adjustment applied to accrual start and end dates.
    pub accrual: BusinessDayConvention,
    /// Adjustment applied after the payment lag.
    pub payment: BusinessDayConvention,
    /// Adjustment applied after the fixing offset.
    pub fixing: BusinessDayConvention,
}

impl ScheduleConventions {
    /// Returns the conventions used by the original schedule API.
    pub fn legacy(spec: &ScheduleSpec) -> Self {
        Self {
            accrual: spec.business_day_convention,
            payment: BusinessDayConvention::Following,
            fixing: BusinessDayConvention::Following,
        }
    }
}

/// One accrual period and its associated dates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SchedulePeriod {
    /// Adjusted accrual start.
    pub accrual_start: Date,
    /// Adjusted accrual end.
    pub accrual_end: Date,
    /// Adjusted payment date.
    pub payment: Date,
    /// Adjusted fixing date.
    pub fixing: Date,
    /// Unadjusted accrual start.
    pub unadjusted_start: Date,
    /// Unadjusted accrual end.
    pub unadjusted_end: Date,
    /// Start of the notional regular period used by Act/Act ICMA.
    pub reference_start: Date,
    /// End of the notional regular period used by Act/Act ICMA.
    pub reference_end: Date,
    /// Whether this is an irregular front or back stub.
    pub is_stub: bool,
}

/// An immutable sequence of contiguous accrual periods.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Schedule {
    periods: Vec<SchedulePeriod>,
    frequency: Frequency,
    #[serde(default, skip_serializing_if = "Diagnostics::is_empty")]
    diagnostics: Diagnostics,
}

impl Schedule {
    /// Returns periods in chronological order.
    pub fn periods(&self) -> &[SchedulePeriod] {
        &self.periods
    }

    /// Returns the regular period frequency used by ICMA day counts.
    pub fn frequency(&self) -> Frequency {
        self.frequency
    }

    /// Returns calculation findings in generation order, including every removed collapsed period.
    pub fn diagnostics(&self) -> &Diagnostics {
        &self.diagnostics
    }
}

/// Behaviour when a schedule uses dates outside declared calendar coverage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarCoveragePolicy {
    /// Allow dates outside declared coverage and record structured `time.calendar.outside-coverage`
    /// warnings in [`Schedule::diagnostics`].
    Allow,
    /// Allow dates outside declared coverage without recording coverage warnings.
    Silent,
    /// Return an error when any generated date is outside declared coverage.
    Error,
}

/// Behaviour when business-day adjustment collapses an accrual period to zero length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollapsedPeriodPolicy {
    /// Remove collapsed periods, preserving the existing default.
    Remove,
    /// Return an error identifying the collapsed period instead of removing it silently.
    Error,
}

/// Calendar and accrual-period policies applied to schedule generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchedulePolicy {
    /// Calendar-coverage handling.
    pub calendar_coverage: CalendarCoveragePolicy,
    /// Zero-length adjusted-period handling.
    pub collapsed_periods: CollapsedPeriodPolicy,
}

impl SchedulePolicy {
    /// Requires complete calendar coverage and rejects every collapsed accrual period.
    pub fn strict() -> Self {
        Self {
            calendar_coverage: CalendarCoveragePolicy::Error,
            collapsed_periods: CollapsedPeriodPolicy::Error,
        }
    }
}

impl Default for SchedulePolicy {
    fn default() -> Self {
        Self {
            calendar_coverage: CalendarCoveragePolicy::Allow,
            collapsed_periods: CollapsedPeriodPolicy::Remove,
        }
    }
}

/// Generates a schedule using separately supplied accrual and payment calendars.
///
/// This preserves the legacy allow/remove policy. Use [`make_schedule_with_policy`] for strict
/// coverage or collapse handling.
///
/// # Errors
///
/// Returns an error for reversed dates, calendar identifier mismatches, incompatible roll and
/// frequency rules, negative payment lags, or an unstated stub convention.
pub fn make_schedule(
    spec: &ScheduleSpec,
    accrual_calendar: &Calendar,
    payment_calendar: &Calendar,
) -> Result<Schedule> {
    make_schedule_with_policy(
        spec,
        accrual_calendar,
        payment_calendar,
        SchedulePolicy::default(),
    )
}

/// Generates a schedule with explicit calendar-coverage and collapsed-period policies.
///
/// # Errors
///
/// Returns the same errors as [`make_schedule`], plus out-of-coverage or collapsed-period errors
/// when those strict policies are selected.
pub fn make_schedule_with_policy(
    spec: &ScheduleSpec,
    accrual_calendar: &Calendar,
    payment_calendar: &Calendar,
    policy: SchedulePolicy,
) -> Result<Schedule> {
    make_schedule_with_conventions(
        spec,
        accrual_calendar,
        payment_calendar,
        ScheduleConventions::legacy(spec),
        policy,
    )
}

/// Generates a schedule with independent accrual, payment, and fixing conventions.
///
/// An unadjusted payment convention requires zero payment lag. Use this API when a product's
/// payment convention differs from the legacy following-payment behavior.
///
/// # Errors
///
/// Returns the same errors as [`make_schedule_with_policy`], plus an error for an unadjusted
/// payment convention with a nonzero payment lag.
pub fn make_schedule_with_conventions(
    spec: &ScheduleSpec,
    accrual_calendar: &Calendar,
    payment_calendar: &Calendar,
    conventions: ScheduleConventions,
    policy: SchedulePolicy,
) -> Result<Schedule> {
    if conventions.payment == BusinessDayConvention::Unadjusted && spec.payment_lag != 0 {
        return Err(Error::InvalidSchedule(
            "an unadjusted payment convention requires zero payment lag".into(),
        ));
    }
    validate_spec(spec, accrual_calendar, payment_calendar)?;
    let roll = resolved_roll(spec);
    let dates = unadjusted_dates(spec, roll)?;
    let mut periods = Vec::new();
    for (index, pair) in dates.windows(2).enumerate() {
        let [unadjusted_start, unadjusted_end] = pair else {
            return Err(Error::InvalidSchedule("period boundary is missing".into()));
        };
        let (unadjusted_start, unadjusted_end) = (*unadjusted_start, *unadjusted_end);
        let regular_end = step(unadjusted_start, spec.frequency, roll, true)?;
        let is_stub = regular_end != unadjusted_end;
        let (reference_start, reference_end) = if is_stub && index == 0 {
            (
                step(unadjusted_end, spec.frequency, roll, false)?,
                unadjusted_end,
            )
        } else if is_stub && index + 2 == dates.len() {
            (unadjusted_start, regular_end)
        } else {
            (unadjusted_start, unadjusted_end)
        };
        let accrual_start = accrual_calendar.adjust(unadjusted_start, conventions.accrual)?;
        let accrual_end = accrual_calendar.adjust(unadjusted_end, conventions.accrual)?;
        let payment = payment_calendar.adjust(
            payment_calendar.add_business_days(accrual_end, spec.payment_lag)?,
            conventions.payment,
        )?;
        let fixing = accrual_calendar.adjust(
            accrual_calendar.add_business_days(accrual_start, spec.fixing_offset)?,
            conventions.fixing,
        )?;
        periods.push(SchedulePeriod {
            accrual_start,
            accrual_end,
            payment,
            fixing,
            unadjusted_start,
            unadjusted_end,
            reference_start,
            reference_end,
            is_stub,
        });
    }
    if policy.calendar_coverage == CalendarCoveragePolicy::Error {
        for period in &periods {
            accrual_calendar.validate_coverage(period.accrual_start)?;
            accrual_calendar.validate_coverage(period.accrual_end)?;
            accrual_calendar.validate_coverage(period.fixing)?;
            payment_calendar.validate_coverage(period.payment)?;
        }
    }
    if policy.collapsed_periods == CollapsedPeriodPolicy::Error
        && let Some(period) = periods
            .iter()
            .find(|period| period.accrual_start >= period.accrual_end)
    {
        return Err(Error::InvalidSchedule(format!(
            "business-day adjustment collapsed period {} to {} onto {}",
            period.unadjusted_start, period.unadjusted_end, period.accrual_start
        )));
    }
    // Business-day adjustment can collapse a very short stub to zero accrual days.
    let mut diagnostics = Diagnostics::new();
    let collapsed_code = DiagnosticCode::new("time.schedule.collapsed-period-removed")?;
    periods.retain(|period| {
        let keep = period.accrual_start < period.accrual_end;
        if !keep && policy.collapsed_periods == CollapsedPeriodPolicy::Remove {
            diagnostics.add(Diagnostic::new(
                Severity::Warning,
                collapsed_code.clone(),
                format!(
                    "adjusted accrual period {} to {} collapsed onto {} and was removed",
                    period.unadjusted_start, period.unadjusted_end, period.accrual_start
                ),
                Some(format!(
                    "accrual_calendar={}, payment_calendar={}",
                    spec.accrual_calendar, spec.payment_calendar
                )),
            ));
        }
        keep
    });
    if periods.is_empty() {
        return Err(Error::InvalidSchedule(
            "every accrual period is empty after business-day adjustment".into(),
        ));
    }
    if policy.calendar_coverage == CalendarCoveragePolicy::Allow {
        let mut uncovered: BTreeMap<CalendarId, (crate::CalendarCoverage, Date, Date, bool)> =
            BTreeMap::new();
        let mut scratch = Vec::new();
        for period in &periods {
            for (cal, date) in [
                (accrual_calendar, period.accrual_start),
                (accrual_calendar, period.accrual_end),
                (accrual_calendar, period.fixing),
                (payment_calendar, period.payment),
            ] {
                scratch.clear();
                cal.collect_out_of_coverage(date, &mut scratch);
                for (id, cov, has_rules) in scratch.drain(..) {
                    uncovered
                        .entry(id.clone())
                        .and_modify(|(_, min_d, max_d, _)| {
                            *min_d = (*min_d).min(date);
                            *max_d = (*max_d).max(date);
                        })
                        .or_insert((cov, date, date, has_rules));
                }
            }
        }
        if !uncovered.is_empty() {
            let coverage_code = DiagnosticCode::new("time.calendar.outside-coverage")?;
            for (id, (cov, min_d, max_d, has_rules)) in uncovered {
                let fallback = if has_rules {
                    "statutory recurrence rules active; ad hoc holiday exceptions unverified"
                } else {
                    "no recurring holiday rules; weekend-only fallback active"
                };
                diagnostics.add(Diagnostic::new(
                    Severity::Warning,
                    coverage_code.clone(),
                    format!(
                        "schedule dates {min_d} to {max_d} lie outside calendar {id} coverage {} to {} ({fallback})",
                        cov.start, cov.end
                    ),
                    Some(format!(
                        "calendar={id}, coverage={}..={}, recurring_rules={has_rules}",
                        cov.start, cov.end
                    )),
                ));
            }
        }
    }
    Ok(Schedule {
        periods,
        frequency: spec.frequency,
        diagnostics,
    })
}

fn resolved_roll(spec: &ScheduleSpec) -> RollConvention {
    if spec.roll != RollConvention::EffectiveDay {
        return spec.roll;
    }
    let day = match spec.generation {
        GenerationDirection::Backward => spec.termination_date.day(),
        GenerationDirection::Forward => spec.effective_date.day(),
    };
    RollConvention::Day(day)
}

fn validate_spec(
    spec: &ScheduleSpec,
    accrual_calendar: &Calendar,
    payment_calendar: &Calendar,
) -> Result<()> {
    if spec.effective_date >= spec.termination_date {
        return Err(Error::InvalidSchedule(
            "effective date must precede termination date".into(),
        ));
    }
    if spec.accrual_calendar != *accrual_calendar.id()
        || spec.payment_calendar != *payment_calendar.id()
    {
        return Err(Error::InvalidSchedule(
            "calendar identifiers do not match the schedule specification".into(),
        ));
    }
    if spec.payment_lag < 0 {
        return Err(Error::InvalidSchedule(
            "payment lag cannot be negative".into(),
        ));
    }
    match (spec.frequency, spec.roll) {
        (Frequency::Daily | Frequency::Weekly, RollConvention::None)
        | (Frequency::Quarterly, RollConvention::Imm)
        | (
            Frequency::Monthly | Frequency::Quarterly | Frequency::SemiAnnual | Frequency::Annual,
            RollConvention::Day(_) | RollConvention::EffectiveDay | RollConvention::EndOfMonth,
        ) => Ok(()),
        _ => Err(Error::InvalidSchedule(format!(
            "frequency {:?} is incompatible with roll {:?}",
            spec.frequency, spec.roll
        ))),
    }
}

fn unadjusted_dates(spec: &ScheduleSpec, roll: RollConvention) -> Result<Vec<Date>> {
    let mut dates = match spec.generation {
        GenerationDirection::Backward => backward_dates(spec, roll)?,
        GenerationDirection::Forward => forward_dates(spec, roll)?,
    };
    dates.sort_unstable();
    dates.dedup();
    if dates.len() < 2 {
        return Err(Error::InvalidSchedule(
            "at least one accrual period is required".into(),
        ));
    }
    Ok(dates)
}

fn backward_dates(spec: &ScheduleSpec, roll: RollConvention) -> Result<Vec<Date>> {
    let mut anchors = vec![spec.termination_date];
    let mut current = spec.termination_date;
    while current > spec.effective_date {
        current = step(current, spec.frequency, roll, false)?;
        anchors.push(current);
    }
    match spec.stub {
        StubConvention::None if current != spec.effective_date => Err(Error::InvalidSchedule(
            "a front stub is required but the stub convention is none".into(),
        )),
        StubConvention::None => Ok(anchors),
        StubConvention::Short => {
            anchors.retain(|date| *date > spec.effective_date);
            anchors.push(spec.effective_date);
            Ok(anchors)
        }
        StubConvention::Long => {
            anchors.retain(|date| *date > spec.effective_date);
            if let Some(first_regular) = anchors.iter().min().copied()
                && first_regular > spec.effective_date
            {
                anchors.retain(|date| *date != first_regular);
            }
            anchors.push(spec.effective_date);
            Ok(anchors)
        }
    }
}

fn forward_dates(spec: &ScheduleSpec, roll: RollConvention) -> Result<Vec<Date>> {
    let mut anchors = vec![spec.effective_date];
    let mut current = spec.effective_date;
    while current < spec.termination_date {
        current = step(current, spec.frequency, roll, true)?;
        anchors.push(current);
    }
    match spec.stub {
        StubConvention::None if current != spec.termination_date => Err(Error::InvalidSchedule(
            "a back stub is required but the stub convention is none".into(),
        )),
        StubConvention::None => Ok(anchors),
        StubConvention::Short => {
            anchors.retain(|date| *date < spec.termination_date);
            anchors.push(spec.termination_date);
            Ok(anchors)
        }
        StubConvention::Long => {
            anchors.retain(|date| *date < spec.termination_date);
            if let Some(last_regular) = anchors.iter().max().copied()
                && last_regular < spec.termination_date
                && anchors.len() > 1
            {
                anchors.retain(|date| *date != last_regular);
            }
            anchors.push(spec.termination_date);
            Ok(anchors)
        }
    }
}

fn step(date: Date, frequency: Frequency, roll: RollConvention, forward: bool) -> Result<Date> {
    let direction = if forward { 1 } else { -1 };
    match frequency {
        Frequency::Daily => date.add_days(direction),
        Frequency::Weekly => date.add_days(direction * 7),
        Frequency::Quarterly if roll == RollConvention::Imm => {
            if forward {
                date.next_imm()
            } else {
                previous_imm(date)
            }
        }
        _ => {
            let months = frequency
                .months()
                .ok_or_else(|| Error::InvalidSchedule("frequency has no month step".into()))?;
            let target = date.add_months(direction * months)?;
            let (year, month, _) = target.ymd();
            match roll {
                RollConvention::Day(day) => {
                    if !(1..=31).contains(&day) {
                        return Err(Error::InvalidSchedule(format!(
                            "roll day {day} is outside 1 to 31"
                        )));
                    }
                    Date::from_ymd(year, month, day.min(days_in_month(year, month)?))
                }
                RollConvention::EndOfMonth => target.end_of_month(),
                RollConvention::None | RollConvention::EffectiveDay | RollConvention::Imm => Err(
                    Error::InvalidSchedule("monthly frequency requires a day or EOM roll".into()),
                ),
            }
        }
    }
}

fn previous_imm(date: Date) -> Result<Date> {
    for month_offset in 0..12 {
        let candidate_month = date.add_months(-month_offset)?;
        let (year, month, _) = candidate_month.ymd();
        if matches!(month, 3 | 6 | 9 | 12) {
            let imm = Date::third_wednesday(year, month)?;
            if imm < date {
                return Ok(imm);
            }
        }
    }
    Err(Error::DateOutOfRange)
}
