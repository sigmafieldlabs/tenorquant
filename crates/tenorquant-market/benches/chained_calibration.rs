//! Sixty-parameter, three-stage dependent calibration benchmark.

use std::hint::black_box;
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};
use tenorquant_core::{Currency, Date, DayCount, Dual, Extrapolation, Real};
use tenorquant_data::{
    AsOf, InstrumentKey, MarketSnapshot, Measure, Quote, QuoteKey, QuoteStatus, ReferenceData,
    SnapshotBuilder, SourceId, Template, Term, Timestamp,
};
use tenorquant_market::{
    CalibrationInstrument, CurveId, CurveSpec, CurveValueKind, InterpolationMethod, Market,
    MarketContext, NodeCurveBuilder, Result, SolverProgram, SolverStage, solve_chain,
};

const STAGES: usize = 3;
const POINTS: usize = 20;

#[derive(Debug)]
struct LinkedPoint {
    key: QuoteKey,
    curve: CurveId,
    parent: Option<CurveId>,
    date: Date,
}

impl<T: Real> CalibrationInstrument<T> for LinkedPoint {
    fn key(&self) -> &QuoteKey {
        &self.key
    }

    fn value(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        let own = market.curve(&self.curve)?.value(self.date)?;
        if let Some(parent) = &self.parent {
            Ok(own / market.curve(parent)?.value(self.date)?)
        } else {
            Ok(own)
        }
    }
}

fn curve_id(stage: usize) -> Result<CurveId> {
    Ok(CurveId::new(format!("BENCH.CHAIN.{stage}"))?)
}

fn spec(stage: usize) -> Result<CurveSpec> {
    let nodes = (0..=POINTS)
        .map(|year| Date::EPOCH.add_days(year as i32 * 365))
        .collect::<tenorquant_core::Result<Vec<_>>>()?;
    Ok(CurveSpec {
        schema_version: 1,
        id: curve_id(stage)?,
        currency: Some(Currency::new("USD")?),
        valuation_date: Date::EPOCH,
        nodes,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    })
}

fn instruments(stage: usize) -> Result<Vec<LinkedPoint>> {
    (1..=POINTS)
        .map(|year| {
            let parent = if stage == 0 {
                None
            } else {
                Some(curve_id(stage - 1)?)
            };
            Ok(LinkedPoint {
                key: QuoteKey {
                    instrument: InstrumentKey::Template(Template {
                        convention: format!("BENCH.CHAIN.{stage}").parse()?,
                        term: Term::Tenor(format!("{year}Y").parse()?),
                        strike: None,
                    }),
                    measure: Measure::Price,
                    side: tenorquant_data::Side::Mid,
                },
                curve: curve_id(stage)?,
                parent,
                date: Date::EPOCH.add_days(year as i32 * 365)?,
            })
        })
        .collect()
}

fn truth(stage: usize, year: usize) -> f64 {
    1.0 / (1.0 + (0.03 + stage as f64 * 0.005) * year as f64)
}

fn snapshot(stage: usize) -> Result<MarketSnapshot> {
    let mut builder = SnapshotBuilder::new(AsOf {
        date: Date::EPOCH,
        close: "BENCH".parse()?,
    });
    for instrument in instruments(stage)? {
        let own = truth(stage, instrument.date.days_since_epoch() as usize / 365);
        let value = if stage == 0 {
            own
        } else {
            own / truth(stage - 1, instrument.date.days_since_epoch() as usize / 365)
        };
        builder = builder.with_canonical_quote(
            instrument.key.clone(),
            Quote {
                value,
                observed: Timestamp::new("1970-01-01T00:00:00Z")?,
                source: SourceId::new("BENCH")?,
                status: QuoteStatus::Synthetic,
            },
        )?;
    }
    Ok(builder.build("2026.11.28")?)
}

fn stages() -> Result<Vec<SolverStage<Dual>>> {
    (0..STAGES)
        .map(|stage| {
            let builders: Vec<Arc<dyn tenorquant_market::MarketObjectBuilder<Dual>>> =
                vec![Arc::new(NodeCurveBuilder::new(
                    spec(stage)?,
                    vec![0.8; POINTS + 1],
                )?)];
            let instruments: Vec<Arc<dyn CalibrationInstrument<Dual>>> = instruments(stage)?
                .into_iter()
                .map(|instrument| Arc::new(instrument) as Arc<dyn CalibrationInstrument<_>>)
                .collect();
            Ok(SolverStage::new(
                format!("stage.{stage}"),
                SolverProgram::new(builders, instruments)?,
                snapshot(stage)?,
            ))
        })
        .collect()
}

fn calibrate(criterion: &mut Criterion) {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"));
    if let (Ok(data), Ok(stages)) = (data, stages()) {
        let context = MarketContext::new(Date::EPOCH, Arc::new(data));
        let verification = solve_chain(&stages, &context);
        assert!(
            verification.is_ok(),
            "benchmark chain failed: {:?}",
            verification.err()
        );
        if let Ok(solved) = verification {
            assert!(
                solved
                    .stages
                    .iter()
                    .all(|stage| stage.diagnostics.residual_norm < 1e-8)
            );
        }
        criterion.bench_function("calibrate_chain_3x20_parameters", |bencher| {
            bencher.iter(|| black_box(solve_chain(&stages, &context)))
        });
    }
}

criterion_group!(chained_calibration, calibrate);
criterion_main!(chained_calibration);
