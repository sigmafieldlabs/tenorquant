//! Quote delta, gamma, and independent bump-and-revalue validation.

use std::collections::BTreeMap;

use tenorquant_core::{Dual, Dual2, Matrix, ResidualScalar, VariableId};
use tenorquant_data::{MarketSnapshot, QuoteKey};
use tenorquant_market::{
    ChainSolveResult, Error, MarketContext, Result, SolveResult, SolverProgram, SolverStage,
    solve_chain,
};
use tenorquant_pricing::Priceable;

/// The unit and sign convention of a risk result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskUnit {
    /// PV change for a +1 bp quote move.
    PvPerBasisPoint,
    /// PV change for a +1 bp squared move.
    PvPerBasisPointSquared,
}

/// A quote-keyed first-order sensitivity vector.
#[derive(Debug, Clone, PartialEq)]
pub struct RiskVector {
    /// Risk unit and sign convention.
    pub unit: RiskUnit,
    /// Sensitivities in canonical quote order.
    pub values: BTreeMap<QuoteKey, f64>,
}

impl RiskVector {
    /// Returns a quote's sensitivity, or zero when absent.
    pub fn get(&self, key: &QuoteKey) -> f64 {
        self.values.get(key).copied().unwrap_or(0.0)
    }
}

/// A quote-keyed second-order sensitivity matrix.
#[derive(Debug, Clone, PartialEq)]
pub struct RiskMatrix {
    /// Risk unit and sign convention.
    pub unit: RiskUnit,
    /// Sensitivities in canonical quote-pair order.
    pub values: BTreeMap<(QuoteKey, QuoteKey), f64>,
}

impl RiskMatrix {
    /// Returns a quote-pair sensitivity, or zero when absent.
    pub fn get(&self, first: &QuoteKey, second: &QuoteKey) -> f64 {
        self.values
            .get(&(first.clone(), second.clone()))
            .copied()
            .unwrap_or(0.0)
    }
}

/// Computes quote delta as `∂PV/∂p × ∂p/∂q`.
///
/// # Errors
///
/// Propagates pricing and matrix errors.
pub fn delta<P: Priceable>(
    instrument: &P,
    solved: &SolveResult<Dual>,
    context: &MarketContext,
) -> Result<RiskVector> {
    let pv = instrument.price(&solved.market, context)?;
    let mut gradient = vec![0.0; solved.variables.len()];
    for (index, variable) in solved.variables.iter().enumerate() {
        *gradient.get_mut(index).ok_or_else(index_error)? = pv.pv().derivative(variable);
    }
    let sensitivity = vector_times_matrix(&gradient, &solved.parameter_sensitivity)?;
    let values = solved
        .quote_keys
        .iter()
        .zip(sensitivity)
        .map(|(key, value)| (key.clone(), value * 1e-4))
        .collect();
    Ok(RiskVector {
        unit: RiskUnit::PvPerBasisPoint,
        values,
    })
}

/// Computes quote delta through every dependent stage of a calibration chain.
///
/// # Errors
///
/// Propagates pricing and matrix errors.
pub fn chain_delta<P: Priceable>(
    instrument: &P,
    solved: &ChainSolveResult<Dual>,
    context: &MarketContext,
) -> Result<RiskVector> {
    let pv = instrument.price(&solved.market, context)?;
    let mut gradient = vec![0.0; solved.variables.len()];
    for (index, variable) in solved.variables.iter().enumerate() {
        *gradient.get_mut(index).ok_or_else(index_error)? = pv.pv().derivative(variable);
    }
    let sensitivity = vector_times_matrix(&gradient, &solved.parameter_sensitivity)?;
    let values = solved
        .quote_keys
        .iter()
        .zip(sensitivity)
        .map(|(key, value)| (key.clone(), value * 1e-4))
        .collect();
    Ok(RiskVector {
        unit: RiskUnit::PvPerBasisPoint,
        values,
    })
}

