//! Independent CDS references, survival identities, calibration, and intrinsic index tests.

use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{
    BusinessDayConvention, Currency, Date, DayCount, Dual, Extrapolation, Frequency,
    GenerationDirection, Real, RollConvention, ScheduleSpec, StubConvention, VariableId,
};
use tenorquant_credit::{
    CdsIndex, CdsIndexConstituent, CreditCurveKey, CreditDefaultSwap, ProtectionSide,
    SURVIVAL_ROUTING_ID, SurvivalCurve, SurvivalCurveBuilder, SurvivalCurveRouting,
    SurvivalRoutingKind, survival_curve,
};
use tenorquant_data::{
    AsOf, Measure, Quote, QuoteStatus, ReferenceData, Side, SnapshotBuilder, SourceId, Timestamp,
    template_key,
};
use tenorquant_market::{
    CalibrationInstrument, ConstantCurve, Curve, CurveId, CurveSpec, CurveValueKind,
    InterpolationMethod, Market, MarketContext, MarketObjectBuilder, MarketObjectId,
    NodeCurveBuilder, ParentMarket, Result, SolverAlgorithm, SolverOptions, SolverProgram, solve,
};
use tenorquant_pricing::Priceable;

#[derive(Debug, Deserialize)]
struct Fixture {
    source: String,
    valuation_date: String,
    recovery_rate: f64,
    discount_continuous_rate: f64,
    piecewise: ReferenceCase,
    flat: ReferenceCase,
    flat_one_year: ReferenceCase,
    piecewise_survival: Vec<Node>,
    flat_survival: Vec<Node>,
}

#[derive(Debug, Deserialize)]
struct ReferenceCase {
    maturity: String,
    coupon: f64,
    npv: f64,
    coupon_leg_npv: f64,
    default_leg_npv: f64,
    coupon_leg_bps: f64,
    fair_spread: f64,
    payment_dates: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct Node {
    date: String,
    value: f64,
}

fn fixture() -> Result<Fixture> {
    serde_json::from_str(include_str!("data/cds.json"))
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

fn curve_spec(id: &str, nodes: &[Node]) -> Result<CurveSpec> {
    Ok(CurveSpec {
        schema_version: 1,
        id: CurveId::new(id)?,
        currency: None,
        valuation_date: date(
            &nodes
                .first()
                .ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification("missing curve origin".into())
                })?
                .date,
        )?,
        nodes: nodes
            .iter()
            .map(|node| date(&node.date))
            .collect::<Result<_>>()?,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::SurvivalProbability,
    })
}

fn add_curve<T: Real>(
    mut builder: tenorquant_market::MarketBuilder<T>,
    id: &str,
    key: &CreditCurveKey,
    spec: CurveSpec,
    values: &[f64],
) -> Result<tenorquant_market::MarketBuilder<T>> {
    let curve = SurvivalCurve::new(spec, values.iter().copied().map(T::from_f64).collect())?;
    let curve_id = CurveId::new(id)?;
    builder = builder.with_curve(curve_id.clone(), Arc::new(curve))?;
    let routing_id = MarketObjectId::<SurvivalRoutingKind>::new(SURVIVAL_ROUTING_ID)?;
    builder.update_object(routing_id, SurvivalCurveRouting::new, |routing| {
        routing.insert(key.clone(), curve_id);
    });
    Ok(builder)
}

