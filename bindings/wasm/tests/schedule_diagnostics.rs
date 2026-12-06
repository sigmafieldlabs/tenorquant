//! Collapsed-period diagnostics in a real WebAssembly runtime.
#![cfg(target_arch = "wasm32")]

use tenorquant::core::{
    BusinessDayConvention, Calendar, CalendarId, GenerationDirection, RollConvention, Schedule,
    ScheduleConventions, ScheduleSpec, StubConvention, make_schedule_with_conventions,
};
use tenorquant::{Date, Frequency, Severity};
use wasm_bindgen_test::wasm_bindgen_test;

fn collapsed_schedule() -> tenorquant::core::Result<Schedule> {
    let calendar = Calendar::weekends_only(CalendarId::new("WEEKEND")?)?;
    let specification = ScheduleSpec {
        effective_date: Date::from_ymd(2026, 11, 20)?,
        termination_date: Date::from_ymd(2026, 11, 22)?,
        frequency: Frequency::Daily,
        roll: RollConvention::None,
        business_day_convention: BusinessDayConvention::Following,
        accrual_calendar: calendar.id().clone(),
        payment_calendar: calendar.id().clone(),
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Backward,
        stub: StubConvention::Short,
    };
    make_schedule_with_conventions(
        &specification,
        &calendar,
        &calendar,
        ScheduleConventions::legacy(&specification),
        Default::default(),
    )
}

#[wasm_bindgen_test]
fn collapsed_period_returns_structured_warning() {
    let result = collapsed_schedule();
    assert!(result.is_ok());
    if let Ok(schedule) = result {
        assert_eq!(schedule.periods().len(), 1);
        let findings = schedule.diagnostics().entries();
        assert_eq!(findings.len(), 1);
        assert!(findings.iter().all(|finding| {
            finding.severity == Severity::Warning
                && finding.code.as_str() == "time.schedule.collapsed-period-removed"
                && finding.message.contains("2026-11-21 to 2026-11-22")
        }));
    }
}
