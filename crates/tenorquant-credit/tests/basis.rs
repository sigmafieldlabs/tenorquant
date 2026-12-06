//! Independent maturity-matched par-asset-swap/CDS-basis tests.

use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{
    BusinessDayConvention, Currency, Date, DayCount, Dual, Extrapolation, Frequency,
    GenerationDirection, Real, RollConvention, ScheduleSpec, StubConvention, Tenor, VariableId,
};
use tenorquant_credit::{
    AssetSwapConventions, CreditCurveKey, ParAssetSwap, ProtectionSide, RiskyBond, StandardCds,
    StandardCdsConvention, SurvivalCurve, SurvivalCurveRouting, SurvivalRoutingKind,
    bond_cds_basis, bond_cds_basis_with_asset_swap,
};
use tenorquant_data::{Measure, ReferenceData, Side, template_key};
use tenorquant_market::{
    ConstantCurve, CurveId, CurveSpec, CurveValueKind, InterpolationMethod, Market, MarketContext,
    MarketObjectId, Result,
};
use tenorquant_rates::{FixedRateBond, ForecastRouting, ForecastRoutingKind};

#[derive(Debug, Deserialize)]
struct Fixture {
    source: String,
    convention: String,
    trade_date: String,
    maturity: String,
    notional: f64,
    bond_coupon: f64,
    cds_coupon: f64,
    recovery_rate: f64,
    hazard_rate: f64,
    discount_continuous_rate: f64,
    bond_clean_price: f64,
    asset_swap_spread: f64,
    asset_swap_spread_including_upfront: f64,
    asset_swap_npv_including_upfront_at_fair: f64,
    cds_fair_spread: f64,
    basis: f64,
    basis_including_upfront: f64,
}

fn fixture() -> Result<Fixture> {
    serde_json::from_str(include_str!("data/bond_cds_basis.json"))
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))
}

fn date(value: &str) -> Result<Date> {
    Ok(value.parse()?)
}

fn credit_key(entity: &str) -> Result<CreditCurveKey> {
    Ok(CreditCurveKey {
        entity: entity.parse()?,
        tier: "SNR".parse()?,
        doc_clause: "XR".parse()?,
        currency: Currency::new("USD")?,
    })
}

