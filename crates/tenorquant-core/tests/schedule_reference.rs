//! Independent generated schedule fixtures; see `scripts/reference/schedules.py`.

use serde::Deserialize;
use tenorquant_core::{
    BusinessDayConvention, Calendar, CalendarId, Date, Frequency, GenerationDirection, Result,
    RollConvention, ScheduleSpec, StubConvention, make_schedule,
};

#[derive(Deserialize)]
struct Document {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    effective: Date,
    termination: Date,
    dates: Vec<Date>,
}

#[test]
fn five_hundred_independent_schedules_agree() -> Result<()> {
    let document: Document = serde_json::from_str(include_str!("data/schedules.json"))
        .map_err(|error| tenorquant_core::Error::InvalidInput(error.to_string()))?;
    let calendar = Calendar::weekends_only(CalendarId::new("WEEKEND")?)?;
    for (index, case) in document.cases.iter().enumerate() {
        let spec = ScheduleSpec {
            effective_date: case.effective,
            termination_date: case.termination,
            frequency: Frequency::Quarterly,
            roll: RollConvention::EndOfMonth,
            business_day_convention: BusinessDayConvention::ModifiedFollowing,
            accrual_calendar: calendar.id().clone(),
            payment_calendar: calendar.id().clone(),
            payment_lag: 0,
            fixing_offset: 0,
            generation: GenerationDirection::Backward,
            stub: StubConvention::Short,
        };
        let schedule = make_schedule(&spec, &calendar, &calendar)?;
        let mut found = Vec::new();
        if let Some(first) = schedule.periods().first() {
            found.push(first.accrual_start);
        }
        found.extend(schedule.periods().iter().map(|period| period.accrual_end));
        assert_eq!(found, case.dates, "schedule case {index}: {spec:?}");
    }
    Ok(())
}
