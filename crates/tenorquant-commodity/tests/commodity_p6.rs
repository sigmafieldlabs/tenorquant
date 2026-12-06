//! Phase P6 Commodity Pack (`CM01`–`CM07`) integration tests verified against QuantLib 1.44 &
//! analytical reference values in `tests/data/commodity_p6.json`.

use std::str::FromStr;
use std::sync::Arc;

use serde::Deserialize;
use tenorquant_commodity::{
    AveragePriceOption, AveragePriceSwap, COMMODITY_BASIS_ID, COMMODITY_FORWARDS_ID,
    COMMODITY_VOL_SURFACES_ID, CommodityAccumulator, CommodityBasisCurve, CommodityBasisPillar,
    CommodityBasisStore, CommodityBasisStoreKind, CommodityBasisSwap, CommodityCalendarSpread,
    CommodityCurvePillar, CommodityDocument, CommodityExerciseStyle, CommodityForwardCurve,
    CommodityForwardStore, CommodityForwardStoreKind, CommodityFutureOption, CommodityLinkedNote,
    CommodityRollSchedule, CommoditySpreadOption, CommodityVolSurfaceStore,
    CommodityVolSurfaceStoreKind, ContractMonthVolSlice, ContractMonthVolSurface, CrackSpread,
    ForwardCurveFactorSpec, GabillonModel, GabillonParams, MonthlySeasonalityProfile,
    MultiFactorForwardCurveModel, SchwartzSmithModel, SchwartzSmithParams, SwingContractScopeSpec,
    ThreeWayProducerHedge, ZeroCostCollar, commodity_future_contract, commodity_option_contract,
    evaluate_commodity_roll_yield, simulate_stack_and_roll_hedge,
};
use tenorquant_core::{
    ContractMonth, Currency, Date, DayCount, DayCountContext, Dual, Pcg64, Quantity, UnitOfMeasure,
    VariableId, inverse_normal_cdf,
};
use tenorquant_data::{ConventionId, IndexId, ReferenceData};
use tenorquant_market::{
    ConstantCurve, CurveId, MarketBuilder, MarketContext, MarketObjectId, OptionType,
};
use tenorquant_pricing::{ForwardCurveModel, ModelId, SaCcrDecomposable, SmoothingConfig};

#[derive(Debug, Deserialize)]
struct CommodityFixture {
    wti_cma_swap: WtiCmaFixture,
    commodity_options: CommodityOptionsFixture,
    schwartz_smith: SchwartzSmithFixture,
}

#[derive(Debug, Deserialize)]
struct WtiCmaFixture {
    j27_expiry: String,
    march_2027_bday_count: usize,
    j27_days: usize,
    k27_days: usize,
    f_j27: f64,
    f_k27: f64,
    r_usd: f64,
    payment_date: String,
    quantity_bbl: f64,
    fixed_strike: f64,
    unseasoned_fair_price: f64,
    unseasoned_payer_pv: f64,
    seasoned_val_date: String,
    realised_first_5: Vec<f64>,
    seasoned_fair_price: f64,
    seasoned_payer_pv: f64,
}

#[derive(Debug, Deserialize)]
struct CommodityOptionsFixture {
    f0: f64,
    r_usd: f64,
    vol: f64,
    strike: f64,
    apo_dates: Vec<String>,
    ql_apo_unseasoned_call: f64,
    ql_apo_unseasoned_put: f64,
    apo_future_8_dates: Vec<String>,
    past_count: usize,
    past_running_sum: f64,
    ql_apo_seasoned_call: f64,
    ql_american_futures_put_180d_k75: f64,
    kirk_brent_wti_spread_call: f64,
}

#[derive(Debug, Deserialize)]
struct SchwartzSmithFixture {
    params: SchwartzSmithParamsFixture,
    tenors: Vec<SchwartzSmithTenorFixture>,
    opt_6m_on_1y_k75_vol: f64,
    opt_6m_on_1y_k75_call: f64,
}

#[derive(Debug, Deserialize)]
struct SchwartzSmithParamsFixture {
    chi0: f64,
    xi0: f64,
    kappa: f64,
    sigma_chi: f64,
    sigma_xi: f64,
    rho: f64,
    lambda_chi: f64,
    mu_xi_rn: f64,
}

#[derive(Debug, Deserialize)]
struct SchwartzSmithTenorFixture {
    maturity: f64,
    futures_price: f64,
    log_variance: f64,
    implied_vol: f64,
}

fn build_commodity_ref_data() -> Result<Arc<ReferenceData>, Box<dyn std::error::Error>> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = base.overlay();
    let comm_doc =
        CommodityDocument::from_json(include_str!("../../../data/reference/commodity.json"))?;
    comm_doc.install(&mut builder)?;
    Ok(Arc::new(builder.build()?))
}

