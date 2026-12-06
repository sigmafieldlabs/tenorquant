//! Risky-bond, credit-risk, and idempotent event-settlement tests.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{
    BusinessDayConvention, Currency, Date, DayCount, Extrapolation, Frequency, GenerationDirection,
    Real, RollConvention, ScheduleSpec, StubConvention,
};
use tenorquant_credit::{
    CreditCurveKey, CreditEvent, CreditEventBook, CreditEventKind, CreditEventStatus, RiskyBond,
    SurvivalCurve, SurvivalCurveRouting, SurvivalRoutingKind, cs01, jump_to_default_pnl,
    recovery_risk,
};
use tenorquant_data::{Measure, ReferenceData, Side, template_key};
use tenorquant_market::{
    ConstantCurve, CurveId, CurveSpec, CurveValueKind, InterpolationMethod, Market, MarketContext,
    MarketObjectId, Result,
};
use tenorquant_rates::FixedRateBond;

#[derive(Debug, Deserialize)]
struct Fixture {
    source: String,
    valuation_date: String,
    maturity: String,
    notional: f64,
    coupon: f64,
    recovery_rate: f64,
    discount_continuous_rate: f64,
    npv: f64,
    cs01: f64,
    recovery_risk: f64,
    jump_to_default_pnl: f64,
    clean_price: f64,
    dirty_price: f64,
    accrued_amount: f64,
    cashflows: Vec<Cashflow>,
    survival: Vec<Node>,
}

#[derive(Debug, Deserialize)]
struct Cashflow {
    date: String,
    amount: f64,
}

#[derive(Debug, Clone, Deserialize)]
struct Node {
    date: String,
    value: f64,
}

fn fixture() -> Result<Fixture> {
    serde_json::from_str(include_str!("data/risky_bond.json"))
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))
}

fn date(value: &str) -> Result<Date> {
    Ok(value.parse()?)
}

fn credit_key() -> Result<CreditCurveKey> {
    Ok(CreditCurveKey {
        entity: "ENTITY.RISKY".parse()?,
        tier: "SNR".parse()?,
        doc_clause: "XR".parse()?,
        currency: Currency::new("USD")?,
    })
}

fn market<T: Real>(fixture: &Fixture) -> Result<Market<T>> {
    let valuation = date(&fixture.valuation_date)?;
    let spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("CREDIT.RISKY")?,
        currency: None,
        valuation_date: valuation,
        nodes: fixture
            .survival
            .iter()
            .map(|node| date(&node.date))
            .collect::<Result<_>>()?,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::SurvivalProbability,
    };
    let survival = SurvivalCurve::new(
        spec,
        fixture
            .survival
            .iter()
            .map(|node| T::from_f64(node.value))
            .collect(),
    )?;
    let discount = ConstantCurve::new(
        valuation,
        T::from_f64(fixture.discount_continuous_rate),
        DayCount::Act365F,
    );
    let usd = Currency::new("USD")?;
    let discount_id = CurveId::new("USD.DISC")?;
    let survival_id = CurveId::new("CREDIT.RISKY")?;
    let mut builder = Market::builder()
        .with_curve(survival_id.clone(), Arc::new(survival))?
        .with_curve(discount_id.clone(), Arc::new(discount))?;
    let routing_id = MarketObjectId::<SurvivalRoutingKind>::new("CREDIT.SURVIVAL.ROUTING")?;
    let credit_key = credit_key()?;
    builder.update_object(routing_id, SurvivalCurveRouting::new, |routing| {
        routing.insert(credit_key, survival_id);
    });
    builder.with_discount_route(usd, usd, discount_id).build()
}

fn context(fixture: &Fixture) -> Result<MarketContext> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    Ok(MarketContext::new(
        date(&fixture.valuation_date)?,
        Arc::new(data),
    ))
}

fn bond(fixture: &Fixture) -> Result<RiskyBond> {
    let schedule = ScheduleSpec {
        effective_date: date(&fixture.valuation_date)?,
        termination_date: date(&fixture.maturity)?,
        frequency: Frequency::Annual,
        roll: RollConvention::Day(2),
        business_day_convention: BusinessDayConvention::Following,
        accrual_calendar: "US.SETTLEMENT".parse()?,
        payment_calendar: "US.SETTLEMENT".parse()?,
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Forward,
        stub: StubConvention::Short,
    };
    Ok(RiskyBond {
        bond: FixedRateBond {
            schedule,
            notional: fixture.notional,
            coupon_rate: fixture.coupon,
            day_count: DayCount::Act360,
            currency: Currency::new("USD")?,
            settlement: date(&fixture.valuation_date)?,
            redemption: 1.0,
            quote_key: template_key("BOND.RISKY", "3Y", Measure::Price, Side::Mid)?,
        },
        credit: credit_key()?,
        recovery_rate: fixture.recovery_rate,
    })
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "actual {actual:.16e}, expected {expected:.16e}"
    );
}

