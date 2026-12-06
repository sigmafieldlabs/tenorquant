//! FX solver-chain execution inside a WebAssembly runtime.
#![cfg(target_arch = "wasm32")]

use std::sync::Arc;

use tenorquant::analytics::chain_gamma;
use tenorquant::core::{Dual, Dual2, Extrapolation, Real, VariableId};
use tenorquant::data::{
    AsOf, CurrencyPair, MarketSnapshot, Measure, Quote, QuoteKey, QuoteStatus, Side,
    SnapshotBuilder, SourceId, Timestamp, template_key,
};
use tenorquant::fx::{FxForward, FxSpotQuote};
use tenorquant::market::{
    CalibrationInstrument, ChainSolveResult, ConstantCurve, Curve, CurveId, CurveSpec,
    CurveValueKind, FxSpotBuilder, InterpolationMethod, MarketBuilder, MarketContext,
    MarketObjectBuilder, NodeCurveBuilder, SolverProgram, SolverStage, currency_pair, solve_chain,
};
use tenorquant::{Currency, Date, DayCount, ReferenceData};
use wasm_bindgen_test::wasm_bindgen_test;

struct EurCurveBuilder;

impl<T: Real> MarketObjectBuilder<T> for EurCurveBuilder {
    fn variables(&self) -> &[VariableId] {
        &[]
    }

    fn initial_values(&self) -> &[f64] {
        &[]
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<()> {
        if !parameters.is_empty() {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "static curve received parameters".into(),
            ));
        }
        let curve: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
            Date::EPOCH,
            T::from_f64(-0.98_f64.ln()),
            DayCount::Act365F,
        ));
        let eur = Currency::new("EUR")?;
        let replacement = std::mem::take(market);
        *market = replacement
            .with_curve(CurveId::new("EUR.DISC")?, curve)?
            .with_discount_route(eur, eur, CurveId::new("EUR.DISC")?);
        Ok(())
    }
}

fn pair() -> tenorquant_market::Result<CurrencyPair> {
    currency_pair("EUR", "USD")
}

fn snapshot(key: QuoteKey, value: f64) -> tenorquant_market::Result<MarketSnapshot> {
    Ok(SnapshotBuilder::new(AsOf {
        date: Date::EPOCH,
        close: "TEST".parse()?,
    })
    .with_canonical_quote(
        key,
        Quote {
            value,
            observed: Timestamp::new("1970-01-01T00:00:00Z")?,
            source: SourceId::new("SYNTHETIC")?,
            status: QuoteStatus::Synthetic,
        },
    )?
    .build("2026.11.28")?)
}

fn chained() -> tenorquant_market::Result<ChainSolveResult<Dual>> {
    chained_scalar()
}

fn chained_scalar<T: tenorquant::core::ResidualScalar>()
-> tenorquant_market::Result<ChainSolveResult<T>> {
    let context = MarketContext::new(
        Date::EPOCH,
        Arc::new(ReferenceData::from_json(include_str!(
            "../../../data/reference/initial.json"
        ))?),
    );
    let spot_key = template_key("EURUSD.SPOT", "1D", Measure::FxRate, Side::Mid)?;
    let forward_key = template_key("EURUSD.FWD", "1Y", Measure::FxRate, Side::Mid)?;
    let spot_builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = vec![
        Arc::new(EurCurveBuilder),
        Arc::new(FxSpotBuilder::new(pair()?, 1.0)?),
    ];
    let spot_instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = vec![Arc::new(FxSpotQuote {
        pair: pair()?,
        quote_key: spot_key.clone(),
    })];
    let spot_program = SolverProgram::new(spot_builders, spot_instruments)?;
    let curve = CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.DISC")?,
        currency: Some(Currency::new("USD")?),
        valuation_date: Date::EPOCH,
        nodes: vec![Date::EPOCH, Date::EPOCH.add_days(365)?],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    };
    let usd_builders: Vec<Arc<dyn MarketObjectBuilder<T>>> =
        vec![Arc::new(NodeCurveBuilder::new(curve, vec![0.9, 0.9])?)];
    let usd_instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = vec![Arc::new(FxForward {
        pair: pair()?,
        base_notional: 1.0,
        fixed_forward: 1.2,
        settlement: Date::EPOCH.add_days(365)?,
        quote_key: forward_key.clone(),
    })];
    let usd_program = SolverProgram::new(usd_builders, usd_instruments)?;
    let stages = vec![
        SolverStage::new("FX", spot_program, snapshot(spot_key, 1.2)?),
        SolverStage::new(
            "USD",
            usd_program,
            snapshot(forward_key, 1.2 * 0.98 / 0.97)?,
        ),
    ];
    solve_chain(&stages, &context)
}

#[wasm_bindgen_test]
fn fx_solver_chain_recovers_truth_and_parent_sensitivity() {
    let result = chained();
    assert!(result.is_ok(), "chain error: {:?}", result.err());
    if let Ok(result) = result {
        assert_eq!(result.parameters.len(), 2);
        assert!((result.parameters[0] - 1.2).abs() < 1e-10);
        assert!((result.parameters[1] - 0.97).abs() < 1e-10);
        let sensitivity = result.parameter_sensitivity.get(1, 0);
        assert!(sensitivity.is_ok());
        if let Ok(sensitivity) = sensitivity {
            assert!((sensitivity - 0.97 / 1.2).abs() < 1e-8);
        }
    }
}

#[wasm_bindgen_test]
fn fx_solver_chain_computes_second_order_gamma() {
    let result = chained_scalar::<Dual2>();
    assert!(result.is_ok(), "Dual2 chain error: {:?}", result.err());
    if let Ok(result) = result {
        let reference =
            ReferenceData::from_json(include_str!("../../../data/reference/initial.json"));
        assert!(reference.is_ok(), "reference error: {:?}", reference.err());
        if let (Ok(reference), Some(key), Ok(pair), Ok(settlement)) = (
            reference,
            result.quote_keys.get(1),
            pair(),
            Date::EPOCH.add_days(365),
        ) {
            let context = MarketContext::new(Date::EPOCH, Arc::new(reference));
            let product = FxForward {
                pair,
                base_notional: 1_000_000.0,
                fixed_forward: 1.2,
                settlement,
                quote_key: key.clone(),
            };
            let gamma = chain_gamma(&product, &result, &context);
            assert!(gamma.is_ok(), "gamma error: {:?}", gamma.err());
            if let Ok(gamma) = gamma {
                assert_eq!(gamma.values.len(), 4);
                assert!(gamma.values.values().all(|value| value.is_finite()));
                assert!(
                    result
                        .parameter_hessians
                        .as_ref()
                        .is_some_and(|h| h.len() == 2)
                );
            }
        }
    }
}