#[test]
fn cm01_conventions_prompt_rules_and_wti_cma_swap_match_quantlib()
-> Result<(), Box<dyn std::error::Error>> {
    let fx: CommodityFixture = serde_json::from_str(include_str!("data/commodity_p6.json"))?;
    let ref_data = build_commodity_ref_data()?;

    // 1. CM01 prompt & option expiry dates
    let cl_fut = commodity_future_contract(&ref_data, &ConventionId::new("NYMEX.CL.FUT")?)?;
    let j27 = ContractMonth::from_str("J27")?;
    let k27 = ContractMonth::from_str("K27")?;
    let j27_exp = cl_fut.expiry_date(j27, &ref_data)?;
    let k27_exp = cl_fut.expiry_date(k27, &ref_data)?;
    assert_eq!(j27_exp, Date::from_str(&fx.wti_cma_swap.j27_expiry)?);

    let lo_opt = commodity_option_contract(&ref_data, &ConventionId::new("NYMEX.LO.OPT")?)?;
    let lo_j27_exp = lo_opt.expiry_date(j27, &ref_data)?;
    assert!(lo_j27_exp < j27_exp);

    let lme_cu = commodity_future_contract(&ref_data, &ConventionId::new("LME.CA.3M")?)?;
    let h27 = ContractMonth::from_str("H27")?;
    assert_eq!(
        lme_cu.expiry_date(h27, &ref_data)?,
        Date::from_ymd(2027, 3, 17)?
    );

    // RBOB 42,000 Gallon lot converts to 1,000 Barrel automatically
    let rb_fut = commodity_future_contract(&ref_data, &ConventionId::new("NYMEX.RB.FUT")?)?;
    let rb_idx = tenorquant_commodity::commodity_index(&ref_data, &IndexId::new("RBOB")?)?;
    assert!((rb_fut.lot_size_in_index_unit(&rb_idx)? - 1_000.0).abs() < 1e-10);

    // 2. CM03 Unseasoned NYMEX WTI March 2027 CMA Swap (`2026-11-20` valuation)
    let val = Date::from_ymd(2026, 11, 20)?;
    let usd_disc = CurveId::new("USD.OIS")?;
    let mut fwd_store = CommodityForwardStore::new();
    fwd_store.insert(CommodityForwardCurve::new(
        IndexId::new("WTI")?,
        vec![
            CommodityCurvePillar {
                contract_month: j27,
                expiry_date: j27_exp,
                price: fx.wti_cma_swap.f_j27,
            },
            CommodityCurvePillar {
                contract_month: k27,
                expiry_date: k27_exp,
                price: fx.wti_cma_swap.f_k27,
            },
        ],
        MonthlySeasonalityProfile::default(),
    )?);
    let market = MarketBuilder::new()
        .with_curve(
            usd_disc.clone(),
            Arc::new(ConstantCurve::new(
                val,
                fx.wti_cma_swap.r_usd,
                DayCount::Act365F,
            )),
        )?
        .with_discount_route(
            Currency::new("USD")?,
            Currency::new("USD")?,
            usd_disc.clone(),
        )
        .with_object(
            MarketObjectId::<CommodityForwardStoreKind>::new(COMMODITY_FORWARDS_ID)?,
            fwd_store,
        )
        .build()?;
    let ctx = MarketContext::new(val, Arc::clone(&ref_data));

    let pay_date = Date::from_str(&fx.wti_cma_swap.payment_date)?;
    let mut aps = AveragePriceSwap::calendar_month_cma(
        IndexId::new("WTI")?,
        h27,
        pay_date,
        Quantity::new(fx.wti_cma_swap.quantity_bbl, UnitOfMeasure::Barrel)?,
        fx.wti_cma_swap.fixed_strike,
        true,
        &ctx,
    )?;
    assert_eq!(
        aps.averaging_schedule.scheduled_dates.len(),
        fx.wti_cma_swap.march_2027_bday_count
    );
    let j27_obs = aps
        .averaging_schedule
        .scheduled_dates
        .iter()
        .filter(|&&d| d <= j27_exp)
        .count();
    let k27_obs = aps.averaging_schedule.scheduled_dates.len() - j27_obs;
    assert_eq!(j27_obs, fx.wti_cma_swap.j27_days);
    assert_eq!(k27_obs, fx.wti_cma_swap.k27_days);

    let fair_unseasoned = aps.fair_average_price(&market, &ctx)?;
    let pv_unseasoned = *aps.price(&market, &ctx)?.pv();
    assert!((fair_unseasoned - fx.wti_cma_swap.unseasoned_fair_price).abs() < 1e-12);
    assert!((pv_unseasoned - fx.wti_cma_swap.unseasoned_payer_pv).abs() < 1e-9);

    // Check SA-CCR attributes on WTI APS (`Energy` => `SF = 18%`, hedging_set = `"ENERGY"`)
    let saccr = aps.saccr_attributes("APS.WTI.H27", &market, &ctx)?;
    assert_eq!(saccr.hedging_set, "ENERGY");
    assert!((saccr.notional - fx.wti_cma_swap.quantity_bbl * fair_unseasoned).abs() < 1e-8);

    // 3. CM03 Seasoned NYMEX WTI March 2027 CMA Swap (`2027-03-08` valuation)
    let val_seasoned = Date::from_str(&fx.wti_cma_swap.seasoned_val_date)?;
    let mut fwd_store_s = CommodityForwardStore::new();
    fwd_store_s.insert(CommodityForwardCurve::new(
        IndexId::new("WTI")?,
        vec![
            CommodityCurvePillar {
                contract_month: j27,
                expiry_date: j27_exp,
                price: fx.wti_cma_swap.f_j27,
            },
            CommodityCurvePillar {
                contract_month: k27,
                expiry_date: k27_exp,
                price: fx.wti_cma_swap.f_k27,
            },
        ],
        MonthlySeasonalityProfile::default(),
    )?);
    let market_s = MarketBuilder::new()
        .with_curve(
            usd_disc.clone(),
            Arc::new(ConstantCurve::new(
                val_seasoned,
                fx.wti_cma_swap.r_usd,
                DayCount::Act365F,
            )),
        )?
        .with_discount_route(Currency::new("USD")?, Currency::new("USD")?, usd_disc)
        .with_object(
            MarketObjectId::<CommodityForwardStoreKind>::new(COMMODITY_FORWARDS_ID)?,
            fwd_store_s,
        )
        .build()?;
    let ctx_s = MarketContext::new(val_seasoned, Arc::clone(&ref_data));

    // Missing historical fixings on or before `2027-03-08` must fail loudly (no silent fallback)
    assert!(aps.price(&market_s, &ctx_s).is_err());

    for (d, &px) in aps
        .averaging_schedule
        .scheduled_dates
        .iter()
        .take(5)
        .zip(&fx.wti_cma_swap.realised_first_5)
    {
        aps.realised_fixings.insert(*d, px);
    }
    let fair_seasoned = aps.fair_average_price(&market_s, &ctx_s)?;
    let pv_seasoned = *aps.price(&market_s, &ctx_s)?.pv();
    assert!((fair_seasoned - fx.wti_cma_swap.seasoned_fair_price).abs() < 1e-12);
    assert!((pv_seasoned - fx.wti_cma_swap.seasoned_payer_pv).abs() < 1e-9);
    Ok(())
}