#[test]
fn risky_bond_matches_quantlib_price_and_cashflows() -> Result<()> {
    let fixture = fixture()?;
    assert!(
        fixture
            .source
            .contains("QuantLib-Python 1.44 RiskyBondEngine")
    );
    let bond = bond(&fixture)?;
    let market = market::<f64>(&fixture)?;
    let context = context(&fixture)?;
    let flows = bond.bond.cashflows(&context)?;
    let mut expected_by_date = BTreeMap::new();
    for expected in &fixture.cashflows {
        expected_by_date
            .entry(expected.date.clone())
            .and_modify(|amount: &mut f64| *amount += expected.amount)
            .or_insert(expected.amount);
    }
    assert_eq!(flows.len(), expected_by_date.len());
    for actual in &flows {
        let expected = expected_by_date
            .get(&actual.payment.to_string())
            .copied()
            .ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification(
                    "unexpected cashflow date in risky-bond test".into(),
                )
            })?;
        close(actual.amount, expected, 1e-8);
    }
    close(bond.value(&market, &context)?, fixture.npv, 1e-6);
    close(
        bond.survival_value(&market, &context)? + bond.default_recovery_value(&market, &context)?,
        fixture.npv,
        1e-6,
    );
    close(
        bond.clean_price(&market, &context)?,
        fixture.clean_price,
        1e-10,
    );
    close(
        bond.dirty_price(&market, &context)?,
        fixture.dirty_price,
        1e-10,
    );
    close(
        bond.accrued_interest(context.valuation, &context)?,
        fixture.accrued_amount,
        1e-10,
    );
    Ok(())
}

#[test]
fn credit_risk_measures_match_independent_reference_values() -> Result<()> {
    let fixture = fixture()?;
    let bond = bond(&fixture)?;
    let market = market::<f64>(&fixture)?;
    let context = context(&fixture)?;
    close(cs01(&bond, &market, &context)?, fixture.cs01, 1e-6);
    close(
        recovery_risk(&bond, &market, &context, 0.01)?,
        fixture.recovery_risk,
        1e-6,
    );
    close(
        jump_to_default_pnl(&bond, &market, &context)?,
        fixture.jump_to_default_pnl,
        1e-6,
    );
    Ok(())
}

#[test]
fn default_and_auction_events_are_idempotent_and_explicit() -> Result<()> {
    let fixture = fixture()?;
    let bond = bond(&fixture)?;
    let market = market::<f64>(&fixture)?;
    let context = context(&fixture)?;
    let event = CreditEvent {
        id: "DEFAULT-1".into(),
        entity: bond.credit.entity.clone(),
        determination_date: date("2026-01-01")?,
        settlement_date: date("2026-01-05")?,
        kind: CreditEventKind::Default,
        recovery_rate: None,
        sequence: None,
    };
    let mut book = CreditEventBook::new();
    let first = book.apply_to_product(bond.clone(), event.clone(), &context)?;
    let second = book.apply_to_product(bond.clone(), event.clone(), &context)?;
    assert_eq!(book.events().count(), 1);
    let first_settlement = first.settlement(&market, &context)?;
    let second_settlement = second.settlement(&market, &context)?;
    close(first_settlement.total, second_settlement.total, 1e-12);
    close(first_settlement.accrued_premium, 0.0, 1e-12);
    let days = context.valuation.days_until(event.settlement_date) as f64 / 365.0;
    close(
        first_settlement.recovery_payment,
        400_000.0 * (-0.03 * days).exp(),
        1e-6,
    );
    let mut conflicting = event.clone();
    conflicting.settlement_date = date("2027-07-06")?;
    assert!(
        book.apply_to_product(bond.clone(), conflicting, &context)
            .is_err()
    );

    let auction = CreditEvent {
        id: "AUCTION-1".into(),
        recovery_rate: Some(0.35),
        sequence: None,
        ..event
    };
    let auction_position = book.apply_to_product(bond, auction.clone(), &context)?;
    let auction_settlement = auction_position.settlement(&market, &context)?;
    close(
        auction_settlement.recovery_payment,
        350_000.0 * (-0.03 * days).exp(),
        1e-6,
    );
    assert_eq!(book.events().count(), 2);
    let applied = book.apply(auction.clone())?;
    assert_eq!(applied.status, CreditEventStatus::AlreadyApplied);
    Ok(())
}