fn market<T: Real>(fixture: &Fixture) -> Result<Market<T>> {
    let valuation = date(&fixture.valuation_date)?;
    let discount_id = CurveId::new("USD.DISC")?;
    let discount = ConstantCurve::new(
        valuation,
        T::from_f64(fixture.discount_continuous_rate),
        DayCount::Act365F,
    );
    let usd = Currency::new("USD")?;
    let mut builder = Market::builder().with_curve(discount_id.clone(), Arc::new(discount))?;
    builder = add_curve(
        builder,
        "CREDIT.TEST",
        &credit_key("ENTITY.TEST")?,
        curve_spec("CREDIT.TEST", &fixture.piecewise_survival)?,
        &fixture
            .piecewise_survival
            .iter()
            .map(|node| node.value)
            .collect::<Vec<_>>(),
    )?;
    builder = add_curve(
        builder,
        "CREDIT.SECOND",
        &credit_key("ENTITY.SECOND")?,
        curve_spec("CREDIT.SECOND", &fixture.flat_survival)?,
        &fixture
            .flat_survival
            .iter()
            .map(|node| node.value)
            .collect::<Vec<_>>(),
    )?;
    builder.with_discount_route(usd, usd, discount_id).build()
}

fn schedule(valuation: Date, maturity: Date) -> Result<ScheduleSpec> {
    Ok(ScheduleSpec {
        effective_date: valuation,
        termination_date: maturity,
        frequency: Frequency::Quarterly,
        roll: RollConvention::Day(2),
        business_day_convention: BusinessDayConvention::Unadjusted,
        accrual_calendar: "US.SETTLEMENT".parse()?,
        payment_calendar: "US.SETTLEMENT".parse()?,
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Forward,
        stub: StubConvention::Short,
    })
}

fn cds(fixture: &Fixture, case: &ReferenceCase, entity: &str) -> Result<CreditDefaultSwap> {
    let valuation = date(&fixture.valuation_date)?;
    let term = if case.maturity == "2027-01-02" {
        "1Y"
    } else {
        "3Y"
    };
    Ok(CreditDefaultSwap {
        credit: credit_key(entity)?,
        schedule: schedule(valuation, date(&case.maturity)?)?,
        notional: 1_000_000.0,
        coupon: case.coupon,
        recovery_rate: fixture.recovery_rate,
        day_count: DayCount::Act360,
        settles_accrual: true,
        pays_at_default_time: false,
        payment_convention: BusinessDayConvention::Unadjusted,
        side: ProtectionSide::Buyer,
        quote_key: template_key(&format!("CDS.{entity}"), term, Measure::ParRate, Side::Mid)?,
    })
}

fn context(fixture: &Fixture) -> Result<MarketContext> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    Ok(MarketContext::new(
        date(&fixture.valuation_date)?,
        Arc::new(data),
    ))
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "actual {actual:.16e}, expected {expected:.16e}"
    );
}

#[test]
fn cds_legs_and_fair_spread_match_quantlib() -> Result<()> {
    let fixture = fixture()?;
    assert!(fixture.source.contains("QuantLib-Python 1.44"));
    let market = market::<f64>(&fixture)?;
    let context = context(&fixture)?;
    let cds = cds(&fixture, &fixture.piecewise, "ENTITY.TEST")?;
    let valuation = cds.valuation(&market, &context)?;
    close(valuation.npv, fixture.piecewise.npv, 1e-7);
    close(
        -valuation.premium_leg,
        fixture.piecewise.coupon_leg_npv,
        1e-7,
    );
    close(
        valuation.protection_leg,
        fixture.piecewise.default_leg_npv,
        1e-7,
    );
    close(
        -valuation.risky_annuity * 1e-4,
        fixture.piecewise.coupon_leg_bps,
        1e-9,
    );
    close(
        cds.fair_spread(&market, &context)?,
        fixture.piecewise.fair_spread,
        1e-13,
    );
    close(
        cds.upfront_fraction(&market, &context)? * cds.notional,
        fixture.piecewise.npv,
        1e-7,
    );
    let schedule = context.reference_data.make_schedule(&cds.schedule)?;
    let dates = std::iter::once(cds.schedule.effective_date.to_string())
        .chain(
            schedule
                .periods()
                .iter()
                .map(|period| period.accrual_end.to_string()),
        )
        .collect::<Vec<_>>();
    assert_eq!(dates, fixture.piecewise.payment_dates);
    Ok(())
}

