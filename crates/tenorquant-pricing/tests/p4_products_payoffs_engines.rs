//! Integration tests for P4 `PR01` (product architecture, legs, notes, setup, state), `PR02`
//! (payoff language parser, round-trip formatter, causal analysis, smoothing, AD), and `PR03`
//! (shared `Model<T>` interface, ClosedForm / COS / Carr–Madan / TrinomialTree / Pde1D / Pde2D /
//! MonteCarlo / LSMC / checkpointed `AdjointTape` Greeks).

use std::str::FromStr;
use std::sync::Arc;

use tenorquant_core::{Adjoint, AdjointTape, Currency, Date, DayCount, Dual, Real, VariableId};
use tenorquant_data::{Fixing, FixingStore, IndexId, ReferenceDataBuilder, Timestamp};
use tenorquant_market::{
    ConstantCurve, CorrelationMatrix, CurveId, Market, MarketContext, OptionType, Result,
};
use tenorquant_pricing::{
    BarrierDirection, BarrierKnock, BarrierMonitoring, BarrierSpec, BlackScholesModel,
    CASHFLOW_SCHEMA_VERSION, CompositeModel, CurveForwardCoupon, EngineSpec, ExerciseStyle,
    GenericLeg, Instrument, LegPeriod, LsmcBasisSpec, Model, ModelId, MonteCarloEngine, Note,
    ObservableKind, ObservableRegistry, ObservableSpec, PAYOFF_SCHEMA_VERSION,
    PRICING_SETUP_SCHEMA_VERSION, Pde1DCoefficients, Pde2DCoefficients, Pde2DEngine, Priceable,
    PricingResult, PricingSetup, ProductState, SmoothingConfig, VanillaOptionSpec, analyse_payoff,
    evaluate_payoff, evaluate_payoff_sharp_and_smoothed, format_payoff, parse_payoff,
    price_vanilla_with_engine,
};

fn d(s: &str) -> Result<Date> {
    Ok(Date::from_str(s)?)
}

fn ccy(s: &str) -> Result<Currency> {
    Ok(Currency::from_str(s)?)
}

fn flat_curve<T: Real>(val: Date, rate: T) -> Arc<ConstantCurve<T>> {
    Arc::new(ConstantCurve::new(val, rate, DayCount::Act365F))
}

#[derive(Clone)]
struct FixedAmountDerivative {
    pay_date: Date,
    currency: Currency,
    collateral: Currency,
    amount: f64,
}

impl Priceable for FixedAmountDerivative {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if self.pay_date <= context.valuation {
            return Ok(PricingResult::new(T::from_f64(0.0)));
        }
        let df = market
            .discount(self.currency, self.collateral)?
            .value(self.pay_date)?;
        Ok(PricingResult::new(df * T::from_f64(self.amount)))
    }
}