#[test]
fn cm02_cm03_seasonality_basis_calendar_and_crack_spreads_work()
-> Result<(), Box<dyn std::error::Error>> {
    let ref_data = build_commodity_ref_data()?;
    let val = Date::from_ymd(2026, 11, 20)?;
    let usd_disc = CurveId::new("USD.OIS")?;

    // Winter/summer natural-gas seasonal shaping (`Jan/Dec` elevated, `May/Sep` shoulder)
    let ng_season = MonthlySeasonalityProfile::normalized([
        1.22, 1.16, 1.00, 0.90, 0.88, 0.94, 1.02, 1.03, 0.90, 0.93, 1.04, 1.18,
    ])?;
    let ng_fut = commodity_future_contract(&ref_data, &ConventionId::new("NYMEX.NG.FUT")?)?;
    let f27 = ContractMonth::from_str("F27")?;
    let n27 = ContractMonth::from_str("N27")?;
    let z27 = ContractMonth::from_str("Z27")?;
    let mut fwd_store = CommodityForwardStore::new();
    fwd_store.insert(CommodityForwardCurve::new(
        IndexId::new("HENRY_HUB")?,
        vec![
            CommodityCurvePillar {
                contract_month: f27,
                expiry_date: ng_fut.expiry_date(f27, &ref_data)?,
                price: 3.60,
            },
            CommodityCurvePillar {
                contract_month: z27,
                expiry_date: ng_fut.expiry_date(z27, &ref_data)?,
                price: 3.90,
            },
        ],
        ng_season,
    )?);

    let cl_fut = commodity_future_contract(&ref_data, &ConventionId::new("NYMEX.CL.FUT")?)?;
    let rb_fut = commodity_future_contract(&ref_data, &ConventionId::new("NYMEX.RB.FUT")?)?;
    let ho_fut = commodity_future_contract(&ref_data, &ConventionId::new("NYMEX.HO.FUT")?)?;
    let m27 = ContractMonth::from_str("M27")?;
    let u27 = ContractMonth::from_str("U27")?;
    fwd_store.insert(CommodityForwardCurve::new(
        IndexId::new("WTI")?,
        vec![
            CommodityCurvePillar {
                contract_month: m27,
                expiry_date: cl_fut.expiry_date(m27, &ref_data)?,
                price: 72.0,
            },
            CommodityCurvePillar {
                contract_month: u27,
                expiry_date: cl_fut.expiry_date(u27, &ref_data)?,
                price: 70.5,
            },
        ],
        MonthlySeasonalityProfile::default(),
    )?);
    fwd_store.insert(CommodityForwardCurve::new(
        IndexId::new("RBOB")?,
        vec![CommodityCurvePillar {
            contract_month: m27,
            expiry_date: rb_fut.expiry_date(m27, &ref_data)?,
            price: 96.0, // $/bbl
        }],
        MonthlySeasonalityProfile::default(),
    )?);
    fwd_store.insert(CommodityForwardCurve::new(
        IndexId::new("ULSD")?,
        vec![CommodityCurvePillar {
            contract_month: m27,
            expiry_date: ho_fut.expiry_date(m27, &ref_data)?,
            price: 102.0, // $/bbl
        }],
        MonthlySeasonalityProfile::default(),
    )?);

    let mut basis_store = CommodityBasisStore::new();
    basis_store.insert(CommodityBasisCurve::new(
        IndexId::new("MIDLAND_WTI_BASIS")?,
        IndexId::new("WTI")?,
        vec![CommodityBasisPillar {
            contract_month: m27,
            expiry_date: cl_fut.expiry_date(m27, &ref_data)?,
            differential: 1.15,
        }],
    )?);

    let market = MarketBuilder::new()
        .with_curve(
            usd_disc.clone(),
            Arc::new(ConstantCurve::new(val, 0.04, DayCount::Act365F)),
        )?
        .with_discount_route(Currency::new("USD")?, Currency::new("USD")?, usd_disc)
        .with_object(
            MarketObjectId::<CommodityForwardStoreKind>::new(COMMODITY_FORWARDS_ID)?,
            fwd_store,
        )
        .with_object(
            MarketObjectId::<CommodityBasisStoreKind>::new(COMMODITY_BASIS_ID)?,
            basis_store,
        )
        .build()?;
    let ctx = MarketContext::new(val, Arc::clone(&ref_data));

    // Seasonal interpolation at July (`N27`) reflects lower summer factor than Jan/Dec pillars
    let ng_curve =
        tenorquant_commodity::commodity_forward_curve(&market, &IndexId::new("HENRY_HUB")?)?;
    let f_jul = ng_curve.price_for_month(n27, ng_fut.expiry_date(n27, &ref_data)?)?;
    assert!(f_jul < 3.60);

    // Basis swap (`Midland - WTI = +1.15` vs fixed `1.00`)
    let m27_exp = cl_fut.expiry_date(m27, &ref_data)?;
    let pay = Date::from_ymd(2027, 6, 25)?;
    let basis_swap = CommodityBasisSwap {
        basis_id: IndexId::new("MIDLAND_WTI_BASIS")?,
        contract_month: m27,
        expiry_date: m27_exp,
        payment_date: pay,
        quantity: Quantity::new(10_000.0, UnitOfMeasure::Barrel)?,
        fixed_differential: 1.00,
        pay_fixed_differential: true,
    };
    assert!(*basis_swap.price(&market, &ctx)?.pv() > 1_400.0);

    // Calendar spread (`M27 = 72.0` vs `U27 = 70.5` => backwardation `+1.50`)
    let cal_spd = CommodityCalendarSpread {
        index: IndexId::new("WTI")?,
        near_month: m27,
        near_expiry: m27_exp,
        far_month: u27,
        far_expiry: cl_fut.expiry_date(u27, &ref_data)?,
        payment_date: Date::from_ymd(2027, 9, 1)?,
        quantity: Quantity::new(5_000.0, UnitOfMeasure::Barrel)?,
        fixed_spread: 1.00,
        long_near_short_far: true,
    };
    assert!((cal_spd.fair_spread(&market)? - 1.50).abs() < 1e-12);
    assert!(*cal_spd.price(&market, &ctx)?.pv() > 2_400.0);

    // 3:2:1 Crack Spread: `(2 * 96 + 1 * 102) / 3 - 72 = 98 - 72 = 26.0 $/bbl`
    let crack = CrackSpread::standard_3_2_1(
        IndexId::new("WTI")?,
        IndexId::new("RBOB")?,
        IndexId::new("ULSD")?,
        m27,
        m27_exp,
        pay,
        Quantity::new(420_000.0, UnitOfMeasure::Gallon)?, // = 10,000 Barrel!
    );
    let fair_crack = crack.fair_margin_per_crude_unit(&market, &ctx)?;
    assert!((fair_crack - 26.0).abs() < 1e-12);
    let pv_crack = *crack.price(&market, &ctx)?.pv();
    assert!(pv_crack > 250_000.0);
    Ok(())
}

