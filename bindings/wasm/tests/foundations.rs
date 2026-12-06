//! Numerical and data-model checks running inside a WebAssembly runtime.
#![cfg(target_arch = "wasm32")]

use tenorquant::core::{
    BusinessDayConvention, Dual, GenerationDirection, RollConvention, ScheduleSpec, StubConvention,
    VariableId,
};
use tenorquant::{Date, Frequency, ReferenceData};
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen_test]
fn dual_derivative_runs() {
    let id = VariableId::new("rate");
    assert!(id.is_ok());
    if let Ok(id) = id {
        let value = Dual::variable(id.clone(), 0.04).exp();
        assert!((value.derivative(&id) - value.value()).abs() < 1e-12);
    }
}

#[wasm_bindgen_test]
fn schedule_runs() {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"));
    assert!(data.is_ok());
    if let Ok(data) = data {
        let id = "US.SETTLEMENT".parse();
        assert!(id.is_ok());
        if let Ok(id) = id {
            let calendar = data.calendar(&id);
            assert!(calendar.is_ok());
            if let Ok(calendar) = calendar {
                let effective = Date::from_ymd(2026, 1, 30);
                let termination = Date::from_ymd(2027, 1, 29);
                assert!(effective.is_ok());
                assert!(termination.is_ok());
                if let (Ok(effective), Ok(termination)) = (effective, termination) {
                    let spec = ScheduleSpec {
                        effective_date: effective,
                        termination_date: termination,
                        frequency: Frequency::Annual,
                        roll: RollConvention::EffectiveDay,
                        business_day_convention: BusinessDayConvention::ModifiedFollowing,
                        accrual_calendar: calendar.id().clone(),
                        payment_calendar: calendar.id().clone(),
                        payment_lag: 2,
                        fixing_offset: -2,
                        generation: GenerationDirection::Backward,
                        stub: StubConvention::Short,
                    };
                    let schedule = data.make_schedule(&spec);
                    assert!(schedule.is_ok());
                }
            }
        }
    }
}

#[wasm_bindgen_test]
fn exported_date_function_runs() {
    let found = tenorquant_wasm::date_add_days("2026-02-28", 1);
    assert!(found.is_ok());
    if let Ok(found) = found {
        assert_eq!(found, "2026-03-01");
    }
}