fn market<T: Real>(fixture: &Fixture, discount_rate: T) -> Result<Market<T>> {
    let trade = date(&fixture.trade_date)?;
    let maturity = date(&fixture.maturity)?;
    let years = trade.days_until(maturity) as f64 / 365.0;
    let spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("CREDIT.BASIS")?,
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
    let discount = ConstantCurve::new(trade, discount_rate, DayCount::Act365F);
    let usd = Currency::new("USD")?;
    let discount_id = CurveId::new("USD.DISC")?;
    let survival_id = CurveId::new("CREDIT.BASIS")?;
    let mut builder = Market::builder()
        .with_curve(survival_id.clone(), Arc::new(survival))?
        .with_curve(discount_id.clone(), Arc::new(discount))?;
    let routing_id = MarketObjectId::<SurvivalRoutingKind>::new("CREDIT.SURVIVAL.ROUTING")?;
    let credit_key = credit_key("ENTITY.BASIS")?;
    builder.update_object(routing_id, SurvivalCurveRouting::new, |routing| {
        routing.insert(credit_key, survival_id);
    });
    let forecast_id = MarketObjectId::<ForecastRoutingKind>::new("RATES.FORECAST_ROUTING")?;
    let floating_index = "USD.SYNTHETIC3M".parse()?;
    builder.update_object(forecast_id, ForecastRouting::new, |routing| {
        routing.insert(floating_index, discount_id.clone());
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

fn schedule(fixture: &Fixture) -> Result<ScheduleSpec> {
    Ok(ScheduleSpec {
        effective_date: date(&fixture.trade_date)?,
        termination_date: date(&fixture.maturity)?,
        frequency: Frequency::Quarterly,
        roll: RollConvention::Day(20),
        business_day_convention: BusinessDayConvention::Following,
        accrual_calendar: "US.SETTLEMENT".parse()?,
        payment_calendar: "US.SETTLEMENT".parse()?,
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Backward,
        stub: StubConvention::Short,
    })
}

fn bond(fixture: &Fixture) -> Result<RiskyBond> {
    Ok(RiskyBond {
        bond: FixedRateBond {
            schedule: schedule(fixture)?,
            notional: fixture.notional,
            coupon_rate: fixture.bond_coupon,
            day_count: DayCount::Act360,
            currency: Currency::new("USD")?,
            settlement: date(&fixture.trade_date)?,
            redemption: 1.0,
            quote_key: template_key("BOND.BASIS", "3Y", Measure::Price, Side::Mid)?,
        },
        credit: credit_key("ENTITY.BASIS")?,
        recovery_rate: fixture.recovery_rate,
    })
}

fn asset_swap(bond: &RiskyBond) -> Result<ParAssetSwap> {
    Ok(ParAssetSwap::new(
        bond.bond.clone(),
        AssetSwapConventions {
            floating_index: "USD.SYNTHETIC3M".parse()?,
            floating_tenor: Tenor::Months(3),
            floating_day_count: DayCount::Act360,
        },
    ))
}

fn cds(fixture: &Fixture) -> Result<StandardCds> {
    Ok(StandardCds {
        credit: credit_key("ENTITY.BASIS")?,
        convention: StandardCdsConvention::usd()?,
        trade_date: date(&fixture.trade_date)?,
        maturity: date(&fixture.maturity)?,
        notional: fixture.notional,
        coupon: fixture.cds_coupon,
        recovery_rate: fixture.recovery_rate,
        side: ProtectionSide::Buyer,
        quote_key: template_key("CDS.BASIS", "3Y", Measure::ParRate, Side::Mid)?,
    })
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "actual {actual:.16e}, expected {expected:.16e}"
    );
}

#[test]
fn internal_asset_swap_matches_quantlib_and_reprices_to_zero() -> Result<()> {
    let fixture = fixture()?;
    let bond = bond(&fixture)?;
    let swap = asset_swap(&bond)?;
    let market = market::<f64>(&fixture, fixture.discount_continuous_rate)?;
    let context = context(&fixture)?;
    let clean = bond.clean_price(&market, &context)?;
    let zero = swap.value(clean, 0.0, &market, &context)?;
    close(zero.fixed_leg_pv, 1_065_527.0664969967, 1e-8);
    close(zero.floating_leg_pv, 95_856.43764851846, 1e-8);
    close(zero.upfront_pv, 25_923.5751856221, 1e-8);
    close(zero.spread_annuity, 3_227_670.082910311, 1e-7);
    close(zero.npv, -39_603.49131137459, 1e-8);
    let fair_spread = swap.fair_spread(clean, &market, &context)?;
    close(
        fair_spread,
        fixture.asset_swap_spread_including_upfront,
        1e-12,
    );
    let valuation = swap.value(clean, fair_spread, &market, &context)?;
    close(valuation.npv, 0.0, 1e-8);
    close(valuation.upfront_pv, 25_923.5751856221, 1e-8);
    close(fixture.asset_swap_npv_including_upfront_at_fair, 0.0, 0.0);
    let final_floating_notional = fixture.notional
        * market
            .discount(Currency::new("USD")?, Currency::new("USD")?)?
            .value(date(&fixture.maturity)?)?;
    close(
        valuation.fixed_leg_pv
            - valuation.floating_leg_pv
            - valuation.upfront_pv
            - final_floating_notional,
        fair_spread * valuation.spread_annuity,
        1e-8,
    );
    let excluded = swap
        .clone()
        .with_upfront_included(false)
        .fair_spread(clean, &market, &context)?;
    close(excluded, fixture.asset_swap_spread, 1e-12);
    let priced = bond_cds_basis_with_asset_swap(&bond, &cds(&fixture)?, &swap, &market, &context)?;
    close(
        priced.asset_swap_spread,
        fixture.asset_swap_spread_including_upfront,
        1e-12,
    );
    close(priced.cds_spread, fixture.cds_fair_spread, 1e-12);
    close(priced.basis, fixture.basis_including_upfront, 1e-12);
    close(priced.asset_swap_npv, 0.0, 1e-8);
    Ok(())
}

#[test]
fn internal_asset_swap_preserves_clean_price_and_curve_ad() -> Result<()> {
    let fixture = fixture()?;
    let id = VariableId::new("ASSET_SWAP.DISCOUNT")?;
    let market = market::<Dual>(
        &fixture,
        Dual::variable(id.clone(), fixture.discount_continuous_rate),
    )?;
    let context = context(&fixture)?;
    let bond = bond(&fixture)?;
    let swap = asset_swap(&bond)?;
    let clean = bond.clean_price(&market, &context)?;
    let fair_spread = swap.fair_spread(clean, &market, &context)?;
    close(
        fair_spread.value(),
        fixture.asset_swap_spread_including_upfront,
        1e-12,
    );
    assert!(fair_spread.derivative(&id).abs() > 1e-5);
    let priced = bond_cds_basis_with_asset_swap(&bond, &cds(&fixture)?, &swap, &market, &context)?;
    close(priced.basis.value(), fixture.basis_including_upfront, 1e-12);
    close(
        priced.basis.derivative(&id),
        priced.cds_spread.derivative(&id) - priced.asset_swap_spread.derivative(&id),
        1e-12,
    );
    close(priced.asset_swap_npv.value(), 0.0, 1e-8);
    close(priced.asset_swap_npv.derivative(&id), 0.0, 1e-8);
    Ok(())
}

#[test]
fn internal_asset_swap_rejects_seasoned_or_mismatched_contracts() -> Result<()> {
    let fixture = fixture()?;
    let bond = bond(&fixture)?;
    let swap = asset_swap(&bond)?;
    let market = market::<f64>(&fixture, fixture.discount_continuous_rate)?;
    let mut context = context(&fixture)?;
    context.valuation = date("2026-02-11")?;
    assert!(swap.fair_spread(100.0, &market, &context).is_err());
    let context = self::context(&fixture)?;
    let mut other_bond = bond.clone();
    other_bond.bond.notional *= 2.0;
    assert!(
        bond_cds_basis_with_asset_swap(&other_bond, &cds(&fixture)?, &swap, &market, &context,)
            .is_err()
    );
    Ok(())
}

#[test]
fn basis_matches_independent_asset_swap_and_standard_cds() -> Result<()> {
    let fixture = fixture()?;
    assert!(fixture.source.contains("AssetSwap"));
    assert!(fixture.source.contains("IsdaCdsEngine"));
    assert!(fixture.convention.contains("CDS fair spread -"));
    let bond = bond(&fixture)?;
    let cds = cds(&fixture)?;
    let market = market::<f64>(&fixture, fixture.discount_continuous_rate)?;
    let context = context(&fixture)?;
    close(
        bond.clean_price(&market, &context)?,
        fixture.bond_clean_price,
        1e-10,
    );
    let report = bond_cds_basis(&bond, &cds, fixture.asset_swap_spread, &market, &context)?;
    close(report.asset_swap_spread, fixture.asset_swap_spread, 0.0);
    close(report.cds_spread, fixture.cds_fair_spread, 1e-12);
    close(report.basis, fixture.basis, 1e-12);
    close(
        report.basis,
        report.cds_spread - report.asset_swap_spread,
        1e-15,
    );
    Ok(())
}

#[test]
fn basis_rejects_mismatched_terms_and_invalid_spread() -> Result<()> {
    let fixture = fixture()?;
    let bond = bond(&fixture)?;
    let cds = cds(&fixture)?;
    let market = market::<f64>(&fixture, fixture.discount_continuous_rate)?;
    let context = context(&fixture)?;
    assert!(bond_cds_basis(&bond, &cds, f64::NAN, &market, &context,).is_err());
    let mut other_entity = cds.clone();
    other_entity.credit = credit_key("ENTITY.OTHER")?;
    assert!(
        bond_cds_basis(
            &bond,
            &other_entity,
            fixture.asset_swap_spread,
            &market,
            &context,
        )
        .is_err()
    );
    let mut other_maturity = cds.clone();
    other_maturity.maturity = date("2029-09-20")?;
    assert!(
        bond_cds_basis(
            &bond,
            &other_maturity,
            fixture.asset_swap_spread,
            &market,
            &context,
        )
        .is_err()
    );
    let mut other_notional = cds.clone();
    other_notional.notional *= 2.0;
    assert!(
        bond_cds_basis(
            &bond,
            &other_notional,
            fixture.asset_swap_spread,
            &market,
            &context,
        )
        .is_err()
    );
    let mut other_recovery = cds;
    other_recovery.recovery_rate = 0.35;
    assert!(
        bond_cds_basis(
            &bond,
            &other_recovery,
            fixture.asset_swap_spread,
            &market,
            &context,
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn basis_preserves_discount_curve_derivatives() -> Result<()> {
    let fixture = fixture()?;
    let id = VariableId::new("BASIS.DISCOUNT")?;
    let market = market::<Dual>(
        &fixture,
        Dual::variable(id.clone(), fixture.discount_continuous_rate),
    )?;
    let report = bond_cds_basis(
        &bond(&fixture)?,
        &cds(&fixture)?,
        fixture.asset_swap_spread,
        &market,
        &context(&fixture)?,
    )?;
    close(report.cds_spread.value(), fixture.cds_fair_spread, 1e-12);
    close(report.basis.value(), fixture.basis, 1e-12);
    close(
        report.basis.derivative(&id),
        report.cds_spread.derivative(&id),
        1e-12,
    );
    Ok(())
}