#[test]
fn cm04_apo_american_futures_option_and_spread_option_match_quantlib()
-> Result<(), Box<dyn std::error::Error>> {
    let fx: CommodityFixture = serde_json::from_str(include_str!("data/commodity_p6.json"))?;
    let val = Date::from_ymd(2026, 11, 20)?;

    // 1. Unseasoned Turnbull-Wakeman APO vs QuantLib 1.44 `TurnbullWakemanAsianEngine`
    let apo_times: Vec<f64> = fx
        .commodity_options
        .apo_dates
        .iter()
        .map(|s| {
            let d = Date::from_str(s).unwrap_or(val);
            DayCount::Act365F
                .year_fraction(val, d, DayCountContext::default())
                .unwrap_or(0.0)
        })
        .collect();
    let fwds = vec![fx.commodity_options.f0; apo_times.len()];
    let vols = vec![fx.commodity_options.vol; apo_times.len()];
    let df_last = (-fx.commodity_options.r_usd * apo_times[apo_times.len() - 1]).exp();

    let apo_call = AveragePriceOption {
        option_type: OptionType::Call,
        strike: fx.commodity_options.strike,
        past_fixing_count: 0,
        past_running_sum: 0.0,
        future_fixing_times: apo_times.clone(),
        quantity: 1.0,
        long: true,
    };
    let tw_call = apo_call.price_turnbull_wakeman(&fwds, &vols, df_last)?;
    assert!((tw_call - fx.commodity_options.ql_apo_unseasoned_call).abs() < 1e-12);

    // Geometric-average control-variate MC agrees closely with Turnbull-Wakeman
    let mc_cv_call = apo_call.price_mc_control_variate(&fwds, &vols, df_last, 8_192, 42)?;
    assert!((mc_cv_call - tw_call).abs() < 1.5e-2);

    let apo_put = AveragePriceOption {
        option_type: OptionType::Put,
        ..apo_call.clone()
    };
    let tw_put = apo_put.price_turnbull_wakeman(&fwds, &vols, df_last)?;
    assert!((tw_put - fx.commodity_options.ql_apo_unseasoned_put).abs() < 1e-12);

    // 2. Seasoned APO (`4` past fixings with sum `298.0`, `8` future fixings) vs QuantLib 1.44
    let fut_8_times: Vec<f64> = fx
        .commodity_options
        .apo_future_8_dates
        .iter()
        .map(|s| {
            let d = Date::from_str(s).unwrap_or(val);
            DayCount::Act365F
                .year_fraction(val, d, DayCountContext::default())
                .unwrap_or(0.0)
        })
        .collect();
    let df_s = (-fx.commodity_options.r_usd * fut_8_times[fut_8_times.len() - 1]).exp();
    let apo_seasoned = AveragePriceOption {
        option_type: OptionType::Call,
        strike: fx.commodity_options.strike,
        past_fixing_count: fx.commodity_options.past_count,
        past_running_sum: fx.commodity_options.past_running_sum,
        future_fixing_times: fut_8_times,
        quantity: 1.0,
        long: true,
    };
    let tw_seasoned = apo_seasoned.price_turnbull_wakeman(&[72.5; 8], &[0.30; 8], df_s)?;
    assert!((tw_seasoned - fx.commodity_options.ql_apo_seasoned_call).abs() < 1e-12);

    // 3. American futures Put vs QuantLib 1.44 `FdBlackScholesVanillaEngine` + Tree agreement
    let t_am = 180.0 / 365.0;
    let am_pde = CommodityFutureOption::price_direct(
        OptionType::Put,
        CommodityExerciseStyle::American,
        72.5,
        75.0,
        t_am,
        fx.commodity_options.r_usd,
        0.30,
    )?;
    let am_tree = CommodityFutureOption::price_american_tree(
        OptionType::Put,
        72.5,
        75.0,
        t_am,
        fx.commodity_options.r_usd,
        0.30,
        300,
    )?;
    assert!((am_pde - fx.commodity_options.ql_american_futures_put_180d_k75).abs() < 1.5e-2);
    assert!((am_pde - am_tree).abs() < 1.5e-2);

    // Full Market<f64> wiring check for `NYMEX.LO.OPT`
    let ref_data = build_commodity_ref_data()?;
    let usd_disc = CurveId::new("USD.OIS")?;
    let cl_fut = commodity_future_contract(&ref_data, &ConventionId::new("NYMEX.CL.FUT")?)?;
    let lo_opt = commodity_option_contract(&ref_data, &ConventionId::new("NYMEX.LO.OPT")?)?;
    let j27 = ContractMonth::from_str("J27")?;
    let mut fwd_store = CommodityForwardStore::new();
    fwd_store.insert(CommodityForwardCurve::new(
        IndexId::new("WTI")?,
        vec![CommodityCurvePillar {
            contract_month: j27,
            expiry_date: cl_fut.expiry_date(j27, &ref_data)?,
            price: 72.5,
        }],
        MonthlySeasonalityProfile::default(),
    )?);
    let mut vol_store = CommodityVolSurfaceStore::new();
    vol_store.insert(ContractMonthVolSurface::new(
        ConventionId::new("NYMEX.LO.OPT")?,
        val,
        vec![ContractMonthVolSlice {
            contract_month: j27,
            option_expiry: lo_opt.expiry_date(j27, &ref_data)?,
            atm_vol: 0.30,
            skew: -0.05,
            curvature: 0.04,
        }],
    )?);
    let mkt = MarketBuilder::new()
        .with_curve(
            usd_disc.clone(),
            Arc::new(ConstantCurve::new(val, 0.045, DayCount::Act365F)),
        )?
        .with_discount_route(Currency::new("USD")?, Currency::new("USD")?, usd_disc)
        .with_object(
            MarketObjectId::<CommodityForwardStoreKind>::new(COMMODITY_FORWARDS_ID)?,
            fwd_store,
        )
        .with_object(
            MarketObjectId::<CommodityVolSurfaceStoreKind>::new(COMMODITY_VOL_SURFACES_ID)?,
            vol_store,
        )
        .build()?;
    let ctx = MarketContext::new(val, Arc::clone(&ref_data));
    let lo_trade = CommodityFutureOption {
        option_contract_id: ConventionId::new("NYMEX.LO.OPT")?,
        contract_month: j27,
        option_type: OptionType::Put,
        strike: 73.0,
        contracts: 1.0,
        long: true,
    };
    assert!(*lo_trade.price(&mkt, &ctx)?.pv() > 4_000.0);

    // 4. Kirk (1995) vs exact 1D-conditioned Gauss-Hermite Spread Option + Dual AD
    let spread_opt = CommoditySpreadOption {
        option_type: OptionType::Call,
        strike: 5.0,
        maturity: 0.5,
        correlation: 0.88,
        quantity: Quantity::new(1.0, UnitOfMeasure::Barrel)?,
        long: true,
    };
    let df_half = (-fx.commodity_options.r_usd * 0.5).exp();
    let kirk = spread_opt.price_kirk(82.0, 76.0, 0.28, 0.31, df_half)?;
    let exact = spread_opt.price_exact_quadrature(82.0, 76.0, 0.28, 0.31, df_half)?;
    assert!((kirk - fx.commodity_options.kirk_brent_wti_spread_call).abs() < 1e-12);
    assert!((exact - kirk).abs() < 1.0e-2);

    // Dual AD delta wrt `F1` matches central finite difference
    let v_f1 = VariableId::new("SPREAD.F1")?;
    let f1_dual = Dual::variable(v_f1.clone(), 82.0);
    let exact_dual = spread_opt.price_exact_quadrature(
        f1_dual,
        Dual::constant(76.0),
        Dual::constant(0.28),
        Dual::constant(0.31),
        Dual::constant(df_half),
    )?;
    let h = 1e-5;
    let fd_up = spread_opt.price_exact_quadrature(82.0 + h, 76.0, 0.28, 0.31, df_half)?;
    let fd_dn = spread_opt.price_exact_quadrature(82.0 - h, 76.0, 0.28, 0.31, df_half)?;
    assert!((exact_dual.derivative(&v_f1) - (fd_up - fd_dn) / (2.0 * h)).abs() < 1e-8);
    Ok(())
}

