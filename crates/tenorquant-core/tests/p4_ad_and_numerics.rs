//! Verification tests for P4 `D1/CO03` production adjoint AD (`AdjointTape`, `TapeCheckpoint`,
//! `DenseDual`, HVP Hessians) and `CO03` engine numerics (`Pcg64`, `SobolGenerator`,
//! `BrownianBridge`, quadrature, tridiagonal/banded solvers, and `BasisRegression`).

use std::sync::Arc;

use tenorquant_core::{
    Adjoint, AdjointTape, BasisKind, BasisRegression, BrownianBridge, DenseDual, Dual, Dual2,
    Pcg64, Real, SampleStats, SobolGenerator, VariableId, VariableSpace, adaptive_simpson,
    integrate_gauss_legendre, integrate_standard_normal, inverse_normal_cdf,
    simulate_deterministic_mc, solve_banded, solve_tridiagonal,
};

fn smooth_test_expr<T: Real>(x: &[T]) -> tenorquant_core::Result<T> {
    let x0 = x[0].clone();
    let x1 = x[1].clone();
    let x2 = x[2].clone();
    let part1 = (x0.clone() * x1.clone()).exp() * x2.clone().ln()?;
    let part2 = (x0.clone() * x0.clone() + x1.clone().abs() + T::from_f64(0.25)).sqrt()?;
    let part3 = x2.clone().powf(1.5)? * (x1.clone() - x0).normal_cdf() + x2.erf() + x1.normal_pdf();
    Ok(part1 / part2 + part3)
}

#[test]
fn adjoint_and_dense_dual_match_dual_and_dual2_hessians_with_arena_reuse()
-> tenorquant_core::Result<()> {
    let ids = vec![
        VariableId::new("X0")?,
        VariableId::new("X1")?,
        VariableId::new("X2")?,
    ];
    let vals = [0.65, -0.35, 1.40];
    let inputs: Vec<(VariableId, f64)> = ids.iter().cloned().zip(vals).collect();

    // 1. Dual2 exact first & second derivatives
    let dual2_vars: Vec<Dual2> = inputs
        .iter()
        .map(|(id, v)| Dual2::variable(id.clone(), *v))
        .collect();
    let y_dual2 = smooth_test_expr(&dual2_vars)?;

    // 2. DenseDual over shared VariableSpace
    let space = Arc::new(VariableSpace::from_ids(&ids)?);
    let dense_vars: Vec<DenseDual> = inputs
        .iter()
        .map(|(id, v)| DenseDual::variable(Arc::clone(&space), id, *v))
        .collect::<tenorquant_core::Result<_>>()?;
    let y_dense = smooth_test_expr(&dense_vars)?;

    // 3. AdjointTape with arena reuse check
    let mut tape = AdjointTape::with_capacity(8, 256);
    let initial_cap = tape.node_capacity();
    let (y_adj, grad_adj) = tape.value_and_gradient(&inputs, smooth_test_expr)?;
    assert!((y_adj - y_dual2.value()).abs() < 1e-15);
    assert!((y_dense.value() - y_dual2.value()).abs() < 1e-15);
    assert_eq!(tape.node_capacity(), initial_cap);

    // Repeat 10 passes and verify arena capacity never grows
    for _ in 0..10 {
        let (v_rep, g_rep) = tape.value_and_gradient(&inputs, smooth_test_expr)?;
        assert!((v_rep - y_adj).abs() < 1e-15);
        for id in &ids {
            assert!((g_rep.derivative(id) - y_dual2.derivative(id)).abs() < 1e-13);
            assert!((y_dense.derivative(id) - y_dual2.derivative(id)).abs() < 1e-13);
        }
        assert_eq!(tape.node_capacity(), initial_cap);
    }
    let _ = grad_adj.to_btree_map();

    // 4. Reverse-mode HVP Hessian matches Dual2 analytical Hessian
    let hess = tape.hessian_matrix(&inputs, 1e-6, smooth_test_expr)?;
    for (r, id_r) in ids.iter().enumerate() {
        for (c, id_c) in ids.iter().enumerate() {
            let expected = y_dual2.second_derivative(id_r, id_c);
            let actual = hess.get(r, c)?;
            assert!(
                (actual - expected).abs() < 1e-6,
                "Hessian mismatch at ({r}, {c}): {actual} vs {expected}"
            );
        }
    }
    Ok(())
}

