//! Interpolation node, shape, derivative, and exactness tests.

use tenorquant_core::{BSpline, Dual, Error, Extrapolation, Interpolation, Result, VariableId};

fn assert_close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance * expected.abs().max(1.0),
        "expected {expected:.16e}, found {actual:.16e}"
    );
}

#[test]
fn linear_interpolation_reproduces_nodes_and_dual_slope() -> Result<()> {
    let id = VariableId::new("right_node")?;
    let curve = Interpolation::linear(
        vec![0.0, 2.0],
        vec![Dual::constant(1.0), Dual::variable(id.clone(), 3.0)],
        Extrapolation::Error,
    )?;
    let value = curve.value(1.0)?;
    assert_close(value.value(), 2.0, 1e-12);
    assert_close(value.derivative(&id), 0.5, 1e-12);
    assert!(curve.value(3.0).is_err());
    Ok(())
}

#[test]
fn discount_interpolators_reproduce_nodes_and_positive_values() -> Result<()> {
    let x = vec![0.0, 1.0, 2.0, 5.0];
    let df = vec![1.0, 0.97, 0.94, 0.85];
    let log_linear = Interpolation::log_linear(x.clone(), df.clone(), Extrapolation::FlatForward)?;
    let zero = Interpolation::linear_zero_rate(x.clone(), df.clone(), Extrapolation::FlatForward)?;
    let flat = Interpolation::flat_forward(x.clone(), df.clone(), Extrapolation::FlatForward)?;
    let monotone = Interpolation::monotone_convex(x.clone(), df, Extrapolation::FlatForward)?;
    for (index, time) in x.iter().enumerate() {
        let expected = [1.0, 0.97, 0.94, 0.85]
            .get(index)
            .copied()
            .ok_or_else(|| Error::InvalidInput("test node is missing".into()))?;
        assert_close(log_linear.value(*time)?, expected, 1e-12);
        assert_close(zero.value(*time)?, expected, 1e-12);
        assert_close(flat.value(*time)?, expected, 1e-12);
        assert_close(monotone.value(*time)?, expected, 1e-12);
    }
    for curve in [log_linear, zero, flat, monotone] {
        let value = curve.value(1.4)?;
        assert!(value > 0.0, "negative discount factor {value}");
        assert!(curve.value(6.0)? > 0.0);
    }
    Ok(())
}

#[test]
fn monotone_convex_derivatives_match_finite_differences() -> Result<()> {
    let id = VariableId::new("two_year_df")?;
    let build = |middle: Dual| -> Result<Interpolation<Dual>> {
        Interpolation::monotone_convex(
            vec![0.0, 1.0, 2.0, 5.0],
            vec![
                Dual::constant(1.0),
                Dual::constant(0.97),
                middle,
                Dual::constant(0.85),
            ],
            Extrapolation::Error,
        )
    };
    let curve = build(Dual::variable(id.clone(), 0.94))?;
    let value = curve.value(1.4)?;
    let bump = 1e-6;
    let up = build(Dual::constant(0.94 + bump))?.value(1.4)?.value();
    let down = build(Dual::constant(0.94 - bump))?.value(1.4)?.value();
    let expected = (up - down) / (2.0 * bump);
    assert_close(value.derivative(&id), expected, 1e-5);
    Ok(())
}

#[test]
fn natural_and_clamped_cubic_splines_reproduce_nodes() -> Result<()> {
    let x = vec![0.0, 1.0, 2.0, 4.0];
    let y = vec![0.0, 1.0, 4.0, 16.0];
    let natural = Interpolation::natural_cubic(x.clone(), y.clone(), Extrapolation::Error)?;
    let clamped = Interpolation::clamped_cubic(x.clone(), y, 0.0, 8.0, Extrapolation::Error)?;
    for (index, time) in x.iter().enumerate() {
        let expected = [0.0, 1.0, 4.0, 16.0]
            .get(index)
            .copied()
            .ok_or_else(|| Error::InvalidInput("test node is missing".into()))?;
        assert_close(natural.value(*time)?, expected, 1e-10);
        assert_close(clamped.value(*time)?, expected, 1e-10);
    }
    Ok(())
}

#[test]
fn clamped_spline_of_a_line_is_that_line() -> Result<()> {
    let spline = Interpolation::clamped_cubic(
        vec![0.0, 1.0, 3.0],
        vec![1.0, 3.0, 7.0],
        2.0,
        2.0,
        Extrapolation::Error,
    )?;
    assert_close(spline.value(0.4)?, 1.8, 1e-10);
    assert_close(spline.value(2.0)?, 5.0, 1e-10);
    Ok(())
}

