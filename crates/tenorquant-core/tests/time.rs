//! Exhaustive date checks and known-answer calendar and day-count examples.

use tenorquant_core::{
    BusinessDayConvention, Calendar, CalendarId, Date, DayCount, DayCountContext,
    GenerationDirection, HolidayRule, NthWeekday, Result, RollConvention, ScheduleSpec,
    StubConvention, Tenor, Weekday, WeekendSubstitution, days_in_month, make_schedule,
};

fn date(value: &str) -> Result<Date> {
    value.parse()
}

fn calendar(id: &str) -> Result<Calendar> {
    Calendar::weekends_only(CalendarId::new(id)?)
}

#[test]
fn every_day_from_1900_to_2200_round_trips() -> Result<()> {
    let first = date("1900-01-01")?.days_since_epoch();
    let last = date("2200-12-31")?.days_since_epoch();
    for serial in first..=last {
        let original = Date::from_days_since_epoch(serial)?;
        let (year, month, day) = original.ymd();
        let reconstructed = Date::from_ymd(year, month, day)?;
        assert_eq!(original, reconstructed);
        let text = original.to_string();
        assert_eq!(text.parse::<Date>()?, original);
    }
    Ok(())
}

#[test]
fn civil_date_rules_cover_leap_years_month_ends_and_imm() -> Result<()> {
    assert_eq!(date("2000-01-01")?.weekday()?, Weekday::Saturday);
    assert_eq!(date("2024-01-31")?.add_months(1)?, date("2024-02-29")?);
    assert_eq!(date("2023-01-31")?.add_months(1)?, date("2023-02-28")?);
    assert_eq!(days_in_month(2000, 2)?, 29);
    assert_eq!(days_in_month(1900, 2)?, 28);
    assert_eq!(Date::third_wednesday(2026, 3)?, date("2026-03-18")?);
    assert_eq!(date("2026-03-18")?.next_imm()?, date("2026-06-17")?);
    assert_eq!(Date::easter_sunday(2024)?, date("2024-03-31")?);
    assert_eq!(Date::easter_sunday(2025)?, date("2025-04-20")?);
    Ok(())
}

#[test]
fn tenor_text_and_arithmetic_are_explicit() -> Result<()> {
    assert_eq!("5Y".parse::<Tenor>()?, Tenor::Years(5));
    assert_eq!("IMM2".parse::<Tenor>()?.to_string(), "IMM2");
    assert_eq!(
        Tenor::Months(2).add_to(date("2026-01-31")?)?,
        date("2026-03-31")?
    );
    assert_eq!(
        Tenor::Imm(1).add_to(date("2026-01-01")?)?,
        date("2026-03-18")?
    );
    assert!(Tenor::Overnight.add_to(date("2026-01-01")?).is_err());
    assert!("IMM0".parse::<Tenor>().is_err());
    Ok(())
}

#[test]
fn calendar_rules_exceptions_and_joint_semantics_work() -> Result<()> {
    let new_year = Calendar::weekends_only(CalendarId::new("TEST")?)?
        .with_rule(HolidayRule::Fixed {
            month: 1,
            day: 1,
            substitution: WeekendSubstitution::FridayMonday,
        })?
        .with_rule(HolidayRule::NthWeekday {
            month: 5,
            weekday: Weekday::Monday,
            nth: NthWeekday::Last,
        })?
        .with_rule(HolidayRule::EasterRelative { offset_days: -2 })?;
    assert!(!new_year.is_business_day(date("2022-12-31")?)?);
    assert!(!new_year.is_business_day(date("2023-01-02")?)?);
    assert!(new_year.is_business_day(date("2023-01-03")?)?);
    assert!(!new_year.is_business_day(date("2024-05-27")?)?);
    assert!(!new_year.is_business_day(date("2024-03-29")?)?);

    let modified = new_year
        .clone()
        .with_holiday(date("2026-11-17")?)?
        .without_holiday(date("2024-05-27")?)?;
    assert!(!modified.is_business_day(date("2026-11-17")?)?);
    assert!(modified.is_business_day(date("2024-05-27")?)?);

    let other = calendar("OTHER")?.with_holiday(date("2026-11-18")?)?;
    let union = Calendar::union_holidays("JOINT".parse()?, vec![modified.clone(), other.clone()]);
    let intersection = Calendar::intersection_holidays("OPEN".parse()?, vec![modified, other]);
    assert!(!union.is_business_day(date("2026-11-18")?)?);
    assert!(intersection.is_business_day(date("2026-11-18")?)?);
    Ok(())
}

