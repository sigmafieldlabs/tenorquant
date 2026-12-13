//! Integration tests for Multi-Curve / Mono-Curve / Foreign-CSA / Treasury-Funded valuation
//! policies, `IborCurve`, `DirectRateCurve` (`ZERO:` / `DF:`) & `DirectCreditCurve` (`HAZARD:`),
//! selectable `InterpolationMethod`, and deal-level `ConventionOverridesSpec`.

use tenorquant::rates::CompoundingMethod as RfrCompounding;
use tenorquant::{
    ConventionOverridesSpec, CurveFrameworkMode, Date, DayCount, DirectCreditInputKind,
    DirectRateInputKind, DiscreteDividendOverrideSpec, Frequency, FundingPolicyMode,
    InterpolationMethod, Market, MarketSpec, MarketStageSpec, NotionalProfileSpec, Quotes, Result,
    RiskOptions, Trade, TradeEnvelope, TradePayloadSpec, ValuationPolicySpec, ZeroCompoundingKind,
};

#[test]
fn bi_curve_euribor_mono_curve_foreign_csa_and_funding_work_with_aad() -> Result<()> {
    let as_of = Date::from_ymd(2026, 12, 12)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0430),
            ("USD.SOFR.OIS:2Y", 0.0415),
            ("USD.SOFR.OIS:5Y", 0.0405),
            ("USD.SOFR.OIS:10Y", 0.0420),
            ("EUR.ESTR.OIS:1Y", 0.0220),
            ("EUR.ESTR.OIS:2Y", 0.0215),
            ("EUR.ESTR.OIS:5Y", 0.0225),
            ("EUR.ESTR.OIS:10Y", 0.0245),
            ("EUR.EURIBOR.6M.IRS:1Y", 0.0248),
            ("EUR.EURIBOR.6M.IRS:2Y", 0.0246),
            ("EUR.EURIBOR.6M.IRS:5Y", 0.0260),
            ("EUR.EURIBOR.6M.IRS:10Y", 0.0282),
            ("FX.SPOT:EURUSD", 1.0650),
            ("EURUSD.XCS:1Y", -0.0018),
            ("EURUSD.XCS:2Y", -0.0020),
            ("EURUSD.XCS:5Y", -0.0024),
            ("EURUSD.XCS:10Y", -0.0026),
        ],
    )?;

    let spec = MarketSpec::new(vec![
        MarketStageSpec::RateCurve {
            convention: "USD.SOFR.OIS".into(),
            tenors: vec!["1Y".into(), "2Y".into(), "5Y".into(), "10Y".into()],
            interpolation: Some(InterpolationMethod::LogLinear),
            day_count: None,
        },
        MarketStageSpec::RateCurve {
            convention: "EUR.ESTR.OIS".into(),
            tenors: vec!["1Y".into(), "2Y".into(), "5Y".into(), "10Y".into()],
            interpolation: Some(InterpolationMethod::LogLinear),
            day_count: None,
        },
        MarketStageSpec::IborCurve {
            convention: "EUR.EURIBOR.6M.IRS".into(),
            tenors: vec!["1Y".into(), "2Y".into(), "5Y".into(), "10Y".into()],
            discount_curve: None,
            interpolation: Some(InterpolationMethod::MonotoneConvex),
        },
        MarketStageSpec::FxSpot {
            pair: "EURUSD".into(),
        },
        MarketStageSpec::XcsCurve {
            base_ois_convention: "EUR.ESTR.OIS".into(),
            quote_ois_convention: "USD.SOFR.OIS".into(),
            tenors: vec!["1Y".into(), "2Y".into(), "5Y".into(), "10Y".into()],
            interpolation: None,
        },
    ]);
    let market = Market::calibrate_spec(&quotes, &spec)?;

    // 1. True Bi-Curve EUR 5Y IRS reproduces market par quote 2.60% under €STR OIS discounting.
    let bi_env = TradeEnvelope::new(
        "EUR-IRS-5Y-BI",
        TradePayloadSpec::IborSwap {
            convention: "EUR.EURIBOR.6M.IRS".into(),
            second_convention: None,
            tenor: "5Y".into(),
            notional: 10_000_000.0,
            fixed_or_spread: Some(0.0260),
            pay_first: true,
            trade_date: Some(as_of),
        },
    );
    let bi_trade = bi_env.clone().into_trade()?;
    let bi_val = bi_trade.valuation(&market)?;
    assert!(
        bi_val.pv.amount().abs() < 1e-3,
        "Bi-curve 5Y EURIBOR IRS at quoted 2.60% must price to 0 PV, got {}",
        bi_val.pv.amount()
    );
    assert!((bi_val.par_rate_or_spread.unwrap_or(0.0) - 0.0260).abs() < 1e-9);
    assert_eq!(bi_val.resolved_discount_curve.as_deref(), Some("EUR.ESTR"));
    assert_eq!(
        bi_val.resolved_forecast_curve.as_deref(),
        Some("EUR.EURIBOR.6M")
    );

    // 2. Mono-Curve policy on the same trade uses EUR.EURIBOR.6M for BOTH forecast & discount.
    let mut mono_env = bi_env.clone();
    mono_env.payload = TradePayloadSpec::IborSwap {
        convention: "EUR.EURIBOR.6M.IRS".into(),
        second_convention: None,
        tenor: "5Y".into(),
        notional: 10_000_000.0,
        fixed_or_spread: Some(0.0220), // in-the-money payer swap so discount curve shift moves PV
        pay_first: true,
        trade_date: Some(as_of),
    };
    let bi_itm_trade = mono_env.clone().into_trade()?;
    let bi_itm_pv = *bi_itm_trade.valuation(&market)?.pv.amount();

    mono_env.valuation_policy = Some(ValuationPolicySpec {
        curve_framework: CurveFrameworkMode::MonoCurve,
        discount_curve_id: Some("EUR.EURIBOR.6M".into()),
        ..Default::default()
    });
    let mono_trade = mono_env.into_trade()?;
    let mono_val = mono_trade.valuation(&market)?;
    assert_eq!(
        mono_val.resolved_discount_curve.as_deref(),
        Some("EUR.EURIBOR.6M")
    );
    assert!(
        (*mono_val.pv.amount() - bi_itm_pv).abs() > 50.0,
        "Mono-curve vs Bi-curve discounting on an ITM swap must produce distinct PVs"
    );

    // 3. Multi-Curve CSA: USD 5Y OIS swap collateralized in EUR (`USD/EUR` implied via CIP parity!).
    let usd_clean = Trade::ois("USD-5Y-CLEAN", "USD.SOFR.OIS", "5Y")
        .notional(20_000_000.0)
        .fixed_rate(0.0360)
        .pay_fixed(true)
        .build()?;
    let pv_usd_csa = *usd_clean.valuation(&market)?.pv.amount();

    let usd_eur_csa = usd_clean
        .clone()
        .with_valuation_policy(ValuationPolicySpec {
            curve_framework: CurveFrameworkMode::MultiCurveCsa,
            collateral_currency: Some("EUR".into()),
            ..Default::default()
        });
    let pv_eur_csa = *usd_eur_csa.valuation(&market)?.pv.amount();
    assert!(
        (pv_eur_csa - pv_usd_csa).abs() > 100.0,
        "EUR-CSA discounting on an ITM USD swap must reflect EURUSD cross-currency basis"
    );
    let csa_risk = usd_eur_csa.risk(&market, RiskOptions::new())?;
    let has_xcs_delta =
        csa_risk.delta.values.iter().any(|(k, v)| {
            tenorquant::format_shorthand_key(k).contains("EURUSD.XCS") && v.abs() > 1e-2
        });
    assert!(
        has_xcs_delta,
        "Foreign-CSA discounted swap must exhibit analytical AAD sensitivity to EURUSD.XCS basis quotes"
    );

    // 4. Own Treasury Funding (`ExplicitFva` & `DiscountOnFunding`).
    let usd_fva_trade = usd_clean
        .clone()
        .with_valuation_policy(ValuationPolicySpec {
            curve_framework: CurveFrameworkMode::Default,
            funding_mode: FundingPolicyMode::ExplicitFva,
            funding_spread: 0.0080, // +80 bps Treasury funding spread
            ..Default::default()
        });
    let fva_val = usd_fva_trade.valuation(&market)?;
    assert!((*fva_val.pv.amount() - pv_usd_csa).abs() < 1e-9);
    assert!(fva_val.fva.is_some(), "ExplicitFva must populate fva");
    let fva_amt = fva_val.fva.unwrap_or_default();
    assert!(
        fva_amt > 1_000.0,
        "Positive MTM swap at +80bp funding must incur positive FVA cost"
    );

    let usd_funded_trade = usd_clean.with_valuation_policy(ValuationPolicySpec {
        curve_framework: CurveFrameworkMode::Default,
        funding_mode: FundingPolicyMode::DiscountOnFunding,
        funding_spread: 0.0080,
        ..Default::default()
    });
    let funded_pv = *usd_funded_trade.valuation(&market)?.pv.amount();
    assert!(((pv_usd_csa - funded_pv) - fva_amt).abs() < 1e-6);

    Ok(())
}

