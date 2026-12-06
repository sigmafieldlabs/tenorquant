//! Small deterministic least-squares optimisers using AD Jacobians.

use crate::{Error, Matrix, ResidualScalar, Result, VariableId, least_squares_svd};

/// The algorithm used by [`least_squares`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeastSquaresMethod {
    /// Backtracked gradient descent.
    GradientDescent,
    /// Gauss–Newton with step backtracking.
    GaussNewton,
    /// Levenberg–Marquardt with adaptive diagonal damping.
    LevenbergMarquardt,
}

/// Options shared by least-squares methods.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OptimiserOptions {
    /// Maximum accepted or rejected trial iterations.
    pub max_iterations: usize,
    /// Step and gradient convergence tolerance.
    pub tolerance: f64,
    /// Initial Levenberg–Marquardt diagonal damping.
    pub initial_damping: f64,
}

impl Default for OptimiserOptions {
    fn default() -> Self {
        Self {
            max_iterations: 200,
            tolerance: 1e-10,
            initial_damping: 1e-3,
        }
    }
}

/// A converged least-squares result.
#[derive(Debug, Clone, PartialEq)]
pub struct OptimisationResult {
    /// The fitted parameters in caller-supplied order.
    pub parameters: Vec<f64>,
    /// Residuals at the fitted parameters.
    pub residuals: Vec<f64>,
    /// The sum of squared residuals.
    pub objective: f64,
    /// Iterations used, including rejected damping trials.
    pub iterations: usize,
}

/// Minimises a vector of AD residuals.
///
/// `residuals` receives ordinary parameter values and returns dual residuals whose independent
/// variables are `variables`. The same function is used for every method.
///
/// # Errors
///
/// Returns an error for inconsistent dimensions, singular normal equations, invalid numerical
/// values, or non-convergence.
pub fn least_squares<T: ResidualScalar, F>(
    method: LeastSquaresMethod,
    initial: &[f64],
    variables: &[VariableId],
    options: OptimiserOptions,
    residuals: F,
) -> Result<OptimisationResult>
where
    F: Fn(&[f64]) -> Result<Vec<T>>,
{
    if initial.is_empty()
        || initial.len() != variables.len()
        || initial.iter().any(|value| !value.is_finite())
        || options.max_iterations == 0
        || !options.tolerance.is_finite()
        || options.tolerance <= 0.0
        || !options.initial_damping.is_finite()
        || options.initial_damping < 0.0
    {
        return Err(Error::Solver(
            "invalid least-squares inputs or options".into(),
        ));
    }
    let mut current = initial.to_vec();
    let mut current_residuals = residuals(&current)?;
    validate_residuals(&current_residuals, variables.len())?;
    let mut objective = objective(&current_residuals)?;
    let mut damping = options.initial_damping;
    for iteration in 1..=options.max_iterations {
        let (jacobian, gradient) = jacobian_and_gradient(&current_residuals, variables)?;
        if norm(&gradient) <= options.tolerance {
            return Ok(result(current, current_residuals, objective, iteration));
        }
        let (candidate, step) = match method {
            LeastSquaresMethod::GradientDescent => {
                let direction: Vec<f64> = gradient.iter().map(|value| -2.0 * value).collect();
                let step = backtracking_step(
                    &current,
                    &direction,
                    options.tolerance,
                    &residuals,
                    objective,
                )?;
                (step.0, step.1)
            }
            LeastSquaresMethod::GaussNewton | LeastSquaresMethod::LevenbergMarquardt => {
                let damping_used = if method == LeastSquaresMethod::LevenbergMarquardt {
                    damping
                } else {
                    0.0
                };
                let direction =
                    least_squares_direction(&jacobian, &current_residuals, damping_used)?;
                let step = backtracking_step(
                    &current,
                    &direction,
                    options.tolerance,
                    &residuals,
                    objective,
                )?;
                (step.0, step.1)
            }
        };
        let (candidate_parameters, candidate_objective, accepted) = candidate;
        let step_norm = norm(&step);
        if accepted {
            current = candidate_parameters;
            current_residuals = residuals(&current)?;
            validate_residuals(&current_residuals, variables.len())?;
            objective = candidate_objective;
            damping = (damping / 3.0).max(1e-12);
            if step_norm <= options.tolerance * (1.0 + norm(&current)) {
                return Ok(result(current, current_residuals, objective, iteration));
            }
        } else if method == LeastSquaresMethod::LevenbergMarquardt {
            damping = (damping * 5.0).max(1e-12);
        } else {
            return Err(Error::NotConverged(
                "no objective-reducing step was found".into(),
            ));
        }
    }
    Err(Error::NotConverged(format!(
        "least-squares method exceeded {} iterations",
        options.max_iterations
    )))
}

