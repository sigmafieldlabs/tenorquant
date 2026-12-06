//! Native P0 benchmark baselines for AD, interpolation, and dense solving.

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use tenorquant_core::{Dual, Extrapolation, Interpolation, VariableId, solve_dense};

fn dual_exponential(criterion: &mut Criterion) {
    if let Ok(id) = VariableId::new("rate") {
        criterion.bench_function("dual_exponential", |bencher| {
            bencher.iter(|| {
                let value = Dual::variable(id.clone(), black_box(0.04));
                black_box(value.exp())
            });
        });
    }
}

fn monotone_convex(criterion: &mut Criterion) {
    let curve = Interpolation::monotone_convex(
        vec![0.0, 1.0, 2.0, 5.0, 10.0, 20.0, 30.0],
        vec![1.0, 0.97, 0.94, 0.85, 0.72, 0.50, 0.30],
        Extrapolation::Error,
    );
    if let Ok(curve) = curve {
        criterion.bench_function("monotone_convex_value", |bencher| {
            bencher.iter(|| black_box(curve.value(black_box(7.3))))
        });
    }
}

fn dense_solve(criterion: &mut Criterion) {
    criterion.bench_function("dense_solve_3x3", |bencher| {
        bencher.iter(|| {
            black_box(solve_dense(
                vec![
                    vec![0.0, 2.0, 1.0],
                    vec![1.0, -2.0, -3.0],
                    vec![2.0, 3.0, 1.0],
                ],
                vec![4.0, -6.0, 7.0],
            ))
        });
    });
}

criterion_group!(foundations, dual_exponential, monotone_convex, dense_solve);
criterion_main!(foundations);
