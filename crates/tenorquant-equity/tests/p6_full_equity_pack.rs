//! Comprehensive Phase P6 integration tests for `tenorquant-equity` (`EQ01`–`EQ07`), verified
//! against `scripts/reference/equity_full_p6.py --check`.

use std::str::FromStr;
use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{
    ContractMonth, Currency, Date, DayCount, Dual, Extrapolation, Real, VariableId,
};
use tenorquant_data::{
    AsOf, CloseId, InstrumentKey, Measure, Quote, QuoteKey, QuoteStatus, ReferenceData, Side,
    SnapshotBuilder, SourceId, Timestamp,
};
use tenorquant_equity::{
    AmericanStockOption, AutocallableNote, BorrowCurveBuilder, BorrowStore, BorrowStoreKind,
    CliquetOption, DiscreteDividend, DividendSchedule, DividendStore, DividendStoreKind,
    DividendSwap, EQUITY_BORROW_ID, EQUITY_DIVIDENDS_ID, EQUITY_SPOTS_ID, EQUITY_VOL_SURFACES_ID,
    EquityAccumulator, EquityBarrierOption, EquityBlackScholesModel, EquityDocument,
    EquityDupireLocalVol, EquityHestonModel, EquityHestonParams, EquityLinkedNote,
    EquityLocalStochasticVol, EquityReturnKind, EquitySpotStore, EquitySpotStoreKind,
    EquitySsviSlice, EquitySsviSurface, EquitySwap, EquitySwapPeriod, EquityVolSurfaceStore,
    EquityVolSurfaceStoreKind, IndexConstituentBasketCatalogue, MertonJumpDiffusionModel,
    MertonJumpParams, OptionType, SingleStockForward, SingleStockFuture, VarianceSwap,
    VolatilitySwap, WorstOfBasketNote, build_equity_listed_hedge_set, evaluate_dispersion_trade,
    evaluate_equity_roll_carry, evaluate_equity_vol_relative_value, fair_variance_strike_from_ssvi,
    single_stock, vega_to_variance_notional,
};
use tenorquant_market::{
    CalibrationInstrument, ConstantCurve, Curve, CurveId, CurveSpec, CurveValueKind,
    InterpolationMethod, MarketBuilder, MarketContext, MarketObjectBuilder, MarketObjectId,
    SolverProgram, VolatilityId, solve,
};
use tenorquant_pricing::{
    BarrierDirection, BarrierKnock, BarrierMonitoring, BarrierSpec, DiscreteDividendJump,
    EngineSpec, ModelId, Priceable, SaCcrDecomposable, VanillaOptionSpec,
    price_vanilla_with_engine,
};

#[derive(Debug, Deserialize)]
struct EquityP6Fixture {
    single_stock_parity: StockParityRef,
    american_discrete_dividends: AmDivsRef,
    variance_swap_ssvi: VarSwapRef,
    merton76: MertonRef,
    heston_equity: HestonRef,
    dispersion: DispersionRef,
}

#[derive(Debug, Deserialize)]
struct StockParityRef {
    spot: f64,
    r_usd: f64,
    borrow_rate: f64,
    div_ex_days: Vec<i32>,
    div_pay_days: Vec<i32>,
    div_cash: f64,
    forward_1y: f64,
    div_swap_sum: f64,
}

#[derive(Debug, Deserialize)]
struct AmCaseRef {
    spot: f64,
    strike: f64,
    r: f64,
    q: f64,
    vol: f64,
    div_days: Vec<i32>,
    div_cash: f64,
    #[serde(default)]
    ql_american_put: f64,
    #[serde(default)]
    ql_american_call: f64,
    #[serde(default)]
    ql_european_call: f64,
}

#[derive(Debug, Deserialize)]
struct AmDivsRef {
    put_case: AmCaseRef,
    call_case: AmCaseRef,
}

#[derive(Debug, Deserialize)]
struct VarSwapRef {
    forward: f64,
    r: f64,
    maturity: f64,
    theta: f64,
    rho: f64,
    phi: f64,
    fair_variance: f64,
    fair_vol_strike: f64,
}

#[derive(Debug, Deserialize)]
struct StrikeCallPutRef {
    strike: f64,
    call: f64,
    put: f64,
}

#[derive(Debug, Deserialize)]
struct MertonRef {
    spot: f64,
    r: f64,
    q: f64,
    sigma: f64,
    lambda: f64,
    mu_j: f64,
    sigma_j: f64,
    maturity: f64,
    cases: Vec<StrikeCallPutRef>,
}

