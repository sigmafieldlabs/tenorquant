//! Regional ISDA standard-CDS validation, upfront calibration, CDX/iTraxx roll, and auction tests.

use std::sync::Arc;

use tenorquant_core::{Currency, Date, DayCount, Dual, Extrapolation, Tenor};
use tenorquant_credit::{
    CdsIndexConstituent, CreditCurveKey, CreditDocument, CreditEventBook, DatedCdsIndex,
    ProtectionSide, StandardCds, SurvivalCurveBuilder, SurvivalCurveRouting, SurvivalRoutingKind,
    cds_legal_convention, credit_auction_record, credit_index_series, evaluate_index_roll,
};
use tenorquant_data::{
    AsOf, CloseId, ConventionId, InputUnit, Measure, QuoteStatus, ReferenceData, Side,
    SnapshotBuilder, SourceId, Term, Timestamp, cds_quote_key,
};
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, CurveSpec, CurveValueKind, InterpolationMethod, Market,
    MarketContext, MarketObjectBuilder, MarketObjectId, NodeCurveBuilder, ParentMarket, Result,
    SolverProgram, solve,
};

#[derive(serde::Deserialize)]
struct RegionalCase {
    name: String,
    legal_convention: String,
    currency: String,
    trade_date: String,
    maturity: String,
    cash_settlement_date: String,
    notional: f64,
    coupon: f64,
    recovery_rate: f64,
    hazard_rate: f64,
    discount_rate: f64,
    npv: f64,
    coupon_leg_npv: f64,
    default_leg_npv: f64,
    accrual_rebate_npv: f64,
    clean_upfront_fraction: f64,
    fair_spread: f64,
}

#[derive(serde::Deserialize)]
struct RegionalFixture {
    cases: Vec<RegionalCase>,
}

fn build_credit_context(valuation: Date) -> Result<MarketContext> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut overlay = base.overlay();
    CreditDocument::from_json(include_str!("../../../data/reference/credit.json"))?
        .register(&mut overlay);
    Ok(MarketContext::new(valuation, Arc::new(overlay.build()?)))
}

#[test]
fn regional_na_eu_jp_standard_cds_match_quantlib_isda_engine() -> Result<()> {
    let fixture: RegionalFixture = serde_json::from_str(include_str!("data/credit_regional.json"))
        .map_err(|err| tenorquant_market::Error::InvalidSpecification(err.to_string()))?;

    for case in &fixture.cases {
        let trade_date: Date = case.trade_date.parse()?;
        let maturity: Date = case.maturity.parse()?;
        let context = build_credit_context(trade_date)?;
        let legal = cds_legal_convention(
            &context.reference_data,
            &ConventionId::new(&case.legal_convention)?,
        )?;
        let ccy = Currency::new(&case.currency)?;
        let credit_key = CreditCurveKey {
            entity: format!("ENT_{}", case.name).parse()?,
            tier: "SNRFOR".parse()?,
            doc_clause: legal.default_doc_clause.clone(),
            currency: ccy,
        };
        let disc_curve: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(
            trade_date,
            case.discount_rate,
            DayCount::Act365F,
        ));
        let surv_spec = CurveSpec {
            schema_version: 1,
            id: CurveId::new("SURV")?,
            currency: None,
            valuation_date: trade_date,
            nodes: vec![trade_date, maturity.add_days(365)?],
            kind: CurveValueKind::SurvivalProbability,
            interpolation: InterpolationMethod::FlatForward,
            extrapolation: Extrapolation::FlatForward,
            day_count: DayCount::Act365F,
        };
        let t_end = f64::from(trade_date.days_until(maturity.add_days(365)?)) / 365.0;
        let surv_curve = tenorquant_market::NodeCurve::new(
            surv_spec,
            vec![1.0, (-case.hazard_rate * t_end).exp()],
        )?;
        let mut routing = SurvivalCurveRouting::new();
        routing.insert(credit_key.clone(), CurveId::new("SURV")?);
        let market = Market::builder()
            .with_curve(CurveId::new("DISC")?, disc_curve)?
            .with_discount_route(ccy, ccy, CurveId::new("DISC")?)
            .with_curve(CurveId::new("SURV")?, Arc::new(surv_curve))?
            .with_object::<SurvivalRoutingKind>(
                MarketObjectId::new("CREDIT.SURVIVAL.ROUTING")?,
                routing,
            )
            .build()?;

        let cds = StandardCds {
            credit: credit_key,
            convention: legal.to_standard_cds_convention(),
            trade_date,
            maturity,
            notional: case.notional,
            coupon: case.coupon,
            recovery_rate: case.recovery_rate,
            side: ProtectionSide::Buyer,
            quote_key: cds_quote_key(
                legal.id.clone(),
                Term::Tenor(Tenor::Years(5)),
                Some(case.coupon),
                Measure::Upfront,
                Side::Mid,
            )?,
        };
        let val = cds.valuation(&market, &context)?;
        assert_eq!(
            val.dates.cash_settlement.to_string(),
            case.cash_settlement_date
        );
        let scale = case.notional * 1e-9;
        assert!(
            (val.npv - case.npv).abs() < scale,
            "{} NPV expected {}, found {}",
            case.name,
            case.npv,
            val.npv
        );
        assert!((val.premium_leg - (-case.coupon_leg_npv)).abs() < scale);
        assert!((val.protection_leg - case.default_leg_npv).abs() < scale);
        assert!((val.accrued_rebate_npv - case.accrual_rebate_npv).abs() < scale);
        assert!((val.clean_upfront_fraction - case.clean_upfront_fraction).abs() < 1e-10);
        assert!((val.fair_spread - case.fair_spread).abs() < 1e-10);

        // Verify implied_hazard_rate recovers exact hazard rate from upfront quote!
        let implied_h = cds.implied_hazard_rate(case.clean_upfront_fraction, &market, &context)?;
        assert!((implied_h - case.hazard_rate).abs() < 1e-9);
    }
    Ok(())
}

