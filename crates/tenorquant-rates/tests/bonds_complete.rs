//! Independent QuantLib 1.44 and CME conversion-factor tests for RT04 complete bonds and futures.

use std::sync::Arc;

use tenorquant_core::{
    BusinessDayConvention, CalendarId, Currency, Date, DayCount, Dual, Frequency,
    GenerationDirection, RollConvention, ScheduleSpec, StubConvention, VariableId,
};
use tenorquant_data::{Measure, QuoteKey, ReferenceData, Side, template_key};
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, Market, MarketContext, MarketObjectId, Result,
};
use tenorquant_rates::{
    BondAssetSwap, BondAssetSwapKind, BondYieldConvention, CompoundingMethod,
    ConversionFactorConvention, DeliverableBond, FixedRateBond, FloatingRateNote, ForecastRouting,
    ForecastRoutingKind, FrnIndex, InstrumentConventionCatalogue, Ois, OisTrade, RatesDocument,
    RepoContract, RfrFixingMethod, SpreadHandling, ZeroCouponBill, calculate_conversion_factor,
    select_cheapest_to_deliver,
};

#[derive(serde::Deserialize)]
struct BillRef {
    settlement: String,
    maturity: String,
    clean_price: f64,
    discount_rate: f64,
    money_market_yield: f64,
    bond_equivalent_yield: f64,
    npv_per_100: f64,
}

#[derive(serde::Deserialize)]
struct UstNoteRef {
    effective: String,
    maturity: String,
    coupon: f64,
    clean_price: f64,
    dirty_price: f64,
    accrued_per_100: f64,
    street_yield: f64,
    icma_yield: f64,
    target_clean_for_z: f64,
    z_spread: f64,
}

#[derive(serde::Deserialize)]
struct UkGiltExDivRef {
    settlement: String,
    accrued_per_100: f64,
}

#[derive(serde::Deserialize)]
struct CfCaseRef {
    coupon: f64,
    first_delivery: String,
    maturity: String,
    conversion_factor: f64,
}

#[derive(serde::Deserialize)]
struct BondsFuturesFixture {
    valuation_date: String,
    flat_continuous_rate: f64,
    bill: BillRef,
    ust_note: UstNoteRef,
    uk_gilt_ex_div: UkGiltExDivRef,
    cme_conversion_factors: Vec<CfCaseRef>,
}

fn build_rates_context(valuation: Date) -> Result<MarketContext> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut overlay = base.overlay();
    RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
        .map_err(|err| tenorquant_market::Error::InvalidSpecification(err.to_string()))?
        .register(&mut overlay);
    Ok(MarketContext::new(valuation, Arc::new(overlay.build()?)))
}

fn flat_market(valuation: Date, ccy: Currency, rate: f64) -> Result<Market<f64>> {
    let curve: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(valuation, rate, DayCount::Act365F));
    let mut routing = ForecastRouting::new();
    routing.insert("USD.SOFR".parse()?, CurveId::new("DISC")?);
    Market::builder()
        .with_curve(CurveId::new("DISC")?, curve)?
        .with_discount_route(ccy, ccy, CurveId::new("DISC")?)
        .with_object::<ForecastRoutingKind>(MarketObjectId::new("RATES.FORECAST_ROUTING")?, routing)
        .build()
}

fn unadjusted_semi_schedule(effective: Date, maturity: Date, cal: &str) -> Result<ScheduleSpec> {
    Ok(ScheduleSpec {
        effective_date: effective,
        termination_date: maturity,
        frequency: Frequency::SemiAnnual,
        roll: RollConvention::EffectiveDay,
        business_day_convention: BusinessDayConvention::Unadjusted,
        accrual_calendar: cal.parse()?,
        payment_calendar: cal.parse()?,
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Backward,
        stub: StubConvention::Short,
    })
}