#[test]
fn pr01_generic_leg_note_issuer_survival_cashflows_and_pricing_setup_work() -> Result<()> {
    let val = d("2026-01-15")?;
    let d_6m = d("2026-07-15")?;
    let d_1y = d("2027-01-15")?;
    let usd = ccy("USD")?;
    let ref_data = Arc::new(ReferenceDataBuilder::new("test")?.build()?);
    let ctx = MarketContext::new(val, ref_data);

    let disc_id = CurveId::new("USD.DISC")?;
    let proj_id = CurveId::new("USD.PROJ")?;
    let surv_id = CurveId::new("ISSUER.SURV")?;

    let mkt = Market::<f64>::builder()
        .with_curve(disc_id.clone(), flat_curve(val, 0.04))?
        .with_curve(proj_id.clone(), flat_curve(val, 0.045))?
        .with_curve(surv_id.clone(), flat_curve(val, 0.02))?
        .with_discount_route(usd, usd, disc_id)
        .build()?;

    let fwd_cpn = Arc::new(CurveForwardCoupon {
        projection_curve: proj_id,
        fixing_date: val,
        start_date: val,
        end_date: d_6m,
        year_fraction: 0.5,
    });
    let leg = GenericLeg::new(
        usd,
        usd,
        vec![
            LegPeriod::Projected {
                accrual_start: val,
                accrual_end: d_6m,
                payment_date: d_6m,
                notional: 1_000_000.0,
                year_fraction: 0.5,
                gearing: 1.0,
                spread: 0.005,
                coupon: fwd_cpn,
            },
            LegPeriod::FixedCoupon {
                accrual_start: d_6m,
                accrual_end: d_1y,
                payment_date: d_1y,
                notional: 1_000_000.0,
                fixed_rate: 0.05,
                year_fraction: 0.5,
            },
        ],
    );

    let leg_pv = *leg.price(&mkt, &ctx)?.pv();
    let leg_cf = leg.cashflow_table(&mkt, &ctx)?;
    assert_eq!(leg_cf.schema_version, CASHFLOW_SCHEMA_VERSION);
    assert_eq!(leg_cf.rows.len(), 2);
    assert!((leg_cf.total_pv - leg_pv).abs() < 1e-9);

    // Risk-free vs issuer-credit-weighted Note with embedded derivative
    let embedded = Instrument::new(FixedAmountDerivative {
        pay_date: d_1y,
        currency: usd,
        collateral: usd,
        amount: -15_000.0,
    });
    let rf_note = Note::new(1_000_000.0, usd, usd, val, d_1y)
        .with_funding_leg(leg.clone())
        .with_embedded_derivative(embedded.clone());
    let risky_note = rf_note.clone().with_issuer_credit(surv_id, 0.40);

    let pv_rf = *rf_note.price(&mkt, &ctx)?.pv();
    let pv_risky = *risky_note.price(&mkt, &ctx)?.pv();
    assert!(pv_rf > pv_risky);
    let note_table = risky_note.cashflow_table(&mkt, &ctx)?;
    assert!((note_table.total_pv - pv_risky).abs() < 1e-8);

    // Knocked-out / terminated state evaluates to 0.0 PV
    let mut dead_state = ProductState::new();
    dead_state.mark_terminated(val);
    let dead_note = rf_note.with_state(dead_state);
    assert_eq!(*dead_note.price(&mkt, &ctx)?.pv(), 0.0);

    // PricingSetup explicit resolution & no-fallback error
    let hw_id = ModelId::new("USD.HW1F")?;
    let bs_id = ModelId::new("FX.BS")?;
    let setup = PricingSetup::new("desk-default")
        .with_category(
            "bermudan_swaption",
            hw_id.clone(),
            EngineSpec::TrinomialTree { steps: 80 },
        )
        .with_trade_override(
            "TRD-99",
            bs_id.clone(),
            EngineSpec::Pde1D {
                space_steps: 120,
                time_steps: 60,
                std_devs: 5.0,
                rannacher_steps: 2,
            },
        );
    assert_eq!(setup.schema_version, PRICING_SETUP_SCHEMA_VERSION);
    setup.validate()?;
    assert_eq!(setup.resolve(None, "bermudan_swaption")?.model_id, hw_id);
    assert_eq!(
        setup.resolve(Some("TRD-99"), "bermudan_swaption")?.model_id,
        bs_id
    );
    assert!(setup.resolve(None, "unconfigured_exotic").is_err());

    Ok(())
}