#[test]
fn adjoint_checkpoint_mc_matches_full_forward_dual_with_bounded_nodes()
-> tenorquant_core::Result<()> {
    let n_vars = 12_usize;
    let n_paths = 200_usize;
    let mut inputs = Vec::with_capacity(n_vars);
    for i in 0..n_vars {
        inputs.push((
            VariableId::new(format!("P.{i}"))?,
            0.03 + (i as f64) * 0.002,
        ));
    }

    // Reference forward Dual average across all 200 paths
    let dual_vars: Vec<Dual> = inputs
        .iter()
        .map(|(id, v)| Dual::variable(id.clone(), *v))
        .collect();
    let mut base_dual = Dual::constant(1.0);
    for v in &dual_vars {
        base_dual = base_dual * (-v.clone() * Dual::constant(0.5)).exp();
    }
    let mut dual_sum = Dual::constant(0.0);
    for p in 0..n_paths {
        let z = -1.5 + 3.0 * (p as f64) / ((n_paths - 1) as f64);
        let term = (base_dual.clone()
            * (Dual::constant(0.2 * z) + dual_vars[p % n_vars].clone()).exp()
            - Dual::constant(0.80))
        .abs();
        dual_sum = dual_sum + term;
    }
    let dual_mean = dual_sum / Dual::constant(n_paths as f64);

    // Checkpointed AdjointTape: tape length returns to `cp_nodes` after EVERY path!
    let mut tape = AdjointTape::with_capacity(n_vars, 512);
    let mut mean_val = 0.0_f64;
    let grad = tape.record(|scope| {
        let vars = scope.variables(&inputs)?;
        let mut base = Adjoint::constant(1.0);
        for &v in &vars {
            base = base * (-v * Adjoint::constant(0.5)).exp();
        }
        let cp = scope.checkpoint()?;
        let cp_nodes = scope.node_count();
        let w = 1.0 / (n_paths as f64);
        for p in 0..n_paths {
            let z = -1.5 + 3.0 * (p as f64) / ((n_paths - 1) as f64);
            let term = (base * (Adjoint::constant(0.2 * z) + vars[p % n_vars]).exp()
                - Adjoint::constant(0.80))
            .abs();
            mean_val += term.value() * w;
            scope.accumulate_and_rewind(term, w, cp)?;
            assert_eq!(scope.node_count(), cp_nodes);
        }
        scope.finish_checkpoint_gradient(cp)
    })?;

    assert!((mean_val - dual_mean.value()).abs() < 1e-14);
    for (id, _) in &inputs {
        assert!((grad.derivative(id) - dual_mean.derivative(id)).abs() < 1e-12);
    }
    Ok(())
}

