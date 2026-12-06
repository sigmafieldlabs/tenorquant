//! `D8` numerical follow-up: column-pivoted Householder QR (`least_squares_qr`) versus one-sided
//! Jacobi SVD (`least_squares_svd`) across benign, moderately ill-conditioned, extreme
//! ill-conditioned, and rank-deficient design matrices, including `Dual` AD sensitivity parity.

use tenorquant_core::{Dual, Matrix, VariableId, least_squares_qr, least_squares_svd};

fn build_graded_design(
    rows: usize,
    cols: usize,
    target_cond: f64,
) -> Result<Matrix, tenorquant_core::Error> {
    let mut mat_rows = Vec::with_capacity(rows);
    for r in 0..rows {
        let t = (r as f64 + 0.5) / (rows as f64);
        let mut row = Vec::with_capacity(cols);
        for c in 0..cols {
            let scale = target_cond.powf(-(c as f64) / ((cols.saturating_sub(1)).max(1) as f64));
            let cheb = ((c as f64 + 1.0) * t.acos()).cos();
            row.push(scale * cheb);
        }
        mat_rows.push(row);
    }
    Matrix::from_rows(mat_rows)
}

#[test]
fn d8_qr_and_svd_agree_in_value_and_dual_sensitivities_up_to_1e8_conditioning()
-> Result<(), Box<dyn std::error::Error>> {
    let true_beta = [1.25_f64, -0.75, 0.40, -0.15, 0.08, -0.03];
    for &(cond, coeff_tol, deriv_tol) in &[
        (10.0_f64, 1e-12_f64, 1e-11_f64),
        (1e5_f64, 1e-8_f64, 1e-7_f64),
        (1e8_f64, 1e-5_f64, 1e-4_f64),
    ] {
        let design = build_graded_design(24, 6, cond)?;
        let mut obs_dual = Vec::with_capacity(24);
        let mut vars = Vec::with_capacity(24);
        for r in 0..24 {
            let mut y = 0.0;
            for (c, &b) in true_beta.iter().enumerate() {
                y += design.get(r, c)? * b;
            }
            let vid = VariableId::new(format!("Y.{r}"))?;
            vars.push(vid.clone());
            obs_dual.push(Dual::variable(vid, y));
        }

        let svd_sol = least_squares_svd(&design, &obs_dual)?;
        let qr_sol = least_squares_qr(&design, &obs_dual)?;

        for ((s_c, q_c), &exact) in svd_sol
            .coefficients
            .iter()
            .zip(&qr_sol.coefficients)
            .zip(&true_beta)
        {
            assert!(
                (s_c.value() - exact).abs() < coeff_tol,
                "SVD error at cond={cond}: {} vs {exact}",
                s_c.value()
            );
            assert!(
                (q_c.value() - exact).abs() < coeff_tol,
                "QR error at cond={cond}: {} vs {exact}",
                q_c.value()
            );
            assert!(
                (s_c.value() - q_c.value()).abs() < coeff_tol,
                "QR vs SVD mismatch at cond={cond}"
            );
            for v in &vars {
                assert!(
                    (s_c.derivative(v) - q_c.derivative(v)).abs() < deriv_tol,
                    "Dual sensitivity mismatch at cond={cond}"
                );
            }
        }
    }

    // Rank-deficient matrix: both SVD and column-pivoted QR must explicitly reject!
    let rank_def = Matrix::from_rows(vec![
        vec![1.0, 2.0, 3.0],
        vec![2.0, 4.0, 6.0],
        vec![0.5, 1.0, 2.5],
        vec![1.5, 3.0, 5.5],
    ])?;
    let rhs = [1.0_f64, 2.0, 1.2, 3.2];
    assert!(least_squares_svd(&rank_def, &rhs).is_err());
    assert!(least_squares_qr(&rank_def, &rhs).is_err());

    Ok(())
}
