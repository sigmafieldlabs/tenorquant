//! Elementary scalar identities and finite-difference verification.

use tenorquant_core::{Dual, Dual2, Result, VariableId};

fn assert_close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance * expected.abs().max(1.0),
        "expected {expected:.16e}, found {actual:.16e}"
    );
}

#[test]
fn logarithm_sqrt_and_power_match_hand_derivatives() -> Result<()> {
    let id = VariableId::new("x")?;
    let x = 1.7;
    let logarithm = Dual2::variable(id.clone(), x).ln()?;
    assert_close(logarithm.derivative(&id), 1.0 / x, 1e-12);
    assert_close(logarithm.second_derivative(&id, &id), -1.0 / (x * x), 1e-12);

    let root = Dual2::variable(id.clone(), x).sqrt()?;
    assert_close(root.derivative(&id), 0.5 / x.sqrt(), 1e-12);
    assert_close(root.second_derivative(&id, &id), -0.25 / x.powf(1.5), 1e-12);

    let power = Dual2::variable(id.clone(), x).powf(2.3)?;
    assert_close(power.derivative(&id), 2.3 * x.powf(1.3), 1e-12);
    assert_close(
        power.second_derivative(&id, &id),
        2.3 * 1.3 * x.powf(0.3),
        1e-12,
    );
    Ok(())
}

#[test]
fn quotient_derivatives_cover_first_and_second_order() -> Result<()> {
    let x_id = VariableId::new("x")?;
    let y_id = VariableId::new("y")?;
    let x = Dual2::variable(x_id.clone(), 3.0);
    let y_id_for_value = y_id.clone();
    let y = Dual2::variable(y_id_for_value, 2.0);
    let quotient = x / y;
    assert_close(quotient.derivative(&y_id), -3.0 / 4.0, 1e-12);
    assert_close(quotient.second_derivative(&y_id, &y_id), 6.0 / 8.0, 1e-12);
    assert_close(quotient.second_derivative(&x_id, &y_id), -0.25, 1e-12);
    Ok(())
}

#[test]
fn normal_functions_match_central_finite_differences() -> Result<()> {
    let id = VariableId::new("x")?;
    let x = 0.7;
    let bump = 1e-5;
    let cdf = Dual::variable(id.clone(), x).normal_cdf();
    let expected = (normal_cdf(x + bump) - normal_cdf(x - bump)) / (2.0 * bump);
    assert_close(cdf.derivative(&id), expected, 1e-8);

    let cdf2 = Dual2::variable(id.clone(), x).normal_cdf();
    let first = (normal_cdf(x + bump) - normal_cdf(x - bump)) / (2.0 * bump);
    let second =
        (normal_cdf(x + bump) - 2.0 * normal_cdf(x) + normal_cdf(x - bump)) / (bump * bump);
    assert_close(cdf2.derivative(&id), first, 1e-8);
    assert_close(cdf2.second_derivative(&id, &id), second, 1e-5);

    let pdf = Dual2::variable(id.clone(), x).normal_pdf();
    assert_close(pdf.derivative(&id), -x * normal_pdf(x), 1e-10);
    assert_close(
        pdf.second_derivative(&id, &id),
        (x * x - 1.0) * normal_pdf(x),
        1e-10,
    );
    Ok(())
}

#[test]
fn error_function_and_absolute_value_have_documented_derivatives() -> Result<()> {
    let id = VariableId::new("x")?;
    let erf = Dual2::variable(id.clone(), 0.4).erf();
    let first = 2.0 / std::f64::consts::PI.sqrt() * (-0.4_f64 * 0.4).exp();
    assert_close(erf.derivative(&id), first, 1e-12);
    assert_close(erf.second_derivative(&id, &id), -0.8 * first, 1e-12);
    let absolute = Dual2::variable(id.clone(), 0.0).abs();
    assert_eq!(absolute.derivative(&id), 0.0);
    assert_eq!(absolute.second_derivative(&id, &id), 0.0);
    assert!(Dual::constant(-1.0).ln().is_err());
    assert!(Dual2::constant(-1.0).sqrt().is_err());
    Ok(())
}

fn normal_pdf(value: f64) -> f64 {
    (-0.5 * value * value).exp() / std::f64::consts::TAU.sqrt()
}

fn normal_cdf(value: f64) -> f64 {
    0.5 * (1.0 + libm::erf(value / std::f64::consts::SQRT_2))
}