#[derive(Debug, Deserialize)]
struct StrikeCallRef {
    strike: f64,
    call: f64,
}

#[derive(Debug, Deserialize)]
struct HestonRef {
    spot: f64,
    r: f64,
    q: f64,
    v0: f64,
    kappa: f64,
    theta: f64,
    xi: f64,
    rho: f64,
    maturity: f64,
    cases: Vec<StrikeCallRef>,
}

#[derive(Debug, Deserialize)]
struct DispersionRef {
    weights: Vec<f64>,
    stock_vols: Vec<f64>,
    index_vol: f64,
    implied_correlation: f64,
}

fn build_equity_ref_data() -> Result<Arc<ReferenceData>, Box<dyn std::error::Error>> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut overlay = base.overlay();
    let eq_doc = EquityDocument::from_json(include_str!("../../../data/reference/equity.json"))?;
    eq_doc.register(&mut overlay);
    Ok(Arc::new(overlay.build()?))
}

#[test]
fn eq01_to_eq04_single_stock_parity_borrow_calibration_trs_div_swap_american_and_varswap_match_quantlib()
-> Result<(), Box<dyn std::error::Error>> {
    let fix: EquityP6Fixture = serde_json::from_str(include_str!("data/equity_full_p6.json"))?;
    let ref_data = build_equity_ref_data()?;
    let val = Date::from_ymd(2026, 11, 20)?;
    let ctx = MarketContext::new(val, ref_data.clone());
    let usd = Currency::from_str("USD")?;

    // Verify EQ01 SingleStock & IndexConstituentBasket registration
    let aapl = single_stock(&ref_data, &"AAPL".parse()?)?;
    assert_eq!(aapl.settlement_lag_days, 1);
    assert_eq!(aapl.lot_size, 100);
    let spx_bsk = ref_data.get::<IndexConstituentBasketCatalogue>(&"SPX".parse()?)?;
    assert_eq!(spx_bsk.constituents.len(), 3);

    // 1. EQ02 Single-Stock Discrete-Dividend + Borrow Forward Parity & BorrowCurveBuilder Calibration
    let p_ref = &fix.single_stock_parity;
    let r_curve: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(val, p_ref.r_usd, DayCount::Act365F));
    let b_curve: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(
        val,
        p_ref.borrow_rate,
        DayCount::Act365F,
    ));
    let divs: Vec<DiscreteDividend> = p_ref
        .div_ex_days
        .iter()
        .zip(&p_ref.div_pay_days)
        .map(|(&ex, &pay)| {
            Ok(DiscreteDividend {
                ex_date: val.add_days(ex)?,
                payment_date: val.add_days(pay)?,
                cash_amount: p_ref.div_cash,
                proportional_yield: 0.0,
            })
        })
        .collect::<Result<Vec<_>, tenorquant_core::Error>>()?;

    let mut spots = EquitySpotStore::new();
    spots.insert("AAPL".parse()?, p_ref.spot)?;
    let mut div_store = DividendStore::new();
    div_store.insert("AAPL".parse()?, DividendSchedule::new(None, divs)?);
    let mut bor_store = BorrowStore::new();
    bor_store.insert("AAPL".parse()?, b_curve);

    let mkt = MarketBuilder::<f64>::new()
        .with_curve(CurveId::new("USD.SOFR")?, r_curve)?
        .with_discount_route(usd, usd, CurveId::new("USD.SOFR")?)
        .with_object::<EquitySpotStoreKind>(MarketObjectId::new(EQUITY_SPOTS_ID)?, spots)
        .with_object::<DividendStoreKind>(MarketObjectId::new(EQUITY_DIVIDENDS_ID)?, div_store)
        .with_object::<BorrowStoreKind>(MarketObjectId::new(EQUITY_BORROW_ID)?, bor_store)
        .build()?;

    let fwd_1y_date = val.add_days(365)?;
    let qkey = QuoteKey {
        instrument: InstrumentKey::Security("AAPL.FWD.1Y".parse()?),
        measure: Measure::Price,
        side: Side::Mid,
    };
    let ssfwd = SingleStockForward {
        stock: "AAPL".parse()?,
        shares: 100.0,
        strike: p_ref.forward_1y,
        expiry: fwd_1y_date,
        settlement: fwd_1y_date,
        long: true,
        quote_key: qkey.clone(),
    };
    let model_fwd = ssfwd.fair_forward(&mkt, &ctx)?;
    assert!((model_fwd - p_ref.forward_1y).abs() < 1e-10);
    assert!(ssfwd.price(&mkt, &ctx)?.pv().abs() < 1e-9);

    // Calibrate BorrowCurveBuilder from SingleStockForward quote and verify recovery of exp(-borrow_rate)
    let borrow_spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("AAPL.BORROW")?,
        currency: Some(usd),
        valuation_date: val,
        nodes: vec![val, fwd_1y_date],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    };
    let borrow_builder = BorrowCurveBuilder::new("AAPL".parse()?, borrow_spec, vec![0.99])?;
    let snap = SnapshotBuilder::new(AsOf {
        date: val,
        close: CloseId::new("EOD")?,
    })
    .with_canonical_quote(
        qkey,
        Quote {
            value: p_ref.forward_1y,
            observed: Timestamp::new("2026-11-20T21:00:00Z")?,
            source: SourceId::new("SYNTH")?,
            status: QuoteStatus::Synthetic,
        },
    )?
    .build("2026.11.28")?;

    struct FixedStockParentBuilder {
        currency: Currency,
        rate: f64,
        spot: f64,
        valuation: Date,
        divs: Vec<DiscreteDividend>,
    }
    impl<T: Real> MarketObjectBuilder<T> for FixedStockParentBuilder {
        fn variables(&self) -> &[VariableId] {
            &[]
        }
        fn initial_values(&self) -> &[f64] {
            &[]
        }
        fn build(
            &self,
            _params: &[T],
            mb: &mut MarketBuilder<T>,
            _ctx: &MarketContext,
        ) -> tenorquant_market::Result<()> {
            let cid = CurveId::new("USD.SOFR")?;
            let c: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
                self.valuation,
                T::from_f64(self.rate),
                DayCount::Act365F,
            ));
            let mut s = EquitySpotStore::new();
            s.insert("AAPL".parse()?, T::from_f64(self.spot))?;
            let mut d = DividendStore::new();
            d.insert(
                "AAPL".parse()?,
                DividendSchedule::new(None, self.divs.clone())?,
            );
            let rep = std::mem::take(mb);
            *mb = rep
                .with_curve(cid.clone(), c)?
                .with_discount_route(self.currency, self.currency, cid)
                .with_object::<EquitySpotStoreKind>(MarketObjectId::new(EQUITY_SPOTS_ID)?, s)
                .with_object::<DividendStoreKind>(MarketObjectId::new(EQUITY_DIVIDENDS_ID)?, d);
            Ok(())
        }
    }

    let divs_d: Vec<DiscreteDividend> = p_ref
        .div_ex_days
        .iter()
        .zip(&p_ref.div_pay_days)
        .map(|(&ex, &pay)| DiscreteDividend {
            ex_date: val.add_days(ex).unwrap_or(val),
            payment_date: val.add_days(pay).unwrap_or(val),
            cash_amount: p_ref.div_cash,
            proportional_yield: 0.0,
        })
        .collect();
    let builders: Vec<Arc<dyn MarketObjectBuilder<Dual>>> = vec![
        Arc::new(FixedStockParentBuilder {
            currency: usd,
            rate: p_ref.r_usd,
            spot: p_ref.spot,
            valuation: val,
            divs: divs_d,
        }),
        Arc::new(borrow_builder),
    ];
    let insts: Vec<Arc<dyn CalibrationInstrument<Dual>>> = vec![Arc::new(ssfwd)];
    let prog = SolverProgram::new(builders, insts)?;
    let solved = solve(prog, &snap, &ctx)?;
    assert!((solved.parameters[0] - (-p_ref.borrow_rate).exp()).abs() < 1e-10);

    // 2. EQ03 EquitySwap (TRS vs PriceReturn) & DividendSwap + SingleStockFuture + SA-CCR
    let ssf = SingleStockFuture {
        stock: "AAPL".parse()?,
        lot_size: 100.0,
        contracts: 5.0,
        quoted_price: 230.0,
        expiry: fwd_1y_date,
        long: true,
    };
    assert!(ssf.price(&mkt, &ctx)?.pv().is_finite());
    assert_eq!(ssf.saccr_attributes("SSF-1", &mkt, &ctx)?.trade_id, "SSF-1");

    let periods = vec![EquitySwapPeriod {
        start: val,
        end: fwd_1y_date,
        payment: fwd_1y_date,
        funding_accrual: 1.0,
        initial_reset_price: Some(p_ref.spot),
    }];
    let trs = EquitySwap {
        underlying: "AAPL".parse()?,
        shares: 1_000.0,
        return_kind: EquityReturnKind::TotalReturn {
            dividend_pass_through_bps: 10_000,
        },
        forecast_curve: CurveId::new("USD.SOFR")?,
        funding_spread: 0.0,
        receive_equity: true,
        periods,
    };
    let prs = EquitySwap {
        return_kind: EquityReturnKind::PriceReturn,
        ..trs.clone()
    };
    let trs_fair = trs.fair_funding_spread(&mkt, &ctx)?;
    let prs_fair = prs.fair_funding_spread(&mkt, &ctx)?;
    assert!(trs_fair > prs_fair + 0.004);

    let mut trs_par = trs;
    trs_par.funding_spread = trs_fair;
    assert!(trs_par.price(&mkt, &ctx)?.pv().abs() < 1e-8);

    let div_swap = DividendSwap {
        underlying: "AAPL".parse()?,
        multiplier: 1_000.0,
        start_date: val,
        maturity: fwd_1y_date,
        payment_date: fwd_1y_date,
        dividend_strike: p_ref.div_swap_sum,
        realised_dividends_to_date: 0.0,
        long_dividends: true,
    };
    assert!((div_swap.fair_strike(&mkt, &ctx)? - p_ref.div_swap_sum).abs() < 1e-12);
    assert!(div_swap.price(&mkt, &ctx)?.pv().abs() < 1e-10);

    // 3. EQ04 American Stock Options vs QuantLib 1.44 `FdBlackScholesVanillaEngine` (`put_case` & `call_case`)
    for (is_call, case_ref) in [
        (false, &fix.american_discrete_dividends.put_case),
        (true, &fix.american_discrete_dividends.call_case),
    ] {
        let mut sp = EquitySpotStore::new();
        sp.insert("AAPL".parse()?, case_ref.spot)?;

        let q_curve: Option<Arc<dyn Curve<f64>>> = if case_ref.q > 0.0 {
            Some(Arc::new(ConstantCurve::new(
                val,
                case_ref.q,
                DayCount::Act365F,
            )))
        } else {
            None
        };
        let am_divs: Vec<DiscreteDividend> = case_ref
            .div_days
            .iter()
            .map(|&d| DiscreteDividend {
                ex_date: val.add_days(d).unwrap_or(val),
                payment_date: val.add_days(d).unwrap_or(val),
                cash_amount: case_ref.div_cash,
                proportional_yield: 0.0,
            })
            .collect();
        let mut ds = DividendStore::new();
        ds.insert("AAPL".parse()?, DividendSchedule::new(q_curve, am_divs)?);

        let r_am: Arc<dyn Curve<f64>> =
            Arc::new(ConstantCurve::new(val, case_ref.r, DayCount::Act365F));
        let mkt_am = MarketBuilder::<f64>::new()
            .with_curve(CurveId::new("USD.SOFR")?, r_am)?
            .with_discount_route(usd, usd, CurveId::new("USD.SOFR")?)
            .with_object::<EquitySpotStoreKind>(MarketObjectId::new(EQUITY_SPOTS_ID)?, sp)
            .with_object::<DividendStoreKind>(MarketObjectId::new(EQUITY_DIVIDENDS_ID)?, ds)
            .build()?;

        let am_opt = AmericanStockOption {
            underlying: "AAPL".parse()?,
            option_type: if is_call {
                OptionType::Call
            } else {
                OptionType::Put
            },
            strike: case_ref.strike,
            expiry: fwd_1y_date,
            multiplier: 1.0,
            contracts: 1.0,
            long: true,
            surface_contract_id: None,
            flat_volatility: Some(case_ref.vol),
        };
        let pv_pde = am_opt.price_pde(&mkt_am, &ctx, 260, 200)?;
        let pv_tree = am_opt.price_tree(&mkt_am, &ctx, 260)?;
        let ql_ref = if is_call {
            case_ref.ql_american_call
        } else {
            case_ref.ql_american_put
        };
        assert!(
            (pv_pde - ql_ref).abs() < 0.03,
            "is_call={is_call}: PDE {pv_pde} vs QuantLib {ql_ref}"
        );
        assert!(
            (pv_pde - pv_tree).abs() < 0.04,
            "is_call={is_call}: PDE {pv_pde} vs Tree {pv_tree}"
        );
        if is_call {
            assert!(pv_pde > case_ref.ql_european_call + 0.40);
        }
    }

    // 4. EQ04 SSVI Carr-Madan / DDKZ Variance Swap & Volatility Swap
    let vs_ref = &fix.variance_swap_ssvi;
    let ssvi_slice = EquitySsviSlice {
        expiry: fwd_1y_date,
        time: vs_ref.maturity,
        forward: vs_ref.forward,
        theta: vs_ref.theta,
        rho: vs_ref.rho,
        phi: vs_ref.phi,
    };
    let df_vs = (-vs_ref.r * vs_ref.maturity).exp();
    let k_var =
        fair_variance_strike_from_ssvi(vs_ref.forward, df_vs, vs_ref.maturity, &ssvi_slice, 600)?;
    assert!((k_var - vs_ref.fair_variance).abs() < 2e-5);
    assert!((k_var.sqrt() - vs_ref.fair_vol_strike).abs() < 5e-5);

    let mut sp_spx = EquitySpotStore::new();
    sp_spx.insert("SPX".parse()?, vs_ref.forward * df_vs)?;
    let ssvi_surf = Arc::new(EquitySsviSurface::new(
        VolatilityId::new("SPX.SSVI")?,
        "CBOE.SPXW.PM.OPT".parse()?,
        val,
        DayCount::Act365F,
        vec![ssvi_slice],
    )?);
    let mut vs_store = EquityVolSurfaceStore::new();
    vs_store.insert(ssvi_surf);
    let r_vs: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(val, vs_ref.r, DayCount::Act365F));
    let mkt_spx = MarketBuilder::<f64>::new()
        .with_curve(CurveId::new("USD.SOFR")?, r_vs)?
        .with_discount_route(usd, usd, CurveId::new("USD.SOFR")?)
        .with_object::<EquitySpotStoreKind>(MarketObjectId::new(EQUITY_SPOTS_ID)?, sp_spx)
        .with_object::<EquityVolSurfaceStoreKind>(
            MarketObjectId::new(EQUITY_VOL_SURFACES_ID)?,
            vs_store,
        )
        .build()?;

    let var_not = vega_to_variance_notional(50_000.0, vs_ref.fair_vol_strike)?;
    let var_swap = VarianceSwap {
        underlying: "SPX".parse()?,
        surface_contract_id: "CBOE.SPXW.PM.OPT".parse()?,
        variance_notional: var_not,
        strike_vol: vs_ref.fair_vol_strike,
        expiry: fwd_1y_date,
        payment_date: fwd_1y_date,
        elapsed_observations: 0,
        total_observations: 252,
        realised_variance_to_date: 0.0,
        long_variance: true,
    };
    assert!(var_swap.price(&mkt_spx, &ctx)?.pv().abs() < 25.0);

    let vol_swap = VolatilitySwap {
        underlying_var_swap: var_swap,
        vol_of_vol: 0.60,
    };
    assert!(vol_swap.fair_volatility_strike::<f64>(&mkt_spx, &ctx)? < vs_ref.fair_vol_strike);

    Ok(())
}

