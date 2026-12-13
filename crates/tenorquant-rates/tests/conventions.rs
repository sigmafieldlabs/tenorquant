//! Rates-convention validation, clearing settlement profiles, and lifecycle diagnostics.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{Date, DayCount, Extrapolation, Tenor};
use tenorquant_data::{ConventionVerification, Lifecycle, ReferenceData};
use tenorquant_market::{
    Curve, CurveId, CurveSpec, CurveValueKind, InterpolationMethod, Market, MarketContext,
    MarketObjectId, NodeCurve,
};
use tenorquant_rates::{
    ClearingProfileCatalogue, CompoundingMethod, FORECAST_ROUTING_ID, ForecastRouting,
    ForecastRoutingKind, FuturesSpecCatalogue, InstrumentConventionCatalogue, Ois, OisTrade,
    RateIndexCatalogue, RatesDocument, fallback_diagnostic,
};

fn document() -> tenorquant_rates::Result<RatesDocument> {
    RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
}

#[test]
fn initial_rates_data_registers_in_typed_catalogues() -> tenorquant_rates::Result<()> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = data.overlay();
    document()?.register(&mut builder);
    let data: ReferenceData = builder.build()?;
    let sofr = data.get::<RateIndexCatalogue>(&"USD.SOFR".parse()?)?;
    assert_eq!(sofr.day_count, DayCount::Act360);
    let ois = data.get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
    assert_eq!(ois.payment_lag, 2);
    assert_eq!(
        ois.rfr_fixing.as_ref().map(|method| method.method),
        Some(CompoundingMethod::Compounding)
    );
    let future = data.get::<FuturesSpecCatalogue>(&"CME.SR3".parse()?)?;
    assert_eq!(future.tick_value, 12.5);
    Ok(())
}

#[test]
fn lifecycle_fall_back_is_explicit() -> tenorquant_rates::Result<()> {
    let mut sofr = document()?.indices.remove(0);
    sofr.lifecycle = Lifecycle::Ceased {
        date: "2030-01-01".parse()?,
        fallback: Some(tenorquant_data::FallbackRule {
            index: "USD.NEW.RFR".parse()?,
            spread_adjustment: 0.0025,
        }),
    };
    let before = fallback_diagnostic(&sofr, Date::from_ymd(2029, 12, 31)?)?;
    assert!(before.is_none());
    let after = fallback_diagnostic(&sofr, Date::from_ymd(2030, 1, 1)?)?;
    assert!(after.is_some());
    Ok(())
}

#[test]
fn apac_indices_and_swap_conventions_are_registered() -> tenorquant_rates::Result<()> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = data.overlay();
    let document = document()?;
    assert_eq!(document.indices.len(), 27);
    assert_eq!(document.instruments.len(), 27);
    assert_eq!(document.futures.len(), 1);
    assert_eq!(document.clearing_profiles.len(), 11);
    document.register(&mut builder);
    let data = builder.build()?;
    for index in [
        "HKD.HONIA",
        "HKD.HIBOR.3M",
        "CNY.FR007",
        "CNY.SHIBOR.3M",
        "CNH.HIBOR.3M",
        "SGD.SORA",
        "KRW.KOFR",
        "KRW.CD.3M",
        "INR.MIBOR.3M",
        "THB.THOR",
        "TWD.TAIBOR.3M",
        "IDR.JIBOR.3M",
        "MYR.KLIBOR.3M",
        "PHP.PHPREF.3M",
    ] {
        assert!(
            data.get::<RateIndexCatalogue>(&index.parse()?).is_ok(),
            "missing {index}"
        );
    }
    Ok(())
}

#[derive(Deserialize)]
struct ClearingNodeFixture {
    date: Date,
    discount_factor: f64,
}

#[derive(Deserialize)]
struct ClearingPeriodFixture {
    accrual_start: Date,
    accrual_end: Date,
    payment: Date,
}

#[derive(Deserialize)]
struct ClearingOisCase {
    convention: String,
    profile: Option<String>,
    effective_date: Date,
    unadjusted_termination: Date,
    spot_lag: i32,
    payment_lag: i32,
    fair_rate: f64,
    periods: Vec<ClearingPeriodFixture>,
}

#[derive(Deserialize)]
struct ClearingScheduleFixture {
    trade_date: Date,
    curve_nodes: Vec<ClearingNodeFixture>,
    ois_cases: Vec<ClearingOisCase>,
}