/// Computes full-chain quote gamma, including mixed cross-stage implicit curvature.
///
/// The direct parameter Hessian is composed with the chain Jacobian and every parameter's global
/// quote Hessian. Unlike applying [`gamma`] to only the final stage, this includes parent–parent,
/// parent–own, own–own, and incoming parent-Hessian terms from every ordered solver stage.
///
/// # Errors
///
/// Returns an error if second-order chain data is absent and propagates pricing or matrix errors.
pub fn chain_gamma<P: Priceable>(
    instrument: &P,
    solved: &ChainSolveResult<Dual2>,
    context: &MarketContext,
) -> Result<RiskMatrix> {
    let parameter_hessians = solved.parameter_hessians.as_ref().ok_or_else(|| {
        Error::InvalidSpecification("Dual2 chain solve did not return parameter Hessians".into())
    })?;
    if parameter_hessians.len() != solved.variables.len() {
        return Err(index_error());
    }
    let pv = instrument.price(&solved.market, context)?;
    let mat = chained_quote_hessian_matrix(
        pv.pv(),
        &solved.variables,
        &solved.parameter_sensitivity,
        parameter_hessians,
    )?;
    let mut result = BTreeMap::new();
    for (first_index, first_key) in solved.quote_keys.iter().enumerate() {
        for (second_index, second_key) in solved.quote_keys.iter().enumerate() {
            let value = mat.get(first_index, second_index)?;
            result.insert((first_key.clone(), second_key.clone()), value * 1e-8);
        }
    }
    Ok(RiskMatrix {
        unit: RiskUnit::PvPerBasisPointSquared,
        values: result,
    })
}

/// Computes quote gamma with solver-aware second-order implicit terms.
///
/// # Errors
///
/// Propagates pricing, Hessian, and matrix errors.
pub fn gamma<P: Priceable>(
    instrument: &P,
    solved: &SolveResult<Dual2>,
    context: &MarketContext,
) -> Result<RiskMatrix> {
    let hessians = solved
        .model_hessians
        .as_ref()
        .ok_or_else(|| Error::InvalidSpecification("Dual2 solve did not return Hessians".into()))?;
    let pv = instrument.price(&solved.market, context)?;
    let mut result = BTreeMap::new();
    for (first_index, first_key) in solved.quote_keys.iter().enumerate() {
        for (second_index, second_key) in solved.quote_keys.iter().enumerate() {
            let value = quote_second_derivative(
                pv.pv(),
                &solved.variables,
                &solved.parameter_sensitivity,
                hessians,
                first_index,
                second_index,
            )?;
            result.insert((first_key.clone(), second_key.clone()), value * 1e-8);
        }
    }
    Ok(RiskMatrix {
        unit: RiskUnit::PvPerBasisPointSquared,
        values: result,
    })
}

pub(crate) fn quote_second_derivative<T: ResidualScalar>(
    value: &T,
    variables: &[VariableId],
    parameter_sensitivity: &Matrix,
    model_hessians: &[Matrix],
    first_index: usize,
    second_index: usize,
) -> Result<f64> {
    let first = sensitivity_column(parameter_sensitivity, first_index)?;
    let second = sensitivity_column(parameter_sensitivity, second_index)?;
    let dimensions = variables.len();
    let mut quadratic = vec![0.0; dimensions];
    for (index, hessian) in model_hessians.iter().enumerate() {
        let value = quadratic_form(hessian, &first, &second)?;
        *quadratic.get_mut(index).ok_or_else(index_error)? = value;
    }
    let implicit_vector = matrix_times_vector(parameter_sensitivity, &quadratic)?;
    let implicit = -pv_gradient(value, variables)
        .iter()
        .zip(implicit_vector)
        .map(|(left, right)| left * right)
        .sum::<f64>();
    let mut direct = 0.0;
    for row in 0..dimensions {
        for column in 0..dimensions {
            let first_param = first.get(row).ok_or_else(index_error)?;
            let second_param = second.get(column).ok_or_else(index_error)?;
            direct += first_param
                * value.second_derivative(&variables[row], &variables[column])
                * second_param;
        }
    }
    Ok(direct + implicit)
}

