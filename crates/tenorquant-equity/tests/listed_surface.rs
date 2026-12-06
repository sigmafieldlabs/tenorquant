//! Exchange-rule and independent BlackCalculator listed-surface tests.

use serde::Deserialize;
use tenorquant_core::{Calendar, Date};
use tenorquant_data::ReferenceData;
use tenorquant_equity::{
    ExerciseStyle, ExpiryRule, ListedOptionContract, ListedOptionSurface, OptionType,
    SettlementType, price_european_index_option,
};
use tenorquant_market::{Result, VolatilitySurface};

#[derive(Debug, Deserialize)]
struct Fixture {
    source: String,
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
struct Case {
    contract: String,
    multiplier: f64,
    forward: f64,
    discount_factor: f64,
    expiries: Vec<f64>,
    strikes: Vec<f64>,
    volatilities: Vec<Vec<f64>>,
    prices: Vec<Vec<Price>>,
}

#[derive(Debug, Deserialize)]
struct Price {
    call: f64,
    put: f64,
}

fn fixture() -> Result<Fixture> {
    serde_json::from_str(include_str!("data/listed_surface.json"))
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "actual {actual:.16e}, expected {expected:.16e}"
    );
}

fn calendar() -> Result<Calendar> {
    Ok(Calendar::weekends_only("TEST.CALENDAR".parse()?)?)
}

fn contract(case: &Case) -> Result<ListedOptionContract> {
    match case.contract.as_str() {
        "HSI" => ListedOptionContract::hsi("TEST.CALENDAR".parse()?),
        "SPX" => ListedOptionContract::spx("TEST.CALENDAR".parse()?),
        other => Err(tenorquant_market::Error::InvalidSpecification(format!(
            "unknown fixture contract {other}"
        ))),
    }
}

#[test]
fn exchange_metadata_and_expiry_rules_are_explicit() -> Result<()> {
    let calendar = calendar()?;
    let hsi = ListedOptionContract::hsi(calendar.id().clone())?;
    assert_eq!(hsi.multiplier, 50.0);
    assert_eq!(hsi.exercise_style, ExerciseStyle::European);
    assert_eq!(hsi.settlement, SettlementType::Cash);
    assert_eq!(
        hsi.expiry_rule,
        ExpiryRule::BusinessDayBeforeLastBusinessDay
    );
    assert_eq!(
        hsi.expiry_date(2026, 3, &calendar)?,
        Date::from_ymd(2026, 3, 30)?
    );
    assert_eq!(
        hsi.expiry_date(2026, 2, &calendar)?,
        Date::from_ymd(2026, 2, 26)?
    );
    let spx = ListedOptionContract::spx(calendar.id().clone())?;
    assert_eq!(spx.multiplier, 100.0);
    assert_eq!(
        spx.expiry_date(2026, 3, &calendar)?,
        Date::from_ymd(2026, 3, 20)?
    );
    let mut american = spx.clone();
    american.exercise_style = ExerciseStyle::American;
    assert!(
        price_european_index_option(&american, 100.0, 100.0, 0.97, 0.2, 1.0, OptionType::Call)
            .is_err()
    );
    Ok(())
}

#[test]
fn listed_surface_prices_match_quantlib_and_put_call_parity() -> Result<()> {
    let fixture = fixture()?;
    assert!(fixture.source.contains("QuantLib-Python 1.44"));
    for case in &fixture.cases {
        let contract = contract(case)?;
        let surface = VolatilitySurface::new(
            Date::EPOCH,
            case.expiries.clone(),
            case.strikes.clone(),
            case.volatilities.clone(),
        )?;
        let listed = ListedOptionSurface::new(contract.clone(), surface)?;
        for (expiry_index, expiry) in case.expiries.iter().enumerate() {
            let row = case.volatilities.get(expiry_index).ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification("missing volatility row".into())
            })?;
            let price_row = case.prices.get(expiry_index).ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification("missing price row".into())
            })?;
            for (strike_index, strike) in case.strikes.iter().enumerate() {
                let expected = price_row.get(strike_index).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification("missing option price".into())
                })?;
                let call = listed.price(
                    *expiry,
                    case.forward,
                    *strike,
                    case.discount_factor,
                    OptionType::Call,
                )?;
                let put = listed.price(
                    *expiry,
                    case.forward,
                    *strike,
                    case.discount_factor,
                    OptionType::Put,
                )?;
                close(call, expected.call, 1e-10);
                close(put, expected.put, 1e-10);
                close(
                    call - put,
                    case.multiplier * case.discount_factor * (case.forward - strike),
                    1e-10,
                );
                let volatility = row.get(strike_index).copied().ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification("missing volatility".into())
                })?;
                close(listed.volatility(*expiry, *strike)?, volatility, 1e-14);
            }
        }
    }
    Ok(())
}

#[test]
fn calendar_identity_and_reference_resolution_are_checked() -> Result<()> {
    let contract = ListedOptionContract::hsi("TEST.CALENDAR".parse()?)?;
    let other = Calendar::weekends_only("OTHER".parse()?)?;
    assert!(contract.expiry_date(2026, 3, &other).is_err());
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    assert!(
        contract
            .expiry_date_with_reference_data(2026, 3, &data)
            .is_err()
    );
    let spx = ListedOptionContract::spx("US.SETTLEMENT".parse()?)?;
    assert_eq!(
        spx.expiry_date_with_reference_data(2026, 3, &data)?,
        Date::from_ymd(2026, 3, 20)?
    );
    Ok(())
}

#[test]
fn surface_rejects_unsupported_or_arbitrageable_inputs() -> Result<()> {
    let contract = ListedOptionContract::hsi("TEST.CALENDAR".parse()?)?;
    let invalid = VolatilitySurface::new(
        Date::EPOCH,
        vec![1.0, 2.0],
        vec![80.0, 100.0],
        vec![vec![0.4, 0.4], vec![0.1, 0.1]],
    )?;
    assert!(ListedOptionSurface::new(contract, invalid).is_err());
    Ok(())
}
