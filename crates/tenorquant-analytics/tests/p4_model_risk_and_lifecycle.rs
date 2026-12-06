//! Integration tests for P4 `AN01` (adjoint quote delta, MC pathwise `Adjoint` Greeks vs CRN
//! bump-and-revalue, and `ModelRiskReport` dispersion) and `AN02` (`StructuredLifecycleSpec`,
//! TARF auto-redemption, barrier knock-in/out, early exercise, and telescoping `StructuredPnlExplain`).

use std::str::FromStr;
use std::sync::Arc;

use tenorquant_analytics::{
    LifecycleEventKind, StructuredLifecycleSpec, StructuredPnlMarkets, apply_structured_eod,
    compare_model_setups, compute_mc_adjoint_greeks, crn_bump_and_revalue_mc_greeks,
    explain_structured_eod,
};
use tenorquant_core::{Adjoint, Currency, Date, DayCount, Real, VariableId};
use tenorquant_data::{Fixing, FixingStore, IndexId, ReferenceDataBuilder, Timestamp};
use tenorquant_market::{ConstantCurve, CurveId, Market, MarketContext, OptionType, Result};
use tenorquant_pricing::{
    BarrierDirection, BlackScholesModel, EngineSpec, GenericLeg, Instrument, LegPeriod, Model,
    ModelId, MonteCarloEngine, Note, ObservableKind, ObservableRegistry, ObservableSpec,
    ProductState, VanillaOptionSpec, parse_payoff,
};

fn d(s: &str) -> Result<Date> {
    Ok(Date::from_str(s)?)
}

fn ccy(s: &str) -> Result<Currency> {
    Ok(Currency::from_str(s)?)
}

#[test]
fn an01_mc_adjoint_greeks_match_crn_bump_and_model_risk_report_captures_dispersion() -> Result<()> {
    let v_spot = VariableId::new("SPOT")?;
    let v_rate = VariableId::new("RATE")?;
    let v_vol = VariableId::new("VOL")?;
    let inputs = vec![
        (v_spot.clone(), 100.0),
        (v_rate.clone(), 0.04),
        (v_vol.clone(), 0.22),
    ];

    let spec = VanillaOptionSpec::european(OptionType::Call, 102.0, 1.0);
    let mc_eng = MonteCarloEngine {
        paths: 2048,
        seed: 2026,
        quasi_random: false,
        antithetic: true,
        brownian_bridge: false,
        lsmc_basis: None,
        smoothing_half_width: None,
    };

    let adj_greeks = compute_mc_adjoint_greeks(&mc_eng, &inputs, &spec, |vars| {
        Ok(Box::new(BlackScholesModel::new(
            ModelId::new("BS.ADJ")?,
            vars[0],
            vars[1],
            Adjoint::from_f64(0.01),
            vars[2],
        )?))
    })?;

    let crn_greeks = crn_bump_and_revalue_mc_greeks(&mc_eng, &inputs, 1e-6, &spec, |vals| {
        Ok(Box::new(BlackScholesModel::new(
            ModelId::new("BS.CRN")?,
            vals[0],
            vals[1],
            0.01,
            vals[2],
        )?))
    })?;

    // Pathwise Adjoint MC Greeks agree with CRN central finite differences on the identical shocks!
    for (id, _) in &inputs {
        let g_adj = adj_greeks.sensitivities[id];
        let g_crn = crn_greeks[id];
        assert!((g_adj - g_crn).abs() < 2e-3);
        assert!(adj_greeks.sensitivity_standard_errors[id] > 0.0);
    }

    // ModelRiskReport across ClosedForm, CosEngine, TrinomialTree, and Pde1D
    type SetupBuilder = Box<dyn Fn(&[Adjoint]) -> Result<Box<dyn Model<Adjoint>>>>;
    let mk_bs = |name: &'static str| -> SetupBuilder {
        Box::new(move |vars: &[Adjoint]| {
            Ok(Box::new(BlackScholesModel::new(
                ModelId::new(name)?,
                vars[0],
                vars[1],
                Adjoint::from_f64(0.01),
                vars[2],
            )?))
        })
    };
    let report = compare_model_setups(
        &inputs,
        &spec,
        vec![
            ("closed_form".into(), EngineSpec::ClosedForm, mk_bs("BS.CF")),
            (
                "cos_128".into(),
                EngineSpec::Cos {
                    expansion_terms: 128,
                    truncation_std_devs: 10.0,
                },
                mk_bs("BS.COS"),
            ),
            (
                "tree_160".into(),
                EngineSpec::TrinomialTree { steps: 160 },
                mk_bs("BS.TREE"),
            ),
            (
                "pde_200".into(),
                EngineSpec::Pde1D {
                    space_steps: 200,
                    time_steps: 80,
                    std_devs: 5.5,
                    rannacher_steps: 2,
                },
                mk_bs("BS.PDE"),
            ),
        ],
    )?;

    assert_eq!(report.rows.len(), 4);
    assert!(report.max_pv_spread < 0.04);
    assert!(report.sensitivity_spreads[&v_spot] < 0.01);

    Ok(())
}