#[test]
fn par_spread_reprices_and_protection_seller_is_opposite() -> Result<()> {
    let fixture = fixture()?;
    let market = market::<f64>(&fixture)?;
    let context = context(&fixture)?;
    let mut cds = cds(&fixture, &fixture.piecewise, "ENTITY.TEST")?;
    cds.coupon = cds.fair_spread(&market, &context)?;
    close(*cds.price(&market, &context)?.pv(), 0.0, 1e-8);
    let buyer = *cds.price(&market, &context)?.pv();
    cds.side = ProtectionSide::Seller;
    close(*cds.price(&market, &context)?.pv(), -buyer, 1e-12);
    Ok(())
}

#[test]
fn survival_hazards_and_invalid_nodes_are_checked() -> Result<()> {
    let fixture = fixture()?;
    let curve = SurvivalCurve::new(
        curve_spec("CREDIT.TEST", &fixture.piecewise_survival)?,
        fixture
            .piecewise_survival
            .iter()
            .map(|node| node.value)
            .collect(),
    )?;
    close(curve.value(date("2027-01-02")?)?, (-0.02_f64).exp(), 1e-12);
    close(
        curve.hazard_rate(date("2026-01-02")?, date("2027-01-02")?)?,
        0.02,
        1e-12,
    );
    close(
        curve.hazard_rate(date("2027-01-02")?, date("2028-01-02")?)?,
        0.03,
        1e-12,
    );
    assert!(
        curve
            .hazard_rate(date("2027-01-02")?, date("2026-01-02")?)
            .is_err()
    );
    let invalid = SurvivalCurve::new(
        curve_spec("CREDIT.TEST", &fixture.piecewise_survival)?,
        fixture
            .piecewise_survival
            .iter()
            .map(|node| {
                if node.date == "2029-01-02" {
                    1.0
                } else {
                    node.value
                }
            })
            .collect(),
    );
    assert!(invalid.is_err());
    Ok(())
}

#[test]
fn calibration_recovers_two_flat_hazard_nodes() -> Result<()> {
    let fixture = fixture()?;
    let context = context(&fixture)?;
    let nodes = fixture
        .flat_survival
        .iter()
        .filter(|node| {
            node.date == "2026-01-02" || node.date == "2027-01-02" || node.date == "2029-01-02"
        })
        .cloned()
        .collect::<Vec<_>>();
    let spec = curve_spec("CREDIT.CALIBRATION", &nodes)?;
    let key = credit_key("ENTITY.TEST")?;
    let builder = SurvivalCurveBuilder::new(spec, key, vec![0.99, 0.93])?;
    let mut first = cds(&fixture, &fixture.flat_one_year, "ENTITY.TEST")?;
    first.schedule.termination_date = date("2027-01-02")?;
    let second = cds(&fixture, &fixture.flat, "ENTITY.TEST")?;
    let mut snapshot = SnapshotBuilder::new(AsOf {
        date: date(&fixture.valuation_date)?,
        close: "TEST".parse()?,
    });
    for (instrument, value) in [
        (&first, fixture.flat_one_year.fair_spread),
        (&second, fixture.flat.fair_spread),
    ] {
        snapshot = snapshot.with_canonical_quote(
            instrument.quote_key.clone(),
            Quote {
                value,
                observed: Timestamp::new("2026-01-02T00:00:00Z")?,
                source: SourceId::new("QUANTLIB")?,
                status: QuoteStatus::Synthetic,
            },
        )?;
    }
    let snapshot = snapshot.build(context.reference_data.version())?;
    let parent_spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.DISC")?,
        currency: Some(Currency::new("USD")?),
        valuation_date: date(&fixture.valuation_date)?,
        nodes: vec![date("2026-01-02")?, date("2029-01-02")?],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    };
    let parent_builder = NodeCurveBuilder::new(parent_spec, vec![1.0, (-0.09_f64).exp()])?;
    let parent = ParentMarket::new(
        vec![Arc::new(parent_builder)],
        vec![VariableId::new("USD.DISC|2029-01-02")?],
        vec![(-0.09_f64).exp()],
    )?;
    let builders: Vec<Arc<dyn MarketObjectBuilder<Dual>>> = vec![Arc::new(builder)];
    let instruments: Vec<Arc<dyn CalibrationInstrument<Dual>>> =
        vec![Arc::new(first), Arc::new(second)];
    let program = SolverProgram::new(builders, instruments)?
        .with_options(
            SolverAlgorithm::LevenbergMarquardt,
            SolverOptions {
                tolerance: 1e-12,
                ..SolverOptions::default()
            },
        )
        .with_parent(parent);
    let result = solve(program, &snapshot, &context)?;
    assert!(result.diagnostics.residual_norm < 1e-11);
    close(
        result
            .market
            .curve(&CurveId::new("CREDIT.CALIBRATION")?)?
            .value(date("2027-01-02")?)?
            .value(),
        (-0.02_f64).exp(),
        1e-9,
    );
    close(
        result
            .market
            .curve(&CurveId::new("CREDIT.CALIBRATION")?)?
            .value(date("2029-01-02")?)?
            .value(),
        (-0.02_f64 * 1096.0 / 365.0).exp(),
        1e-9,
    );
    let id = VariableId::new("CREDIT.CALIBRATION|2027-01-02")?;
    let curve = survival_curve(&result.market, &credit_key("ENTITY.TEST")?)?;
    let probability = curve.value(date("2028-01-02")?)?;
    close(probability.value(), (-0.02_f64 * 730.0 / 365.0).exp(), 1e-9);
    assert!(probability.derivative(&id).abs() > 0.01);
    Ok(())
}

