//! Integration tests for `MK03` multi-currency `CsaSpec`, Piterbarg / Fujii–Shimada–Takahashi
//! piecewise-forward `CheapestToDeliverCsaCurve<T>`, and onshore/offshore `EmFxRouteStore`.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;

use tenorquant_core::{Currency, Date, DayCount, Dual, Extrapolation, Real, VariableId};
use tenorquant_data::CurrencyPair;
use tenorquant_market::{
    CTD_CSA_APPROXIMATION_DIAGNOSTIC, CheapestToDeliverCsaCurve, ConstantCurve, CsaId, CsaSpec,
    Curve, CurveId, CurveSpec, CurveValueKind, EmFxRoute, EmFxRouteStore, EmSettlementVenue,
    FX_RATES_ID, FxRates, FxRatesKind, InterpolationMethod, Market, MarketObjectId, NodeCurve,
};

#[test]
fn csa_vm_balance_ctd_curve_switching_ad_and_em_onshore_offshore_routes_work()
-> Result<(), Box<dyn std::error::Error>> {
    let val = Date::from_ymd(2026, 1, 15)?;
    let usd = Currency::from_str("USD")?;
    let eur = Currency::from_str("EUR")?;
    let cny = Currency::from_str("CNY")?;
    let cnh = Currency::from_str("CNH")?;

    // 1. CsaSpec VM balance with threshold, MTA, and independent amount
    let mut csa = CsaSpec::zero_threshold(CsaId::new("CSA.MULTI.USDEUR")?, usd, vec![usd, eur]);
    csa.threshold_cpty = 100_000.0;
    csa.threshold_own = 50_000.0;
    csa.mta_cpty = 25_000.0;
    csa.mta_own = 25_000.0;
    csa.independent_amount = 10_000.0;
    csa.validate()?;

    // Below threshold + MTA => no VM transfer, only independent amount held
    assert!((csa.collateral_balance(115_000.0, 0.0) - 10_000.0).abs() < 1e-12);
    // Above threshold + MTA (`140k - 100k = 40k >= 25k`) => 40k VM + 10k NICA = 50k
    assert!((csa.collateral_balance(140_000.0, 0.0) - 50_000.0).abs() < 1e-12);
    // Negative MTM (`-90k + 50k = -40k`, `|-40k| >= 25k`) => -40k VM + 10k NICA = -30k
    assert!((csa.collateral_balance(-90_000.0, 0.0) - (-30_000.0)).abs() < 1e-12);

    // 2. Piecewise-forward CheapestToDeliverCsaCurve switching mid-curve + Dual AD!
    // Suppose for USD cashflows:
    // - Under USD collateral: flat 4.0% from 0..2Y, 3.0% from 2..4Y (`DF(2Y)=e^{-0.08}`, `DF(4Y)=e^{-0.14}`)
    // - Under EUR-implied collateral: 3.0% from 0..2Y, 5.0% from 2..4Y (`DF(2Y)=e^{-0.06}`, `DF(4Y)=e^{-0.16}`)
    // Then USD collateral is cheaper (higher rate 4% > 3%) on `[0, 2Y]` while EUR collateral is
    // cheaper (higher rate 5% > 3%) on `[2Y, 4Y]`, so piecewise-forward CTD achieves `e^{-(0.08 + 0.10)} = e^{-0.18}`,
    // strictly below both single-currency curves at 4Y (`e^{-0.14}` and `e^{-0.16}`)!
    let d_2y = val.add_days(730)?;
    let d_4y = val.add_days(1460)?;
    let u_id = CurveId::new("USD.COLL.USD")?;
    let e_id = CurveId::new("USD.COLL.EUR")?;

    let spec_u = CurveSpec {
        schema_version: 1,
        id: u_id.clone(),
        currency: Some(usd),
        valuation_date: val,
        nodes: vec![val, d_2y, d_4y],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    };
    let spec_e = CurveSpec {
        id: e_id.clone(),
        ..spec_u.clone()
    };

    let c_u = Arc::new(NodeCurve::new(
        spec_u.clone(),
        vec![1.0, (-0.08_f64).exp(), (-0.14_f64).exp()],
    )?);
    let c_e = Arc::new(NodeCurve::new(
        spec_e.clone(),
        vec![1.0, (-0.06_f64).exp(), (-0.16_f64).exp()],
    )?);

    let mkt = Market::<f64>::builder()
        .with_curve(u_id.clone(), c_u)?
        .with_curve(e_id.clone(), c_e)?
        .with_discount_route(usd, usd, u_id.clone())
        .with_discount_route(usd, eur, e_id.clone())
        .build()?;

    let (ctd, diags) = CheapestToDeliverCsaCurve::from_market(&mkt, usd, &csa, vec![d_2y, d_4y])?;
    assert!(
        diags
            .entries()
            .iter()
            .any(|d| d.code.as_str() == CTD_CSA_APPROXIMATION_DIAGNOSTIC)
    );
    assert_eq!(ctd.cheapest_currency_on_interval(val, d_2y)?, usd);
    assert_eq!(ctd.cheapest_currency_on_interval(d_2y, d_4y)?, eur);
    let df_ctd_4y = ctd.value(d_4y)?;
    assert!((df_ctd_4y - (-0.18_f64).exp()).abs() < 1e-14);
    assert!(df_ctd_4y < (-0.16_f64).exp());

    // Verify exact `Dual` AD sensitivity wrt the winning leg on each interval!
    let v_u2 = VariableId::new("DF_U_2Y")?;
    let v_e4 = VariableId::new("DF_E_4Y")?;
    let c_u_dual = Arc::new(NodeCurve::new(
        spec_u,
        vec![
            Dual::from_f64(1.0),
            Dual::variable(v_u2.clone(), (-0.08_f64).exp()),
            Dual::from_f64((-0.14_f64).exp()),
        ],
    )?);
    let c_e_dual = Arc::new(NodeCurve::new(
        spec_e,
        vec![
            Dual::from_f64(1.0),
            Dual::from_f64((-0.06_f64).exp()),
            Dual::variable(v_e4.clone(), (-0.16_f64).exp()),
        ],
    )?);
    let mkt_dual = Market::<Dual>::builder()
        .with_curve(u_id.clone(), c_u_dual)?
        .with_curve(e_id.clone(), c_e_dual)?
        .with_discount_route(usd, usd, u_id)
        .with_discount_route(usd, eur, e_id)
        .build()?;
    let (ctd_dual, _) =
        CheapestToDeliverCsaCurve::from_market(&mkt_dual, usd, &csa, vec![d_2y, d_4y])?;
    let df_dual = ctd_dual.value(d_4y)?;
    // `df_ctd_4y = df_u_2y * (df_e_4y / df_e_2y)` => `d / d(df_u_2y) = e^{-0.10}`!
    assert!((df_dual.derivative(&v_u2) - (-0.10_f64).exp()).abs() < 1e-12);
    assert!((df_dual.derivative(&v_e4) - ((-0.08_f64).exp() / (-0.06_f64).exp())).abs() < 1e-12);

    // 3. EM Onshore (`USD/CNY` CFETS) vs Offshore Deliverable (`USD/CNH`) vs NDF (`SAEC.USDCNY.0915.BEJ`)
    let usdcny = CurrencyPair::new(usd, cny)?;
    let usdcnh = CurrencyPair::new(usd, cnh)?;
    let usd_ois_id = CurveId::new("USD.OIS")?;
    let cny_onshore_id = CurveId::new("CNY.ONSHORE")?;
    let cny_ndf_id = CurveId::new("CNY.NDF.IMPLIED")?;
    let cnh_offshore_id = CurveId::new("CNH.OFFSHORE")?;

    let mkt_em = Market::<f64>::builder()
        .with_curve(
            usd_ois_id.clone(),
            Arc::new(ConstantCurve::new(val, 0.045, DayCount::Act365F)),
        )?
        .with_curve(
            cny_onshore_id.clone(),
            Arc::new(ConstantCurve::new(val, 0.018, DayCount::Act365F)),
        )?
        .with_curve(
            cny_ndf_id.clone(),
            Arc::new(ConstantCurve::new(val, 0.024, DayCount::Act365F)),
        )?
        .with_curve(
            cnh_offshore_id.clone(),
            Arc::new(ConstantCurve::new(val, 0.029, DayCount::Act365F)),
        )?
        .with_object(
            MarketObjectId::<FxRatesKind>::new(FX_RATES_ID)?,
            FxRates::new(
                BTreeMap::from([(usdcny, 7.20), (usdcnh, 7.23)]),
                BTreeMap::new(),
            ),
        )
        .build()?;

    let mut em_routes = EmFxRouteStore::new();
    em_routes.insert(EmFxRoute {
        pair: usdcny,
        venue: EmSettlementVenue::OnshoreDeliverable,
        base_curve: usd_ois_id.clone(),
        quote_curve: cny_onshore_id,
    });
    em_routes.insert(EmFxRoute {
        pair: usdcny,
        venue: EmSettlementVenue::NonDeliverable {
            fixing_index: "SAEC.USDCNY.0915.BEJ".parse()?,
        },
        base_curve: usd_ois_id.clone(),
        quote_curve: cny_ndf_id,
    });
    em_routes.insert(EmFxRoute {
        pair: usdcnh,
        venue: EmSettlementVenue::OffshoreDeliverable,
        base_curve: usd_ois_id,
        quote_curve: cnh_offshore_id,
    });

    let d_1y = val.add_days(365)?;
    let fwd_onshore = em_routes.forward_rate(
        &mkt_em,
        &usdcny,
        &EmSettlementVenue::OnshoreDeliverable,
        d_1y,
    )?;
    let fwd_ndf = em_routes.forward_rate(
        &mkt_em,
        &usdcny,
        &EmSettlementVenue::NonDeliverable {
            fixing_index: "SAEC.USDCNY.0915.BEJ".parse()?,
        },
        d_1y,
    )?;
    let fwd_cnh = em_routes.forward_rate(
        &mkt_em,
        &usdcnh,
        &EmSettlementVenue::OffshoreDeliverable,
        d_1y,
    )?;
    assert!((fwd_onshore - 7.20 * (-0.045_f64 + 0.018).exp()).abs() < 1e-12);
    assert!((fwd_ndf - 7.20 * (-0.045_f64 + 0.024).exp()).abs() < 1e-12);
    assert!(fwd_onshore < fwd_ndf && fwd_ndf < fwd_cnh);

    Ok(())
}
