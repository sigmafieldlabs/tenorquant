//! `D8` benchmark comparing column-pivoted Householder QR (`least_squares_qr`) against one-sided
//! Jacobi SVD (`least_squares_svd`) across calibration-sized design matrices and `Dual` IFT steps.

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use tenorquant_core::{Dual, Matrix, VariableId, least_squares_qr, least_squares_svd};

fn make_problem(rows: usize, cols: usize, cond: f64) -> Option<(Matrix, Vec<f64>, Vec<Dual>)> {
    let mut mat_rows = Vec::with_capacity(rows);
    for r in 0..rows {
        let t = (r as f64 + 0.5) / (rows as f64);
        let mut row = Vec::with_capacity(cols);
        for c in 0..cols {
            let scale = cond.powf(-(c as f64) / ((cols.saturating_sub(1)).max(1) as f64));
            row.push(scale * ((c as f64 + 1.0) * t.acos()).cos());
        }
        mat_rows.push(row);
    }
    let mat = Matrix::from_rows(mat_rows).ok()?;
    let mut obs_f64 = Vec::with_capacity(rows);
    let mut obs_dual = Vec::with_capacity(rows);
    for r in 0..rows {
        let val = 0.04 + 0.001 * (r as f64);
        obs_f64.push(val);
        let vid = VariableId::new(format!("Q.{r}")).ok()?;
        obs_dual.push(Dual::variable(vid, val));
    }
    Some((mat, obs_f64, obs_dual))
}

fn bench_d8(c: &mut Criterion) {
    let Some((mat_24x12, obs_f64, obs_dual)) = make_problem(24, 12, 1e5) else {
        return;
    };
    let mut group = c.benchmark_group("d8_qr_vs_svd_24x12_cond1e5");
    group.bench_function("svd_f64", |b| {
        b.iter(|| least_squares_svd(black_box(&mat_24x12), black_box(&obs_f64)));
    });
    group.bench_function("qr_pivoted_f64", |b| {
        b.iter(|| least_squares_qr(black_box(&mat_24x12), black_box(&obs_f64)));
    });
    group.bench_function("svd_dual", |b| {
        b.iter(|| least_squares_svd(black_box(&mat_24x12), black_box(&obs_dual)));
    });
    group.bench_function("qr_pivoted_dual", |b| {
        b.iter(|| least_squares_qr(black_box(&mat_24x12), black_box(&obs_dual)));
    });
    group.finish();
}

criterion_group!(benches, bench_d8);
criterion_main!(benches);