#[test]
fn intrinsic_index_is_weighted_legs_not_a_simple_spread_average() -> Result<()> {
    let fixture = fixture()?;
    let market = market::<f64>(&fixture)?;
    let context = context(&fixture)?;
    let index = CdsIndex {
        schedule: schedule(date(&fixture.valuation_date)?, date("2029-01-02")?)?,
        currency: Currency::new("USD")?,
        notional: 1_000_000.0,
        coupon: 0.015,
        day_count: DayCount::Act360,
        settles_accrual: true,
        pays_at_default_time: false,
        payment_convention: BusinessDayConvention::Unadjusted,
        side: ProtectionSide::Buyer,
        constituents: vec![
            CdsIndexConstituent {
                credit: credit_key("ENTITY.TEST")?,
                recovery_rate: 0.4,
                weight: 0.25,
            },
            CdsIndexConstituent {
                credit: credit_key("ENTITY.SECOND")?,
                recovery_rate: 0.4,
                weight: 0.75,
            },
        ],
        quote_key: template_key("CDS.INDEX.TEST", "3Y", Measure::ParRate, Side::Mid)?,
    };
    let first = cds(&fixture, &fixture.piecewise, "ENTITY.TEST")?.valuation(&market, &context)?;
    let second = cds(&fixture, &fixture.flat, "ENTITY.SECOND")?.valuation(&market, &context)?;
    let actual = index.valuation(&market, &context)?;
    close(
        actual.protection_leg,
        0.25 * first.protection_leg + 0.75 * second.protection_leg,
        1e-9,
    );
    close(
        actual.risky_annuity,
        0.25 * first.risky_annuity + 0.75 * second.risky_annuity,
        1e-9,
    );
    close(
        index.intrinsic_spread(&market, &context)?,
        actual.protection_leg / actual.risky_annuity,
        1e-14,
    );
    close(
        index.index_basis(0.02, &market, &context)?,
        0.02 - actual.protection_leg / actual.risky_annuity,
        1e-14,
    );
    assert!(
        index.intrinsic_spread(&market, &context)?
            - 0.25 * fixture.piecewise.fair_spread
            - 0.75 * fixture.flat.fair_spread
            != 0.0
    );
    Ok(())
}