#[test]
fn bill_ust_note_z_spread_ex_div_and_cme_conversion_factors_match_quantlib() -> Result<()> {
    let fixture: BondsFuturesFixture =
        serde_json::from_str(include_str!("data/bonds_futures.json"))
            .map_err(|err| tenorquant_market::Error::InvalidSpecification(err.to_string()))?;
    let valuation: Date = fixture.valuation_date.parse()?;
    let context = build_rates_context(valuation)?;
    let usd = Currency::new("USD")?;
    let gbp = Currency::new("GBP")?;
    let market = flat_market(valuation, usd, fixture.flat_continuous_rate)?;

    // 1. ZeroCouponBill
    let bill = ZeroCouponBill {
        currency: usd,
        settlement: fixture.bill.settlement.parse()?,
        maturity: fixture.bill.maturity.parse()?,
        notional: 100.0,
        day_count: DayCount::Act360,
        redemption: 1.0,
        quote_key: template_key("USD.TBILL", "3M", Measure::Price, Side::Mid)?,
    };
    let clean = bill.clean_price(&market, &context)?;
    assert!((clean - fixture.bill.clean_price).abs() < 1e-12);
    let disc_rate = bill.discount_rate_from_price(clean)?;
    assert!((disc_rate - fixture.bill.discount_rate).abs() < 1e-13);
    assert!((bill.price_from_discount_rate(disc_rate)? - clean).abs() < 1e-12);
    assert!(
        (bill.money_market_yield_from_price(clean)? - fixture.bill.money_market_yield).abs()
            < 1e-13
    );
    assert!(
        (bill.bond_equivalent_yield(clean)? - fixture.bill.bond_equivalent_yield).abs() < 1e-13
    );
    assert!((*bill.price(&market, &context)?.pv() - fixture.bill.npv_per_100).abs() < 1e-12);

    // 2. FixedRateBond ICMA yield, Z-spread (f64 + Dual AD!), and I-spread
    let note = FixedRateBond {
        schedule: unadjusted_semi_schedule(
            fixture.ust_note.effective.parse()?,
            fixture.ust_note.maturity.parse()?,
            "US.SETTLEMENT",
        )?,
        notional: 100.0,
        coupon_rate: fixture.ust_note.coupon,
        day_count: DayCount::ActActIcma,
        currency: usd,
        settlement: valuation,
        redemption: 1.0,
        quote_key: template_key("USD.UST", "10Y", Measure::Price, Side::Mid)?,
    };
    assert!(
        (note.accrued_interest(valuation, &context)? - fixture.ust_note.accrued_per_100).abs()
            < 1e-12
    );
    assert!((note.clean_price(&market, &context)? - fixture.ust_note.clean_price).abs() < 1e-11);
    assert!((note.dirty_price(&market, &context)? - fixture.ust_note.dirty_price).abs() < 1e-11);
    let ytm_street = note.yield_with_convention(
        fixture.ust_note.clean_price,
        BondYieldConvention::Street,
        &context,
    )?;
    assert!((ytm_street - fixture.ust_note.street_yield).abs() < 1e-11);
    let ytm_icma = note.yield_with_convention(
        fixture.ust_note.clean_price,
        BondYieldConvention::CompoundedIcma,
        &context,
    )?;
    assert!((ytm_icma - fixture.ust_note.icma_yield).abs() < 1e-11);
    let z = note.z_spread(fixture.ust_note.target_clean_for_z, &market, &context)?;
    assert!((z - fixture.ust_note.z_spread).abs() < 1e-10);

    // Dual derivative of z_spread wrt target clean price matches central finite difference
    let p_var = VariableId::new("clean_price")?;
    let dual_market = {
        let c: Arc<dyn Curve<Dual>> = Arc::new(ConstantCurve::new(
            valuation,
            Dual::constant(fixture.flat_continuous_rate),
            DayCount::Act365F,
        ));
        Market::builder()
            .with_curve(CurveId::new("DISC")?, c)?
            .with_discount_route(usd, usd, CurveId::new("DISC")?)
            .build()?
    };
    let z_ad = note.z_spread(
        Dual::variable(p_var.clone(), fixture.ust_note.target_clean_for_z),
        &dual_market,
        &context,
    )?;
    let eps = 1e-4;
    let z_up = note.z_spread(fixture.ust_note.target_clean_for_z + eps, &market, &context)?;
    let z_dn = note.z_spread(fixture.ust_note.target_clean_for_z - eps, &market, &context)?;
    assert!((z_ad.derivative(&p_var) - (z_up - z_dn) / (2.0 * eps)).abs() < 1e-9);

    let sofr_conv = context
        .reference_data
        .get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
    let bench_ois = Ois::from_convention(
        &sofr_conv,
        OisTrade {
            date: valuation,
            tenor: "10Y".parse()?,
            fixed_rate: 0.04,
            notional: 100.0,
            currency: usd,
            pay_fixed: true,
        },
        &context.reference_data,
    )
    .map_err(|err| tenorquant_market::Error::InvalidSpecification(err.to_string()))?;
    let ispread = note.i_spread(
        fixture.ust_note.target_clean_for_z,
        &bench_ois,
        &market,
        &context,
    )?;
    assert!(ispread.is_finite());

    // 3. UK Gilt 7-business-day negative ex-dividend accrued interest
    let gilt = FixedRateBond {
        schedule: unadjusted_semi_schedule(
            "2026-06-07".parse()?,
            "2031-06-07".parse()?,
            "GB.LONDON",
        )?,
        notional: 100.0,
        coupon_rate: 0.04,
        day_count: DayCount::ActActIcma,
        currency: gbp,
        settlement: fixture.uk_gilt_ex_div.settlement.parse()?,
        redemption: 1.0,
        quote_key: template_key("GBP.GILT", "5Y", Measure::Price, Side::Mid)?,
    };
    let ex_accrued = gilt.accrued_interest_ex_dividend(
        gilt.settlement,
        7,
        &CalendarId::new("GB.LONDON")?,
        &context,
    )?;
    assert!(ex_accrued < 0.0);
    assert!((ex_accrued - fixture.uk_gilt_ex_div.accrued_per_100).abs() < 1e-12);

    // 4. Official CME conversion factors + CTD basket selection
    let mut basket = Vec::new();
    for cf_case in &fixture.cme_conversion_factors {
        let deliv_bond = FixedRateBond {
            schedule: unadjusted_semi_schedule(
                "2025-05-15".parse()?,
                cf_case.maturity.parse()?,
                "US.SETTLEMENT",
            )?,
            notional: 100_000.0,
            coupon_rate: cf_case.coupon,
            day_count: DayCount::ActActIcma,
            currency: usd,
            settlement: valuation,
            redemption: 1.0,
            quote_key: QuoteKey {
                instrument: tenorquant_data::InstrumentKey::Security(
                    format!("UST-{}", cf_case.maturity).parse()?,
                ),
                measure: Measure::Price,
                side: Side::Mid,
            },
        };
        let cf = calculate_conversion_factor(
            &deliv_bond,
            cf_case.first_delivery.parse()?,
            ConversionFactorConvention::CmeUsTreasury {
                notional_coupon: 0.06,
            },
            &context,
        )?;
        assert!(
            (cf - cf_case.conversion_factor).abs() < 1e-12,
            "CME CF expected {}, found {cf}",
            cf_case.conversion_factor
        );
        basket.push(DeliverableBond {
            bond: deliv_bond,
            conversion_factor: cf,
        });
    }
    let ctd = select_cheapest_to_deliver(
        &basket,
        108.50,
        "2027-03-01".parse()?,
        0.042,
        DayCount::Act360,
        &market,
        &context,
    )?;
    assert!(ctd.basket_index < basket.len());
    assert!(ctd.implied_repo.is_finite());
    Ok(())
}