#[test]
fn pr02_payoff_dsl_round_trip_causal_checks_state_resumption_and_smooth_ad_work() -> Result<()> {
    let dsl = r#"
payoff "EURUSD_MINI_TARF" currency USD collateral USD {
  state paid = 0.0;
  event 2026-01-10 {
    let s = observe("FX.EURUSD", 2026-01-10);
    let gain = select(s > 1.10, 100000.0 * (s - 1.10), (-200000.0) * (1.10 - s));
    if gain > 0.0 {
      let capped = min(gain, max(0.0, 2500.0 - paid));
      set paid = (paid + capped);
      pay capped USD on 2026-01-12;
      if paid >= 2500.0 {
        terminate;
      }
    } else {
      pay gain USD on 2026-01-12;
    }
  }
  event 2026-07-10 {
    let s = observe("FX.EURUSD", 2026-07-10);
    if between(s, 1.05, 1.20) {
      let rem = max(0.0, 2500.0 - paid);
      let cpn = min(1500.0, rem);
      set paid = (paid + cpn);
      pay cpn USD on 2026-07-14;
    }
  }
}
"#;
    let ast = parse_payoff(dsl)?;
    assert_eq!(ast.schema_version, PAYOFF_SCHEMA_VERSION);
    let formatted = format_payoff(&ast);
    let reparsed = parse_payoff(&formatted)?;
    assert_eq!(ast, reparsed);

    let json = serde_json::to_string(&ast)
        .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?;
    let from_json: tenorquant_pricing::Payoff = serde_json::from_str(&json)
        .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?;
    assert_eq!(ast, from_json);

    // Causal lookahead & undefined variable rejections
    let bad_lookahead = r#"
payoff "BAD" currency USD {
  event 2026-03-01 {
    let x = observe("FX.EURUSD", 2026-03-05);
    pay x USD on 2026-03-05;
  }
}
"#;
    assert!(parse_payoff(bad_lookahead).is_err());

    let bad_undef = r#"
payoff "BAD_VAR" currency USD {
  event 2026-03-01 {
    pay missing_var USD on 2026-03-05;
  }
}
"#;
    assert!(parse_payoff(bad_undef).is_err());

    // Analysis & MarketRequirements extraction for historical fixings
    let val = d("2026-02-01")?;
    let analysis = analyse_payoff(&ast)?;
    let fx_idx = IndexId::new("FX.EURUSD")?;
    let reg = ObservableRegistry::new().with_observable(ObservableSpec {
        id: "FX.EURUSD".into(),
        kind: ObservableKind::FxRate,
        index_id: Some(fx_idx.clone()),
        currency: Some(ccy("USD")?),
    });
    let reqs = analysis.market_requirements(&ast, &reg, val);
    let usd = ccy("USD")?;
    let disc_id = CurveId::new("USD.OIS")?;
    let fixings = FixingStore::new().with_fixing(
        fx_idx,
        d("2026-01-10")?,
        Fixing {
            value: 1.13,
            published: Timestamp::new("2026-01-10T16:00:00Z")?,
            revised: false,
            sequence: None,
        },
    )?;

    let mkt = Market::<f64>::builder()
        .with_curve(disc_id.clone(), flat_curve(val, 0.03))?
        .with_discount_route(usd, usd, disc_id)
        .with_fixings(fixings)
        .build()?;
    mkt.validate(&reqs)?;

    // Replay from inception on MC: event 1 hit target 2500 -> terminates, so event 2 pays 0!
    let bs = BlackScholesModel::new(ModelId::new("EURUSD.BS")?, 1.12, 0.03, 0.02, 0.10)?;
    let mc = MonteCarloEngine {
        paths: 64,
        seed: 7,
        ..MonteCarloEngine::default()
    };
    let pv_terminated = mc.price_payoff(&bs, &mkt, val, &ast, &reg, None)?;
    assert!(pv_terminated.abs() < 1e-12);

    // Mid-life resumption with `paid_to_date = 1800.0` (alive = true): event 2 caps coupon at `2500 - 1800 = 700`!
    let mid_state = ProductState::new().with_paid_to_date(1800.0);
    let pv_mid = mc.price_payoff(&bs, &mkt, val, &ast, &reg, Some(&mid_state))?;
    assert!(pv_mid > 0.0 && pv_mid <= 700.0);

    // Savine-Andreasen indicator smoothing gives non-zero, accurate Dual & Adjoint digital delta!
    let digital = parse_payoff(
        r#"
payoff "DIGITAL" currency USD {
  event 2026-07-15 {
    let s = observe("SPOT", 2026-07-15);
    if s > 100.0 {
      pay 1.0 USD on 2026-07-15;
    }
  }
}
"#,
    )?;

    struct SingleSpotProvider<T: Real> {
        val: Date,
        spot: T,
    }
    impl<T: Real> tenorquant_pricing::PayoffPathProvider<T> for SingleSpotProvider<T> {
        fn valuation_date(&self) -> Date {
            self.val
        }
        fn observe(&self, _observable: &str, _date: Date) -> Result<T> {
            Ok(self.spot.clone())
        }
        fn discount_to_reporting(
            &self,
            _currency: Currency,
            _reporting: Currency,
            _payment_date: Date,
        ) -> Result<T> {
            Ok(T::from_f64(1.0))
        }
    }

    let spot_var = VariableId::new("SPOT")?;
    let prov_dual = SingleSpotProvider {
        val,
        spot: Dual::variable(spot_var.clone(), 100.2),
    };
    let both =
        evaluate_payoff_sharp_and_smoothed(&digital, &prov_dual, None, SmoothingConfig::new(1.0)?)?;
    // Sharp indicator has zero local derivative at 100.2, while ramp `[-1, +1]` has exact slope `1 / (2 * 1.0) = 0.5`!
    assert_eq!(both.sharp.present_value.derivative(&spot_var), 0.0);
    assert!((both.smoothed.present_value.derivative(&spot_var) - 0.5).abs() < 1e-14);

    // Verify Adjoint matches Dual on smoothed payoff
    let mut tape = AdjointTape::with_capacity(4, 32);
    let (_, grad) = tape.value_and_gradient(&[(spot_var.clone(), 100.2)], |vars| {
        let prov_adj = SingleSpotProvider { val, spot: vars[0] };
        let cfg = SmoothingConfig::new(1.0)
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
        evaluate_payoff(&digital, &prov_adj, None, Some(cfg))
            .map(|r| r.present_value)
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))
    })?;
    assert!((grad.derivative(&spot_var) - 0.5).abs() < 1e-14);

    Ok(())
}