#[test]
fn cm05_schwartz_smith_gabillon_and_multifactor_models_match_references()
-> Result<(), Box<dyn std::error::Error>> {
    let fx: CommodityFixture = serde_json::from_str(include_str!("data/commodity_p6.json"))?;
    let p = &fx.schwartz_smith.params;
    let ss = SchwartzSmithModel::new(
        ModelId::new("WTI.SS")?,
        SchwartzSmithParams {
            chi0: p.chi0,
            xi0: p.xi0,
            kappa: p.kappa,
            sigma_chi: p.sigma_chi,
            sigma_xi: p.sigma_xi,
            rho: p.rho,
            lambda_chi: p.lambda_chi,
            mu_xi_rn: p.mu_xi_rn,
        },
    )?;
    let x0 = ss.initial_state();
    for t_ref in &fx.schwartz_smith.tenors {
        let f_mod = ss.forward_price(0.0, t_ref.maturity, &x0)?;
        let v_mod = ss.integrated_log_variance(0.0, t_ref.maturity, t_ref.maturity)?;
        assert!((f_mod - t_ref.futures_price).abs() < 1e-12);
        assert!((v_mod - t_ref.log_variance).abs() < 1e-12);
        assert!(((v_mod / t_ref.maturity).sqrt() - t_ref.implied_vol).abs() < 1e-12);
    }
    let opt_v = (ss.integrated_log_variance(0.0, 0.5, 1.0)? / 0.5).sqrt();
    assert!((opt_v - fx.schwartz_smith.opt_6m_on_1y_k75_vol).abs() < 1e-12);
    let df_6m = (-0.045_f64 * 0.5).exp();
    let opt_call = ss.price_futures_option(OptionType::Call, 0.5, 1.0, 75.0, df_6m)?;
    assert!((opt_call - fx.schwartz_smith.opt_6m_on_1y_k75_call).abs() < 1e-12);

    // Calibrate Schwartz-Smith to Samuelson vol term structure and front/back futures
    let vol_obs = [
        (0.25, 0.34),
        (0.50, 0.305),
        (1.00, 0.262),
        (2.00, 0.221),
        (3.00, 0.205),
    ];
    let cal_ss = SchwartzSmithModel::calibrate_to_curve_and_vols(
        ModelId::new("WTI.SS.CAL")?,
        &vol_obs,
        (0.25, 72.0),
        (2.00, 68.5),
    )?;
    let cal_x0 = cal_ss.initial_state();
    assert!((cal_ss.forward_price(0.0, 0.25, &cal_x0)? - 72.0).abs() < 1e-9);
    assert!((cal_ss.forward_price(0.0, 2.00, &cal_x0)? - 68.5).abs() < 1e-9);
    for &(tm, target_v) in &vol_obs {
        let mod_v = (cal_ss.integrated_log_variance(0.0, tm, tm)? / tm).sqrt();
        assert!((mod_v - target_v).abs() < 5e-3);
    }

    // Gabillon (1991): positive spot-convenience correlation produces Samuelson volatility damping
    let gab = GabillonModel::new(
        ModelId::new("BRENT.GAB")?,
        GabillonParams {
            spot0: 76.0,
            delta0: 0.08,
            risk_free_rate: 0.045,
            delta_bar: 0.05,
            kappa_delta: 1.5,
            sigma_spot: 0.32,
            sigma_delta: 0.22,
            rho: 0.65,
        },
    )?;
    let vol_3m = (gab.integrated_log_variance(0.0, 0.25, 0.25)? / 0.25).sqrt();
    let vol_2y = (gab.integrated_log_variance(0.0, 2.0, 2.0)? / 2.0).sqrt();
    assert!(vol_3m > vol_2y);

    // MultiFactorForwardCurveModel exact initial curve fit + martingale step property
    let mf = MultiFactorForwardCurveModel::new(
        ModelId::new("WTI.MF2")?,
        vec![(0.25, 73.2), (0.50, 72.1), (1.00, 70.4), (2.00, 68.9)],
        vec![
            ForwardCurveFactorSpec {
                sigma: 0.16,
                alpha: 0.0,
            },
            ForwardCurveFactorSpec {
                sigma: 0.26,
                alpha: 1.8,
            },
        ],
    )?;
    let mf_x0 = mf.initial_state();
    assert!((mf.forward_price(0.0, 0.25, &mf_x0)? - 73.2).abs() < 1e-12);
    assert!((mf.forward_price(0.0, 1.00, &mf_x0)? - 70.4).abs() < 1e-12);

    // Martingale check `E_0[F(0.5, 1.0)] == F(0.0, 1.0)` under `evolve_forward_state`
    let n_paths = 4_096usize;
    let mut sum_f = 0.0;
    let mut next_state = vec![0.0; 2];
    for p_idx in 0..n_paths {
        let mut rng = Pcg64::for_path(99, p_idx as u64, 2);
        let dw = [
            inverse_normal_cdf(rng.next_open_u01())?,
            inverse_normal_cdf(rng.next_open_u01())?,
        ];
        mf.evolve_forward_state(0.0, 0.5, &mf_x0, &dw, &mut next_state)?;
        sum_f += mf.forward_price(0.5, 1.0, &next_state)?;
    }
    assert!((sum_f / (n_paths as f64) - 70.4).abs() < 0.35);
    Ok(())
}