#[test]
fn all_business_day_adjustment_conventions_cover_month_boundaries() -> Result<()> {
    let calendar = calendar("WEEKEND")?;
    let saturday = date("2026-10-31")?;
    assert_eq!(
        calendar.adjust(saturday, BusinessDayConvention::Following)?,
        date("2026-11-02")?
    );
    assert_eq!(
        calendar.adjust(saturday, BusinessDayConvention::ModifiedFollowing)?,
        date("2026-10-30")?
    );
    assert_eq!(
        calendar.adjust(saturday, BusinessDayConvention::Preceding)?,
        date("2026-10-30")?
    );
    assert_eq!(
        calendar.adjust(saturday, BusinessDayConvention::Unadjusted)?,
        saturday
    );
    let sunday = date("2026-11-01")?;
    assert_eq!(
        calendar.adjust(sunday, BusinessDayConvention::ModifiedPreceding)?,
        date("2026-11-02")?
    );
    Ok(())
}

#[test]
fn day_counts_match_hand_derived_examples() -> Result<()> {
    let none = DayCountContext::default();
    assert_eq!(
        DayCount::Act360.year_fraction(date("2026-01-31")?, date("2026-02-28")?, none)?,
        28.0 / 360.0
    );
    assert_eq!(
        DayCount::Act365F.year_fraction(date("2026-01-01")?, date("2027-01-01")?, none)?,
        1.0
    );
    let leap = DayCount::Act365L.year_fraction(date("2023-12-31")?, date("2024-03-01")?, none)?;
    assert_eq!(leap, 61.0 / 366.0);
    let isda =
        DayCount::ActActIsda.year_fraction(date("2023-07-01")?, date("2024-07-01")?, none)?;
    assert!((isda - (184.0 / 365.0 + 182.0 / 366.0)).abs() < 1e-15);
    assert_eq!(
        DayCount::Thirty360BondBasis.year_fraction(
            date("2026-01-30")?,
            date("2026-02-28")?,
            none
        )?,
        28.0 / 360.0
    );
    assert_eq!(
        DayCount::ThirtyE360.year_fraction(date("2026-01-31")?, date("2026-03-31")?, none)?,
        60.0 / 360.0
    );
    assert_eq!(
        DayCount::ThirtyE360Isda.year_fraction(date("2024-02-29")?, date("2024-03-31")?, none)?,
        30.0 / 360.0
    );
    assert_eq!(
        DayCount::OneOne.year_fraction(date("2026-01-01")?, date("2026-07-01")?, none)?,
        1.0
    );
    let calendar = calendar("WEEKEND")?;
    let business = DayCount::Bus252.year_fraction(
        date("2026-11-13")?,
        date("2026-11-20")?,
        DayCountContext {
            calendar: Some(&calendar),
            schedule: None,
        },
    )?;
    assert_eq!(business, 5.0 / 252.0);
    Ok(())
}

#[test]
fn actual_actual_icma_uses_regular_reference_periods() -> Result<()> {
    let calendar = calendar("WEEKEND")?;
    let spec = ScheduleSpec {
        effective_date: date("2026-01-31")?,
        termination_date: date("2027-01-31")?,
        frequency: tenorquant_core::Frequency::SemiAnnual,
        roll: RollConvention::EndOfMonth,
        business_day_convention: BusinessDayConvention::Following,
        accrual_calendar: calendar.id().clone(),
        payment_calendar: calendar.id().clone(),
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Backward,
        stub: StubConvention::None,
    };
    let schedule = make_schedule(&spec, &calendar, &calendar)?;
    let fraction = DayCount::ActActIcma.year_fraction(
        date("2026-01-31")?,
        date("2026-07-31")?,
        DayCountContext {
            schedule: Some(&schedule),
            calendar: None,
        },
    )?;
    assert!((fraction - 0.5).abs() < 1e-15, "{fraction}");
    Ok(())
}

#[test]
fn malformed_inputs_return_errors() -> Result<()> {
    assert!(date("2026-02-29").is_err());
    assert!(date("2026-11").is_err());
    assert!(Calendar::new(CalendarId::new("ALL")?, Weekday::ALL).is_err());
    Ok(())
}