/// 2D constant-vol Black-Scholes test wrapper (`X_1 = ln(S/S_0)`, `X_2 = 0` dummy factor) so
/// `Pde2DEngine` can be cross-checked directly against exact Black-Scholes!
struct Bs2DAdapter<T: Real> {
    inner: BlackScholesModel<T>,
}

impl<T: Real> Model<T> for Bs2DAdapter<T> {
    fn id(&self) -> &ModelId {
        self.inner.id()
    }
    fn state_dim(&self) -> usize {
        2
    }
    fn factor_dim(&self) -> usize {
        2
    }
    fn supports(&self, engine: tenorquant_pricing::EngineKind) -> bool {
        engine == tenorquant_pricing::EngineKind::Pde2D
    }
    fn initial_state(&self) -> Vec<T> {
        vec![T::from_f64(0.0), T::from_f64(0.0)]
    }
    fn evolve_step(
        &self,
        _t: f64,
        _dt: f64,
        _state: &[T],
        _shocks: &[f64],
        _out: &mut [T],
    ) -> Result<()> {
        Ok(())
    }
    fn numeraire(&self, t: f64, state: &[T]) -> Result<T> {
        self.inner.numeraire(t, &state[0..1])
    }
    fn spot_at_state(&self, t: f64, state: &[T]) -> Result<T> {
        self.inner.spot_at_state(t, &state[0..1])
    }
    fn discount_factor_0(&self, maturity: f64) -> Result<T> {
        self.inner.discount_factor_0(maturity)
    }
    fn spot_0(&self) -> Result<T> {
        self.inner.spot_0()
    }
    fn pde_2d_grid_bounds(&self, maturity: f64, std_devs: f64) -> Result<((f64, f64), (f64, f64))> {
        let bx = self.inner.pde_1d_grid_bounds(maturity, std_devs)?;
        Ok((bx, (-1.0, 1.0)))
    }
    fn pde_2d_coefficients(&self, t: f64, x: f64, _y: f64) -> Result<Pde2DCoefficients<T>> {
        let c1: Pde1DCoefficients<T> = self.inner.pde_1d_coefficients(t, x)?;
        Ok(Pde2DCoefficients {
            drift_x: c1.drift,
            drift_y: T::from_f64(0.0),
            var_x: c1.diffusion_sq,
            var_y: T::from_f64(0.01),
            cov_xy: T::from_f64(0.0),
            short_rate: c1.short_rate,
        })
    }
    fn pde_2d_spot(&self, t: f64, x: f64, _y: f64) -> Result<T> {
        self.inner.pde_1d_spot(t, x)
    }
    fn pde_2d_x_from_spot(&self, t: f64, spot: f64) -> Result<f64> {
        self.inner.pde_1d_state_from_spot(t, spot)
    }
}