#[test]
fn cubic_b_spline_least_squares_recovers_a_quadratic() -> Result<()> {
    let x = vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
    let y: Vec<f64> = x.iter().map(|value| value * value).collect();
    let spline = BSpline::least_squares(&x, &y, 3, 5)?;
    for value in [0.0, 0.5, 1.5, 2.5, 4.5, 5.0] {
        assert_close(spline.value(value)?, value * value, 1e-8);
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct MonotoneConvexPoint {
    t: f64,
    discount_factor: f64,
    instantaneous_forward: f64,
}

#[derive(serde::Deserialize)]
struct MonotoneConvexCase {
    name: String,
    times: Vec<f64>,
    discount_factors: Vec<f64>,
    points: Vec<MonotoneConvexPoint>,
}

#[derive(serde::Deserialize)]
struct MonotoneConvexFixture {
    cases: Vec<MonotoneConvexCase>,
}

#[test]
fn monotone_convex_matches_independent_hagan_west_and_quantlib_fixture() -> Result<()> {
    let fixture: MonotoneConvexFixture =
        serde_json::from_str(include_str!("data/monotone_convex.json"))
            .map_err(|error| Error::InvalidInput(error.to_string()))?;
    assert_eq!(fixture.cases.len(), 3);
    for case in &fixture.cases {
        let interp = Interpolation::monotone_convex(
            case.times.clone(),
            case.discount_factors.clone(),
            Extrapolation::FlatForward,
        )?;
        for point in &case.points {
            let df = interp.value(point.t)?;
            let fwd = interp.instantaneous_forward(point.t)?;
            assert!(
                (df - point.discount_factor).abs() <= 1e-14,
                "case {} t={} df expected {:.16e}, found {:.16e}",
                case.name,
                point.t,
                point.discount_factor,
                df
            );
            assert!(
                (fwd - point.instantaneous_forward).abs() <= 1e-14,
                "case {} t={} fwd expected {:.16e}, found {:.16e}",
                case.name,
                point.t,
                point.instantaneous_forward,
                fwd
            );
        }
    }
    Ok(())
}

#[test]
fn monotone_convex_dual2_hessians_match_finite_differences_across_zones() -> Result<()> {
    let v1 = VariableId::new("df_1")?;
    let v2 = VariableId::new("df_2")?;
    let times = vec![0.0, 1.0, 2.0, 3.0, 4.5, 6.0];
    let base = [
        1.0,
        (-0.025_f64).exp(),
        (-0.065_f64).exp(),
        (-0.090_f64).exp(),
        (-0.1305_f64).exp(),
        (-0.1980_f64).exp(),
    ];
    let build_dual2 = |d1: tenorquant_core::Dual2, d2: tenorquant_core::Dual2| {
        Interpolation::monotone_convex(
            times.clone(),
            vec![
                tenorquant_core::Dual2::constant(base[0]),
                d1,
                d2,
                tenorquant_core::Dual2::constant(base[3]),
                tenorquant_core::Dual2::constant(base[4]),
                tenorquant_core::Dual2::constant(base[5]),
            ],
            Extrapolation::Error,
        )
    };
    let curve = build_dual2(
        tenorquant_core::Dual2::variable(v1.clone(), base[1]),
        tenorquant_core::Dual2::variable(v2.clone(), base[2]),
    )?;
    let eps = 1e-5;
    let eval_f64 = |x1: f64, x2: f64, q: f64| -> Result<f64> {
        Interpolation::monotone_convex(
            times.clone(),
            vec![base[0], x1, x2, base[3], base[4], base[5]],
            Extrapolation::Error,
        )?
        .value(q)
    };
    for query in [0.4, 1.3, 1.8, 2.6] {
        let val = curve.value(query)?;
        let f_pp = eval_f64(base[1] + eps, base[2] + eps, query)?;
        let f_pm = eval_f64(base[1] + eps, base[2] - eps, query)?;
        let f_mp = eval_f64(base[1] - eps, base[2] + eps, query)?;
        let f_mm = eval_f64(base[1] - eps, base[2] - eps, query)?;
        let fd_cross = (f_pp - f_pm - f_mp + f_mm) / (4.0 * eps * eps);
        assert_close(val.second_derivative(&v1, &v2), fd_cross, 2e-4);
    }
    Ok(())
}

#[test]
fn high_order_b_spline_fit_matches_analytic_polynomial() -> Result<()> {
    let x: Vec<f64> = (0..=20).map(|index| index as f64 / 2.0).collect();
    let polynomial = |value: f64| value * value - 2.0 * value + 3.0;
    let y: Vec<f64> = x.iter().copied().map(polynomial).collect();
    let spline = BSpline::least_squares(&x, &y, 5, 12)?;
    for value in [0.0, 0.25, 1.3, 2.75, 5.5, 8.25, 10.0] {
        assert_close(spline.value(value)?, polynomial(value), 2e-7);
    }
    Ok(())
}
