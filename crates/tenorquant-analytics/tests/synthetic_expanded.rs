//! Expanded AN05 synthetic truth tests: seeded RNG, SABR vol, credit survival, equity SSVI chains,
//! and correlated multi-day factor histories.

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_analytics::{
    DeterministicRng, EquityChainTruthSlice, EquityChainTruthSpec, FactorHistorySpec,
    QuoteNoiseSpec, SabrSwaptionTruthSlice, TruthMarket, build_truth_market, synthesise,
    synthesise_equity_option_chain, synthesise_factor_history, synthesise_noisy,
    synthesise_sabr_swaption_snapshot,
};
use tenorquant_core::{Currency, Date, DayCount, DayCountContext, Extrapolation, Tenor};
use tenorquant_credit::{
    CreditCurveKey, ProtectionSide, StandardCds, StandardCdsConvention, SurvivalCurveBuilder,
};
use tenorquant_data::{
    AsOf, CloseId, ConventionId, IndexId, ListedOptionRight, Measure, MissingHistoryPolicy,
    Provenance, QuoteStatus, ReferenceData, Side, SourceId, Strike, StrikeKind, Timestamp,
    swaption_vol_key,
};
use tenorquant_market::{
    CalibrationInstrument, CorrelationMatrix, CurveId, CurveSpec, CurveValueKind, FactorId,
    InterpolationMethod, MarketContext, MarketObjectBuilder, NodeCurveBuilder, NormalSabrSlice,
    OptionType, ParentMarket, Result, SabrParameters, SolverProgram, SsviParameters,
    VolatilityModel, black_implied_volatility, calibrate_normal_sabr, calibrate_ssvi, solve,
};

fn test_context(valuation: Date) -> Result<MarketContext> {
    let reference_data = Arc::new(
        ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))
            .map_err(|err| tenorquant_market::Error::InvalidSpecification(err.to_string()))?,
    );
    Ok(MarketContext::new(valuation, reference_data))
}

fn test_truth(valuation: Date) -> Result<TruthMarket> {
    Ok(TruthMarket {
        as_of: AsOf {
            date: valuation,
            close: CloseId::new("NY_EOD")?,
        },
        observed: Timestamp::new(format!("{valuation}T21:00:00Z"))?,
        source: SourceId::new("SYNTHETIC_TRUTH")?,
        reference_data_version: "2026.11.28".into(),
    })
}

fn provenance() -> Result<Provenance> {
    Ok(Provenance {
        source: "https://tenorquant.dev/synthetic/an05".into(),
        verified: Date::from_ymd(2026, 11, 28)?,
        notes: Some("Deterministic AN05 synthetic fixture.".into()),
    })
}

#[test]
fn deterministic_rng_reproduces_exact_stream_and_gaussian_moments() {
    let mut rng_a = DeterministicRng::new(42);
    let mut rng_b = DeterministicRng::new(42);
    let n = 10_000_usize;
    let mut sum = 0.0_f64;
    let mut sum_sq = 0.0_f64;
    for _ in 0..n {
        let a = rng_a.next_standard_normal();
        let b = rng_b.next_standard_normal();
        assert_eq!(a.to_bits(), b.to_bits());
        sum += a;
        sum_sq += a * a;
    }
    let mean = sum / n as f64;
    let var = sum_sq / n as f64 - mean * mean;
    assert!(mean.abs() < 0.03, "sample mean {mean}");
    assert!((var - 1.0).abs() < 0.05, "sample variance {var}");
}

