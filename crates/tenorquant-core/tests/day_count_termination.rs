//! Independent 30E/360 ISDA termination and Eurobond day-count tests.

use serde::Deserialize;
use tenorquant_core::{Date, DayCount, DayCountContext, Result};

#[derive(Debug, Deserialize)]
struct Fixture {
    source: String,
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    start: String,
    end: String,
    isda_default: f64,
    isda_termination: f64,
    eurobond: f64,
}

fn date(value: &str) -> Result<Date> {
    value.parse()
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-12,
        "actual {actual}, expected {expected}"
    );
}

#[test]
fn termination_and_eurobond_rules_match_quantlib() -> Result<()> {
    let fixture: Fixture = serde_json::from_str(include_str!("data/day_count_termination.json"))
        .map_err(|error| tenorquant_core::Error::InvalidInput(error.to_string()))?;
    assert!(fixture.source.contains("QuantLib-Python 1.44"));
    for case in fixture.cases {
        let start = date(&case.start)?;
        let end = date(&case.end)?;
        close(
            DayCount::ThirtyE360Isda.year_fraction(start, end, DayCountContext::default())?,
            case.isda_default,
        );
        close(
            DayCount::ThirtyE360Isda.year_fraction_with_termination(
                start,
                end,
                Some(end),
                DayCountContext::default(),
            )?,
            case.isda_termination,
        );
        close(
            DayCount::Thirty360Eurobond.year_fraction_with_termination(
                start,
                end,
                Some(end),
                DayCountContext::default(),
            )?,
            case.eurobond,
        );
        close(
            DayCount::ThirtyE360.year_fraction(start, end, DayCountContext::default())?,
            case.eurobond,
        );
        assert!(!case.name.is_empty());
    }
    Ok(())
}
