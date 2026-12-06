//! Schedule shape, stub, adjustment, and property tests.

use proptest::prelude::*;
use tenorquant_core::{
    BusinessDayConvention, Calendar, CalendarId, Date, Frequency, GenerationDirection, Result,
    RollConvention, ScheduleConventions, ScheduleSpec, Severity, StubConvention, make_schedule,
    make_schedule_with_conventions,
};

fn date(value: &str) -> Result<Date> {
    value.parse()
}

fn calendar() -> Result<Calendar> {
    Calendar::weekends_only(CalendarId::new("WEEKEND")?)
}

fn spec(
    effective: Date,
    termination: Date,
    generation: GenerationDirection,
    stub: StubConvention,
) -> Result<ScheduleSpec> {
    let id = CalendarId::new("WEEKEND")?;
    Ok(ScheduleSpec {
        effective_date: effective,
        termination_date: termination,
        frequency: Frequency::Quarterly,
        roll: RollConvention::EndOfMonth,
        business_day_convention: BusinessDayConvention::ModifiedFollowing,
        accrual_calendar: id.clone(),
        payment_calendar: id,
        payment_lag: 2,
        fixing_offset: -2,
        generation,
        stub,
    })
}

#[test]
fn regular_backward_schedule_has_no_stub() -> Result<()> {
    let calendar = calendar()?;
    let schedule = make_schedule(
        &spec(
            date("2026-03-31")?,
            date("2026-12-31")?,
            GenerationDirection::Backward,
            StubConvention::None,
        )?,
        &calendar,
        &calendar,
    )?;
    assert_eq!(schedule.periods().len(), 3);
    assert!(schedule.periods().iter().all(|period| !period.is_stub));
    Ok(())
}

#[test]
fn short_and_long_front_stubs_have_expected_boundaries() -> Result<()> {
    let calendar = calendar()?;
    let short = make_schedule(
        &spec(
            date("2026-01-31")?,
            date("2026-12-31")?,
            GenerationDirection::Backward,
            StubConvention::Short,
        )?,
        &calendar,
        &calendar,
    )?;
    assert_eq!(short.periods().len(), 4);
    assert_eq!(
        short.periods().first().map(|period| period.unadjusted_end),
        Some(date("2026-03-31")?)
    );

    let long = make_schedule(
        &spec(
            date("2026-01-31")?,
            date("2026-12-31")?,
            GenerationDirection::Backward,
            StubConvention::Long,
        )?,
        &calendar,
        &calendar,
    )?;
    assert_eq!(long.periods().len(), 3);
    assert_eq!(
        long.periods().first().map(|period| period.unadjusted_end),
        Some(date("2026-06-30")?)
    );
    Ok(())
}

#[test]
fn short_and_long_back_stubs_have_expected_boundaries() -> Result<()> {
    let calendar = calendar()?;
    let short = make_schedule(
        &spec(
            date("2026-03-31")?,
            date("2027-01-31")?,
            GenerationDirection::Forward,
            StubConvention::Short,
        )?,
        &calendar,
        &calendar,
    )?;
    assert_eq!(short.periods().len(), 4);
    assert_eq!(
        short.periods().last().map(|period| period.unadjusted_start),
        Some(date("2026-12-31")?)
    );

    let long = make_schedule(
        &spec(
            date("2026-03-31")?,
            date("2027-01-31")?,
            GenerationDirection::Forward,
            StubConvention::Long,
        )?,
        &calendar,
        &calendar,
    )?;
    assert_eq!(long.periods().len(), 3);
    assert_eq!(
        long.periods().last().map(|period| period.unadjusted_start),
        Some(date("2026-09-30")?)
    );
    Ok(())
}

#[test]
fn payment_and_fixing_dates_are_adjusted_business_days() -> Result<()> {
    let calendar = calendar()?;
    let schedule = make_schedule(
        &spec(
            date("2026-03-31")?,
            date("2026-12-31")?,
            GenerationDirection::Backward,
            StubConvention::None,
        )?,
        &calendar,
        &calendar,
    )?;
    for period in schedule.periods() {
        assert!(calendar.is_business_day(period.accrual_start)?);
        assert!(calendar.is_business_day(period.accrual_end)?);
        assert!(calendar.is_business_day(period.payment)?);
        assert!(calendar.is_business_day(period.fixing)?);
        assert!(period.payment >= period.accrual_end);
    }
    Ok(())
}