#[test]
fn pr03_all_engines_agree_on_european_american_barriers_composite_and_adjoint_greeks() -> Result<()>
{
    let id = ModelId::new("TEST.BS")?;
    let bs = BlackScholesModel::new(id.clone(), 100.0, 0.05, 0.02, 0.20)?;
    let call_spec = VanillaOptionSpec::european(OptionType::Call, 100.0, 1.0);
    let put_spec = VanillaOptionSpec::european(OptionType::Put, 105.0, 1.0);

    // 1. European Call & Put across ClosedForm, COS, CarrMadan, TrinomialTree, Pde1D, Pde2D, and QMC!
    let cf_call = price_vanilla_with_engine(&bs, &call_spec, &EngineSpec::ClosedForm)?;
    let cos_call = price_vanilla_with_engine(
        &bs,
        &call_spec,
        &EngineSpec::Cos {
            expansion_terms: 128,
            truncation_std_devs: 10.0,
        },
    )?;
    let cm_call = price_vanilla_with_engine(
        &bs,
        &call_spec,
        &EngineSpec::CarrMadan {
            grid_points: 512,
            damping_alpha: 1.25,
            frequency_step: 0.12,
        },
    )?;
    let tree_call =
        price_vanilla_with_engine(&bs, &call_spec, &EngineSpec::TrinomialTree { steps: 200 })?;
    let pde1_call = price_vanilla_with_engine(
        &bs,
        &call_spec,
        &EngineSpec::Pde1D {
            space_steps: 240,
            time_steps: 100,
            std_devs: 5.5,
            rannacher_steps: 2,
        },
    )?;
    let bs2d = Bs2DAdapter { inner: bs.clone() };
    let pde2_call = Pde2DEngine {
        x_steps: 80,
        y_steps: 16,
        time_steps: 40,
        std_devs: 5.0,
        theta: 0.711_324_865_405_187_1,
    }
    .price_vanilla(&bs2d, &call_spec)?;
    let qmc_call = price_vanilla_with_engine(
        &bs,
        &call_spec,
        &EngineSpec::MonteCarlo {
            paths: 4096,
            seed: 42,
            quasi_random: true,
            antithetic: true,
            brownian_bridge: true,
            lsmc_basis: None,
            smoothing_half_width: None,
        },
    )?;

    assert!((cos_call - cf_call).abs() < 1e-10);
    assert!((cm_call - cf_call).abs() < 1e-5);
    assert!((tree_call - cf_call).abs() < 0.025);
    assert!((pde1_call - cf_call).abs() < 0.015);
    assert!((pde2_call - cf_call).abs() < 0.05);
    assert!((qmc_call - cf_call).abs() < 0.02);

    let cf_put = price_vanilla_with_engine(&bs, &put_spec, &EngineSpec::ClosedForm)?;
    let cos_put = price_vanilla_with_engine(
        &bs,
        &put_spec,
        &EngineSpec::Cos {
            expansion_terms: 128,
            truncation_std_devs: 10.0,
        },
    )?;
    let cm_put = price_vanilla_with_engine(
        &bs,
        &put_spec,
        &EngineSpec::CarrMadan {
            grid_points: 512,
            damping_alpha: 1.25,
            frequency_step: 0.12,
        },
    )?;
    assert!((cos_put - cf_put).abs() < 1e-10);
    assert!((cm_put - cf_put).abs() < 1e-5);

    // 2. American / Bermudan Put across TrinomialTree, Pde1D, and Two-Pass LSMC
    let ex_times: Vec<f64> = (1..=12).map(|m| (m as f64) / 12.0).collect();
    let berm_put = VanillaOptionSpec {
        option_type: OptionType::Put,
        strike: 105.0,
        notional: 1.0,
        exercise: ExerciseStyle::Bermudan {
            exercise_times: ex_times.clone(),
        },
        barrier: None,
    };
    let tree_berm =
        price_vanilla_with_engine(&bs, &berm_put, &EngineSpec::TrinomialTree { steps: 180 })?;
    let pde_berm = price_vanilla_with_engine(
        &bs,
        &berm_put,
        &EngineSpec::Pde1D {
            space_steps: 200,
            time_steps: 96,
            std_devs: 5.5,
            rannacher_steps: 2,
        },
    )?;
    let lsmc_engine = MonteCarloEngine {
        paths: 4096,
        seed: 123,
        quasi_random: false,
        antithetic: true,
        brownian_bridge: false,
        lsmc_basis: Some(LsmcBasisSpec::WeightedLaguerre { degree: 3 }),
        smoothing_half_width: None,
    };
    let lsmc = lsmc_engine.price_bermudan_lsmc(&bs, &ex_times, |t, st, m| {
        let s = m.spot_at_state(t, st)?;
        Ok((105.0 - s).max(0.0))
    })?;

    assert!(tree_berm > cf_put + 0.30);
    assert!((tree_berm - pde_berm).abs() < 0.04);
    assert!((lsmc.out_of_sample_pv - pde_berm).abs() < 3.5 * lsmc.out_of_sample_se + 0.08);

    // 3. Down-and-Out + Down-and-In Call exact In-Out parity & cross-engine agreement
    let ko_spec = VanillaOptionSpec {
        option_type: OptionType::Call,
        strike: 100.0,
        notional: 1.0,
        exercise: ExerciseStyle::European { maturity: 1.0 },
        barrier: Some(BarrierSpec::single(
            BarrierDirection::Down,
            BarrierKnock::Out,
            85.0,
            0.0,
            BarrierMonitoring::Continuous,
        )),
    };
    let mut ki_spec = ko_spec.clone();
    if let Some(b) = &mut ki_spec.barrier {
        b.knock = BarrierKnock::In;
    }
    let pde_cfg = EngineSpec::Pde1D {
        space_steps: 220,
        time_steps: 100,
        std_devs: 5.5,
        rannacher_steps: 2,
    };
    let van_pde = price_vanilla_with_engine(&bs, &call_spec, &pde_cfg)?;
    let ko_pde = price_vanilla_with_engine(&bs, &ko_spec, &pde_cfg)?;
    let ki_pde = price_vanilla_with_engine(&bs, &ki_spec, &pde_cfg)?;
    assert!((ko_pde + ki_pde - van_pde).abs() < 1e-14);
    assert!((ko_pde + ki_pde - cf_call).abs() < 0.02);
    assert!(ko_pde > 0.0 && ko_pde < cf_call);

    // 4. Adjoint Greeks (Delta, Rho, Vega) across ClosedForm, COS, Pde1D, and Checkpointed MC!
    let v_spot = VariableId::new("S0")?;
    let v_rate = VariableId::new("R")?;
    let v_vol = VariableId::new("SIGMA")?;
    let inputs = [
        (v_spot.clone(), 100.0),
        (v_rate.clone(), 0.05),
        (v_vol.clone(), 0.20),
    ];
    let mut tape = AdjointTape::with_capacity(8, 16_384);

    let eval_adj_engine = |tape: &mut AdjointTape, eng: &EngineSpec| -> Result<[f64; 3]> {
        let pv = tape.record(|scope| {
            let vars = scope.variables(&inputs)?;
            let m_adj = BlackScholesModel::new(
                id.clone(),
                vars[0],
                vars[1],
                Adjoint::from_f64(0.02),
                vars[2],
            )
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
            let spec_adj =
                VanillaOptionSpec::european(OptionType::Call, Adjoint::from_f64(100.0), 1.0);
            price_vanilla_with_engine(&m_adj, &spec_adj, eng)
                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))
        })?;
        let g = tape.gradient(pv)?;
        Ok([
            g.derivative(&v_spot),
            g.derivative(&v_rate),
            g.derivative(&v_vol),
        ])
    };

    let grad_exact = eval_adj_engine(&mut tape, &EngineSpec::ClosedForm)?;
    let grad_cos = eval_adj_engine(
        &mut tape,
        &EngineSpec::Cos {
            expansion_terms: 128,
            truncation_std_devs: 10.0,
        },
    )?;
    let grad_pde = eval_adj_engine(
        &mut tape,
        &EngineSpec::Pde1D {
            space_steps: 200,
            time_steps: 80,
            std_devs: 5.5,
            rannacher_steps: 2,
        },
    )?;

    for idx in 0..3 {
        assert!((grad_cos[idx] - grad_exact[idx]).abs() < 1e-8);
    }
    assert!((grad_pde[0] - grad_exact[0]).abs() < 5e-3); // Delta
    assert!((grad_pde[1] - grad_exact[1]).abs() < 0.15); // Rho
    assert!((grad_pde[2] - grad_exact[2]).abs() < 0.15); // Vega

    // Checkpointed Monte Carlo Adjoint Greeks (`O(1)` memory per path!)
    let mc_adj_eng = MonteCarloEngine {
        paths: 4096,
        seed: 77,
        quasi_random: true,
        antithetic: true,
        brownian_bridge: false,
        lsmc_basis: None,
        smoothing_half_width: None,
    };
    let mc_adj_res = tape.record(|scope| {
        let vars_pre = scope.variables(&inputs)?;
        let m_adj = BlackScholesModel::new(
            id.clone(),
            vars_pre[0],
            vars_pre[1],
            Adjoint::from_f64(0.02),
            vars_pre[2],
        )
        .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
        mc_adj_eng
            .price_adjoint_checkpointed(scope, &[1.0], 1, |_p, shocks| {
                let s0 = m_adj.initial_state();
                let mut s1 = s0.clone();
                m_adj.evolve_step(0.0, 1.0, &s0, shocks, &mut s1)?;
                let st = m_adj.spot_at_state(1.0, &s1)?;
                let num = m_adj.numeraire(1.0, &s1)?;
                Ok((st - Adjoint::from_f64(100.0)).max(Adjoint::from_f64(0.0)) / num)
            })
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))
    })?;
    assert!((mc_adj_res.present_value - cf_call).abs() < 0.03);
    assert!((mc_adj_res.gradient.derivative(&v_spot) - grad_exact[0]).abs() < 0.01);
    assert!((mc_adj_res.gradient.derivative(&v_vol) - grad_exact[2]).abs() < 0.25);

    // 5. CompositeModel correlated 2-asset simulation
    let m1: Arc<dyn Model<f64>> = Arc::new(BlackScholesModel::new(
        ModelId::new("A1")?,
        100.0,
        0.03,
        0.0,
        0.20,
    )?);
    let m2: Arc<dyn Model<f64>> = Arc::new(BlackScholesModel::new(
        ModelId::new("A2")?,
        100.0,
        0.03,
        0.0,
        0.20,
    )?);
    let f1 = tenorquant_market::FactorId::new("A1")?;
    let f2 = tenorquant_market::FactorId::new("A2")?;
    let corr = CorrelationMatrix::new(vec![f1, f2], vec![1.0, 0.8, 0.8, 1.0])?;
    let comp = CompositeModel::new(ModelId::new("COMP")?, vec![m1, m2], &corr)?;
    let spread_payoff = parse_payoff(
        r#"
payoff "SPREAD" currency USD {
  event 2027-01-15 {
    let s1 = observe("A1:SPOT", 2027-01-15);
    let s2 = observe("A2:SPOT", 2027-01-15);
    pay max(0.0, s1 - s2) USD on 2027-01-15;
  }
}
"#,
    )?;
    let val = d("2026-01-15")?;
    let usd = ccy("USD")?;
    let disc_id = CurveId::new("USD.DISC")?;
    let mkt = Market::<f64>::builder()
        .with_curve(disc_id.clone(), flat_curve(val, 0.03))?
        .with_discount_route(usd, usd, disc_id)
        .build()?;
    let spread_pv = mc_adj_eng.price_payoff(
        &comp,
        &mkt,
        val,
        &spread_payoff,
        &ObservableRegistry::new(),
        None,
    )?;
    // Margrabe exchange option with `sigma_eff = sqrt(0.04 + 0.04 - 2*0.8*0.04) = sqrt(0.016) = 0.12649`:
    // `PV = 100 * (N(0.063245) - N(-0.063245)) ≈ 5.04`
    assert!((spread_pv - 5.04).abs() < 0.15);

    Ok(())
}