#[test]
fn cm06_cm07_structured_hedges_swing_scope_and_roll_stack_analytics_work()
-> Result<(), Box<dyn std::error::Error>> {
    let df_1y = (-0.045_f64).exp();

    // 1. CommodityLinkedNote (`100%` principal floor + `80%` bull-spread `100%..130%`)
    let cln = CommodityLinkedNote {
        notional: 1_000_000.0,
        redemption_floor_pct: 1.0,
        participation: 0.80,
        reference_price: 72.0,
        call_strike_pct: 1.0,
        cap_strike_pct: Some(1.30),
        maturity: 1.0,
    };
    let cln_pv = cln.price(72.0, 0.28, df_1y)?;
    assert!(cln_pv > 1_000_000.0 * df_1y && cln_pv < 1_100_000.0);

    // 2. CommodityAccumulator with fuzzy smoothing has finite smooth Dual delta
    let acc = CommodityAccumulator {
        is_consumer_buy: true,
        strike: 68.0,
        knock_out_barrier: 80.0,
        base_quantity_per_period: 1_000.0,
        gearing_ratio: 2.0,
        fixing_times: vec![0.25, 0.50, 0.75, 1.00],
        smoothing: Some(SmoothingConfig { half_width: 0.75 }),
    };
    let v_acc = VariableId::new("ACC.F0")?;
    let acc_dual = acc.price_mc(
        Dual::variable(v_acc.clone(), 72.0),
        Dual::constant(0.28),
        Dual::constant(0.045),
        512,
        1234,
    )?;
    assert!(acc_dual.value().is_finite() && acc_dual.derivative(&v_acc).is_finite());

    // 3. ZeroCostCollar exact strike solver + ThreeWayProducerHedge
    let k_call = ZeroCostCollar::solve_zero_cost_call_strike(65.0, 72.0, 0.31, 0.27, 1.0, df_1y)?;
    let collar = ZeroCostCollar {
        is_producer_hedge: true,
        put_strike: 65.0,
        call_strike: k_call,
        maturity: 1.0,
        quantity: Quantity::new(50_000.0, UnitOfMeasure::Barrel)?,
    };
    assert!(collar.price(72.0, 0.31, 0.27, df_1y)?.abs() < 1e-7);

    let three_way = ThreeWayProducerHedge {
        sub_put_strike: 52.0,
        put_strike: 65.0,
        call_strike: k_call,
        maturity: 1.0,
        quantity: Quantity::new(50_000.0, UnitOfMeasure::Barrel)?,
    };
    // Selling sub-floor `52.0` makes three-way strictly cheaper (lower PV to holder) than standard collar
    assert!(three_way.price(72.0, 0.34, 0.31, 0.27, df_1y)? < 0.0);

    // 4. SwingContractScopeSpec explicit scope boundary (`CM06`)
    let non_binding = SwingContractScopeSpec {
        min_daily_quantity: 1_000.0,
        max_daily_quantity: 5_000.0,
        min_cumulative_quantity: 30_000.0,
        max_cumulative_quantity: 150_000.0,
        exercise_dates_count: 30,
    };
    assert!(non_binding.check_decoupled_strip_feasibility().is_ok());

    let coupled_swing = SwingContractScopeSpec {
        min_daily_quantity: 0.0,
        max_daily_quantity: 5_000.0,
        min_cumulative_quantity: 80_000.0, // > 0 => coupled take-or-pay ACQ floor!
        max_cumulative_quantity: 120_000.0,
        exercise_dates_count: 30,
    };
    assert!(coupled_swing.check_decoupled_strip_feasibility().is_err());

    // 5. CM07 Roll schedule, backwardated roll yield, and stack-and-roll cashflow/basis risk
    let sched = CommodityRollSchedule::standard_5_day_gsci();
    assert_eq!(sched.contract_weights_after_bday(4)?, (1.0, 0.0));
    assert!((sched.contract_weights_after_bday(7)?.1 - 0.60).abs() < 1e-12);
    assert_eq!(sched.contract_weights_after_bday(9)?, (0.0, 1.0));

    let ref_data = build_commodity_ref_data()?;
    let val = Date::from_ymd(2026, 11, 20)?;
    let usd_disc = CurveId::new("USD.OIS")?;
    let cl_fut = commodity_future_contract(&ref_data, &ConventionId::new("NYMEX.CL.FUT")?)?;
    let j27 = ContractMonth::from_str("J27")?;
    let v27 = ContractMonth::from_str("V27")?;
    let j27_exp = cl_fut.expiry_date(j27, &ref_data)?;
    let v27_exp = cl_fut.expiry_date(v27, &ref_data)?;
    let mut fwd_store = CommodityForwardStore::new();
    fwd_store.insert(CommodityForwardCurve::new(
        IndexId::new("WTI")?,
        vec![
            CommodityCurvePillar {
                contract_month: j27,
                expiry_date: j27_exp,
                price: 75.0,
            },
            CommodityCurvePillar {
                contract_month: v27,
                expiry_date: v27_exp,
                price: 71.0,
            },
        ],
        MonthlySeasonalityProfile::default(),
    )?);
    let market = MarketBuilder::new()
        .with_curve(
            usd_disc.clone(),
            Arc::new(ConstantCurve::new(val, 0.045, DayCount::Act365F)),
        )?
        .with_discount_route(Currency::new("USD")?, Currency::new("USD")?, usd_disc)
        .with_object(
            MarketObjectId::<CommodityForwardStoreKind>::new(COMMODITY_FORWARDS_ID)?,
            fwd_store,
        )
        .build()?;
    let ctx = MarketContext::new(val, ref_data);
    let ry = evaluate_commodity_roll_yield(
        &market,
        &ctx,
        &IndexId::new("WTI")?,
        j27,
        j27_exp,
        v27,
        v27_exp,
    )?;
    assert!(ry.annualized_roll_yield > 0.08);
    assert!(ry.static_curve_total_carry > ry.annualized_roll_yield);

    // Backwardation-to-contango regime flip (`front` drops from 75 -> 67 while 2Y `back` stays at 70):
    // 1-for-1 front stack (`applied_stack_ratio = 1.0`) suffers negative variation margin drain!
    let stack = simulate_stack_and_roll_hedge(
        &[(1.0, 10_000.0, 72.0, 70.0), (2.0, 10_000.0, 70.0, 70.0)],
        75.0,
        67.0,
        true,
        1.0,
        0.5,
        0.045,
    )?;
    assert!(stack.front_stack_variation_margin < -150_000.0);
    assert!(stack.net_basis_pnl < -130_000.0);
    assert!(stack.tailed_stack_ratio < 0.70);
    Ok(())
}
