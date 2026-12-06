//! Independent ISDA standard-CDS dates and clean/dirty upfront tests.

use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{Currency, Date, DayCount, Extrapolation, Real};
use tenorquant_credit::{
    CreditCurveKey, CreditEvent, CreditEventBook, CreditEventKind, CreditEventStatus, StandardCds,
    StandardCdsConvention, SurvivalCurve, SurvivalCurveRouting, SurvivalRoutingKind, cs01,
    jump_to_default_pnl, recovery_risk,
};
use tenorquant_data::{Measure, ReferenceData, Side, template_key};
use tenorquant_market::{
    ConstantCurve, CurveId, CurveSpec, CurveValueKind, InterpolationMethod, Market, MarketContext,
    MarketObjectId, Result,
};
use tenorquant_pricing::Priceable;

#[derive(Debug, Deserialize)]
struct Fixture {
    source: String,
    trade_date: String,
    maturity: String,
    notional: f64,
    coupon: f64,
    recovery_rate: f64,
    hazard_rate: f64,
    discount_continuous_rate: f64,
    schedule: Vec<String>,
    npv: f64,
    cs01: f64,
    recovery_risk: f64,
    jump_to_default_pnl: f64,
    coupon_leg_npv: f64,
    default_leg_npv: f64,
    accrual_rebate_npv: f64,
    accrual_rebate: Cashflow,
    fair_upfront: f64,
    fair_spread: f64,
}

#[derive(Debug, Deserialize)]
struct Cashflow {
    date: String,
    amount: f64,
}

fn fixture() -> Result<Fixture> {
    serde_json::from_str(include_str!("data/standard_cds.json"))
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))
}

fn date(value: &str) -> Result<Date> {
    Ok(value.parse()?)
}

fn credit_key() -> Result<CreditCurveKey> {
    Ok(CreditCurveKey {
        entity: "ENTITY.STANDARD".parse()?,
        tier: "SNR".parse()?,
        doc_clause: "XR".parse()?,
        currency: Currency::new("USD")?,
    })
}

fn market<T: Real>(fixture: &Fixture) -> Result<Market<T>> {
    let trade = date(&fixture.trade_date)?;
    let maturity = date(&fixture.maturity)?;
    let years = trade.days_until(maturity) as f64 / 365.0;
    let spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("CREDIT.STANDARD")?,
        currency: None,
        valuation_date: trade,
        nodes: vec![trade, maturity],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::SurvivalProbability,
    };
    let survival = SurvivalCurve::new(
        spec,
        vec![
            T::from_f64(1.0),
            T::from_f64((-fixture.hazard_rate * years).exp()),
        ],
    )?;
    let discount = ConstantCurve::new(
        trade,
        T::from_f64(fixture.discount_continuous_rate),
        DayCount::Act365F,
    );
    let usd = Currency::new("USD")?;
    let discount_id = CurveId::new("USD.DISC")?;
    let survival_id = CurveId::new("CREDIT.STANDARD")?;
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
        date(&fixture.trade_date)?,
        Arc::new(data),
    ))
}

fn cds(fixture: &Fixture) -> Result<StandardCds> {
    Ok(StandardCds {
        credit: credit_key()?,
        convention: StandardCdsConvention::usd()?,
        trade_date: date(&fixture.trade_date)?,
        maturity: date(&fixture.maturity)?,
        notional: fixture.notional,
        coupon: fixture.coupon,
        recovery_rate: fixture.recovery_rate,
        side: tenorquant_credit::ProtectionSide::Buyer,
        quote_key: template_key("CDS.STANDARD", "3Y", Measure::ParRate, Side::Mid)?,
    })
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "actual {actual:.16e}, expected {expected:.16e}"
    );
}

#[test]
fn standard_cds_matches_isda_engine_and_clean_upfront() -> Result<()> {
    let fixture = fixture()?;
    assert!(
        fixture
            .source
            .contains("QuantLib-Python 1.44 IsdaCdsEngine")
    );
    let cds = cds(&fixture)?;
    let context = context(&fixture)?;
    let market = market::<f64>(&fixture)?;
    let dates = cds.dates(&context)?;
    assert_eq!(dates.stepin, date("2026-02-11")?);
    assert_eq!(dates.cash_settlement, fixture.accrual_rebate.date.parse()?);
    let boundaries = std::iter::once(dates.accrual_begin.to_string())
        .chain(
            dates
                .periods
                .iter()
                .map(|period| period.accrual_end.to_string()),
        )
        .collect::<Vec<_>>();
    assert_eq!(boundaries, fixture.schedule);
    close(
        cds.accrued_premium(&context)?,
        fixture.accrual_rebate.amount,
        1e-9,
    );
    let valuation = cds.valuation(&market, &context)?;
    close(valuation.premium_leg, -fixture.coupon_leg_npv, 1e-6);
    close(valuation.protection_leg, fixture.default_leg_npv, 1e-6);
    close(
        valuation.accrued_rebate_npv,
        fixture.accrual_rebate_npv,
        1e-6,
    );
    close(valuation.npv, fixture.npv, 1e-6);
    close(valuation.fair_spread, fixture.fair_spread, 1e-12);
    close(
        valuation.clean_upfront_fraction,
        fixture.fair_upfront,
        1e-12,
    );
    close(
        valuation.clean_upfront,
        fixture.fair_upfront * fixture.notional,
        1e-6,
    );
    close(
        valuation.dirty_cash_settlement + valuation.accrued_premium,
        valuation.clean_upfront,
        1e-9,
    );
    close(
        valuation.dirty_upfront * fixture.notional,
        valuation.dirty_cash_settlement,
        1e-9,
    );
    close(*cds.price(&market, &context)?.pv(), valuation.npv, 1e-9);
    Ok(())
}