#[test]
fn engine_numerics_rng_sobol_bridge_quadrature_linalg_and_regression_work()
-> tenorquant_core::Result<()> {
    // 1. PCG64 O(log N) jump-ahead matches sequential stepping bit-for-bit
    let mut seq = Pcg64::new(12345, 7);
    let mut jumped = seq.clone();
    for _ in 0..1000 {
        let _ = seq.next_u64();
    }
    jumped.advance(1000);
    assert_eq!(seq.next_u64(), jumped.next_u64());

    // AS241 round-trip against normal_cdf
    for &u in &[1e-7, 0.01, 0.25, 0.5, 0.975, 1.0 - 1e-7] {
        let z = inverse_normal_cdf(u)?;
        let cdf = z.normal_cdf();
        assert!((cdf - u).abs() < 1e-14);
    }

    // 2. Scrambled Sobol + BrownianBridge on a full 2^11 = 2048 dyadic net reproduces Black-Scholes call
    let times = vec![0.25, 0.50, 0.75, 1.00];
    let bridge = BrownianBridge::new(times)?;
    let sobol = SobolGenerator::with_scramble(4, Some(42))?;
    let n_qmc = 2048_usize;
    let s0 = 100.0_f64;
    let k = 100.0_f64;
    let sigma = 0.20_f64;
    let mut sum_payoff = 0.0_f64;
    let mut z_buf = [0.0_f64; 4];
    let mut dw_buf = [0.0_f64; 4];
    for idx in 0..(n_qmc as u64) {
        sobol.normal_point_at(idx, &mut z_buf)?;
        bridge.build_increments(&z_buf, &mut dw_buf)?;
        let w_t: f64 = dw_buf.iter().sum();
        let st = s0 * (-0.5 * sigma * sigma + sigma * w_t).exp();
        sum_payoff += (st - k).max(0.0);
    }
    let qmc_call = sum_payoff / (n_qmc as f64);
    let bs_exact = 100.0 * (0.10_f64.normal_cdf() - (-0.10_f64).normal_cdf());
    assert!((qmc_call - bs_exact).abs() < 0.015);

    // 3. Deterministic parallel/sequential MC reduction
    let stats = simulate_deterministic_mc(512, |idx| {
        let mut rng = Pcg64::for_path(99, idx as u64, 4);
        Ok(rng.next_standard_normal())
    })?;
    assert_eq!(stats.count(), 512);
    assert!(stats.standard_error() > 0.02 && stats.standard_error() < 0.08);

    // 4. Quadrature: Gauss-Legendre, Gauss-Hermite, and Adaptive Simpson
    let v_id = VariableId::new("ALPHA")?;
    let gl = integrate_gauss_legendre(0.0, 1.0, 16, |x| {
        let a = Dual::variable(v_id.clone(), 2.0);
        Ok((a * Dual::constant(x)).exp())
    })?;
    let exact_gl = (2.0_f64.exp() - 1.0) / 2.0;
    let exact_d = (2.0_f64.exp() * 1.0 - (2.0_f64.exp() - 1.0) / 2.0) / 2.0;
    assert!((gl.value() - exact_gl).abs() < 1e-14);
    assert!((gl.derivative(&v_id) - exact_d).abs() < 1e-14);

    // E[exp(0.3 * Z)] = exp(0.5 * 0.09)
    let gh: f64 = integrate_standard_normal(16, |z| Ok((0.3 * z).exp()))?;
    assert!((gh - (0.5 * 0.09_f64).exp()).abs() < 1e-14);

    let simp = adaptive_simpson(0.0, std::f64::consts::PI, 1e-12, 24, |x| Ok(x.sin()))?;
    assert!((simp - 2.0).abs() < 1e-11);

    // 5. O(n) Thomas tridiagonal with Adjoint AD & banded solver with Dual AD
    let mut tape = AdjointTape::new();
    let (tri_val, tri_grad) =
        tape.value_and_gradient(&[(VariableId::new("RHS0")?, 5.0)], |vars| {
            let lower = vec![Adjoint::constant(-1.0), Adjoint::constant(-1.0)];
            let diag = vec![
                Adjoint::constant(2.0),
                Adjoint::constant(2.0),
                Adjoint::constant(2.0),
            ];
            let upper = vec![Adjoint::constant(-1.0), Adjoint::constant(-1.0)];
            let rhs = vec![vars[0], Adjoint::constant(0.0), Adjoint::constant(1.0)];
            let sol = solve_tridiagonal(&lower, &diag, &upper, &rhs)?;
            Ok(sol[0] + sol[1] + sol[2])
        })?;
    // Inverse of `[2,-1,0; -1,2,-1; 0,-1,2]` is `1/4 * [3,2,1; 2,4,2; 1,2,3]`
    // Column 0 sum = `(3 + 2 + 1) / 4 = 1.5`!
    assert!((tri_val - (5.0 * 1.5 + 1.0 * 1.5)).abs() < 1e-13);
    assert!((tri_grad.values()[0] - 1.5).abs() < 1e-13);

    let b_mat = vec![
        vec![
            Dual::constant(4.0),
            Dual::constant(1.0),
            Dual::constant(0.5),
            Dual::constant(0.0),
        ],
        vec![
            Dual::constant(1.0),
            Dual::constant(4.0),
            Dual::constant(1.0),
            Dual::constant(0.5),
        ],
        vec![
            Dual::constant(0.0),
            Dual::constant(1.0),
            Dual::constant(4.0),
            Dual::constant(1.0),
        ],
        vec![
            Dual::constant(0.0),
            Dual::constant(0.0),
            Dual::constant(1.0),
            Dual::constant(4.0),
        ],
    ];
    let b_rhs = vec![
        Dual::variable(VariableId::new("B0")?, 2.0),
        Dual::constant(1.0),
        Dual::constant(1.0),
        Dual::constant(2.0),
    ];
    let b_sol = solve_banded(b_mat.clone(), b_rhs.clone(), 1, 2)?;
    let d_sol = tenorquant_core::solve_dense(b_mat, b_rhs)?;
    for (bs, ds) in b_sol.iter().zip(&d_sol) {
        assert!((bs.value() - ds.value()).abs() < 1e-13);
        assert!(
            (bs.derivative(&VariableId::new("B0")?) - ds.derivative(&VariableId::new("B0")?)).abs()
                < 1e-13
        );
    }

    // 6. BasisRegression (WeightedLaguerre & Monomial)
    let mut states = Vec::new();
    let mut targets = Vec::new();
    for i in 0..80 {
        let x = 0.5 + (i as f64) * 0.025;
        states.push(vec![x]);
        targets.push(1.2 - 0.5 * x + 0.15 * x * x);
    }
    let reg = BasisRegression::fit(BasisKind::Monomial { degree: 3 }, &states, &targets)?;
    let pred = reg.predict(&[1.35])?;
    let exact = 1.2 - 0.5 * 1.35 + 0.15 * 1.35 * 1.35;
    assert!((pred - exact).abs() < 1e-10);

    let mut sample_acc = SampleStats::new();
    sample_acc.push(1.0)?;
    sample_acc.push(3.0)?;
    assert!((sample_acc.mean() - 2.0).abs() < 1e-15);
    Ok(())
}
