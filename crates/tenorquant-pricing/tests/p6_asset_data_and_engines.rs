//! Integration tests for Wave P6-1 (`CO02/DA01/DA02` asset data & `PR01/PR02/PR03` asset engine support):
//! - `ContractMonth`, `UnitOfMeasure` / `Quantity` dimensional conversions, and `LmePromptRule`
//!   (`Cash`, `ThreeMonth`, `ThirdWednesday`) across `UK.LME` and `US.SETTLEMENT`;
//! - `AssetHistoryDataset` SHA-256 content-hash round-trip and causal `as_of` slicing;
//! - `CorporateAction` (`StockSplit`, `SpecialCashDividend`, `RightsIssue`) OCC vs Ratio-method invariance;
//! - ISDA `AveragingSchedule` (`Omit`, `Postpone`, `ModifiedPostpone`);
//! - `price_discrete_dividend_pde1d` vs `price_discrete_dividend_tree` agreement and `Dual` Greeks
//!   for American calls & puts with discrete cash + proportional dividends.

use std::str::FromStr;

use tenorquant_core::{
    Adjoint, AdjointTape, ContractMonth, Currency, Date, Dual, LmePromptRule, Quantity, Real,
    UnitOfMeasure, VariableId, resolve_lme_prompt_date,
};
use tenorquant_data::{
    AssetHistoryDataset, BorrowRateObservation, CommodityPriceObservation, DividendHistoryEntry,
    Provenance, ReferenceData,
};
use tenorquant_market::OptionType;
use tenorquant_pricing::{
    AveragingKind, AveragingSchedule, CorporateAction, CorporateActionMethod, DiscreteDividendJump,
    DiscreteDividendOptionInput, DisruptedDayPolicy, price_discrete_dividend_pde1d,
    price_discrete_dividend_tree,
};