#[test]
fn sabr_swaption_truth_snapshot_recovers_exact_sabr_parameters() -> Result<()> {
    let valuation = Date::from_ymd(2026, 11, 20)?;
    let truth = test_truth(valuation)?;
    let convention = ConventionId::new("USD.SOFR.SWAPTION")?;
    let offsets = vec![-0.015, -0.010, -0.005, 0.0, 0.005, 0.010, 0.015];
    let true_params = SabrParameters {
        alpha: 0.0085,
        beta: 0.0,
        rho: -0.25,
        nu: 0.45,
    };
    let slice = SabrSwaptionTruthSlice {
        convention: convention.clone(),
        expiry: Tenor::Years(2),
        underlying: Tenor::Years(10),
        forward: 0.035,
        time_to_expiry: 2.0,
        params: true_params.clone(),
        model: VolatilityModel::Normal,
        strike_offsets: offsets.clone(),
    };
    let snapshot = synthesise_sabr_swaption_snapshot(&truth, &[slice], None)?;
    let mut strikes = Vec::new();
    let mut vols = Vec::new();
    for &offset in &offsets {
        let strike_key = if offset.abs() <= 1e-15 {
            None
        } else {
            Some(
                Strike::new(StrikeKind::RelativeToAtm, offset).map_err(|err| {
                    tenorquant_market::Error::InvalidSpecification(err.to_string())
                })?,
            )
        };
        let key = swaption_vol_key(
            convention.clone(),
            Tenor::Years(2),
            Tenor::Years(10),
            strike_key,
            Measure::NormalVol,
            Side::Mid,
        )
        .map_err(|err| tenorquant_market::Error::InvalidSpecification(err.to_string()))?;
        let quote = snapshot
            .quote(&key)
            .ok_or_else(|| tenorquant_market::Error::MissingData(format!("quote {key}")))?;
        assert_eq!(quote.status, QuoteStatus::Synthetic);
        strikes.push(0.035 + offset);
        vols.push(quote.value);
    }
    let calibrated = calibrate_normal_sabr(
        NormalSabrSlice {
            beta: 0.0,
            shift: 0.0,
            forward: 0.035,
            strikes: &strikes,
            time: 2.0,
            volatilities: &vols,
        },
        SabrParameters {
            alpha: 0.0080,
            beta: 0.0,
            rho: -0.10,
            nu: 0.30,
        },
    )?;
    assert!((calibrated.parameters.alpha - true_params.alpha).abs() < 1e-7);
    assert!((calibrated.parameters.rho - true_params.rho).abs() < 1e-6);
    assert!((calibrated.parameters.nu - true_params.nu).abs() < 1e-6);
    Ok(())
}

