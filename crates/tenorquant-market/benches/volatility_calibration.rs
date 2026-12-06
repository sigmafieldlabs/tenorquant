//! Larger-grid SABR and natural-SSVI calibration benchmarks using the production SVD path.

use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use tenorquant_market::{
    SabrParameters, SsviParameters, calibrate_sabr, calibrate_ssvi, sabr_volatility,
    ssvi_total_variance,
};

fn sabr_inputs(count: usize) -> (Vec<f64>, Vec<f64>) {
    let parameters = SabrParameters {
        alpha: 0.2,
        beta: 0.5,
        rho: -0.2,
        nu: 0.4,
    };
    let strikes: Vec<f64> = (0..count)
        .map(|index| 0.5 + 1.0 * index as f64 / count.saturating_sub(1).max(1) as f64)
        .collect();
    let volatilities = strikes
        .iter()
        .map(|strike| sabr_volatility(parameters.clone(), 1.1, *strike, 2.0).unwrap_or(f64::NAN))
        .collect();
    (strikes, volatilities)
}

fn ssvi_inputs(count: usize) -> (Vec<f64>, Vec<f64>) {
    let parameters = SsviParameters {
        theta: 0.04,
        rho: -0.3,
        phi: 0.5,
    };
    let strikes: Vec<f64> = (0..count)
        .map(|index| 0.5 + 1.0 * index as f64 / count.saturating_sub(1).max(1) as f64)
        .collect();
    let volatilities = strikes
        .iter()
        .map(|strike| {
            let k = (strike / 1.1).ln();
            ssvi_total_variance(parameters.clone(), k)
                .map(|total| (total / 2.0).sqrt())
                .unwrap_or(f64::NAN)
        })
        .collect();
    (strikes, volatilities)
}

fn bench_sabr(c: &mut Criterion) {
    let mut group = c.benchmark_group("sabr_svd_calibration");
    for count in [16_usize, 64, 256] {
        let (strikes, volatilities) = sabr_inputs(count);
        let initial = SabrParameters {
            alpha: 0.15,
            beta: 0.5,
            rho: 0.1,
            nu: 0.3,
        };
        group.bench_with_input(BenchmarkId::new("strikes", count), &count, |b, _| {
            b.iter(|| {
                let result =
                    calibrate_sabr(0.5, 1.1, &strikes, 2.0, &volatilities, initial.clone());
                assert!(result.is_ok());
                black_box(result)
            });
        });
    }
    group.finish();
}

fn bench_ssvi(c: &mut Criterion) {
    let mut group = c.benchmark_group("ssvi_svd_calibration");
    for count in [16_usize, 64, 256] {
        let (strikes, volatilities) = ssvi_inputs(count);
        let initial = SsviParameters {
            theta: 0.04,
            rho: 0.1,
            phi: 0.4,
        };
        group.bench_with_input(BenchmarkId::new("strikes", count), &count, |b, _| {
            b.iter(|| {
                let result = calibrate_ssvi(1.1, &strikes, 2.0, &volatilities, initial.clone());
                assert!(result.is_ok());
                black_box(result)
            });
        });
    }
    group.finish();
}

criterion_group!(volatility_calibration, bench_sabr, bench_ssvi);
criterion_main!(volatility_calibration);