pub(crate) fn chained_quote_hessian_matrix<T: ResidualScalar>(
    value: &T,
    variables: &[VariableId],
    parameter_sensitivity: &Matrix,
    parameter_hessians: &[Matrix],
) -> Result<Matrix> {
    let n_vars = variables.len();
    let n_quotes = parameter_sensitivity.columns();
    if parameter_hessians.len() != n_vars || parameter_sensitivity.rows() != n_vars {
        return Err(index_error());
    }
    let mut grad = Vec::with_capacity(n_vars);
    let mut h_vals = Vec::with_capacity(n_vars * n_vars);
    for (row, variable) in variables.iter().enumerate() {
        grad.push(value.derivative(variable));
        for other in variables {
            h_vals.push(value.second_derivative(variable, other));
        }
        let ph = parameter_hessians.get(row).ok_or_else(index_error)?;
        if ph.rows() != n_quotes || ph.columns() != n_quotes {
            return Err(index_error());
        }
    }
    let h_mat = Matrix::new(n_vars, n_vars, h_vals)?;
    let mut total = parameter_sensitivity
        .transpose()
        .try_mul(&h_mat)?
        .try_mul(parameter_sensitivity)?;
    for (row, &g_r) in grad.iter().enumerate() {
        if g_r == 0.0 {
            continue;
        }
        let ph = parameter_hessians.get(row).ok_or_else(index_error)?;
        for qi in 0..n_quotes {
            for qj in 0..n_quotes {
                total.set(qi, qj, total.get(qi, qj)? + g_r * ph.get(qi, qj)?)?;
            }
        }
    }
    Ok(total)
}

/// Computes independent central-difference quote delta with full re-solves.
///
/// # Errors
///
/// Propagates snapshot, solve, and pricing errors.
pub fn bump_and_revalue_delta<P: Priceable>(
    instrument: &P,
    program: &SolverProgram<Dual>,
    snapshot: &MarketSnapshot,
    context: &MarketContext,
    bump: f64,
) -> Result<RiskVector> {
    let mut values = BTreeMap::new();
    for key in program.required_quotes() {
        let up = bumped_snapshot(snapshot, &key, bump)?;
        let down = bumped_snapshot(snapshot, &key, -bump)?;
        let up_price = bump_price(instrument, program, &up, context, bump)?;
        let down_price = bump_price(instrument, program, &down, context, bump)?;
        values.insert(key, (up_price - down_price) / 2.0);
    }
    Ok(RiskVector {
        unit: RiskUnit::PvPerBasisPoint,
        values,
    })
}

/// Computes independent central-difference quote delta with full chain re-solves.
///
/// # Errors
///
/// Propagates snapshot, chain solve, and pricing errors.
pub fn bump_and_revalue_chain_delta<P: Priceable>(
    instrument: &P,
    stages: &[SolverStage<Dual>],
    context: &MarketContext,
    bump: f64,
) -> Result<RiskVector> {
    if !bump.is_finite() || bump <= 0.0 {
        return Err(Error::InvalidSpecification(
            "risk bump must be positive and finite".into(),
        ));
    }
    let mut keys = std::collections::BTreeSet::new();
    for stage in stages {
        keys.extend(stage.program.required_quotes());
    }
    let mut values = BTreeMap::new();
    for key in keys {
        let up = bumped_stages(stages, &key, bump)?;
        let down = bumped_stages(stages, &key, -bump)?;
        let up_price = chain_bump_price(instrument, &up, context)?;
        let down_price = chain_bump_price(instrument, &down, context)?;
        values.insert(key, (up_price - down_price) / 2.0);
    }
    Ok(RiskVector {
        unit: RiskUnit::PvPerBasisPoint,
        values,
    })
}

fn bumped_stages<T: ResidualScalar>(
    stages: &[SolverStage<T>],
    key: &QuoteKey,
    bump: f64,
) -> Result<Vec<SolverStage<T>>> {
    let mut result = stages.to_vec();
    let mut found = false;
    for stage in &mut result {
        if stage.program.required_quotes().contains(key) {
            stage.snapshot = bumped_snapshot(&stage.snapshot, key, bump)?;
            found = true;
        }
    }
    if !found {
        return Err(Error::MissingData(format!("quote {key}")));
    }
    Ok(result)
}

fn chain_bump_price<P: Priceable, T: ResidualScalar>(
    instrument: &P,
    stages: &[SolverStage<T>],
    context: &MarketContext,
) -> Result<f64> {
    let solved = solve_chain(stages, context)?;
    Ok(instrument.price(&solved.market, context)?.pv().value())
}