#[test]
fn frn_seasoned_market_value_geared_asset_swaps_and_repo_identities_hold() -> Result<()> {
    let valuation: Date = "2026-11-20".parse()?;
    let context = build_rates_context(valuation)?;
    let usd = Currency::new("USD")?;
    let market = flat_market(valuation, usd, 0.04)?;

    // Zero-margin compounded SOFR FRN on a single curve prices to 100 par at reset date!
    let frn = FloatingRateNote {
        schedule: ScheduleSpec {
            effective_date: valuation,
            termination_date: "2028-11-20".parse()?,
            frequency: Frequency::Quarterly,
            roll: RollConvention::EffectiveDay,
            business_day_convention: BusinessDayConvention::ModifiedFollowing,
            accrual_calendar: "US.SETTLEMENT".parse()?,
            payment_calendar: "US.SETTLEMENT".parse()?,
            payment_lag: 0,
            fixing_offset: 0,
            generation: GenerationDirection::Backward,
            stub: StubConvention::Short,
        },
        notional: 1_000_000.0,
        quoted_margin: 0.0,
        day_count: DayCount::Act360,
        currency: usd,
        settlement: valuation,
        redemption: 1.0,
        index: FrnIndex::CompoundedRfr {
            index: "USD.SOFR".parse()?,
            fixing: RfrFixingMethod {
                payment_delay_days: 0,
                lookback_days: 0,
                lockout_days: 0,
                observation_shift: false,
                method: CompoundingMethod::Compounding,
                spread_handling: SpreadHandling::FlatCompounding,
                daily_rounding: None,
                rate_rounding: None,
            },
        },
        quote_key: template_key("USD.SOFR.FRN", "2Y", Measure::Price, Side::Mid)?,
    };
    assert!((frn.clean_price(&market, &context)? - 100.0).abs() < 1e-10);
    let dm = frn.discount_margin(99.50, &market, &context)?;
    assert!(dm > 0.0);

    // Seasoned bond settling mid-coupon: SeasonedParPar, MarketValue, and Geared fair spreads zero out NPV!
    let seasoned_bond = FixedRateBond {
        schedule: unadjusted_semi_schedule(
            "2025-08-15".parse()?,
            "2030-08-15".parse()?,
            "US.SETTLEMENT",
        )?,
        notional: 1_000_000.0,
        coupon_rate: 0.0475,
        day_count: DayCount::ActActIcma,
        currency: usd,
        settlement: valuation,
        redemption: 1.0,
        quote_key: template_key("USD.UST.SEASONED", "5Y", Measure::Price, Side::Mid)?,
    };
    for kind in [
        BondAssetSwapKind::SeasonedParPar,
        BondAssetSwapKind::MarketValue,
        BondAssetSwapKind::Geared { gearing: 1.25 },
    ] {
        let asw = BondAssetSwap {
            bond: seasoned_bond.clone(),
            floating_index: frn.index.clone(),
            floating_day_count: DayCount::Act360,
            floating_schedule: seasoned_bond.schedule.clone(),
            kind,
        };
        let s_star = asw.fair_spread(101.25, &market, &context)?;
        let val = asw.value(101.25, s_star, &market, &context)?;
        assert!(val.npv.abs() < 1e-8, "{kind:?} residual NPV {}", val.npv);
    }

    // RepoContract with 2% haircut
    let repo = RepoContract {
        bond: seasoned_bond,
        start_date: valuation,
        end_date: "2027-02-22".parse()?,
        repo_rate: 0.041,
        haircut: 0.02,
        day_count: DayCount::Act360,
        reverse_repo: true,
    };
    assert!(repo.forward_clean_price(101.25, &context)? > 0.0);
    assert!(repo.price(&market, &context)?.pv().is_finite());
    Ok(())
}