#[test]
fn standard_cds_side_and_invalid_conventions_are_checked() -> Result<()> {
    let fixture = fixture()?;
    let context = context(&fixture)?;
    let market = market::<f64>(&fixture)?;
    let buyer = cds(&fixture)?;
    let buyer_value = buyer.valuation(&market, &context)?;
    let mut seller = buyer.clone();
    seller.side = tenorquant_credit::ProtectionSide::Seller;
    let seller_value = seller.valuation(&market, &context)?;
    close(seller_value.npv, -buyer_value.npv, 1e-9);
    close(seller_value.clean_upfront, -buyer_value.clean_upfront, 1e-9);
    let mut invalid = buyer;
    invalid.maturity = date("2029-07-20")?;
    assert!(invalid.dates(&context).is_err());
    let mut unknown = cds(&fixture)?;
    unknown.convention.calendar = "UNKNOWN.CALENDAR".parse()?;
    assert!(unknown.dates(&context).is_err());
    Ok(())
}

#[test]
fn clean_upfront_round_trip_recovers_flat_hazard() -> Result<()> {
    let fixture = fixture()?;
    let cds = cds(&fixture)?;
    let context = context(&fixture)?;
    let market = market::<f64>(&fixture)?;
    let target = cds.valuation(&market, &context)?.clean_upfront_fraction;
    close(target, fixture.fair_upfront, 1e-12);
    let hazard = cds.implied_hazard_rate(target, &market, &context)?;
    close(hazard, fixture.hazard_rate, 1e-9);
    close(
        cds.clean_upfront(&market, &context)? / fixture.notional,
        target,
        1e-12,
    );
    let mut seller = cds;
    seller.side = tenorquant_credit::ProtectionSide::Seller;
    assert!(
        seller
            .implied_hazard_rate(target, &market, &context)
            .is_err()
    );
    Ok(())
}

#[test]
fn standard_cds_risk_measures_match_isda_reference() -> Result<()> {
    let fixture = fixture()?;
    let cds = cds(&fixture)?;
    let market = market::<f64>(&fixture)?;
    let context = context(&fixture)?;
    close(cs01(&cds, &market, &context)?, fixture.cs01, 1e-6);
    close(
        recovery_risk(&cds, &market, &context, 0.01)?,
        fixture.recovery_risk,
        1e-6,
    );
    close(
        jump_to_default_pnl(&cds, &market, &context)?,
        fixture.jump_to_default_pnl,
        1e-6,
    );
    Ok(())
}

#[test]
fn standard_cds_event_settlement_preserves_accrual_sign_and_idempotence() -> Result<()> {
    let fixture = fixture()?;
    let cds = cds(&fixture)?;
    let market = market::<f64>(&fixture)?;
    let context = context(&fixture)?;
    let event = CreditEvent {
        id: "STANDARD-DEFAULT-1".into(),
        entity: cds.credit.entity.clone(),
        determination_date: date(&fixture.trade_date)?,
        settlement_date: fixture.accrual_rebate.date.parse()?,
        kind: CreditEventKind::Default,
        recovery_rate: None,
        sequence: None,
    };
    let mut book = CreditEventBook::new();
    let first = book.apply_to_product(cds.clone(), event.clone(), &context)?;
    let second = book.apply_to_product(cds.clone(), event.clone(), &context)?;
    assert_eq!(book.events().count(), 1);
    let first_settlement = first.settlement(&market, &context)?;
    let second_settlement = second.settlement(&market, &context)?;
    close(first_settlement.total, second_settlement.total, 1e-9);
    let discount = (-0.03_f64 * 3.0 / 365.0).exp();
    close(
        first_settlement.recovery_payment,
        600_000.0 * discount,
        1e-6,
    );
    close(
        first_settlement.accrued_premium,
        -fixture.accrual_rebate.amount * discount,
        1e-6,
    );
    close(
        first_settlement.total,
        (600_000.0 - fixture.accrual_rebate.amount) * discount,
        1e-6,
    );
    let already = book.apply(event.clone())?;
    assert_eq!(already.status, CreditEventStatus::AlreadyApplied);

    let auction = CreditEvent {
        id: "STANDARD-AUCTION-1".into(),
        recovery_rate: Some(0.35),
        sequence: None,
        ..event
    };
    let auction_position = book.apply_to_product(cds, auction.clone(), &context)?;
    let auction_settlement = auction_position.settlement(&market, &context)?;
    close(
        auction_settlement.recovery_payment,
        650_000.0 * discount,
        1e-6,
    );
    close(
        auction_settlement.accrued_premium,
        -fixture.accrual_rebate.amount * discount,
        1e-6,
    );
    assert_eq!(book.events().count(), 2);
    Ok(())
}