#[test]
fn clearing_status_boundary_and_validation_reject_invalid_profiles() -> tenorquant_rates::Result<()>
{
    let verified_ois = BTreeSet::from([
        "USD.SOFR.OIS",
        "EUR.ESTR.OIS",
        "GBP.SONIA.OIS",
        "JPY.TONA.OIS",
        "CHF.SARON.OIS",
        "CAD.CORRA.OIS",
        "AUD.AONIA.OIS",
        "SGD.SORA.OIS",
        "HKD.HONIA.OIS",
        "CNY.FR007.OIS",
        "KRW.KOFR.OIS",
        "USD.SOFR.TERM.3M.IRS",
        "EUR.EURIBOR.3M.IRS",
        "EUR.EURIBOR.6M.IRS",
    ]);
    let document = document()?;
    for entry in &document.instruments {
        let expected = if verified_ois.contains(entry.id.as_str()) {
            ConventionVerification::Verified
        } else {
            ConventionVerification::Provisional
        };
        assert_eq!(entry.status, expected, "unexpected status for {}", entry.id);
    }
    for future in &document.futures {
        assert_eq!(future.status, ConventionVerification::Verified);
    }
    for profile in &document.clearing_profiles {
        assert_eq!(profile.status, ConventionVerification::Verified);
    }

    let mut duplicate = document.clone();
    if let Some(first) = document.clearing_profiles.first().cloned() {
        duplicate.clearing_profiles.push(first);
    }
    let duplicate_json = serde_json::to_string(&duplicate)
        .map_err(|error| tenorquant_rates::Error::Json(error.to_string()))?;
    assert!(RatesDocument::from_json(&duplicate_json).is_err());

    let mut blank_venue = document;
    if let Some(first) = blank_venue.clearing_profiles.first_mut() {
        first.venue = Some(" ".into());
    }
    let blank_json = serde_json::to_string(&blank_venue)
        .map_err(|error| tenorquant_rates::Error::Json(error.to_string()))?;
    assert!(RatesDocument::from_json(&blank_json).is_err());
    Ok(())
}

#[test]
fn verified_ois_conventions_and_clearing_profiles_match_quantlib_schedules_and_par_rates()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let fixture: ClearingScheduleFixture =
        serde_json::from_str(include_str!("data/clearing_schedules.json"))?;
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = base.overlay();
    document()?.register(&mut builder);
    let reference = Arc::new(builder.build()?);
    let context = MarketContext::new(fixture.trade_date, Arc::clone(&reference));

    let nodes: Vec<Date> = fixture.curve_nodes.iter().map(|node| node.date).collect();
    let dfs: Vec<f64> = fixture
        .curve_nodes
        .iter()
        .map(|node| node.discount_factor)
        .collect();

    for case in &fixture.ois_cases {
        let convention =
            reference.get::<InstrumentConventionCatalogue>(&case.convention.parse()?)?;
        let index = reference.get::<RateIndexCatalogue>(&convention.index)?;
        let currency = index.currency;
        let ois = if let Some(profile_id) = &case.profile {
            let profile = reference.get::<ClearingProfileCatalogue>(&profile_id.parse()?)?;
            Ois::from_convention_with_profile(
                &convention,
                OisTrade {
                    date: fixture.trade_date,
                    tenor: Tenor::Years(2),
                    fixed_rate: 0.03,
                    notional: 1_000_000.0,
                    currency,
                    pay_fixed: true,
                },
                &reference,
                &profile,
            )?
        } else {
            assert_eq!(convention.spot_lag, case.spot_lag);
            assert_eq!(convention.payment_lag, case.payment_lag);
            Ois::from_convention(
                &convention,
                OisTrade {
                    date: fixture.trade_date,
                    tenor: Tenor::Years(2),
                    fixed_rate: 0.03,
                    notional: 1_000_000.0,
                    currency,
                    pay_fixed: true,
                },
                &reference,
            )?
        };

        assert_eq!(ois.fixed.schedule.effective_date, case.effective_date);
        assert_eq!(
            ois.fixed.schedule.termination_date,
            case.unadjusted_termination
        );
        assert_eq!(ois.fixed.schedule.payment_lag, case.payment_lag);
        assert_eq!(ois.floating.schedule.payment_lag, case.payment_lag);
        assert_eq!(ois.floating.fixing.payment_delay_days, case.payment_lag);

        let schedule = reference.make_schedule(&ois.fixed.schedule)?;
        assert_eq!(schedule.periods().len(), case.periods.len());
        for (actual, expected) in schedule.periods().iter().zip(&case.periods) {
            assert_eq!(
                actual.accrual_start, expected.accrual_start,
                "{}",
                case.convention
            );
            assert_eq!(
                actual.accrual_end, expected.accrual_end,
                "{}",
                case.convention
            );
            assert_eq!(actual.payment, expected.payment, "{}", case.convention);
        }

        let curve_id = CurveId::new("TEST.OIS")?;
        let curve: Arc<dyn Curve<f64>> = Arc::new(NodeCurve::new(
            CurveSpec {
                schema_version: 1,
                id: curve_id.clone(),
                currency: Some(currency),
                valuation_date: fixture.trade_date,
                nodes: nodes.clone(),
                interpolation: InterpolationMethod::LogLinear,
                extrapolation: Extrapolation::FlatForward,
                day_count: DayCount::Act365F,
                kind: CurveValueKind::DiscountFactor,
            },
            dfs.clone(),
        )?);
        let mut routing = ForecastRouting::new();
        routing.insert(convention.index.clone(), curve_id.clone());
        let market = Market::builder()
            .with_curve(curve_id.clone(), curve)?
            .with_discount_route(currency, currency, curve_id)
            .with_object::<ForecastRoutingKind>(MarketObjectId::new(FORECAST_ROUTING_ID)?, routing)
            .build()?;

        let par_rate = ois.par_rate(&market, &context)?;
        assert!(
            (par_rate - case.fair_rate).abs() < 1e-12,
            "{} ({:?}): TenorQuant {par_rate}, QuantLib {}",
            case.convention,
            case.profile,
            case.fair_rate
        );
    }
    Ok(())
}
