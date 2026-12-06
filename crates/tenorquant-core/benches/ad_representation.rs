//! Sparse `Dual` vs production `DenseDual` vs reusable `AdjointTape` (single-pass & checkpointed
//! multi-path) representation benchmark (`D1/CO03`).

use std::hint::black_box;
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};
use tenorquant_core::{Adjoint, AdjointTape, DenseDual, Dual, Real, VariableId, VariableSpace};

const DIMENSIONS: usize = 30;
const STEPS: usize = 64;
const MC_PATHS: usize = 64;

fn build_ids() -> Vec<VariableId> {
    (0..DIMENSIONS)
        .filter_map(|index| VariableId::new(format!("curve.{index}")).ok())
        .collect()
}

fn sparse_workload(ids: &[VariableId]) -> Dual {
    let variables: Vec<Dual> = ids
        .iter()
        .enumerate()
        .map(|(index, id)| Dual::variable(id.clone(), black_box(0.98 - (index as f64) * 0.0001)))
        .collect();
    let mut result = Dual::constant(1.0);
    for _ in 0..STEPS {
        for variable in &variables {
            result = result * variable.clone() + Dual::constant(0.0001);
        }
        result = result / Dual::constant(1.01);
    }
    result.exp()
}

fn dense_dual_workload(space: &Arc<VariableSpace>) -> Option<DenseDual> {
    let mut variables = Vec::with_capacity(DIMENSIONS);
    for (index, id) in space.ids().iter().enumerate() {
        variables.push(
            DenseDual::variable(
                Arc::clone(space),
                id,
                black_box(0.98 - (index as f64) * 0.0001),
            )
            .ok()?,
        );
    }
    let mut result = DenseDual::constant(1.0);
    for _ in 0..STEPS {
        for variable in &variables {
            result = result * variable.clone() + DenseDual::constant(0.0001);
        }
        result = result / DenseDual::constant(1.01);
    }
    Some(result.exp())
}

fn adjoint_workload(
    tape: &mut AdjointTape,
    inputs: &[(VariableId, f64)],
) -> Option<(f64, Vec<f64>)> {
    let (val, grad) = tape
        .value_and_gradient(inputs, |variables| {
            let mut result = Adjoint::constant(1.0);
            for _ in 0..STEPS {
                for &variable in variables {
                    result = result * variable + Adjoint::constant(0.0001);
                }
                result = result / Adjoint::constant(1.01);
            }
            Ok(Real::exp(result))
        })
        .ok()?;
    Some((val, grad.values().to_vec()))
}

fn adjoint_checkpoint_mc_workload(
    tape: &mut AdjointTape,
    inputs: &[(VariableId, f64)],
) -> Option<Vec<f64>> {
    let grad = tape
        .record(|scope| {
            let vars = scope.variables(inputs)?;
            let mut base = Adjoint::constant(0.0);
            for &v in &vars {
                base = base + v * v;
            }
            let cp = scope.checkpoint()?;
            let weight = 1.0 / (MC_PATHS as f64);
            for p in 0..MC_PATHS {
                let shock = Adjoint::constant(1.0 + (p as f64) * 0.001);
                let mut acc = base * shock;
                for _ in 0..8 {
                    acc = (acc * Adjoint::constant(0.995) + Adjoint::constant(0.01)).exp()
                        * Adjoint::constant(0.35);
                }
                scope.accumulate_and_rewind(acc, weight, cp)?;
            }
            scope.finish_checkpoint_gradient(cp)
        })
        .ok()?;
    Some(grad.values().to_vec())
}

fn compare(criterion: &mut Criterion) {
    let ids = build_ids();
    let Ok(raw_space) = VariableSpace::from_ids(&ids) else {
        return;
    };
    let space = Arc::new(raw_space);
    let inputs: Vec<(VariableId, f64)> = ids
        .iter()
        .enumerate()
        .map(|(index, id)| (id.clone(), 0.98 - (index as f64) * 0.0001))
        .collect();
    let mut tape = AdjointTape::with_capacity(DIMENSIONS, 4096);

    let sparse = sparse_workload(&ids);
    let Some(dense) = dense_dual_workload(&space) else {
        return;
    };
    let Some((adj_val, adj_grad)) = adjoint_workload(&mut tape, &inputs) else {
        return;
    };
    assert!((sparse.value() - dense.value()).abs() < 1e-12);
    assert!((sparse.value() - adj_val).abs() < 1e-12);
    for (index, id) in ids.iter().enumerate() {
        let s_d = sparse.derivative(id);
        let d_d = dense.derivative(id);
        let a_d = adj_grad.get(index).copied().unwrap_or(0.0);
        assert!((s_d - d_d).abs() < 1e-8);
        assert!((s_d - a_d).abs() < 1e-8);
    }

    criterion.bench_function("ad_sparse_30x1920", |bencher| {
        bencher.iter(|| black_box(sparse_workload(&ids)))
    });
    criterion.bench_function("ad_dense_dual_30x1920", |bencher| {
        bencher.iter(|| black_box(dense_dual_workload(&space)))
    });
    criterion.bench_function("ad_adjoint_tape_30x1920", |bencher| {
        bencher.iter(|| black_box(adjoint_workload(&mut tape, &inputs)))
    });
    criterion.bench_function("ad_adjoint_checkpoint_mc_30x64", |bencher| {
        bencher.iter(|| black_box(adjoint_checkpoint_mc_workload(&mut tape, &inputs)))
    });
}

criterion_group!(ad_representation, compare);
criterion_main!(ad_representation);