#[test]
fn an02_structured_eod_transitions_barriers_tarns_and_telescopes_pnl_explain() -> Result<()> {
    let d0 = d("2026-01-15")?;
    let d1 = d("2026-02-15")?;
    let d_mat = d("2027-01-15")?;
    let usd = ccy("USD")?;

    // 1. TARN / TARF Payoff hitting target cap on `2026-02-10` -> `TargetRedeemed` (`alive = false`)!
    let tarf = parse_payoff(
        r#"
payoff "TARF_LIFECYCLE" currency USD {
  state paid = 0.0;
  event 2026-02-10 {
    let s = observe("FX.EURUSD", 2026-02-10);
    let raw = 100000.0 * max(0.0, s - 1.10);
    let cpn = min(raw, max(0.0, 2000.0 - paid));
    set paid = paid + cpn;
    pay cpn USD on 2026-02-12;
    if paid >= 2000.0 {
      terminate;
    }
  }
  event 2026-08-10 {
    let s = observe("FX.EURUSD", 2026-08-10);
    pay 100000.0 * max(0.0, s - 1.10) USD on 2026-08-12;
  }
}
"#,
    )?;
    let fx_id = IndexId::new("FX.EURUSD")?;
    let reg = ObservableRegistry::new().with_observable(ObservableSpec {
        id: "FX.EURUSD".into(),
        kind: ObservableKind::FxRate,
        index_id: Some(fx_id.clone()),
        currency: Some(usd),
    });

    let fixings = FixingStore::new().with_fixing(
        fx_id.clone(),
        d("2026-02-10")?,
        Fixing {
            value: 1.125, // raw = 2500 -> capped at `2000 - 500 = 1500` -> `paid = 2000` -> `TargetRedeemed`!
            published: Timestamp::new("2026-02-10T16:00:00Z")?,
            revised: false,
            sequence: None,
        },
    )?;

    let init_state = ProductState::new().with_paid_to_date(500.0);
    let spec = StructuredLifecycleSpec {
        trade_id: "TRD-TARF-1".into(),
        currency: usd,
        maturity_date: d_mat,
        fixing_index: None,
        observation_dates: Vec::new(),
        knock_in_barrier: None,
        knock_out_barrier: None,
        exercise_decision: None,
        payoff_program: Some((tarf, reg)),
    };

    let eod = apply_structured_eod(&spec, &init_state, &fixings, d0, d1)?;
    assert!(!eod.updated_state.alive);
    assert!((eod.updated_state.paid_to_date - 2000.0).abs() < 1e-12);
    assert_eq!(eod.realized_cashflows.len(), 1);
    assert!((eod.realized_cashflows[0].amount - 1500.0).abs() < 1e-12);
    assert!(
        eod.events
            .iter()
            .any(|ev| ev.kind == LifecycleEventKind::TargetRedeemed)
    );

    // 2. Knock-Out Note with rebate + exact telescoping `StructuredPnlExplain`!
    let ko_spec = StructuredLifecycleSpec {
        trade_id: "TRD-KO-NOTE".into(),
        currency: usd,
        maturity_date: d_mat,
        fixing_index: Some(fx_id.clone()),
        observation_dates: vec![d("2026-02-10")?],
        knock_in_barrier: Some((BarrierDirection::Up, 1.11)),
        knock_out_barrier: Some((BarrierDirection::Up, 1.12, 1_020_000.0)),
        exercise_decision: None,
        payoff_program: None,
    };

    let ref_data = Arc::new(ReferenceDataBuilder::new("test")?.build()?);
    let ctx0 = MarketContext::new(d0, ref_data.clone());
    let ctx1 = MarketContext::new(d1, ref_data);
    let disc_id = CurveId::new("USD.OIS")?;
    let mkt0 = Market::<f64>::builder()
        .with_curve(
            disc_id.clone(),
            Arc::new(ConstantCurve::new(d0, 0.04, DayCount::Act365F)),
        )?
        .with_discount_route(usd, usd, disc_id.clone())
        .build()?;
    let mkt1 = Market::<f64>::builder()
        .with_curve(
            disc_id.clone(),
            Arc::new(ConstantCurve::new(d1, 0.045, DayCount::Act365F)),
        )?
        .with_discount_route(usd, usd, disc_id)
        .with_fixings(fixings)
        .build()?;

    let pnl = explain_structured_eod(
        &ko_spec,
        &ProductState::new(),
        &StructuredPnlMarkets {
            start: (&mkt0, &ctx0),
            end: (&mkt1, &ctx1),
            reporting_currency: usd,
        },
        |st| {
            let leg = GenericLeg::new(
                usd,
                usd,
                vec![LegPeriod::FixedCoupon {
                    accrual_start: d0,
                    accrual_end: d_mat,
                    payment_date: d_mat,
                    notional: 1_000_000.0,
                    fixed_rate: 0.05,
                    year_fraction: 1.0,
                }],
            );
            let note = Note::new(1_000_000.0, usd, usd, d0, d_mat)
                .with_funding_leg(leg)
                .with_state(st.clone());
            Ok(Instrument::new(note))
        },
    )?;

    assert!(pnl.eod.updated_state.knocked_in);
    assert!(!pnl.eod.updated_state.alive);
    assert_eq!(pnl.closing_pv, 0.0);
    assert!((pnl.realized_cash - 1_020_000.0).abs() < 1e-9);
    // Exact telescoping decomposition: `total_pnl == carry_and_theta + state_transition_effect + market_move_effect`
    let sum_parts = pnl.carry_and_theta + pnl.state_transition_effect + pnl.market_move_effect;
    assert!((pnl.total_pnl - sum_parts).abs() < 1e-9);

    Ok(())
}