type Trial = (Vec<f64>, f64, bool);

fn backtracking_step<T: ResidualScalar, F>(
    current: &[f64],
    direction: &[f64],
    tolerance: f64,
    residuals: &F,
    current_objective: f64,
) -> Result<(Trial, Vec<f64>)>
where
    F: Fn(&[f64]) -> Result<Vec<T>>,
{
    let mut scale = 1.0_f64;
    for _ in 0..30 {
        let step: Vec<f64> = direction.iter().map(|value| value * scale).collect();
        let candidate: Vec<f64> = current
            .iter()
            .zip(&step)
            .map(|(parameter, change)| parameter + change)
            .collect();
        let candidate_residuals = residuals(&candidate)?;
        let candidate_objective = objective(&candidate_residuals)?;
        if candidate_objective < current_objective || candidate_objective <= tolerance {
            return Ok(((candidate, candidate_objective, true), step));
        }
        scale *= 0.5;
    }
    Ok((
        (current.to_vec(), current_objective, false),
        direction.to_vec(),
    ))
}

fn least_squares_direction<T: ResidualScalar>(
    jacobian: &Matrix,
    residuals: &[T],
    damping: f64,
) -> Result<Vec<f64>> {
    let parameters = jacobian.columns();
    let mut rows = Vec::with_capacity(jacobian.rows() + parameters);
    let mut targets = Vec::with_capacity(jacobian.rows() + parameters);
    for row in 0..jacobian.rows() {
        rows.push(
            (0..parameters)
                .map(|column| jacobian.get(row, column))
                .collect::<Result<_>>()?,
        );
        targets.push(-residuals.get(row).ok_or_else(solver_error)?.value());
    }
    if damping > 0.0 {
        for column in 0..parameters {
            let mut squared_norm = 0.0;
            for row in 0..jacobian.rows() {
                let derivative = jacobian.get(row, column)?;
                squared_norm += derivative * derivative;
            }
            let diagonal = damping.sqrt() * squared_norm.sqrt().max(1e-12);
            let mut row = vec![0.0; parameters];
            *row.get_mut(column).ok_or_else(solver_error)? = diagonal;
            rows.push(row);
            targets.push(0.0);
        }
    }
    least_squares_svd(&Matrix::from_rows(rows)?, &targets).map(|solution| solution.coefficients)
}

fn jacobian_and_gradient<T: ResidualScalar>(
    residuals: &[T],
    variables: &[VariableId],
) -> Result<(Matrix, Vec<f64>)> {
    let parameters = variables.len();
    let mut jacobian = Vec::with_capacity(residuals.len());
    let mut gradient = vec![0.0; parameters];
    for residual in residuals {
        let derivatives: Vec<f64> = variables
            .iter()
            .map(|variable| residual.derivative(variable))
            .collect();
        for (index, derivative) in derivatives.iter().enumerate() {
            *gradient.get_mut(index).ok_or_else(solver_error)? += residual.value() * derivative;
        }
        jacobian.push(derivatives);
    }
    Ok((Matrix::from_rows(jacobian)?, gradient))
}

fn validate_residuals<T: ResidualScalar>(residuals: &[T], parameters: usize) -> Result<()> {
    if residuals.is_empty() || residuals.iter().any(|value| !value.value().is_finite()) {
        return Err(Error::Solver(
            "residual function must return finite, non-empty values".into(),
        ));
    }
    if parameters == 0 {
        return Err(Error::Solver("at least one parameter is required".into()));
    }
    Ok(())
}

fn objective<T: ResidualScalar>(residuals: &[T]) -> Result<f64> {
    let mut objective = 0.0;
    for residual in residuals {
        objective += residual.value() * residual.value();
    }
    if objective.is_finite() {
        Ok(objective)
    } else {
        Err(Error::Solver("non-finite least-squares objective".into()))
    }
}

fn norm(values: &[f64]) -> f64 {
    values.iter().map(|value| value * value).sum::<f64>().sqrt()
}

fn result<T: ResidualScalar>(
    parameters: Vec<f64>,
    residuals: Vec<T>,
    objective: f64,
    iterations: usize,
) -> OptimisationResult {
    OptimisationResult {
        parameters,
        residuals: residuals.into_iter().map(|value| value.value()).collect(),
        objective,
        iterations,
    }
}

fn solver_error() -> Error {
    Error::Solver("least-squares matrix index is out of bounds".into())
}