#[test]
fn cold_start_direct_zero_and_credit_curves_preserve_exact_dual_aad() -> Result<()> {
    let as_of = Date::from_ymd(2026, 12, 15)?;
    let base_pairs = [
        ("ZERO:USD.SCRATCH:1Y", 0.0420),
        ("ZERO:USD.SCRATCH:2Y", 0.0410),
        ("ZERO:USD.SCRATCH:5Y", 0.0400),
        ("ZERO:USD.SCRATCH:10Y", 0.0415),
        ("HAZARD:ACME.SNRFOR.USD.XR14:1Y", 0.0120),
        ("HAZARD:ACME.SNRFOR.USD.XR14:3Y", 0.0140),
        ("HAZARD:ACME.SNRFOR.USD.XR14:5Y", 0.0165),
    ];
    let quotes = Quotes::from_pairs(as_of, base_pairs)?;
    let spec = MarketSpec::new(vec![
        MarketStageSpec::DirectRateCurve {
            curve_id: "USD.SCRATCH".into(),
            currency: Some("USD".into()),
            is_discount_default: true,
            route_index: None, // auto-routes USD.SOFR!
            input_kind: DirectRateInputKind::ZeroRate,
            compounding: ZeroCompoundingKind::Continuous,
            day_count: Some(DayCount::Act365F),
            interpolation: Some(InterpolationMethod::LinearZeroRate),
            pillars: vec!["1Y".into(), "2Y".into(), "5Y".into(), "10Y".into()],
        },
        MarketStageSpec::DirectCreditCurve {
            credit_id: "ACME.SNRFOR.USD.XR14".into(),
            input_kind: DirectCreditInputKind::HazardRate,
            recovery_rate: 0.40,
            interpolation: Some(InterpolationMethod::LogLinear),
            pillars: vec!["1Y".into(), "3Y".into(), "5Y".into()],
        },
    ]);
    let market = Market::calibrate_spec(&quotes, &spec)?;

    let swap = Trade::ois("SCRATCH-OIS-5Y", "USD.SOFR.OIS", "5Y")
        .notional(10_000_000.0)
        .fixed_rate(0.0390)
        .pay_fixed(true)
        .build()?;
    let risk = swap.risk(&market, RiskOptions::new())?;

    // Verify analytical Dual AAD DV01 at ZERO:USD.SCRATCH:5Y against +1bp finite difference!
    let aad_5y = risk
        .delta
        .values
        .iter()
        .find(|(k, _)| tenorquant::format_shorthand_key(k) == "ZERO:USD.SCRATCH:5Y")
        .map(|(_, &v)| v);
    assert!(aad_5y.is_some(), "must have ZERO:USD.SCRATCH:5Y AAD bucket");
    let aad_5y = aad_5y.unwrap_or_default();

    let mut bumped_pairs = base_pairs;
    bumped_pairs[2].1 += 1e-4; // +1bp on 5Y zero rate
    let bumped_mkt = Market::calibrate_spec(&Quotes::from_pairs(as_of, bumped_pairs)?, &spec)?;
    let fd_5y = *swap.valuation(&bumped_mkt)?.pv.amount() - *risk.pv.amount();
    assert!(
        (aad_5y - fd_5y).abs() < 2.5,
        "Direct Zero Curve AAD DV01 ({aad_5y:.4}) must match +1bp FD ({fd_5y:.4})"
    );

    // Price a CDS directly off the pasted hazard curve too!
    let cds = Trade::standard_cds("SCRATCH-CDS-5Y", "ACME.SNRFOR.USD.XR14", "5Y")
        .coupon(0.0100)
        .notional(10_000_000.0)
        .build()?;
    let cds_risk = cds.risk(&market, RiskOptions::new())?;
    let haz_5y_delta = cds_risk
        .delta
        .values
        .iter()
        .find(|(k, _)| tenorquant::format_shorthand_key(k) == "HAZARD:ACME.SNRFOR.USD.XR14:5Y")
        .map(|(_, &v)| v)
        .unwrap_or(0.0);
    assert!(
        haz_5y_delta > 100.0,
        "Long protection CDS must have positive bucketed AAD sensitivity to 5Y hazard pillar"
    );

    Ok(())
}