/// Computes independent central second differences with full re-solves.
///
/// # Errors
///
/// Propagates snapshot, solve, and pricing errors.
pub fn bump_and_revalue_gamma<P: Priceable>(
    instrument: &P,
    program: &SolverProgram<Dual2>,
    snapshot: &MarketSnapshot,
    context: &MarketContext,
    bump: f64,
) -> Result<RiskMatrix> {
    let base = bump_price(instrument, program, snapshot, context, bump)?;
    let mut values = BTreeMap::new();
    let keys: Vec<QuoteKey> = program.required_quotes().into_iter().collect();
    for (first_index, first) in keys.iter().enumerate() {
        let first_up = bumped_snapshot(snapshot, first, bump)?;
        let first_down = bumped_snapshot(snapshot, first, -bump)?;
        for (second_index, second) in keys.iter().enumerate() {
            if first_index == second_index {
                let up_price = bump_price(instrument, program, &first_up, context, bump)?;
                let down_price = bump_price(instrument, program, &first_down, context, bump)?;
                values.insert(
                    (first.clone(), second.clone()),
                    (up_price + down_price - 2.0 * base) / (bump * bump) * 1e-8,
                );
                continue;
            }
            let up_up = bumped_snapshot(&first_up, second, bump)?;
            let up_down = bumped_snapshot(&first_up, second, -bump)?;
            let down_up = bumped_snapshot(&first_down, second, bump)?;
            let down_down = bumped_snapshot(&first_down, second, -bump)?;
            let both_up = bump_price(instrument, program, &up_up, context, bump)?;
            let first_up_second_down = bump_price(instrument, program, &up_down, context, bump)?;
            let first_down_second_up = bump_price(instrument, program, &down_up, context, bump)?;
            let both_down = bump_price(instrument, program, &down_down, context, bump)?;
            let mixed = (both_up - first_up_second_down - first_down_second_up + both_down)
                / (4.0 * bump * bump)
                * 1e-8;
            values.insert((first.clone(), second.clone()), mixed);
        }
    }
    Ok(RiskMatrix {
        unit: RiskUnit::PvPerBasisPointSquared,
        values: result_values(values),
    })
}

/// Computes independent diagonal and mixed second differences with full chain re-solves.
///
/// # Errors
///
/// Returns an error for an invalid bump, missing quote, chain failure, or pricing failure.
pub fn bump_and_revalue_chain_gamma<P: Priceable>(
    instrument: &P,
    stages: &[SolverStage<Dual2>],
    context: &MarketContext,
    bump: f64,
) -> Result<RiskMatrix> {
    if !bump.is_finite() || bump <= 0.0 {
        return Err(Error::InvalidSpecification(
            "risk bump must be positive and finite".into(),
        ));
    }
    let base = chain_bump_price(instrument, stages, context)?;
    let keys: Vec<QuoteKey> = stages
        .iter()
        .flat_map(|stage| stage.program.required_quotes())
        .collect();
    let mut values = BTreeMap::new();
    for (first_index, first) in keys.iter().enumerate() {
        let first_up = bumped_stages(stages, first, bump)?;
        let first_down = bumped_stages(stages, first, -bump)?;
        for (second_index, second) in keys.iter().enumerate() {
            if first_index == second_index {
                let up = chain_bump_price(instrument, &first_up, context)?;
                let down = chain_bump_price(instrument, &first_down, context)?;
                values.insert(
                    (first.clone(), second.clone()),
                    (up + down - 2.0 * base) / (bump * bump) * 1e-8,
                );
                continue;
            }
            let up_up = bumped_stages(&first_up, second, bump)?;
            let up_down = bumped_stages(&first_up, second, -bump)?;
            let down_up = bumped_stages(&first_down, second, bump)?;
            let down_down = bumped_stages(&first_down, second, -bump)?;
            let both_up = chain_bump_price(instrument, &up_up, context)?;
            let first_up_second_down = chain_bump_price(instrument, &up_down, context)?;
            let first_down_second_up = chain_bump_price(instrument, &down_up, context)?;
            let both_down = chain_bump_price(instrument, &down_down, context)?;
            let mixed = (both_up - first_up_second_down - first_down_second_up + both_down)
                / (4.0 * bump * bump)
                * 1e-8;
            values.insert((first.clone(), second.clone()), mixed);
        }
    }
    Ok(RiskMatrix {
        unit: RiskUnit::PvPerBasisPointSquared,
        values,
    })
}