#[test]
fn eq05_to_eq07_models_structured_notes_greeks_and_dispersion_strategy_work()
-> Result<(), Box<dyn std::error::Error>> {
    let fix: EquityP6Fixture = serde_json::from_str(include_str!("data/equity_full_p6.json"))?;
    let ref_data = build_equity_ref_data()?;
    let val = Date::from_ymd(2026, 11, 20)?;
    let ctx = MarketContext::new(val, ref_data);
    let usd = Currency::from_str("USD")?;

    // 1. EQ05 Merton (1976) Jump-Diffusion: ClosedForm vs Reference vs CosEngine vs MC!
    let m_ref = &fix.merton76;
    let r_m: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(val, m_ref.r, DayCount::Act365F));
    let q_m: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(val, m_ref.q, DayCount::Act365F));
    let m76 = MertonJumpDiffusionModel::new(
        ModelId::new("EQ.MERTON")?,
        m_ref.spot,
        r_m.clone(),
        q_m.clone(),
        MertonJumpParams {
            sigma: m_ref.sigma,
            jump_intensity: m_ref.lambda,
            jump_mean: m_ref.mu_j,
            jump_std: m_ref.sigma_j,
        },
        vec![],
    )?;
    for c in &m_ref.cases {
        let cf_call = price_vanilla_with_engine(
            &m76,
            &VanillaOptionSpec::european(OptionType::Call, c.strike, m_ref.maturity),
            &EngineSpec::ClosedForm,
        )?;
        let cf_put = price_vanilla_with_engine(
            &m76,
            &VanillaOptionSpec::european(OptionType::Put, c.strike, m_ref.maturity),
            &EngineSpec::ClosedForm,
        )?;
        let cos_call = price_vanilla_with_engine(
            &m76,
            &VanillaOptionSpec::european(OptionType::Call, c.strike, m_ref.maturity),
            &EngineSpec::Cos {
                expansion_terms: 160,
                truncation_std_devs: 12.0,
            },
        )?;
        assert!((cf_call - c.call).abs() < 1e-10);
        assert!((cf_put - c.put).abs() < 1e-10);
        assert!((cf_call - cos_call).abs() < 1e-5);
    }
    let mc_paths = m76.simulate_mc_paths(1.0, 64, 4_000, 42)?;
    let mc_call: f64 = mc_paths
        .iter()
        .map(|p| (p.last().copied().unwrap_or(0.0) - 100.0).max(0.0))
        .sum::<f64>()
        * (-m_ref.r).exp()
        / 4_000.0;
    assert!((mc_call - m_ref.cases[1].call).abs() < 0.45);

    // 2. EQ05 EquityHestonModel vs QuantLib 1.44 `AnalyticHestonEngine`
    let h_ref = &fix.heston_equity;
    let r_h: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(val, h_ref.r, DayCount::Act365F));
    let q_h: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(val, h_ref.q, DayCount::Act365F));
    let heston = EquityHestonModel::new(
        ModelId::new("EQ.HESTON")?,
        h_ref.spot,
        r_h,
        q_h.clone(),
        EquityHestonParams {
            v0: h_ref.v0,
            kappa: h_ref.kappa,
            theta: h_ref.theta,
            xi: h_ref.xi,
            rho: h_ref.rho,
        },
        vec![],
    )?;
    for c in &h_ref.cases {
        let pv = price_vanilla_with_engine(
            &heston,
            &VanillaOptionSpec::european(OptionType::Call, c.strike, h_ref.maturity),
            &EngineSpec::ClosedForm,
        )?;
        assert!(
            (pv - c.call).abs() < 2e-4,
            "K={}: Heston {pv} vs QuantLib {}",
            c.strike,
            c.call
        );
    }

    // 3. EQ05 EquityDupireLocalVol & EquityLocalStochasticVol + EQ06 Cliquet Forward-Smile Dispersion
    let ssvi = EquitySsviSurface::new(
        VolatilityId::new("EQ.SSVI")?,
        "CBOE.SPXW.PM.OPT".parse()?,
        val,
        DayCount::Act365F,
        vec![
            EquitySsviSlice {
                expiry: val.add_days(180)?,
                time: 180.0 / 365.0,
                forward: 100.0 * ((0.04 - 0.015) * 180.0 / 365.0).exp(),
                theta: 0.04 * (180.0 / 365.0),
                rho: -0.60,
                phi: 0.55,
            },
            EquitySsviSlice {
                expiry: val.add_days(365)?,
                time: 1.0,
                forward: 100.0 * (0.04 - 0.015_f64).exp(),
                theta: 0.04,
                rho: -0.60,
                phi: 0.55,
            },
        ],
    )?;
    let dupire = EquityDupireLocalVol::new(
        ModelId::new("EQ.DUPIRE")?,
        100.0,
        r_m.clone(),
        q_h,
        ssvi,
        vec![],
    )?;
    let lsv = EquityLocalStochasticVol::new(
        ModelId::new("EQ.LSV")?,
        dupire.clone(),
        EquityHestonParams {
            v0: 0.04,
            kappa: 2.0,
            theta: 0.04,
            xi: 0.45,
            rho: -0.60,
        },
    )?;

    let cliquet = CliquetOption {
        notional: 1_000_000.0,
        reset_times: vec![0.25, 0.50, 0.75, 1.00],
        local_floor: -0.04,
        local_cap: 0.04,
        global_floor: 0.0,
        global_cap: Some(0.12),
        base_coupon: 0.0,
    };
    let clq_dup = cliquet.price_mc(&dupire, 1_024, 8, 77)?;
    let clq_hes = cliquet.price_mc(&heston, 1_024, 8, 77)?;
    let clq_lsv = cliquet.price_mc(&lsv, 1_024, 8, 77)?;
    assert!(clq_dup > 0.0 && clq_hes > 0.0 && clq_lsv > 0.0);
    assert!((clq_dup - clq_hes).abs() > 100.0);

    // 4. EQ06 AutocallableNote (smooth Dual Greeks), ELN, EquityAccumulator, EquityBarrierOption, WorstOfBasketNote
    let s_var = VariableId::new("S0")?;
    let r_dual: Arc<dyn Curve<Dual>> = Arc::new(ConstantCurve::new(
        val,
        Dual::constant(0.04),
        DayCount::Act365F,
    ));
    let q_dual: Arc<dyn Curve<Dual>> = Arc::new(ConstantCurve::new(
        val,
        Dual::constant(0.01),
        DayCount::Act365F,
    ));
    let bs_dual = EquityBlackScholesModel::new(
        ModelId::new("EQ.BS.DUAL")?,
        Dual::variable(s_var.clone(), 100.0),
        r_dual,
        q_dual,
        Dual::constant(0.22),
        vec![DiscreteDividendJump {
            time: 0.45,
            cash_amount: 1.0,
            proportional_yield: 0.0,
        }],
    )?;
    let autocall = AutocallableNote {
        notional: 1_000_000.0,
        initial_spot: 100.0,
        observation_times: vec![0.25, 0.50, 0.75, 1.00],
        autocall_barrier_ratios: vec![1.05, 1.00, 0.95, 0.90],
        coupon_barrier_ratio: 0.75,
        periodic_coupon: 0.0225,
        memory_coupon: true,
        put_knock_in_ratio: 0.65,
        put_strike_ratio: 1.00,
        smoothing_width_ratio: 0.015,
    };
    let ac_dual = autocall.price_mc(&bs_dual, 512, 4, 123)?;
    assert!(ac_dual.value() > 850_000.0 && ac_dual.value() < 1_100_000.0);
    assert!(ac_dual.derivative(&s_var).is_finite() && ac_dual.derivative(&s_var) > 0.0);

    let bs_f64 = EquityBlackScholesModel::new(
        ModelId::new("EQ.BS")?,
        100.0,
        r_m.clone(),
        q_m,
        0.22,
        vec![],
    )?;
    let eln = EquityLinkedNote {
        notional: 1_000_000.0,
        initial_spot: 100.0,
        maturity: 1.0,
        fixed_coupon: 0.01,
        upside_strike_ratio: 1.0,
        participation: 1.15,
        upside_cap_return: Some(0.20),
        downside_put_strike_ratio: None,
    };
    assert!(eln.price(&bs_f64, &EngineSpec::ClosedForm)? > 950_000.0);

    let accum = EquityAccumulator {
        shares_per_period: 100.0,
        accumulation_strike: 90.0,
        knock_out_barrier: 108.0,
        downside_gearing: 2.0,
        guaranteed_periods: 2,
        observation_times: vec![0.25, 0.50, 0.75, 1.00],
        smoothing_half_width: 1.0,
    };
    assert!(accum.price_mc(&bs_f64, 512, 55)?.is_finite());

    let eq_bar = EquityBarrierOption {
        option_type: OptionType::Call,
        strike: 100.0,
        multiplier: 100.0,
        maturity: 1.0,
        barrier: BarrierSpec::single(
            BarrierDirection::Down,
            BarrierKnock::Out,
            85.0,
            0.0,
            BarrierMonitoring::Continuous,
        ),
    };
    let bar_pv = eq_bar.price(
        &bs_f64,
        &EngineSpec::Pde1D {
            space_steps: 140,
            time_steps: 100,
            std_devs: 5.5,
            rannacher_steps: 2,
        },
    )?;
    assert!(bar_pv > 100.0);

    // WorstOfBasketNote: verify negative correlation vega on Worst-Of Put (`dV_put / d_rho < 0`)!
    let rho_var = VariableId::new("RHO_12")?;
    let wof = WorstOfBasketNote {
        notional: 1_000_000.0,
        spots: vec![100.0, 100.0, 100.0],
        forward_drifts: vec![0.03, 0.03, 0.03],
        volatilities: vec![0.25, 0.28, 0.22],
        correlation_matrix: vec![1.0, 0.4, 0.4, 0.4, 1.0, 0.4, 0.4, 0.4, 1.0],
        discount_rate: 0.04,
        maturity: 1.0,
        option_type: OptionType::Put,
        strike_ratio: 1.00,
        soft_min_temperature: Some(0.015),
    };
    let spots_d = [
        Dual::constant(100.0),
        Dual::constant(100.0),
        Dual::constant(100.0),
    ];
    let vols_d = [
        Dual::constant(0.25),
        Dual::constant(0.28),
        Dual::constant(0.22),
    ];
    let rho_d = Dual::variable(rho_var.clone(), 0.40);
    let corr_d = [
        Dual::constant(1.0),
        rho_d.clone(),
        rho_d.clone(),
        rho_d.clone(),
        Dual::constant(1.0),
        rho_d.clone(),
        rho_d.clone(),
        rho_d,
        Dual::constant(1.0),
    ];
    let wof_dual = wof.price_generic(&spots_d, &vols_d, &corr_d, 1_024, 99)?;
    assert!(wof_dual.value() > 50_000.0);
    assert!(wof_dual.derivative(&rho_var) < 0.0);

    // 5. EQ07 Strategy: Dispersion, Roll Carry, Vol RV, and Listed Hedge Set
    let d_ref = &fix.dispersion;
    let disp = evaluate_dispersion_trade(
        &d_ref.weights,
        &d_ref.stock_vols,
        d_ref.index_vol,
        100_000.0,
    )?;
    assert!((disp.implied_correlation - d_ref.implied_correlation).abs() < 1e-12);
    assert!(disp.variance_dispersion_spread > 0.0);

    let mut sp_s = EquitySpotStore::new();
    sp_s.insert("SPX".parse()?, 5800.0)?;
    let spx_ssvi = Arc::new(EquitySsviSurface::new(
        VolatilityId::new("SPX.SURF")?,
        "CBOE.SPXW.PM.OPT".parse()?,
        val,
        DayCount::Act365F,
        vec![
            EquitySsviSlice {
                expiry: val.add_days(90)?,
                time: 90.0 / 365.0,
                forward: 5850.0,
                theta: 0.0324 * (90.0 / 365.0),
                rho: -0.50,
                phi: 0.45,
            },
            EquitySsviSlice {
                expiry: val.add_days(270)?,
                time: 270.0 / 365.0,
                forward: 5950.0,
                theta: 0.0400 * (270.0 / 365.0),
                rho: -0.45,
                phi: 0.45,
            },
        ],
    )?);
    let mut vs_s = EquityVolSurfaceStore::new();
    vs_s.insert(spx_ssvi);
    let mkt_strat = MarketBuilder::<f64>::new()
        .with_curve(CurveId::new("USD.SOFR")?, r_m)?
        .with_discount_route(usd, usd, CurveId::new("USD.SOFR")?)
        .with_object::<EquitySpotStoreKind>(MarketObjectId::new(EQUITY_SPOTS_ID)?, sp_s)
        .with_object::<EquityVolSurfaceStoreKind>(
            MarketObjectId::new(EQUITY_VOL_SURFACES_ID)?,
            vs_s,
        )
        .build()?;

    let roll_rep = evaluate_equity_roll_carry(
        &"CME.ES.FUT".parse()?,
        ContractMonth::from_str("Z26")?,
        ContractMonth::from_str("H27")?,
        &mkt_strat,
        &ctx,
    )?;
    assert!(roll_rep.calendar_spread_points > 0.0);

    let rv_rep = evaluate_equity_vol_relative_value(
        &"SPX".parse()?,
        &"CBOE.SPXW.PM.OPT".parse()?,
        val.add_days(90)?,
        val.add_days(270)?,
        0.14,
        &mkt_strat,
        &ctx,
    )?;
    assert!(rv_rep.put_call_skew_90_110 > 0.0);
    assert!(rv_rep.variance_risk_premium > 0.0);

    let hedge_legs = build_equity_listed_hedge_set(
        &"CME.ES.FUT".parse()?,
        &"CBOE.SPXW.PM.OPT".parse()?,
        val.add_days(90)?,
        &mkt_strat,
        &ctx,
    )?;
    assert_eq!(hedge_legs.len(), 3);
    assert!(hedge_legs[0].delta_per_point > 45.0);
    assert!(hedge_legs[1].vega_per_vol_point > 0.0);

    Ok(())
}