#[test]
fn credit_survival_truth_recovers_exact_survival_probabilities_and_noisy_bid_ask() -> Result<()> {
    let valuation = Date::from_ymd(2026, 11, 20)?;
    let context = test_context(valuation)?;
    let truth = test_truth(valuation)?;
    let usd = Currency::new("USD")?;

    let disc_spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.DISCOUNT")?,
        currency: Some(usd),
        valuation_date: valuation,
        nodes: vec![
            valuation,
            Date::from_ymd(2028, 12, 20)?,
            Date::from_ymd(2031, 12, 20)?,
        ],
        kind: CurveValueKind::DiscountFactor,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
    };
    let disc_builder = Arc::new(NodeCurveBuilder::new(disc_spec, vec![0.93, 0.84])?);

    let credit_key = CreditCurveKey {
        entity: "ACME".parse()?,
        tier: "SNRFOR".parse()?,
        doc_clause: "XR14".parse()?,
        currency: usd,
    };
    let surv_spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("CREDIT.ACME")?,
        currency: None,
        valuation_date: valuation,
        nodes: vec![
            valuation,
            Date::from_ymd(2028, 12, 20)?,
            Date::from_ymd(2031, 12, 20)?,
        ],
        kind: CurveValueKind::SurvivalProbability,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
    };
    let surv_builder_f64: Arc<dyn MarketObjectBuilder<f64>> = Arc::new(SurvivalCurveBuilder::new(
        surv_spec.clone(),
        credit_key.clone(),
        vec![0.95, 0.88],
    )?);

    let true_surv = [0.965_f64, 0.905_f64];
    let market = build_truth_market(
        &[
            disc_builder.clone() as Arc<dyn MarketObjectBuilder<f64>>,
            Arc::clone(&surv_builder_f64),
        ],
        &[0.93, 0.84, true_surv[0], true_surv[1]],
        &context,
    )?;

    let conv = StandardCdsConvention::usd()?;
    let cds_2y = StandardCds {
        credit: credit_key.clone(),
        convention: conv.clone(),
        trade_date: valuation,
        maturity: Date::from_ymd(2028, 12, 20)?,
        notional: 10_000_000.0,
        coupon: 0.01,
        recovery_rate: 0.40,
        side: ProtectionSide::Buyer,
        quote_key: "CDS.ACME|2Y|ParRate|Mid"
            .parse()
            .map_err(|err: tenorquant_data::Error| {
                tenorquant_market::Error::InvalidSpecification(err.to_string())
            })?,
    };
    let cds_5y = StandardCds {
        credit: credit_key.clone(),
        convention: conv,
        trade_date: valuation,
        maturity: Date::from_ymd(2031, 12, 20)?,
        notional: 10_000_000.0,
        coupon: 0.01,
        recovery_rate: 0.40,
        side: ProtectionSide::Buyer,
        quote_key: "CDS.ACME|5Y|ParRate|Mid"
            .parse()
            .map_err(|err: tenorquant_data::Error| {
                tenorquant_market::Error::InvalidSpecification(err.to_string())
            })?,
    };
    let instruments_f64: Vec<Arc<dyn CalibrationInstrument<f64>>> =
        vec![Arc::new(cds_2y.clone()), Arc::new(cds_5y.clone())];
    let exact_snap = synthesise(&truth, &market, &instruments_f64, &context)?;

    // Noisy snapshot emits uncrossed Bid <= Mid <= Ask with Synthetic status
    let noisy = synthesise_noisy(
        &truth,
        &market,
        &instruments_f64,
        &QuoteNoiseSpec::uniform(99, 1e-5, 2e-4, true),
        &context,
    )?;
    let mid_q = noisy
        .quote(&cds_2y.quote_key)
        .ok_or_else(|| tenorquant_market::Error::MissingData("mid quote".into()))?;
    let mut bid_key = cds_2y.quote_key.clone();
    bid_key.side = Side::Bid;
    let mut ask_key = cds_2y.quote_key.clone();
    ask_key.side = Side::Ask;
    let bid_q = noisy
        .quote(&bid_key)
        .ok_or_else(|| tenorquant_market::Error::MissingData("bid quote".into()))?;
    let ask_q = noisy
        .quote(&ask_key)
        .ok_or_else(|| tenorquant_market::Error::MissingData("ask quote".into()))?;
    assert!(bid_q.value <= mid_q.value && mid_q.value <= ask_q.value);
    assert_eq!(bid_q.status, QuoteStatus::Synthetic);

    // Calibrate back survival probabilities from exact synthetic CDS quotes on fixed discount parent
    let disc_dual: Arc<dyn MarketObjectBuilder<tenorquant_core::Dual>> = disc_builder;
    let parent_vars = MarketObjectBuilder::<tenorquant_core::Dual>::variables(&*disc_dual).to_vec();
    let parent = ParentMarket::new(vec![disc_dual], parent_vars, vec![0.93, 0.84])?;
    let surv_builder_dual: Arc<dyn MarketObjectBuilder<tenorquant_core::Dual>> = Arc::new(
        SurvivalCurveBuilder::new(surv_spec, credit_key, vec![0.95, 0.88])?,
    );
    let instruments_dual: Vec<Arc<dyn CalibrationInstrument<tenorquant_core::Dual>>> =
        vec![Arc::new(cds_2y), Arc::new(cds_5y)];
    let program =
        SolverProgram::new(vec![surv_builder_dual], instruments_dual)?.with_parent(parent);
    let solved = solve(program, &exact_snap, &context)?;
    assert!((solved.parameters[0] - true_surv[0]).abs() < 1e-10);
    assert!((solved.parameters[1] - true_surv[1]).abs() < 1e-10);
    Ok(())
}