#[test]
fn upfront_calibration_cdx_roll_and_auction_settlement_work_end_to_end() -> Result<()> {
    let valuation: Date = "2026-11-20".parse()?;
    let context = build_credit_context(valuation)?;
    let usd = Currency::new("USD")?;
    let legal = cds_legal_convention(&context.reference_data, &"CDS.NA.CORP".parse()?)?;

    // 1. Calibrate HY 500bp CDS survival curve directly from an Upfront quote!
    let hy_key = CreditCurveKey {
        entity: "ACME".parse()?,
        tier: "SNRFOR".parse()?,
        doc_clause: "XR14".parse()?,
        currency: usd,
    };
    let q_hy = cds_quote_key(
        ConventionId::new("CDS.NA.CORP")?,
        Term::Tenor(Tenor::Years(5)),
        Some(0.05),
        Measure::Upfront,
        Side::Mid,
    )?;
    let snapshot = SnapshotBuilder::new(AsOf {
        date: valuation,
        close: CloseId::new("NY_EOD")?,
    })
    .with_quote(
        q_hy.clone(),
        0.0425,
        InputUnit::Decimal,
        Timestamp::new("2026-11-20T21:00:00Z")?,
        SourceId::new("ICE_CREDIT")?,
        QuoteStatus::Live,
    )?
    .build("2026.11.28")?;

    let mat_5y: Date = "2031-12-20".parse()?;
    let disc_spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.DISC")?,
        currency: Some(usd),
        valuation_date: valuation,
        nodes: vec![valuation, mat_5y],
        kind: CurveValueKind::DiscountFactor,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
    };
    let disc_b = Arc::new(NodeCurveBuilder::new(disc_spec, vec![0.81])?);
    let parent_b: Vec<Arc<dyn MarketObjectBuilder<Dual>>> = vec![disc_b];
    let parent_vars = MarketObjectBuilder::<Dual>::variables(&*parent_b[0]).to_vec();
    let parent = ParentMarket::new(parent_b, parent_vars, vec![0.81])?;

    let surv_spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("SURV.ACME")?,
        currency: None,
        valuation_date: valuation,
        nodes: vec![valuation, mat_5y],
        kind: CurveValueKind::SurvivalProbability,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
    };
    let surv_b: Arc<dyn MarketObjectBuilder<Dual>> = Arc::new(SurvivalCurveBuilder::new(
        surv_spec,
        hy_key.clone(),
        vec![0.70],
    )?);
    let hy_cds = StandardCds {
        credit: hy_key.clone(),
        convention: legal.to_standard_cds_convention(),
        trade_date: valuation,
        maturity: mat_5y,
        notional: 10_000_000.0,
        coupon: 0.05,
        recovery_rate: 0.30,
        side: ProtectionSide::Buyer,
        quote_key: q_hy,
    };
    let solved = solve(
        SolverProgram::new(vec![surv_b], vec![Arc::new(hy_cds.clone())])?.with_parent(parent),
        &snapshot,
        &context,
    )?;
    assert!(
        (hy_cds
            .valuation(&solved.market, &context)?
            .clean_upfront_fraction
            .value()
            - 0.0425)
            .abs()
            < 1e-10
    );

    // 2. Official CDX.NA.IG S42 -> S43 index roll from CreditIndexSeriesSpec
    let s42_spec = credit_index_series(&context.reference_data, &"CDX.NA.IG".parse()?, 42)?;
    let s43_spec = credit_index_series(&context.reference_data, &"CDX.NA.IG".parse()?, 43)?;
    let constituents = vec![CdsIndexConstituent {
        credit: hy_key.clone(),
        recovery_rate: 0.40,
        weight: 1.0,
    }];
    let k_idx: tenorquant_data::QuoteKey = "CDX.NA.IG|5Y|ParRate|Mid".parse()?;
    let idx_s42 = DatedCdsIndex::from_series_spec(
        &s42_spec,
        10_000_000.0,
        ProtectionSide::Buyer,
        constituents.clone(),
        false,
        k_idx.clone(),
        &context,
    )?;
    let idx_s43 = DatedCdsIndex::from_series_spec(
        &s43_spec,
        10_000_000.0,
        ProtectionSide::Buyer,
        constituents,
        false,
        k_idx,
        &context,
    )?;
    let roll = evaluate_index_roll(&idx_s42, &idx_s43, &solved.market, &context)?;
    assert!(roll.net_roll_pv.value().is_finite());
    assert!(roll.new_intrinsic_spread.value() > 0.0);

    // 3. Auction settlement payout from CreditAuctionRecord
    let auction = credit_auction_record(&context.reference_data, "DC-EXEMPLAR-ACME-2026")?;
    let mut book = CreditEventBook::new();
    let settled_pos = book.apply_to_product(hy_cds, auction.to_credit_event()?, &context)?;
    let settlement = settled_pos.settlement(&solved.market, &context)?;
    assert!(settlement.recovery_payment.value() > 0.0);
    Ok(())
}