#[test]
fn payment_conventions_are_independent_and_checked() -> Result<()> {
    let calendar = calendar()?;
    let specification = ScheduleSpec {
        effective_date: date("2026-10-02")?,
        termination_date: date("2027-01-02")?,
        frequency: Frequency::Quarterly,
        roll: RollConvention::Day(2),
        business_day_convention: BusinessDayConvention::Unadjusted,
        accrual_calendar: CalendarId::new("WEEKEND")?,
        payment_calendar: CalendarId::new("WEEKEND")?,
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Forward,
        stub: StubConvention::Short,
    };
    let unadjusted = make_schedule_with_conventions(
        &specification,
        &calendar,
        &calendar,
        ScheduleConventions {
            accrual: BusinessDayConvention::Unadjusted,
            payment: BusinessDayConvention::Unadjusted,
            fixing: BusinessDayConvention::Unadjusted,
        },
        Default::default(),
    )?;
    assert_eq!(unadjusted.periods().len(), 1);
    assert_eq!(
        unadjusted.periods().first().map(|period| period.payment),
        Some(date("2027-01-02")?)
    );
    let legacy = make_schedule(&specification, &calendar, &calendar)?;
    assert_eq!(
        legacy.periods().first().map(|period| period.payment),
        Some(date("2027-01-04")?)
    );
    let mut invalid = specification;
    invalid.payment_lag = 1;
    assert!(
        make_schedule_with_conventions(
            &invalid,
            &calendar,
            &calendar,
            ScheduleConventions {
                accrual: BusinessDayConvention::Unadjusted,
                payment: BusinessDayConvention::Unadjusted,
                fixing: BusinessDayConvention::Following,
            },
            Default::default(),
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn missing_stub_instruction_is_an_error() -> Result<()> {
    let calendar = calendar()?;
    let result = make_schedule(
        &spec(
            date("2026-01-31")?,
            date("2026-12-31")?,
            GenerationDirection::Backward,
            StubConvention::None,
        )?,
        &calendar,
        &calendar,
    );
    assert!(result.is_err());
    Ok(())
}

proptest! {
    #[test]
    fn generated_short_schedules_are_contiguous(offset in 0_i32..500, periods in 1_i32..20) {
        let effective = Date::EPOCH.add_days(offset);
        let termination = effective.clone().and_then(|date| date.add_months(periods * 3 + 1));
        if let (Ok(effective), Ok(termination)) = (effective, termination) {
            let calendar = calendar();
            let specification = calendar.as_ref().ok().and_then(|_| {
                spec(effective, termination, GenerationDirection::Backward, StubConvention::Short).ok()
            });
            if let (Ok(calendar), Some(specification)) = (calendar, specification) {
                let schedule = make_schedule(&specification, &calendar, &calendar);
                prop_assert!(schedule.is_ok());
                if let Ok(schedule) = schedule {
                    for pair in schedule.periods().windows(2) {
                        if let [left, right] = pair {
                            prop_assert_eq!(left.accrual_end, right.accrual_start);
                        }
                    }
                    for period in schedule.periods() {
                        prop_assert!(period.accrual_start < period.accrual_end);
                        prop_assert!(period.payment >= period.accrual_end);
                    }
                }
            }
        }
    }
}

#[test]
fn strict_coverage_rejects_dates_outside_generated_horizon() -> Result<()> {
    let calendar = calendar()?.with_coverage(tenorquant_core::CalendarCoverage::new(
        date("2024-01-01")?,
        date("2030-12-31")?,
    )?)?;
    let specification = spec(
        date("2026-03-31")?,
        date("2031-03-31")?,
        GenerationDirection::Backward,
        StubConvention::Short,
    )?;
    let schedule = make_schedule(&specification, &calendar, &calendar)?;
    assert!(schedule.diagnostics().has_warnings());
    assert!(
        schedule
            .diagnostics()
            .entries()
            .iter()
            .any(|d| d.code.as_str() == "time.calendar.outside-coverage")
    );
    let silent = tenorquant_core::make_schedule_with_policy(
        &specification,
        &calendar,
        &calendar,
        tenorquant_core::SchedulePolicy {
            calendar_coverage: tenorquant_core::CalendarCoveragePolicy::Silent,
            collapsed_periods: tenorquant_core::CollapsedPeriodPolicy::Remove,
        },
    )?;
    assert!(silent.diagnostics().is_empty());
    assert!(
        tenorquant_core::make_schedule_with_policy(
            &specification,
            &calendar,
            &calendar,
            tenorquant_core::SchedulePolicy::strict(),
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn strict_coverage_accepts_dates_inside_generated_horizon() -> Result<()> {
    let calendar = calendar()?.with_coverage(tenorquant_core::CalendarCoverage::new(
        date("2024-01-01")?,
        date("2030-12-31")?,
    )?)?;
    let specification = spec(
        date("2026-03-31")?,
        date("2026-12-31")?,
        GenerationDirection::Backward,
        StubConvention::Short,
    )?;
    let schedule = tenorquant_core::make_schedule_with_policy(
        &specification,
        &calendar,
        &calendar,
        tenorquant_core::SchedulePolicy::strict(),
    )?;
    assert_eq!(schedule.periods().len(), 3);
    Ok(())
}

#[test]
fn collapsed_periods_are_errors_only_when_strictly_requested() -> Result<()> {
    let calendar = calendar()?.with_coverage(tenorquant_core::CalendarCoverage::new(
        date("2024-01-01")?,
        date("2030-12-31")?,
    )?)?;
    let id = CalendarId::new("WEEKEND")?;
    let specification = ScheduleSpec {
        effective_date: date("2026-11-20")?,
        termination_date: date("2026-11-22")?,
        frequency: Frequency::Daily,
        roll: RollConvention::None,
        business_day_convention: BusinessDayConvention::Following,
        accrual_calendar: id.clone(),
        payment_calendar: id,
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Backward,
        stub: StubConvention::Short,
    };
    let schedule = make_schedule(&specification, &calendar, &calendar)?;
    assert_eq!(schedule.periods().len(), 1);
    assert!(schedule.diagnostics().has_warnings());
    let findings = schedule.diagnostics().entries();
    assert_eq!(findings.len(), 1);
    let finding = findings.first().ok_or_else(|| {
        tenorquant_core::Error::InvalidInput("missing collapsed-period diagnostic".into())
    })?;
    assert_eq!(finding.severity, Severity::Warning);
    assert_eq!(
        finding.code.as_str(),
        "time.schedule.collapsed-period-removed"
    );
    assert!(
        finding.message.contains("2026-11-21 to 2026-11-22"),
        "unexpected diagnostic: {}",
        finding.message
    );
    assert!(finding.message.contains("was removed"));
    let json = serde_json::to_string(&schedule)
        .map_err(|error| tenorquant_core::Error::InvalidInput(error.to_string()))?;
    let restored: tenorquant_core::Schedule = serde_json::from_str(&json)
        .map_err(|error| tenorquant_core::Error::InvalidInput(error.to_string()))?;
    assert_eq!(restored, schedule);
    let error = tenorquant_core::make_schedule_with_policy(
        &specification,
        &calendar,
        &calendar,
        tenorquant_core::SchedulePolicy::strict(),
    );
    assert!(error.is_err());
    Ok(())
}

#[test]
fn collapsed_period_diagnostic_exposes_cross_leg_mismatch() -> Result<()> {
    let calendar = calendar()?;
    let id = CalendarId::new("WEEKEND")?;
    let specification = ScheduleSpec {
        effective_date: date("2026-11-20")?,
        termination_date: date("2026-11-22")?,
        frequency: Frequency::Daily,
        roll: RollConvention::None,
        business_day_convention: BusinessDayConvention::Following,
        accrual_calendar: id.clone(),
        payment_calendar: id,
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Backward,
        stub: StubConvention::Short,
    };
    let following = make_schedule(&specification, &calendar, &calendar)?;
    let mut unadjusted_specification = specification;
    unadjusted_specification.business_day_convention = BusinessDayConvention::Unadjusted;
    let unadjusted = make_schedule(&unadjusted_specification, &calendar, &calendar)?;
    assert_eq!(following.periods().len(), 1);
    assert_eq!(unadjusted.periods().len(), 2);
    assert!(following.diagnostics().has_warnings());
    assert!(unadjusted.diagnostics().is_empty());
    assert_ne!(following.periods().len(), unadjusted.periods().len());
    Ok(())
}