#[test]
fn equity_option_chain_truth_recovers_ssvi_parameters() -> Result<()> {
    let valuation = Date::from_ymd(2026, 11, 20)?;
    let expiry = Date::from_ymd(2027, 11, 20)?;
    let truth = test_truth(valuation)?;
    let true_ssvi = SsviParameters {
        theta: 0.04,
        rho: -0.35,
        phi: 0.55,
    };
    let strikes = vec![4_200.0, 4_600.0, 5_000.0, 5_400.0, 5_800.0];
    let spec = EquityChainTruthSpec {
        underlying: IndexId::new("EQ.US.SPX")?,
        spot: 5_000.0,
        vol_day_count: DayCount::Act365F,
        slices: vec![EquityChainTruthSlice {
            expiry,
            forward: 5_100.0,
            discount_factor: 0.96,
            ssvi: true_ssvi.clone(),
            strikes: strikes.clone(),
        }],
        half_spread_fraction: 0.005,
        min_half_spread: 0.25,
        vol_noise_std_dev: 0.0,
        seed: 7,
    };
    let chain = synthesise_equity_option_chain(&truth, &spec, provenance()?)?;
    assert!(chain.is_synthetic());
    let t = DayCount::Act365F.year_fraction(valuation, expiry, DayCountContext::default())?;
    let mut call_strikes = Vec::new();
    let mut vols = Vec::new();
    for obs in chain.slice(expiry) {
        if obs.right == ListedOptionRight::Call {
            let mid = obs
                .effective_price()
                .ok_or_else(|| tenorquant_market::Error::MissingData("missing mid".into()))?;
            let iv = black_implied_volatility(mid, 5_100.0, obs.strike, 0.96, t, OptionType::Call)?;
            call_strikes.push(obs.strike);
            vols.push(iv);
        }
    }
    let fit = calibrate_ssvi(
        5_100.0,
        &call_strikes,
        t,
        &vols,
        SsviParameters {
            theta: 0.04,
            rho: -0.10,
            phi: 0.40,
        },
    )?;
    assert!((fit.parameters.theta - true_ssvi.theta).abs() < 1e-7);
    assert!((fit.parameters.rho - true_ssvi.rho).abs() < 1e-5);
    assert!((fit.parameters.phi - true_ssvi.phi).abs() < 1e-5);
    Ok(())
}

#[derive(Clone)]
struct DiscountFactorProbe {
    curve_id: CurveId,
    maturity_days: i32,
    key: tenorquant_data::QuoteKey,
}

impl<T: tenorquant_core::Real> CalibrationInstrument<T> for DiscountFactorProbe {
    fn key(&self) -> &tenorquant_data::QuoteKey {
        &self.key
    }

    fn value(&self, market: &tenorquant_market::Market<T>, context: &MarketContext) -> Result<T> {
        let maturity = context.valuation.add_days(self.maturity_days)?;
        let df = market.curve(&self.curve_id)?.value(maturity)?;
        Ok(-df.ln()? / T::from_f64(self.maturity_days as f64 / 365.0))
    }
}