fn result_values(
    values: BTreeMap<(QuoteKey, QuoteKey), f64>,
) -> BTreeMap<(QuoteKey, QuoteKey), f64> {
    values
}

fn bump_price<P: Priceable, T: ResidualScalar>(
    instrument: &P,
    program: &SolverProgram<T>,
    snapshot: &MarketSnapshot,
    context: &MarketContext,
    _bump: f64,
) -> Result<f64> {
    let solved = tenorquant_market::solve(program.clone(), snapshot, context)?;
    Ok(instrument.price(&solved.market, context)?.pv().value())
}

fn bumped_snapshot(snapshot: &MarketSnapshot, key: &QuoteKey, bump: f64) -> Result<MarketSnapshot> {
    let mut document = snapshot.document();
    let mut found = false;
    for entry in &mut document.quotes {
        if &entry.key == key {
            entry.quote.value += bump;
            found = true;
        }
    }
    if !found {
        return Err(Error::MissingData(format!("quote {key}")));
    }
    document.hash.clear();
    let text = serde_json::to_string(&document)
        .map_err(|error| Error::InvalidSpecification(error.to_string()))?;
    MarketSnapshot::from_json(&text).map_err(Into::into)
}

fn pv_gradient<T: ResidualScalar>(value: &T, variables: &[VariableId]) -> Vec<f64> {
    variables
        .iter()
        .map(|variable| value.derivative(variable))
        .collect()
}

fn matrix_times_vector(matrix: &Matrix, vector: &[f64]) -> Result<Vec<f64>> {
    if matrix.columns() != vector.len() {
        return Err(index_error());
    }
    let mut result = vec![0.0; matrix.rows()];
    for (row, value) in result.iter_mut().enumerate() {
        for (column, input) in vector.iter().enumerate() {
            *value += matrix.get(row, column)? * input;
        }
    }
    Ok(result)
}

fn vector_times_matrix(vector: &[f64], matrix: &Matrix) -> Result<Vec<f64>> {
    if vector.len() != matrix.rows() {
        return Err(index_error());
    }
    let mut result = vec![0.0; matrix.columns()];
    for (column, value) in result.iter_mut().enumerate() {
        for (row, input) in vector.iter().enumerate() {
            *value += input * matrix.get(row, column)?;
        }
    }
    Ok(result)
}

fn sensitivity_column(matrix: &Matrix, index: usize) -> Result<Vec<f64>> {
    let mut result = Vec::new();
    for row in 0..matrix.rows() {
        result.push(matrix.get(row, index)?);
    }
    Ok(result)
}

fn quadratic_form(matrix: &Matrix, first: &[f64], second: &[f64]) -> Result<f64> {
    let mut result = 0.0;
    for (row, left) in first.iter().enumerate() {
        for (column, right) in second.iter().enumerate() {
            result += left * matrix.get(row, column)? * right;
        }
    }
    Ok(result)
}

fn index_error() -> Error {
    Error::InvalidSpecification("risk vector or matrix dimension is inconsistent".into())
}

/// Filters a [`RiskVector`] to retain only quotes matching `measure` (`AN01`).
pub fn filter_risk_by_measure(risk: &RiskVector, measure: tenorquant_data::Measure) -> RiskVector {
    let values = risk
        .values
        .iter()
        .filter(|(k, _)| k.measure == measure)
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    RiskVector {
        unit: risk.unit,
        values,
    }
}

/// Aggregates parallel `+1 bp` sensitivity across all template quotes in `risk` whose convention
/// identifier starts with `convention_prefix` (e.g. `"EQ.DIV|"`, `"EQ.BORROW|"`, `"COMMOD.BASIS|"`).
pub fn parallel_convention_sensitivity(risk: &RiskVector, convention_prefix: &str) -> f64 {
    risk.values
        .iter()
        .filter(|(k, _)| match &k.instrument {
            tenorquant_data::InstrumentKey::Template(tpl) => {
                tpl.convention.as_str().starts_with(convention_prefix)
            }
            tenorquant_data::InstrumentKey::Security(sec) => {
                sec.as_str().starts_with(convention_prefix)
            }
        })
        .map(|(_, v)| *v)
        .sum()
}