#[test]
fn contract_months_units_lme_prompts_and_asset_histories_work()
-> Result<(), Box<dyn std::error::Error>> {
    // 1. ContractMonth round-trip & chronological arithmetic
    let h27 = ContractMonth::from_str("H27")?;
    assert_eq!(h27.year, 2027);
    assert_eq!(h27.month, 3);
    assert_eq!(h27.code(), "H27");
    assert_eq!(h27.offset_months(9)?, ContractMonth::from_str("Z27")?);
    assert_eq!(h27.offset_months(-3)?, ContractMonth::from_str("Z26")?);
    assert!(ContractMonth::from_str("Z26")? < h27);

    // 2. UnitOfMeasure & Quantity conversions
    let bbl = Quantity::new(1_000.0, UnitOfMeasure::Barrel)?;
    let gal = bbl.convert_to(UnitOfMeasure::Gallon)?;
    assert!((gal.amount - 42_000.0).abs() < 1e-10);
    let mt = Quantity::new(25.0, UnitOfMeasure::MetricTon)?;
    let lbs = mt.convert_to(UnitOfMeasure::Pound)?;
    assert!((lbs.amount - 55_115.565_546_2).abs() < 1e-4);
    assert!(bbl.convert_to(UnitOfMeasure::MegawattHour).is_err());

    // 3. LME Prompt Dates (`UK.LME` + `US.SETTLEMENT`)
    let ref_data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let lme_cal = ref_data.calendar(&"UK.LME".parse()?)?;
    let usd_cal = ref_data.calendar(&"US.SETTLEMENT".parse()?)?;
    let nerc_cal = ref_data.calendar(&"US.NERC".parse()?)?;
    assert!(!nerc_cal.is_business_day(Date::from_ymd(2026, 11, 26)?)?); // Thanksgiving on NERC

    // Trade on Thu 2026-07-02 -> T+2 LME business days is Mon 2026-07-06 (Fri Jul 3 is US Independence Day observed!)
    // Let's also test Wed 2026-07-01: T+2 LME is Fri 2026-07-03, which is a US.SETTLEMENT holiday (Jul 4 on Saturday),
    // so joint LME+USD Cash prompt rolls to Mon 2026-07-06!
    let cash_prompt = resolve_lme_prompt_date(
        Date::from_ymd(2026, 7, 1)?,
        LmePromptRule::Cash,
        lme_cal,
        Some(usd_cal),
    )?;
    assert_eq!(cash_prompt, Date::from_ymd(2026, 7, 6)?);

    let m3_prompt = resolve_lme_prompt_date(
        Date::from_ymd(2026, 8, 14)?, // +3M = Sat 2026-11-14 -> LME rolls Saturday back to Fri 2026-11-13!
        LmePromptRule::ThreeMonth,
        lme_cal,
        Some(usd_cal),
    )?;
    assert_eq!(m3_prompt, Date::from_ymd(2026, 11, 13)?);

    let wed3_prompt = resolve_lme_prompt_date(
        Date::from_ymd(2026, 11, 20)?,
        LmePromptRule::ThirdWednesday {
            contract_month: h27,
        },
        lme_cal,
        Some(usd_cal),
    )?;
    assert_eq!(wed3_prompt, Date::from_ymd(2027, 3, 17)?);

    // 4. AssetHistoryDataset SHA-256 round-trip & causal `as_of` slicing
    let usd = Currency::from_str("USD")?;
    let prov = Provenance {
        source: "synthetic-p6-test".into(),
        verified: Date::from_ymd(2026, 12, 6)?,
        notes: None,
    };
    let dataset = AssetHistoryDataset::build(
        "P6-DEMO-HIST",
        prov,
        vec![
            DividendHistoryEntry {
                underlying: "AAPL".into(),
                ex_date: Date::from_ymd(2026, 5, 11)?,
                payment_date: Date::from_ymd(2026, 5, 15)?,
                cash_amount: 0.25,
                proportional_yield: 0.0,
                currency: usd,
                is_special: false,
            },
            DividendHistoryEntry {
                underlying: "AAPL".into(),
                ex_date: Date::from_ymd(2026, 8, 10)?,
                payment_date: Date::from_ymd(2026, 8, 14)?,
                cash_amount: 0.25,
                proportional_yield: 0.0,
                currency: usd,
                is_special: false,
            },
        ],
        vec![BorrowRateObservation {
            underlying: "AAPL".into(),
            date: Date::from_ymd(2026, 5, 11)?,
            borrow_rate: 0.0035,
        }],
        vec![
            CommodityPriceObservation {
                commodity_id: "NYMEX.CL.FUT".into(),
                observation_date: Date::from_ymd(2026, 5, 11)?,
                contract_month: Some(h27),
                prompt_date: None,
                settlement_price: 72.45,
                unit: UnitOfMeasure::Barrel,
                currency: usd,
                volume: Some(185_000.0),
                open_interest: Some(310_000.0),
            },
            CommodityPriceObservation {
                commodity_id: "NYMEX.CL.FUT".into(),
                observation_date: Date::from_ymd(2026, 8, 10)?,
                contract_month: Some(h27),
                prompt_date: None,
                settlement_price: 75.80,
                unit: UnitOfMeasure::Barrel,
                currency: usd,
                volume: Some(210_000.0),
                open_interest: Some(340_000.0),
            },
        ],
    )?;
    let json = dataset.to_json()?;
    let decoded = AssetHistoryDataset::from_json(&json)?;
    assert_eq!(decoded.hash(), dataset.hash());
    assert!(AssetHistoryDataset::from_json(&json.replace("72.45", "72.46")).is_err());

    let sliced = dataset.as_of(Date::from_ymd(2026, 6, 1)?)?;
    assert_eq!(sliced.document().dividends.len(), 1);
    assert_eq!(sliced.contract_series("NYMEX.CL.FUT", Some(h27)).len(), 1);

    Ok(())
}