#[test]
fn convention_overrides_amortizing_rfr_and_equity_dividends_round_trip() -> Result<()> {
    let as_of = Date::from_ymd(2026, 12, 15)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:2Y", 0.0410),
            ("USD.SOFR.OIS:5Y", 0.0405),
            ("EQ.SPOT:SPX", 6000.0),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .equity_spot("SPX")
        .build()?;

    let bullet = Trade::ois("BULLET-5Y", "USD.SOFR.OIS", "5Y")
        .notional(10_000_000.0)
        .fixed_rate(0.0350)
        .pay_fixed(true)
        .build()?;
    let bullet_pv = *bullet.valuation(&market)?.pv.amount();

    let amortizing = bullet
        .clone()
        .with_convention_overrides(ConventionOverridesSpec {
            fixed_frequency: Some(Frequency::Quarterly),
            fixed_day_count: Some(DayCount::Thirty360BondBasis),
            rfr_method: Some(RfrCompounding::Averaging),
            lookback_days: Some(2),
            lockout_days: Some(2),
            notional_profile: Some(NotionalProfileSpec::LinearAmortizing {
                final_notional: 2_000_000.0,
            }),
            ..Default::default()
        });
    let json = amortizing.to_json()?;
    let reloaded = Trade::from_json(&json)?;
    let amort_pv = *reloaded.valuation(&market)?.pv.amount();
    assert!(
        amort_pv > 0.0 && amort_pv < bullet_pv * 0.85,
        "Linearly amortizing 10M->2M swap PV ({amort_pv:.2}) must be materially smaller than bullet PV ({bullet_pv:.2})"
    );

    // Equity forward with discrete cash dividends and repo spread override
    let eq_fwd_clean = Trade::index_forward("SPX-FWD-1Y", "SPX", "1Y", 6000.0)
        .multiplier(100.0)
        .build()?;
    let fair_clean = eq_fwd_clean
        .valuation(&market)?
        .par_rate_or_spread
        .unwrap_or(0.0);

    let eq_fwd_div = eq_fwd_clean.with_convention_overrides(ConventionOverridesSpec {
        equity_repo_spread: Some(0.0050), // +50 bps borrow cost lowers forward
        discrete_dividends: vec![
            DiscreteDividendOverrideSpec {
                ex_date: Date::from_ymd(2027, 3, 19)?,
                amount: 25.0,
            },
            DiscreteDividendOverrideSpec {
                ex_date: Date::from_ymd(2027, 6, 18)?,
                amount: 25.0,
            },
        ],
        ..Default::default()
    });
    let fair_div = eq_fwd_div
        .valuation(&market)?
        .par_rate_or_spread
        .unwrap_or(0.0);
    assert!(
        fair_clean - fair_div > 70.0,
        "Escrowed $50 discrete cash dividends + 50bp repo spread must reduce 1Y SPX forward ({fair_clean:.2} -> {fair_div:.2})"
    );

    Ok(())
}
