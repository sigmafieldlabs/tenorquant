//! Known-answer tests for dense systems, roots, and least squares.

use tenorquant_core::{
    Dual, Error, LeastSquaresMethod, OptimiserOptions, Result, VariableId, brent, least_squares,
    newton, solve_dense,
};

fn assert_close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected:.16e}, found {actual:.16e}"
    );
}

#[test]
fn dense_system_uses_deterministic_pivoting() -> Result<()> {
    let solution = solve_dense(
        vec![
            vec![0.0, 2.0, 1.0],
            vec![1.0, -2.0, -3.0],
            vec![2.0, 3.0, 1.0],
        ],
        vec![4.0, -6.0, 7.0],
    )?;
    assert_close(
        solution
            .first()
            .copied()
            .ok_or_else(|| Error::Solver("missing solution".into()))?,
        6.0 / 7.0,
        1e-12,
    );
    assert_close(
        solution
            .get(1)
            .copied()
            .ok_or_else(|| Error::Solver("missing solution".into()))?,
        9.0 / 7.0,
        1e-12,
    );
    assert_close(
        solution
            .get(2)
            .copied()
            .ok_or_else(|| Error::Solver("missing solution".into()))?,
        10.0 / 7.0,
        1e-12,
    );
    assert!(solve_dense(vec![vec![0.0]], vec![1.0]).is_err());
    Ok(())
}

#[test]
fn brent_and_newton_find_square_root_of_two() -> Result<()> {
    let brent_root = brent(0.0, 2.0, 1e-12, 100, |value| Ok(value * value - 2.0))?;
    assert_close(brent_root.root, std::f64::consts::SQRT_2, 1e-10);
    let newton_root = newton(1.0, VariableId::new("x")?, 1e-12, 100, |value| {
        Ok(value.clone() * value - Dual::constant(2.0))
    })?;
    assert_close(newton_root.root, std::f64::consts::SQRT_2, 1e-10);
    assert!(brent(0.0, 1.0, 1e-12, 10, |value| Ok(value * value + 1.0)).is_err());
    Ok(())
}

#[test]
fn every_least_squares_method_solves_a_linear_problem() -> Result<()> {
    let variables = vec![VariableId::new("x")?, VariableId::new("y")?];
    for method in [
        LeastSquaresMethod::GradientDescent,
        LeastSquaresMethod::GaussNewton,
        LeastSquaresMethod::LevenbergMarquardt,
    ] {
        let variables_for_call = variables.clone();
        let result = least_squares(
            method,
            &[0.0, 0.0],
            &variables,
            OptimiserOptions {
                max_iterations: 500,
                tolerance: 1e-10,
                initial_damping: 1e-3,
            },
            move |parameters| {
                let x = Dual::variable(variables_for_call[0].clone(), parameters[0]);
                let y = Dual::variable(variables_for_call[1].clone(), parameters[1]);
                Ok(vec![
                    x.clone() + y.clone() - Dual::constant(3.0),
                    x - y - Dual::constant(1.0),
                ])
            },
        )?;
        assert_close(result.parameters[0], 2.0, 1e-7);
        assert_close(result.parameters[1], 1.0, 1e-7);
    }
    Ok(())
}

#[test]
fn levenberg_marquardt_solves_rosenbrock() -> Result<()> {
    let variables = vec![VariableId::new("x")?, VariableId::new("y")?];
    let variables_for_call = variables.clone();
    let result = least_squares(
        LeastSquaresMethod::LevenbergMarquardt,
        &[-1.2, 1.0],
        &variables,
        OptimiserOptions {
            max_iterations: 1_000,
            tolerance: 1e-9,
            initial_damping: 1e-2,
        },
        move |parameters| {
            let x = Dual::variable(variables_for_call[0].clone(), parameters[0]);
            let y = Dual::variable(variables_for_call[1].clone(), parameters[1]);
            Ok(vec![
                Dual::constant(1.0) - x.clone(),
                (y - x.clone() * x) * Dual::constant(10.0),
            ])
        },
    )?;
    assert_close(result.parameters[0], 1.0, 1e-6);
    assert_close(result.parameters[1], 1.0, 1e-6);
    Ok(())
}