#[test]
fn corporate_actions_averaging_schedules_and_discrete_dividend_american_engines_agree()
-> Result<(), Box<dyn std::error::Error>> {
    // 1. Corporate Actions: 4-for-1 split & OCC vs Ratio special dividend
    let split = CorporateAction::StockSplit {
        ex_date: Date::from_ymd(2026, 8, 31)?,
        numerator: 4,
        denominator: 1,
    };
    let adj_split =
        split.apply_to_contract(400.0, 420.0, 100.0, 5.0, CorporateActionMethod::RatioFactor)?;
    assert!((adj_split.r_factor - 0.25).abs() < 1e-12);
    assert!((adj_split.adjusted_strike - 105.0).abs() < 1e-12);
    assert!((adj_split.adjusted_multiplier - 100.0).abs() < 1e-12);
    assert!((adj_split.adjusted_contracts - 20.0).abs() < 1e-12);

    let spec_div = CorporateAction::SpecialCashDividend {
        ex_date: Date::from_ymd(2026, 9, 15)?,
        amount: 10.0,
    };
    let occ_adj = spec_div.apply_to_contract(
        100.0,
        105.0,
        100.0,
        1.0,
        CorporateActionMethod::OccStrikeReduction,
    )?;
    assert!((occ_adj.adjusted_strike - 95.0).abs() < 1e-12);
    let ratio_adj =
        spec_div.apply_to_contract(100.0, 105.0, 100.0, 1.0, CorporateActionMethod::RatioFactor)?;
    assert!((ratio_adj.adjusted_strike - 94.5).abs() < 1e-12);
    assert!(
        (ratio_adj.adjusted_strike * ratio_adj.adjusted_multiplier - 105.0 * 100.0).abs() < 1e-10
    );

    // 2. ISDA AveragingSchedule ModifiedPostpone vs Postpone
    let ref_data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let nyse = ref_data.calendar(&"US.NYSE".parse()?)?;
    let mut avg = AveragingSchedule::all_business_days(
        Date::from_ymd(2026, 5, 4)?,
        Date::from_ymd(2026, 5, 8)?,
        nyse,
        AveragingKind::Arithmetic,
    )?;
    // Suppose Tue May 5 is disrupted:
    // Under ModifiedPostpone, Wed May 6..Fri May 8 are already occupied by scheduled observations,
    // so May 5 rolls to Mon May 11 (5 distinct observation dates, each weight 0.20)!
    let disrupted = [Date::from_ymd(2026, 5, 5)?];
    let mod_post = avg.resolve_observations(nyse, &disrupted)?;
    assert_eq!(mod_post.len(), 5);
    assert_eq!(mod_post[4].0, Date::from_ymd(2026, 5, 11)?);
    assert!((mod_post.iter().map(|(_, w)| *w).sum::<f64>() - 1.0).abs() < 1e-14);

    // Under Postpone, May 5 merges onto May 6 with combined weight 0.40!
    avg.disrupted_policy = DisruptedDayPolicy::Postpone;
    let post = avg.resolve_observations(nyse, &disrupted)?;
    assert_eq!(post.len(), 4);
    assert!((post[1].1 - 0.40).abs() < 1e-14);

    // 3. Discrete-Dividend American Call & Put: PDE1D vs Vellekoop-Nieuwenhuis Tree + Early Call Exercise!
    // Deep-dividend American Call (`S = 100, K = 90, r = 0.04, vol = 0.25, T = 1.0`, large $6 cash dividend at t = 0.5):
    // Notice before the $6 ex-dividend at t = 0.5, American Call MUST exceed European Call due to optimal pre-dividend exercise!
    let base_call = DiscreteDividendOptionInput {
        spot: 100.0,
        strike: 90.0,
        maturity: 1.0,
        risk_free_rate: 0.04,
        dividend_plus_borrow_rate: 0.0,
        volatility: 0.25,
        option_type: OptionType::Call,
        is_american: true,
        dividends: vec![DiscreteDividendJump {
            time: 0.5,
            cash_amount: 6.0,
            proportional_yield: 0.0,
        }],
    };
    let mut euro_call = base_call.clone();
    euro_call.is_american = false;

    let am_call_pde = price_discrete_dividend_pde1d(&base_call, 240, 160)?;
    let am_call_tree = price_discrete_dividend_tree(&base_call, 240)?;
    let eu_call_pde = price_discrete_dividend_pde1d(&euro_call, 240, 160)?;
    assert!(am_call_pde > eu_call_pde + 0.50);
    assert!(
        (am_call_pde - am_call_tree).abs() < 0.04,
        "American call PDE {am_call_pde} vs Tree {am_call_tree}"
    );

    // American Put with two quarterly cash + proportional dividends
    let am_put = DiscreteDividendOptionInput {
        spot: 100.0,
        strike: 102.0,
        maturity: 1.0,
        risk_free_rate: 0.045,
        dividend_plus_borrow_rate: 0.005,
        volatility: 0.22,
        option_type: OptionType::Put,
        is_american: true,
        dividends: vec![
            DiscreteDividendJump {
                time: 0.25,
                cash_amount: 1.25,
                proportional_yield: 0.005,
            },
            DiscreteDividendJump {
                time: 0.75,
                cash_amount: 1.25,
                proportional_yield: 0.005,
            },
        ],
    };
    let am_put_pde = price_discrete_dividend_pde1d(&am_put, 240, 160)?;
    let am_put_tree = price_discrete_dividend_tree(&am_put, 240)?;
    assert!(
        (am_put_pde - am_put_tree).abs() < 0.04,
        "American put PDE {am_put_pde} vs Tree {am_put_tree}"
    );

    // Verify `Dual` and `AdjointTape` dividend & spot sensitivities match central finite differences!
    let s_var = VariableId::new("SPOT")?;
    let d_var = VariableId::new("DIV1")?;
    let dual_inp = DiscreteDividendOptionInput {
        spot: Dual::variable(s_var.clone(), 100.0),
        strike: Dual::constant(102.0),
        maturity: 1.0,
        risk_free_rate: Dual::constant(0.045),
        dividend_plus_borrow_rate: Dual::constant(0.005),
        volatility: Dual::constant(0.22),
        option_type: OptionType::Put,
        is_american: true,
        dividends: vec![
            DiscreteDividendJump {
                time: 0.25,
                cash_amount: Dual::variable(d_var.clone(), 1.25),
                proportional_yield: 0.005,
            },
            DiscreteDividendJump {
                time: 0.75,
                cash_amount: Dual::constant(1.25),
                proportional_yield: 0.005,
            },
        ],
    };
    let dual_res = price_discrete_dividend_tree(&dual_inp, 120)?;
    let h = 1e-4;
    let mut up_s = am_put.clone();
    up_s.spot += h;
    let mut dn_s = am_put.clone();
    dn_s.spot -= h;
    let fd_delta = (price_discrete_dividend_tree(&up_s, 120)?
        - price_discrete_dividend_tree(&dn_s, 120)?)
        / (2.0 * h);
    assert!((dual_res.derivative(&s_var) - fd_delta).abs() < 5e-3);

    let mut tape = AdjointTape::with_capacity(2, 65_536);
    let (_, grad) =
        tape.value_and_gradient(&[(s_var.clone(), 100.0), (d_var.clone(), 1.25)], |vars| {
            let adj_inp = DiscreteDividendOptionInput {
                spot: vars[0],
                strike: Adjoint::from_f64(102.0),
                maturity: 1.0,
                risk_free_rate: Adjoint::from_f64(0.045),
                dividend_plus_borrow_rate: Adjoint::from_f64(0.005),
                volatility: Adjoint::from_f64(0.22),
                option_type: OptionType::Put,
                is_american: true,
                dividends: vec![
                    DiscreteDividendJump {
                        time: 0.25,
                        cash_amount: vars[1],
                        proportional_yield: 0.005,
                    },
                    DiscreteDividendJump {
                        time: 0.75,
                        cash_amount: Adjoint::from_f64(1.25),
                        proportional_yield: 0.005,
                    },
                ],
            };
            price_discrete_dividend_tree(&adj_inp, 120)
                .map_err(|e| tenorquant_core::Error::Solver(e.to_string()))
        })?;
    assert!((grad.derivative(&s_var) - dual_res.derivative(&s_var)).abs() < 1e-10);
    assert!((grad.derivative(&d_var) - dual_res.derivative(&d_var)).abs() < 1e-10);
    assert!(grad.derivative(&d_var) > 0.0); // Higher cash dividend increases put value!

    Ok(())
}
