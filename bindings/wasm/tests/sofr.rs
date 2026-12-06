//! SOFR/OIS calibration executed inside a WebAssembly runtime.
#![cfg(target_arch = "wasm32")]

use std::sync::Arc;

use tenorquant::core::{Dual, Extrapolation};
use tenorquant::market::{
    CalibrationInstrument, InterpolationMethod, Market, MarketBuilder, MarketContext,
    MarketObjectBuilder, SolverProgram, solve,
};
use tenorquant::rates::{Ois, OisTrade, RateCurveBuilder, RateCurveSpec};
use tenorquant::{Currency, Date, DayCount, ReferenceData, Tenor};
use tenorquant_data::{
    AsOf, MarketSnapshot, Quote, QuoteStatus, SnapshotBuilder, SourceId, Timestamp,
};
use tenorquant_market::{CurveId, CurveSpec, CurveValueKind};
use tenorquant_rates::{InstrumentConventionCatalogue, RatesDocument};
use wasm_bindgen_test::wasm_bindgen_test;

fn spec() -> tenorquant_market::Result<CurveSpec> {
    Ok(CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.SOFR")?,
        currency: Some(Currency::new("USD")?),
        valuation_date: Date::EPOCH,
        nodes: vec![
            Date::EPOCH,
            Date::EPOCH.add_days(365)?,
            Date::EPOCH.add_days(730)?,
        ],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    })
}

fn context() -> tenorquant_market::Result<MarketContext> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = base.overlay();
    RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?
        .register(&mut builder);
    Ok(MarketContext::new(Date::EPOCH, Arc::new(builder.build()?)))
}

fn ois(tenor: Tenor) -> tenorquant_market::Result<Ois> {
    let context = context()?;
    let convention = context
        .reference_data
        .get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
    Ois::from_convention(
        &convention,
        OisTrade {
            date: Date::EPOCH,
            tenor,
            fixed_rate: 0.04,
            notional: 1_000_000.0,
            currency: Currency::new("USD")?,
            pay_fixed: true,
        },
        &context.reference_data,
    )
}

fn truth_market() -> tenorquant_market::Result<Market<f64>> {
    let context = context()?;
    let mut builder = MarketBuilder::new();
    RateCurveBuilder::new(
        RateCurveSpec::new(spec()?, "USD.SOFR".parse()?),
        vec![1.0, 0.97, 0.94],
    )?
    .build(&[0.97, 0.94], &mut builder, &context)?;
    builder.build()
}

fn snapshot() -> tenorquant_market::Result<MarketSnapshot> {
    let context = context()?;
    let market = truth_market()?;
    let mut builder = SnapshotBuilder::new(AsOf {
        date: Date::EPOCH,
        close: "TEST".parse()?,
    });
    for tenor in [Tenor::Years(1), Tenor::Years(2)] {
        let product = ois(tenor)?;
        let key = product.quote_key.clone();
        let value = product.par_rate(&market, &context)?;
        builder = builder.with_canonical_quote(
            key,
            Quote {
                value,
                observed: Timestamp::new("1970-01-01T00:00:00Z")?,
                source: SourceId::new("SYNTHETIC")?,
                status: QuoteStatus::Synthetic,
            },
        )?;
    }
    Ok(builder.build("2026.11.28")?)
}

fn program() -> tenorquant_market::Result<SolverProgram<Dual>> {
    let builders: Vec<Arc<dyn MarketObjectBuilder<Dual>>> = vec![Arc::new(RateCurveBuilder::new(
        RateCurveSpec::new(spec()?, "USD.SOFR".parse()?),
        vec![0.8, 0.8],
    )?)];
    let instruments: Vec<Arc<dyn CalibrationInstrument<Dual>>> = vec![
        Arc::new(ois(Tenor::Years(1))?),
        Arc::new(ois(Tenor::Years(2))?),
    ];
    SolverProgram::new(builders, instruments)
}

#[wasm_bindgen_test]
fn sofr_ois_calibration_recovers_truth() {
    let context = context();
    assert!(context.is_ok());
    if let Ok(context) = context {
        let program = program();
        let snapshot = snapshot();
        assert!(program.is_ok(), "program error: {:?}", program.err());
        assert!(snapshot.is_ok(), "snapshot error: {:?}", snapshot.err());
        if let (Ok(program), Ok(snapshot)) = (program, snapshot) {
            let result = solve(program, &snapshot, &context);
            assert!(result.is_ok());
            if let Ok(result) = result {
                assert!(result.diagnostics.residual_norm < 1e-10);
                for (actual, expected) in result.parameters.iter().zip([0.97, 0.94]) {
                    assert!((actual - expected).abs() < 1e-10);
                }
            }
        }
    }
}