#[test]
fn correlated_factor_history_reproduces_empirical_factor_correlation() -> Result<()> {
    let start = Date::from_ymd(2025, 1, 2)?;
    let context = test_context(start)?;
    let mut dates = Vec::with_capacity(253);
    let mut cur = start;
    let cal = context.reference_data.calendar(&"US.SETTLEMENT".parse()?)?;
    while dates.len() < 253 {
        if cal.is_business_day(cur)? {
            dates.push(cur);
        }
        cur = cur.add_days(1)?;
    }

    let usd = Currency::new("USD")?;
    let curve_id = CurveId::new("USD.HIST")?;
    let key_1y: tenorquant_data::QuoteKey =
        "USD.SOFR.OIS|1Y|ZeroRate|Mid"
            .parse()
            .map_err(|err: tenorquant_data::Error| {
                tenorquant_market::Error::InvalidSpecification(err.to_string())
            })?;
    let key_5y: tenorquant_data::QuoteKey =
        "USD.SOFR.OIS|5Y|ZeroRate|Mid"
            .parse()
            .map_err(|err: tenorquant_data::Error| {
                tenorquant_market::Error::InvalidSpecification(err.to_string())
            })?;

    let corr = CorrelationMatrix::from_upper_triangle(
        vec![FactorId::new("LEVEL")?, FactorId::new("SLOPE")?],
        &[0.65],
    )?;

    // Param 0 = DF(1Y), Param 1 = DF(5Y); diagonal loadings isolate the two factors cleanly
    let spec = FactorHistorySpec {
        history_id: "HIST.RATES.252D".into(),
        close: CloseId::new("NY_EOD")?,
        source: SourceId::new("SYNTH")?,
        reference_data_version: "2026.11.28".into(),
        provenance: provenance()?,
        dates,
        initial_parameters: vec![(-0.035_f64).exp(), (-0.040_f64 * 5.0).exp()],
        loadings: vec![1.0, 0.0, 0.0, 1.0],
        factor_std_devs: vec![0.0004, 0.0015],
        parameter_bounds: Some((0.20, 0.9999)),
        observation_noise_std_dev: 0.0,
        seed: 2026,
    };

    let curve_id_b = curve_id.clone();
    let generated = synthesise_factor_history(
        &spec,
        Some(&corr),
        &context,
        move |date| {
            let c_spec = CurveSpec {
                schema_version: 1,
                id: curve_id_b.clone(),
                currency: Some(usd),
                valuation_date: date,
                nodes: vec![date, date.add_days(365)?, date.add_days(1825)?],
                kind: CurveValueKind::DiscountFactor,
                interpolation: InterpolationMethod::LogLinear,
                extrapolation: Extrapolation::FlatForward,
                day_count: DayCount::Act365F,
            };
            let b: Arc<dyn MarketObjectBuilder<f64>> =
                Arc::new(NodeCurveBuilder::new(c_spec, vec![0.96, 0.82])?);
            Ok(vec![b])
        },
        |_| {
            Ok(vec![
                Arc::new(DiscountFactorProbe {
                    curve_id: curve_id.clone(),
                    maturity_days: 365,
                    key: key_1y.clone(),
                }),
                Arc::new(DiscountFactorProbe {
                    curve_id: curve_id.clone(),
                    maturity_days: 1825,
                    key: key_5y.clone(),
                }),
            ])
        },
    )?;

    assert_eq!(generated.history.len(), 253);
    assert_eq!(generated.factor_draws.len(), 252);

    // Check realised factor correlation matches target 0.65 within finite-sample tolerance
    let m = generated.factor_draws.len() as f64;
    let mean0 = generated.factor_draws.iter().map(|z| z[0]).sum::<f64>() / m;
    let mean1 = generated.factor_draws.iter().map(|z| z[1]).sum::<f64>() / m;
    let mut cov01 = 0.0_f64;
    let mut var0 = 0.0_f64;
    let mut var1 = 0.0_f64;
    for z in &generated.factor_draws {
        let d0 = z[0] - mean0;
        let d1 = z[1] - mean1;
        cov01 += d0 * d1;
        var0 += d0 * d0;
        var1 += d1 * d1;
    }
    let emp_corr = cov01 / (var0 * var1).sqrt();
    assert!(
        (emp_corr - 0.65).abs() < 0.10,
        "empirical factor correlation {emp_corr} drifted from 0.65"
    );

    let series = generated.history.extract_changes(
        &[key_1y, key_5y],
        &BTreeMap::new(),
        MissingHistoryPolicy::Strict,
    )?;
    assert_eq!(series.rows(), 252);
    assert_eq!(series.cols(), 2);
    Ok(())
}
