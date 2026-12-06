//! Thirty-instrument calibration baseline for the approved performance review.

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
    MarketContext, NodeCurve, NodeCurveBuilder, Result, SolverProgram, solve,
};

#[derive(Debug)]
struct BenchmarkInstrument {
    key: QuoteKey,
    curve: CurveId,
    date: Date,
}

impl<T: Real> CalibrationInstrument<T> for BenchmarkInstrument {
    fn key(&self) -> &QuoteKey {
        &self.key
    }

    fn value(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        market.curve(&self.curve)?.value(self.date)
    }
}

fn spec() -> Result<CurveSpec> {
    let nodes = (0..=30)
        .map(|year| Date::EPOCH.add_days(year * 365))
        .collect::<tenorquant_core::Result<Vec<_>>>()?;
    Ok(CurveSpec {
        schema_version: 1,
        id: CurveId::new("BENCH.SOFR")?,
        currency: Some(Currency::new("USD")?),
        valuation_date: Date::EPOCH,
        nodes,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    })
}

fn instruments() -> Result<Vec<BenchmarkInstrument>> {
    (1..=30)
        .map(|year| {
            let date = Date::EPOCH.add_days(year * 365)?;
            Ok(BenchmarkInstrument {
                key: QuoteKey {
                    instrument: InstrumentKey::Template(Template {
                        convention: "BENCH.CURVE".parse()?,
                        term: Term::Tenor(format!("{year}Y").parse()?),
                        strike: None,
                    }),
                    measure: Measure::Price,
                    side: tenorquant_data::Side::Mid,
                },
                curve: CurveId::new("BENCH.SOFR")?,
                date,
            })
        })
        .collect()
}

fn truth_market() -> Result<Market<f64>> {
    let curve = NodeCurve::new(
        spec()?,
        (0..=30)
            .map(|year| 1.0 / (1.0 + 0.04 * year as f64))
            .collect(),
    )?;
    Market::builder()
        .with_curve(CurveId::new("BENCH.SOFR")?, Arc::new(curve))
        .and_then(|builder| {
            builder
                .with_discount_route(
                    Currency::new("USD")?,
                    Currency::new("USD")?,
                    CurveId::new("BENCH.SOFR")?,
                )
                .build()
        })
}

fn snapshot() -> Result<MarketSnapshot> {
    let market = truth_market()?;
    let mut builder = SnapshotBuilder::new(AsOf {
        date: Date::EPOCH,
        close: "BENCH".parse()?,
    });
    for instrument in instruments()? {
        let value = market.curve(&instrument.curve)?.value(instrument.date)?;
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

fn calibrate(criterion: &mut Criterion) {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"));
    if let (Ok(data), Ok(snapshot)) = (data, snapshot()) {
        let context = MarketContext::new(Date::EPOCH, Arc::new(data));
        let builders: Vec<Arc<dyn tenorquant_market::MarketObjectBuilder<_>>> =
            if let Ok(spec) = spec() {
                match NodeCurveBuilder::new(spec, vec![0.8; 31]) {
                    Ok(builder) => vec![Arc::new(builder)],
                    Err(_) => Vec::new(),
                }
            } else {
                Vec::new()
            };
        let instruments: Vec<Arc<dyn CalibrationInstrument<Dual>>> = instruments()
            .unwrap_or_default()
            .into_iter()
            .map(|instrument| Arc::new(instrument) as Arc<dyn CalibrationInstrument<_>>)
            .collect();
        let program = SolverProgram::new(builders, instruments);
        if let Ok(program) = program {
            criterion.bench_function("calibrate_30_instruments", |bencher| {
                bencher.iter(|| black_box(solve(program.clone(), &snapshot, &context)))
            });
        }
    }
}

criterion_group!(calibration, calibrate);
criterion_main!(calibration);
