//! Known-answer checks for first- and second-order forward-mode arithmetic.

use tenorquant_core::{Dual, Dual2, Result, VariableId};

fn assert_close(actual: f64, expected: f64) {
    let tolerance = 1e-12 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected:.16e}, found {actual:.16e}"
    );
}

#[test]
fn dual_multiplication_applies_the_product_rule() -> Result<()> {
    let x_id = VariableId::new("x")?;
    let y_id = VariableId::new("y")?;
    let x = Dual::variable(x_id.clone(), 2.0);
    let y = Dual::variable(y_id.clone(), 3.0);

    let product = x * y;

    assert_close(product.value(), 6.0);
    assert_close(product.derivative(&x_id), 3.0);
    assert_close(product.derivative(&y_id), 2.0);
    Ok(())
}

#[test]
fn dual_exponential_propagates_the_chain_rule() -> Result<()> {
    let x_id = VariableId::new("x")?;
    let x = Dual::variable(x_id.clone(), 0.2);

    let exponential = x.exp();

    assert_close(exponential.value(), 0.2_f64.exp());
    assert_close(exponential.derivative(&x_id), 0.2_f64.exp());
    Ok(())
}

#[test]
fn dual2_multiplication_applies_the_second_order_product_rule() -> Result<()> {
    let x_id = VariableId::new("x")?;
    let y_id = VariableId::new("y")?;
    let x = Dual2::variable(x_id.clone(), 2.0);
    let y = Dual2::variable(y_id.clone(), 3.0);

    let product = x * y;

    assert_close(product.value(), 6.0);
    assert_close(product.derivative(&x_id), 3.0);
    assert_close(product.derivative(&y_id), 2.0);
    assert_close(product.second_derivative(&x_id, &y_id), 1.0);
    assert_close(product.second_derivative(&y_id, &x_id), 1.0);
    assert_close(product.second_derivative(&x_id, &x_id), 0.0);
    Ok(())
}

#[test]
fn dual2_exponential_propagates_gradient_and_hessian() -> Result<()> {
    let x_id = VariableId::new("x")?;
    let x = Dual2::variable(x_id.clone(), 0.2);

    let exponential = x.exp();

    assert_close(exponential.value(), 0.2_f64.exp());
    assert_close(exponential.derivative(&x_id), 0.2_f64.exp());
    assert_close(exponential.second_derivative(&x_id, &x_id), 0.2_f64.exp());
    Ok(())
}

#[test]
fn dual2_exponential_handles_mixed_variable_pairs() -> Result<()> {
    let x_id = VariableId::new("x")?;
    let y_id = VariableId::new("y")?;
    let x = Dual2::variable(x_id.clone(), 0.2);
    let y = Dual2::variable(y_id.clone(), -0.1);

    let exponential = (x + y).exp();

    assert_close(exponential.value(), 0.1_f64.exp());
    assert_close(exponential.second_derivative(&x_id, &x_id), 0.1_f64.exp());
    assert_close(exponential.second_derivative(&x_id, &y_id), 0.1_f64.exp());
    assert_close(exponential.second_derivative(&y_id, &y_id), 0.1_f64.exp());
    Ok(())
}

#[test]
fn variable_identifiers_reject_empty_and_uncanonical_text() {
    assert!(VariableId::new("").is_err());
    assert!(VariableId::new("   ").is_err());
    assert!(VariableId::new(" rate").is_err());
    assert!(VariableId::new("rate ").is_err());
    assert!(VariableId::new("USD.SOFR").is_ok());
}
