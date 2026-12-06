//! P2/P3 closeout and vertical slices (`D3`, `D6`, `MK01`, `FX01–03/AP03`, `RT04`, `CR01/03/AP04`,
//! `AN03/05/06/07`, `RT09`, and `EQ02–04/AP05`) executed inside a WebAssembly runtime.
#![cfg(target_arch = "wasm32")]

use tenorquant::analytics::{
    EquityChainTruthSlice, EquityChainTruthSpec, TruthMarket, kupiec_pof_backtest, pca_covariance,
    synthesise_equity_option_chain,
};
use tenorquant::core::{Dual, Extrapolation, Interpolation, Matrix, Real, VariableId};
use tenorquant::data::{AsOf, Provenance, SourceId, Timestamp};
use tenorquant::equity::{ChainFitConfig, calibrate_listed_option_chain, listed_option_contract};
use tenorquant::market::{CorrelationMatrix, SsviParameters};
use tenorquant::prelude::*;
use tenorquant::rates::{
    ButterflyWeighting, CurveButterflySpec, InstrumentConventionCatalogue, build_curve_butterfly,
};
use wasm_bindgen_test::wasm_bindgen_test;

fn run_p3_closeout_wasm() -> Result<()> {
    let ref_data = ReferenceData::standard()?;

    // 1. D3 statutory calendars beyond 2030 (Good Friday 2055-04-16 & Juneteenth 2055-06-18).
    let nyse = ref_data.calendar(&"US.NYSE".parse()?)?;
    assert!(!nyse.is_business_day(Date::from_ymd(2055, 4, 16)?)?);
    assert!(!nyse.is_business_day(Date::from_ymd(2055, 6, 18)?)?);
    assert!(nyse.is_business_day(Date::from_ymd(2055, 6, 21)?)?);

    // 2. D6 monotone-convex spline with exact Dual AD in WASM.
    let v0 = VariableId::new("MC.0")?;
    let xs = vec![0.0, 1.0, 2.0, 5.0, 10.0];
    let ys = vec![
        Dual::from_f64(1.0),
        Dual::variable(v0.clone(), 0.958),
        Dual::from_f64(0.920),
        Dual::from_f64(0.825),
        Dual::from_f64(0.685),
    ];
    let interp = Interpolation::monotone_convex(xs, ys, Extrapolation::FlatForward)?;
    let fwd = interp.instantaneous_forward(3.25)?;
    assert!(fwd.value() > 0.03 && fwd.derivative(&v0).is_finite());

    // 3. MK01 Dual correlation matrix Cholesky in WASM.
    let rho_var = VariableId::new("CORR.RHO")?;
    let corr = CorrelationMatrix::new(
        vec!["F1".parse()?, "F2".parse()?],
        vec![
            Dual::from_f64(1.0),
            Dual::variable(rho_var.clone(), 0.45),
            Dual::variable(rho_var.clone(), 0.45),
            Dual::from_f64(1.0),
        ],
    )?;
    let chol = corr.cholesky_lower()?;
    assert!((chol[2].derivative(&rho_var) - 1.0).abs() < 1e-12);

    // 4. AN03 PCA + Kupiec POF backtest in WASM.
    let cov = Matrix::new(2, 2, vec![4.0e-6, 2.0e-6, 2.0e-6, 3.0e-6])?;
    let pca = pca_covariance(&cov)?;
    assert!(pca.explained_variance_ratio[0] > 0.70);
    let pnls: Vec<f64> = (0..250)
        .map(|i| if i % 90 == 0 { -2.5 } else { 0.4 })
        .collect();
    let vars = vec![1.5; 250];
    let pof = kupiec_pof_backtest(&pnls, &vars, 0.99)?;
    assert_eq!(pof.exceptions, 3);
    assert!(pof.p_value > 0.50);

    // 5. FX01–03/AP03 + CR01/03/AP04 + RT04 + RT09 + EQ02–04/AP05 in WASM.
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:3M", 0.0445),
            ("USD.SOFR.OIS:6M", 0.0435),
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:2Y", 0.0405),
            ("USD.SOFR.OIS:5Y", 0.0390),
            ("USD.SOFR.OIS:10Y", 0.0382),
            ("EUR.ESTR.OIS:3M", 0.0245),
            ("EUR.ESTR.OIS:1Y", 0.0230),
            ("FX.SPOT:EURUSD", 1.0850),
            ("FXOPT:EURUSD:3M:ATM", 0.0780),
            ("FXOPT:EURUSD:3M:25RR", -0.0065),
            ("FXOPT:EURUSD:3M:25BF", 0.0022),
            ("CDS:ACME.SNRFOR.USD.XR14:1Y:500bp:upfront", -0.0280),
            ("CDS:ACME.SNRFOR.USD.XR14:5Y:500bp:upfront", 0.0350),
            ("EQ.SPOT:SPX", 5900.0),
            ("EQ.FWD:SPX:3M", 5940.0),
            ("EQ.FWD:SPX:6M", 5978.0),
            ("EQOPT:CBOE.SPX.OPT:H27:5600", 0.2150),
            ("EQOPT:CBOE.SPX.OPT:H27:5900", 0.1720),
            ("EQOPT:CBOE.SPX.OPT:H27:6200", 0.1480),
        ],
    )?;

    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y", "2Y", "5Y", "10Y"])
        .rate_curve("EUR.ESTR.OIS", ["3M", "1Y"])
        .fx_spot("EURUSD")
        .cds_upfront_curve("ACME.SNRFOR.USD.XR14", ["1Y", "5Y"], 0.05, 0.40)
        .fx_vol_surface("EURUSD", ["3M"])
        .equity_spot("SPX")
        .equity_dividend_curve("SPX", ["3M", "6M"])
        .equity_ssvi_surface("CBOE.SPX.OPT", ["H27"], [5600.0, 5900.0, 6200.0])
        .build()?;

    // RT09 curve butterfly in WASM
    let sofr_conv = ref_data.get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
    let fly = build_curve_butterfly(
        &sofr_conv,
        &CurveButterflySpec {
            tenors: [Tenor::Years(2), Tenor::Years(5), Tenor::Years(10)],
            target_belly_dv01: 5_000.0,
            receive_belly: true,
            weighting: ButterflyWeighting::DurationSlopeNeutral,
        },
        market.engine_market(),
        market.engine_context(),
    )?;
    assert!(fly.net_parallel_dv01.abs() < 1e-6);

    // EQ04 synthetic listed option chain + SSVI fit in WASM
    let exp_h27 = Date::from_ymd(2027, 3, 19)?;
    let truth = TruthMarket {
        as_of: AsOf {
            date: as_of,
            close: "EOD".parse()?,
        },
        observed: Timestamp::new("2026-11-20T21:00:00Z")?,
        source: SourceId::new("SYNTHETIC")?,
        reference_data_version: ref_data.version().to_owned(),
    };
    let chain = synthesise_equity_option_chain(
        &truth,
        &EquityChainTruthSpec {
            underlying: "SPX".parse()?,
            spot: 5900.0,
            vol_day_count: DayCount::Act365F,
            slices: vec![EquityChainTruthSlice {
                expiry: exp_h27,
                forward: market.equity_forward("SPX", exp_h27)?,
                discount_factor: market.discount_factor(Currency::new("USD")?, exp_h27)?,
                ssvi: SsviParameters {
                    theta: 0.012,
                    rho: -0.40,
                    phi: 0.55,
                },
                strikes: vec![5600.0, 5750.0, 5900.0, 6050.0, 6200.0],
            }],
            half_spread_fraction: 0.005,
            min_half_spread: 0.10,
            vol_noise_std_dev: 0.0,
            seed: 42,
        },
        Provenance {
            source: "synthetic://wasm-spx".into(),
            verified: as_of,
            notes: None,
        },
    )?;
    let spx_contract = listed_option_contract(&ref_data, &"CBOE.SPX.OPT".parse()?)?;
    let chain_fit = calibrate_listed_option_chain(
        &chain,
        &spx_contract,
        &ChainFitConfig::default(),
        market.engine_market(),
        market.engine_context(),
    )?;
    assert!(chain_fit.rms_iv_error < 2e-3);

    // Multi-asset Book valuation + Dual2 gamma in WASM
    let fx_opt = Trade::fx_option("WASM-FXOPT", "EURUSD", "3M", 1.085)
        .base_notional(1_000_000.0)
        .build()?;
    let bill = Trade::bill("WASM-BILL", "USD", as_of, Date::from_ymd(2027, 5, 20)?)
        .notional(1_000_000.0)
        .build()?;
    let es_fut = Trade::index_future("WASM-ES", "CME.ES.FUT", "H27", 5945.0)
        .contracts(2.0)
        .build()?;
    let spx_call = Trade::index_option("WASM-SPX-C", "CBOE.SPX.OPT", "H27", 5900.0)
        .contracts(2.0)
        .build()?;
    let book = Book::builder()
        .trades([fx_opt, bill, es_fut, spx_call])
        .build()?;
    let usd = Currency::new("USD")?;
    let risk = book.risk(&market, usd, RiskOptions::new().with_gamma(true))?;
    assert!(risk.total_pv.amount().is_finite());
    assert!(risk.gamma.is_some());
    Ok(())
}

#[wasm_bindgen_test]
fn p3_closeout_slices_run_in_wasm() {
    let res = run_p3_closeout_wasm();
    assert!(res.is_ok(), "p3_closeout wasm failed: {:?}", res.err());
}
