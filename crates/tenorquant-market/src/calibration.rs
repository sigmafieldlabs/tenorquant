//! Scalar-generic calibration, sensitivity, and bootstrap solving.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{
    Adjoint, AdjointGradient, LeastSquaresMethod, Matrix, OptimiserOptions, Real, ResidualScalar,
    Svd, TapeScope, VariableId, brent, least_squares, parallel, parameter_sensitivity,
};
use tenorquant_data::{ConventionId, FixingStore, MarketSnapshot, QuoteKey, SnapshotBuilder};

use crate::{CurveSpec, Error, Market, MarketBuilder, MarketContext, NodeCurve, Result};

/// A product that can be valued by a scalar-specific calibration solver.
pub trait CalibrationInstrument<T: Real>: Send + Sync + 'static {
    /// The quote this instrument reprises.
    fn key(&self) -> &QuoteKey;

    /// Returns the model quote in canonical units.
    ///
    /// # Errors
    ///
    /// Returns an error for missing market data or an invalid calculation.
    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T>;

    /// Positive least-squares weight.
    fn weight(&self) -> f64 {
        1.0
    }
}

/// A market object built from an ordered parameter vector.
pub trait MarketObjectBuilder<T: Real>: Send + Sync + 'static {
    /// Independent parameter identifiers.
    fn variables(&self) -> &[VariableId];
    /// Initial parameter values.
    fn initial_values(&self) -> &[f64];

    /// Builds and inserts the object into `market`.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid parameters or market construction.
    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        context: &MarketContext,
    ) -> Result<()>;
}

/// Builds a [`NodeCurve`] and its currency discount route.
pub struct NodeCurveBuilder {
    spec: CurveSpec,
    initial_values: Vec<f64>,
    variables: Vec<VariableId>,
}

impl NodeCurveBuilder {
    /// Creates a builder with one variable per non-origin curve node.
    ///
    /// # Errors
    ///
    /// Returns an error for inconsistent node and initial-value counts.
    pub fn new(spec: CurveSpec, initial_values: Vec<f64>) -> Result<Self> {
        let fixed_origin = has_fixed_origin(&spec);
        let includes_origin = fixed_origin && initial_values.len() == spec.nodes.len();
        let valid_length = initial_values.len() == spec.nodes.len()
            || (fixed_origin && initial_values.len() + 1 == spec.nodes.len());
        if !valid_length {
            return Err(Error::InvalidSpecification(
                "curve nodes and initial values have different lengths".into(),
            ));
        }
        let variables = spec
            .nodes
            .iter()
            .skip(usize::from(fixed_origin))
            .map(|date| VariableId::new(format!("{}|{date}", spec.id)))
            .collect::<tenorquant_core::Result<Vec<_>>>()?;
        let initial_values = initial_values
            .into_iter()
            .skip(usize::from(includes_origin))
            .collect();
        Ok(Self {
            spec,
            initial_values,
            variables,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for NodeCurveBuilder {
    fn variables(&self) -> &[VariableId] {
        &self.variables
    }

    fn initial_values(&self) -> &[f64] {
        &self.initial_values
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        _context: &MarketContext,
    ) -> Result<()> {
        let mut curve_parameters = Vec::new();
        if has_fixed_origin(&self.spec) {
            curve_parameters.push(T::from_f64(1.0));
        }
        curve_parameters.extend_from_slice(parameters);
        let curve = NodeCurve::new(self.spec.clone(), curve_parameters)?;
        let replacement = std::mem::take(market);
        *market = replacement.with_curve(self.spec.id.clone(), Arc::new(curve))?;
        if let Some(currency) = self.spec.currency {
            let replacement = std::mem::take(market);
            *market = replacement.with_discount_route(currency, currency, self.spec.id.clone());
        }
        Ok(())
    }
}

fn has_fixed_origin(spec: &CurveSpec) -> bool {
    spec.kind != crate::CurveValueKind::Line
        && spec
            .nodes
            .first()
            .is_some_and(|date| *date == spec.valuation_date)
}

/// Calibration algorithm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SolverAlgorithm {
    /// Global Levenberg–Marquardt least squares.
    LevenbergMarquardt,
    /// Global Gauss–Newton least squares.
    GaussNewton,
    /// Sequential Brent bootstrap for exactly determined systems.
    Bootstrap,
}

/// Solver stopping and damping options.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SolverOptions {
    /// Maximum iterations, including rejected damping trials.
    pub max_iterations: usize,
    /// Residual, gradient, and step tolerance.
    pub tolerance: f64,
    /// Initial LM damping.
    pub initial_damping: f64,
}

impl Default for SolverOptions {
    fn default() -> Self {
        Self {
            max_iterations: 200,
            tolerance: 1e-10,
            initial_damping: 1e-3,
        }
    }
}

impl From<SolverOptions> for OptimiserOptions {
    fn from(value: SolverOptions) -> Self {
        Self {
            max_iterations: value.max_iterations,
            tolerance: value.tolerance,
            initial_damping: value.initial_damping,
        }
    }
}

/// A quoted instrument and its least-squares weight.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct InstrumentSpec {
    /// Quote identity.
    pub key: QuoteKey,
    /// Positive least-squares weight.
    pub weight: f64,
}

/// A versioned calibration specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SolverSpec {
    /// Format version, currently 1.
    pub schema_version: u32,
    /// Curves to build.
    pub curves: Vec<CurveSpec>,
    /// Initial values for each curve's nodes.
    pub initial_node_values: Vec<Vec<f64>>,
    /// Calibration instruments and weights.
    pub instruments: Vec<InstrumentSpec>,
    /// Calibration algorithm.
    pub algorithm: SolverAlgorithm,
    /// Solver options.
    pub options: SolverOptions,
}

/// Reconstructible upstream market state used by a dependent calibration stage.
///
/// Parent builders retain their original variable identities so automatic differentiation can
/// expose residual sensitivity to upstream curve and FX parameters.
#[derive(Clone)]
pub struct ParentMarket<T: Real> {
    builders: Vec<Arc<dyn MarketObjectBuilder<T>>>,
    variables: Vec<VariableId>,
    values: Vec<f64>,
}

impl<T: Real> ParentMarket<T> {
    /// Creates an upstream state from builders, their variable order, and solved values.
    ///
    /// # Errors
    ///
    /// Returns an error for inconsistent dimensions, duplicate variables, or non-finite values.
    pub fn new(
        builders: Vec<Arc<dyn MarketObjectBuilder<T>>>,
        variables: Vec<VariableId>,
        values: Vec<f64>,
    ) -> Result<Self> {
        let expected: Vec<VariableId> = builders
            .iter()
            .flat_map(|builder| builder.variables().to_vec())
            .collect();
        let unique: BTreeSet<&VariableId> = variables.iter().collect();
        if expected != variables
            || variables.len() != values.len()
            || unique.len() != variables.len()
            || values.iter().any(|value| !value.is_finite())
        {
            return Err(Error::InvalidSpecification(
                "parent market builders, variables, and values are inconsistent".into(),
            ));
        }
        Ok(Self {
            builders,
            variables,
            values,
        })
    }

    /// Returns parent variable identifiers in builder order.
    pub fn variables(&self) -> &[VariableId] {
        &self.variables
    }

    /// Returns solved parent values in builder order.
    pub fn values(&self) -> &[f64] {
        &self.values
    }
}

/// An immutable scalar-specific calibration program.
#[derive(Clone)]
pub struct SolverProgram<T: Real> {
    builders: Vec<Arc<dyn MarketObjectBuilder<T>>>,
    instruments: Vec<Arc<dyn CalibrationInstrument<T>>>,
    variables: Vec<VariableId>,
    initial_values: Vec<f64>,
    algorithm: SolverAlgorithm,
    options: SolverOptions,
    warm_start: bool,
    parent: Option<ParentMarket<T>>,
}

impl<T: Real> SolverProgram<T> {
    /// Creates a program from ordered builders and instruments.
    ///
    /// # Errors
    ///
    /// Returns an error for duplicate variables or quotes, invalid weights, or empty inputs.
    pub fn new(
        builders: Vec<Arc<dyn MarketObjectBuilder<T>>>,
        instruments: Vec<Arc<dyn CalibrationInstrument<T>>>,
    ) -> Result<Self> {
        if builders.is_empty() || instruments.is_empty() {
            return Err(Error::InvalidSpecification(
                "a calibration program needs builders and instruments".into(),
            ));
        }
        let mut variables = Vec::new();
        let mut initial_values = Vec::new();
        for builder in &builders {
            variables.extend_from_slice(builder.variables());
            initial_values.extend_from_slice(builder.initial_values());
        }
        let mut unique_variables = BTreeSet::new();
        if variables
            .iter()
            .any(|id| !unique_variables.insert(id.clone()))
        {
            return Err(Error::InvalidSpecification(
                "calibration variables are not unique".into(),
            ));
        }
        let mut unique_quotes = BTreeSet::new();
        if instruments
            .iter()
            .any(|instrument| !unique_quotes.insert(instrument.key().clone()))
        {
            return Err(Error::InvalidSpecification(
                "calibration quote keys are not unique".into(),
            ));
        }
        if instruments.iter().any(|instrument| {
            let weight = instrument.weight();
            !weight.is_finite() || weight <= 0.0
        }) {
            return Err(Error::InvalidSpecification(
                "calibration weights must be positive and finite".into(),
            ));
        }
        if variables.len() != initial_values.len()
            || initial_values.iter().any(|value| !value.is_finite())
        {
            return Err(Error::InvalidSpecification(
                "initial calibration values are invalid".into(),
            ));
        }
        Ok(Self {
            builders,
            instruments,
            variables,
            initial_values,
            algorithm: SolverAlgorithm::LevenbergMarquardt,
            options: SolverOptions::default(),
            warm_start: false,
            parent: None,
        })
    }

    /// Sets the algorithm and options.
    pub fn with_options(mut self, algorithm: SolverAlgorithm, options: SolverOptions) -> Self {
        self.algorithm = algorithm;
        self.options = options;
        self
    }

    /// Attaches a reconstructible parent market for dependent-stage sensitivity.
    pub fn with_parent(mut self, parent: ParentMarket<T>) -> Self {
        self.parent = Some(parent);
        self
    }

    /// Replaces initial values with a previous solution.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid dimensions or non-finite values.
    pub fn warm_start(mut self, values: &[f64]) -> Result<Self> {
        if values.len() != self.initial_values.len()
            || values.iter().any(|value| !value.is_finite())
        {
            return Err(Error::InvalidSpecification(
                "warm-start values have the wrong dimension".into(),
            ));
        }
        self.initial_values = values.to_vec();
        self.warm_start = true;
        Ok(self)
    }

    /// Returns the required quote keys in stable order.
    pub fn required_quotes(&self) -> BTreeSet<QuoteKey> {
        self.instruments
            .iter()
            .map(|instrument| instrument.key().clone())
            .collect()
    }
}

/// A factory for persisted instrument specifications.
pub trait InstrumentFactory<T: Real>: Send + Sync + 'static {
    /// Builds an instrument from its specification and valuation context.
    ///
    /// # Errors
    ///
    /// Returns an error for an unsupported or invalid instrument.
    fn build(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>>;
}

/// An explicit, scalar-specific instrument factory registry.
pub struct CalibrationRegistry<T: Real> {
    factories: std::collections::BTreeMap<ConventionId, Arc<dyn InstrumentFactory<T>>>,
}

impl<T: Real> Default for CalibrationRegistry<T> {
    fn default() -> Self {
        Self {
            factories: std::collections::BTreeMap::new(),
        }
    }
}

impl<T: Real> CalibrationRegistry<T> {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers or replaces a factory for a convention.
    pub fn register(
        mut self,
        convention: ConventionId,
        factory: Arc<dyn InstrumentFactory<T>>,
    ) -> Self {
        self.factories.insert(convention, factory);
        self
    }

    /// Merges all convention factories from `other` into `self` (replacing colliding keys).
    pub fn merge(mut self, other: Self) -> Self {
        self.factories.extend(other.factories);
        self
    }

    /// Whether a factory is registered for `convention`.
    pub fn contains(&self, convention: &ConventionId) -> bool {
        self.factories.contains_key(convention)
    }

    /// Instantiates a single calibration instrument through its registered convention factory.
    ///
    /// # Errors
    ///
    /// Returns an error if `spec` is not template-keyed, has no registered factory, or fails
    /// convention validation.
    pub fn build_instrument(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        let convention = match &spec.key.instrument {
            tenorquant_data::InstrumentKey::Template(template) => &template.convention,
            tenorquant_data::InstrumentKey::Security(_) => {
                return Err(Error::InvalidSpecification(
                    "security calibration requires a product-specific program".into(),
                ));
            }
        };
        let factory = self
            .factories
            .get(convention)
            .ok_or_else(|| Error::MissingData(format!("instrument factory for {convention}")))?;
        factory.build(spec, context)
    }

    /// Builds a scalar-specific program from a versioned specification.
    ///
    /// # Errors
    ///
    /// Returns an error for unsupported schema, missing factories, or invalid dimensions.
    pub fn build(&self, spec: &SolverSpec, context: &MarketContext) -> Result<SolverProgram<T>> {
        if spec.schema_version != 1 {
            return Err(Error::InvalidSpecification(format!(
                "unsupported solver schema {}",
                spec.schema_version
            )));
        }
        if spec.curves.len() != spec.initial_node_values.len() {
            return Err(Error::InvalidSpecification(
                "curve and initial-value counts differ".into(),
            ));
        }
        let mut builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = Vec::new();
        for (curve, initial) in spec.curves.iter().zip(&spec.initial_node_values) {
            builders.push(Arc::new(NodeCurveBuilder::new(
                curve.clone(),
                initial.clone(),
            )?));
        }
        let mut instruments = Vec::new();
        for instrument in &spec.instruments {
            instruments.push(self.build_instrument(instrument, context)?);
        }
        Ok(SolverProgram::new(builders, instruments)?.with_options(spec.algorithm, spec.options))
    }
}

/// Initial-guess provenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitialGuess {
    /// Supplied by the curve builders.
    Default,
    /// Supplied by a previous solve.
    WarmStart,
}

/// Convergence and conditioning diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub struct SolverDiagnostics {
    /// Iterations used, including rejected trials.
    pub iterations: usize,
    /// Euclidean residual norm.
    pub residual_norm: f64,
    /// Initial LM damping.
    pub damping: f64,
    /// SVD condition number.
    pub condition_number: f64,
    /// Numerical Jacobian rank.
    pub rank: usize,
    /// Initial-guess provenance.
    pub initial_guess: InitialGuess,
}

/// A calibrated market and its quote-coordinate transformations.
pub struct SolveResult<T: Real> {
    /// Calibrated immutable market.
    pub market: Market<T>,
    /// Parameter identifiers in solver order.
    pub variables: Vec<VariableId>,
    /// Fitted parameter values.
    pub parameters: Vec<f64>,
    /// Quote keys in instrument order.
    pub quote_keys: Vec<QuoteKey>,
    /// Residuals at the solution.
    pub residuals: Vec<f64>,
    /// `∂model/∂parameters`.
    pub model_jacobian: Matrix,
    /// `∂parameters/∂quotes = (W J)⁺W`.
    pub parameter_sensitivity: Matrix,
    /// Parent parameter identifiers, empty for an independent solve.
    pub parent_variables: Vec<VariableId>,
    /// `∂model/∂parent_parameters` when a parent is attached.
    pub parent_model_jacobian: Option<Matrix>,
    /// `∂parameters/∂parent_parameters = -∂parameters/∂quotes × ∂model/∂parent_parameters`.
    pub parent_parameter_sensitivity: Option<Matrix>,
    /// Per-instrument parameter Hessians when second-order scalars are used.
    pub model_hessians: Option<Vec<Matrix>>,
    /// Per-instrument Hessians in `[parent_variables, variables]` order for a dependent solve.
    /// Includes parent–parent, parent–own, and own–own blocks when second-order scalars are used.
    pub joint_model_hessians: Option<Vec<Matrix>>,
    /// SVD decomposition of the weighted model Jacobian.
    pub decomposition: Svd,
    /// Convergence diagnostics.
    pub diagnostics: SolverDiagnostics,
}

/// One named stage in an ordered calibration chain.
#[derive(Clone)]
pub struct SolverStage<T: Real> {
    /// Stable stage name used in diagnostics.
    pub name: String,
    /// Independent builders and instruments for this stage.
    pub program: SolverProgram<T>,
    /// Snapshot containing this stage's quotes and fixings.
    pub snapshot: MarketSnapshot,
}

impl<T: Real> SolverStage<T> {
    /// Creates a named calibration stage.
    pub fn new(
        name: impl Into<String>,
        program: SolverProgram<T>,
        snapshot: MarketSnapshot,
    ) -> Self {
        Self {
            name: name.into(),
            program,
            snapshot,
        }
    }
}

/// The final chained market and every parameter's sensitivity to every upstream quote.
pub struct ChainSolveResult<T: Real> {
    /// Individual stage results in solve order.
    pub stages: Vec<SolveResult<T>>,
    /// Final market containing parent and final-stage objects.
    pub market: Market<T>,
    /// All parameter identifiers in chain order.
    pub variables: Vec<VariableId>,
    /// All fitted parameter values in chain order.
    pub parameters: Vec<f64>,
    /// All quote keys in chain order.
    pub quote_keys: Vec<QuoteKey>,
    /// `∂all_parameters/∂all_quotes`, including implicit upstream dependencies.
    pub parameter_sensitivity: Matrix,
    /// One global quote Hessian per parameter in chain order for second-order scalars.
    /// Includes the complete parent-Hessian recurrence across stage boundaries.
    pub parameter_hessians: Option<Vec<Matrix>>,
}

/// Returns required quote keys that are absent from `snapshot`, in stable order.
pub fn missing_quotes<T: Real>(
    program: &SolverProgram<T>,
    snapshot: &MarketSnapshot,
) -> Vec<QuoteKey> {
    program
        .required_quotes()
        .into_iter()
        .filter(|key| snapshot.quote(key).is_none())
        .collect()
}

/// Calibrates a scalar-specific program from a market snapshot.
///
/// # Errors
///
/// Returns an error for missing quotes, version mismatch, invalid specification, numerical
/// failure, or non-convergence.
pub fn solve<T: ResidualScalar>(
    program: SolverProgram<T>,
    snapshot: &MarketSnapshot,
    context: &MarketContext,
) -> Result<SolveResult<T>> {
    if snapshot.reference_data_version() != context.reference_data.version() {
        return Err(Error::VersionMismatch {
            snapshot: snapshot.reference_data_version().into(),
            catalogue: context.reference_data.version().into(),
        });
    }
    let missing: Vec<String> = program
        .required_quotes()
        .into_iter()
        .filter(|key| snapshot.quote(key).is_none())
        .map(|key| key.to_string())
        .collect();
    if !missing.is_empty() {
        return Err(Error::MissingRequirements(missing));
    }
    let initial = program.initial_values.clone();
    let (parameters, iterations) = match program.algorithm {
        SolverAlgorithm::LevenbergMarquardt => {
            let result = least_squares(
                LeastSquaresMethod::LevenbergMarquardt,
                &initial,
                &program.variables,
                program.options.into(),
                |parameters| {
                    evaluate_with_mode(&program, parameters, snapshot, context, false)
                        .map(|evaluation| evaluation.residuals)
                        .map_err(|error| tenorquant_core::Error::InvalidInput(error.to_string()))
                },
            )?;
            (result.parameters, result.iterations)
        }
        SolverAlgorithm::GaussNewton => {
            let result = least_squares(
                LeastSquaresMethod::GaussNewton,
                &initial,
                &program.variables,
                program.options.into(),
                |parameters| {
                    evaluate_with_mode(&program, parameters, snapshot, context, false)
                        .map(|evaluation| evaluation.residuals)
                        .map_err(|error| tenorquant_core::Error::InvalidInput(error.to_string()))
                },
            )?;
            (result.parameters, result.iterations)
        }
        SolverAlgorithm::Bootstrap => bootstrap(&program, &initial, snapshot, context)?,
    };
    let evaluation = evaluate_with_mode(&program, &parameters, snapshot, context, true)?;
    let model_jacobian = jacobian(&evaluation.residuals, &program.variables)?;
    let weights: Vec<f64> = program
        .instruments
        .iter()
        .map(|instrument| instrument.weight())
        .collect();
    let (parameter_sensitivity, decomposition) = parameter_sensitivity(&model_jacobian, &weights)?;
    let (parent_variables, parent_model_jacobian, parent_parameter_sensitivity) =
        if let Some(parent) = &program.parent {
            let parent_jacobian = jacobian(&evaluation.residuals, &parent.variables)?;
            let parent_sensitivity = -parameter_sensitivity.clone().try_mul(&parent_jacobian)?;
            (
                parent.variables.clone(),
                Some(parent_jacobian),
                Some(parent_sensitivity),
            )
        } else {
            (Vec::new(), None, None)
        };
    let model_hessians = if T::SECOND_ORDER {
        Some(hessians(&evaluation.residuals, &program.variables)?)
    } else {
        None
    };
    let joint_model_hessians = if T::SECOND_ORDER {
        program
            .parent
            .as_ref()
            .map(|parent| {
                let mut joint_variables = parent.variables.clone();
                joint_variables.extend(program.variables.iter().cloned());
                hessians(&evaluation.residuals, &joint_variables)
            })
            .transpose()?
    } else {
        None
    };
    let residuals: Vec<f64> = evaluation
        .residuals
        .iter()
        .map(|value| value.value())
        .collect();
    let residual_norm = residuals
        .iter()
        .map(|value| value * value)
        .sum::<f64>()
        .sqrt();
    Ok(SolveResult {
        market: evaluation.market,
        variables: program.variables,
        parameters,
        quote_keys: program
            .instruments
            .iter()
            .map(|instrument| instrument.key().clone())
            .collect(),
        residuals,
        model_jacobian,
        parameter_sensitivity,
        parent_variables,
        parent_model_jacobian,
        parent_parameter_sensitivity,
        model_hessians,
        joint_model_hessians,
        decomposition: decomposition.clone(),
        diagnostics: SolverDiagnostics {
            iterations,
            residual_norm,
            damping: program.options.initial_damping,
            condition_number: decomposition.condition_number,
            rank: decomposition.rank,
            initial_guess: if program.warm_start {
                InitialGuess::WarmStart
            } else {
                InitialGuess::Default
            },
        },
    })
}

/// Solves dependent stages in order and composes all upstream quote sensitivities.
///
/// For residual form `F(p, q) = model(p) - q`, each stage contributes
/// `-(stage_parameter_sensitivity) × parent_model_jacobian × previous_parameter_sensitivity`.
/// Every stage's own quote sensitivity remains in its diagonal block. Markets are rebuilt
/// immutably from solved parent parameters; no mutable market is shared between stages.
///
/// # Errors
///
/// Returns an error for an empty chain, duplicate variables or quotes, pre-attached parents,
/// inconsistent dimensions, or any stage solve failure.
pub fn solve_chain<T: ResidualScalar>(
    stages: &[SolverStage<T>],
    context: &MarketContext,
) -> Result<ChainSolveResult<T>> {
    if stages.is_empty() {
        return Err(Error::InvalidSpecification(
            "a calibration chain needs at least one stage".into(),
        ));
    }
    let mut results = Vec::with_capacity(stages.len());
    let mut parent_builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = Vec::new();
    let mut variables = Vec::new();
    let mut parameters = Vec::new();
    let mut quote_keys = Vec::new();
    let mut sensitivity = Matrix::zeros(0, 0);
    let mut parameter_hessians = Vec::new();
    let mut final_market = None;
    let mut parent_fixings = FixingStore::new();

    for stage in stages {
        if stage.name.trim().is_empty() {
            return Err(Error::InvalidSpecification(
                "calibration stage name is empty".into(),
            ));
        }
        if stage.program.parent.is_some() {
            return Err(Error::InvalidSpecification(format!(
                "stage {} already has a parent; solve_chain manages parents",
                stage.name
            )));
        }
        let existing_variables: BTreeSet<&VariableId> = variables.iter().collect();
        if stage
            .program
            .variables
            .iter()
            .any(|variable| existing_variables.contains(variable))
        {
            return Err(Error::InvalidSpecification(format!(
                "stage {} repeats an upstream variable",
                stage.name
            )));
        }
        let existing_quotes: BTreeSet<&QuoteKey> = quote_keys.iter().collect();
        if stage
            .program
            .instruments
            .iter()
            .any(|instrument| existing_quotes.contains(instrument.key()))
        {
            return Err(Error::InvalidSpecification(format!(
                "stage {} repeats an upstream quote",
                stage.name
            )));
        }

        let mut program = stage.program.clone();
        if !variables.is_empty() {
            program = program.with_parent(ParentMarket::new(
                parent_builders.clone(),
                variables.clone(),
                parameters.clone(),
            )?);
        }
        let snapshot = with_parent_fixings(&stage.snapshot, &parent_fixings)?;
        let result = solve(program, &snapshot, context)?;
        parent_fixings = snapshot.fixings().clone();
        let previous_variable_count = variables.len();
        let previous_quote_count = quote_keys.len();
        let stage_upstream = if previous_variable_count == 0 {
            None
        } else {
            let direct = result
                .parent_parameter_sensitivity
                .as_ref()
                .ok_or_else(|| {
                    Error::InvalidSpecification(format!(
                        "stage {} did not return parent sensitivity",
                        stage.name
                    ))
                })?;
            Some(direct.try_mul(&sensitivity)?)
        };

        let mut next = Matrix::zeros(
            previous_variable_count + result.variables.len(),
            previous_quote_count + result.quote_keys.len(),
        );
        copy_block(&mut next, &sensitivity, 0, 0)?;
        if let Some(upstream) = &stage_upstream {
            copy_block(&mut next, upstream, previous_variable_count, 0)?;
        }
        copy_block(
            &mut next,
            &result.parameter_sensitivity,
            previous_variable_count,
            previous_quote_count,
        )?;
        if T::SECOND_ORDER {
            let stage_hessians = stage_parameter_hessians(
                &result,
                &sensitivity,
                &next,
                &parameter_hessians,
                previous_variable_count,
                previous_quote_count,
            )?;
            let mut expanded = Vec::with_capacity(next.rows());
            for parent in &parameter_hessians {
                let mut matrix = Matrix::zeros(next.columns(), next.columns());
                copy_block(&mut matrix, parent, 0, 0)?;
                expanded.push(matrix);
            }
            expanded.extend(stage_hessians);
            parameter_hessians = expanded;
        }

        parent_builders.extend(stage.program.builders.iter().cloned());
        variables.extend(result.variables.iter().cloned());
        parameters.extend(result.parameters.iter().copied());
        quote_keys.extend(result.quote_keys.iter().cloned());
        final_market = Some(result.market.clone());
        sensitivity = next;
        results.push(result);
    }

    let market = final_market.ok_or_else(|| {
        Error::InvalidSpecification("calibration chain produced no final market".into())
    })?;
    Ok(ChainSolveResult {
        stages: results,
        market,
        variables,
        parameters,
        quote_keys,
        parameter_sensitivity: sensitivity,
        parameter_hessians: T::SECOND_ORDER.then_some(parameter_hessians),
    })
}

/// Composes one stage's parameter Hessians with every incoming parent Hessian.
///
/// Joint residual derivatives use `[parent, own]` order. The global derivative of an own-stage
/// parameter already contains its implicit parent dependence through `composed_sensitivity`.
fn stage_parameter_hessians<T: ResidualScalar>(
    result: &SolveResult<T>,
    parent_sensitivity: &Matrix,
    composed_sensitivity: &Matrix,
    parent_hessians: &[Matrix],
    parent_count: usize,
    parent_quote_count: usize,
) -> Result<Vec<Matrix>> {
    let joint_count = parent_count + result.variables.len();
    let quote_count = composed_sensitivity.columns();
    if parent_sensitivity.rows() != parent_count
        || parent_sensitivity.columns() != parent_quote_count
        || composed_sensitivity.rows() != joint_count
        || parent_hessians.len() != parent_count
    {
        return Err(chain_hessian_error());
    }
    let residual_hessians = if parent_count == 0 {
        result.model_hessians.as_ref()
    } else {
        result.joint_model_hessians.as_ref()
    }
    .ok_or_else(chain_hessian_error)?;
    if residual_hessians.len() != result.residuals.len()
        || residual_hessians
            .iter()
            .any(|hessian| hessian.rows() != joint_count || hessian.columns() != joint_count)
        || parent_hessians.iter().any(|hessian| {
            hessian.rows() != parent_quote_count || hessian.columns() != parent_quote_count
        })
    {
        return Err(chain_hessian_error());
    }
    let parent_jacobian = if parent_count == 0 {
        None
    } else {
        Some(
            result
                .parent_model_jacobian
                .as_ref()
                .ok_or_else(chain_hessian_error)?,
        )
    };
    let mut output = vec![Matrix::zeros(quote_count, quote_count); result.variables.len()];
    for first_quote in 0..quote_count {
        let first = joint_quote_derivatives(
            parent_sensitivity,
            composed_sensitivity,
            parent_count,
            first_quote,
        )?;
        for second_quote in 0..quote_count {
            let second = joint_quote_derivatives(
                parent_sensitivity,
                composed_sensitivity,
                parent_count,
                second_quote,
            )?;
            let mut implicit = vec![0.0; result.residuals.len()];
            for (residual, hessian) in residual_hessians.iter().enumerate() {
                let mut value = 0.0;
                for (first_index, first_derivative) in first.iter().enumerate() {
                    for (second_index, second_derivative) in second.iter().enumerate() {
                        value += hessian.get(first_index, second_index)?
                            * first_derivative
                            * second_derivative;
                    }
                }
                if let Some(jacobian) = parent_jacobian
                    && first_quote < parent_quote_count
                    && second_quote < parent_quote_count
                {
                    for (parent, parent_hessian) in parent_hessians.iter().enumerate() {
                        value += jacobian.get(residual, parent)?
                            * parent_hessian.get(first_quote, second_quote)?;
                    }
                }
                *implicit.get_mut(residual).ok_or_else(chain_hessian_error)? = value;
            }
            for (parameter, parameter_hessian) in output.iter_mut().enumerate() {
                let mut value = 0.0;
                for (residual, quadratic) in implicit.iter().enumerate() {
                    value -= result.parameter_sensitivity.get(parameter, residual)? * quadratic;
                }
                parameter_hessian.set(first_quote, second_quote, value)?;
            }
        }
    }
    Ok(output)
}

fn joint_quote_derivatives(
    parent_sensitivity: &Matrix,
    composed_sensitivity: &Matrix,
    parent_count: usize,
    quote: usize,
) -> Result<Vec<f64>> {
    (0..composed_sensitivity.rows())
        .map(|variable| {
            Ok(if variable < parent_count {
                if quote < parent_sensitivity.columns() {
                    parent_sensitivity.get(variable, quote)?
                } else {
                    0.0
                }
            } else {
                composed_sensitivity.get(variable, quote)?
            })
        })
        .collect()
}

fn chain_hessian_error() -> Error {
    Error::InvalidSpecification(
        "chained second-order calibration dimensions are inconsistent".into(),
    )
}

fn with_parent_fixings(snapshot: &MarketSnapshot, parent: &FixingStore) -> Result<MarketSnapshot> {
    if parent.entries().next().is_none() {
        return Ok(snapshot.clone());
    }
    let mut builder = SnapshotBuilder::new(snapshot.as_of().clone());
    for (key, quote) in snapshot.quotes() {
        builder = builder.with_canonical_quote(key.clone(), quote.clone())?;
    }
    for (index, date, fixing) in parent.publications() {
        builder = builder.with_fixing(index, date, fixing)?;
    }
    for (index, date, fixing) in snapshot.fixings().publications() {
        builder = builder.with_fixing(index, date, fixing)?;
    }
    Ok(builder.build(snapshot.reference_data_version())?)
}

fn copy_block(
    destination: &mut Matrix,
    source: &Matrix,
    row_offset: usize,
    column_offset: usize,
) -> Result<()> {
    if row_offset
        .checked_add(source.rows())
        .is_none_or(|end| end > destination.rows())
        || column_offset
            .checked_add(source.columns())
            .is_none_or(|end| end > destination.columns())
    {
        return Err(Error::InvalidSpecification(
            "calibration sensitivity block is outside its destination".into(),
        ));
    }
    for row in 0..source.rows() {
        for column in 0..source.columns() {
            destination.set(
                row_offset + row,
                column_offset + column,
                source.get(row, column)?,
            )?;
        }
    }
    Ok(())
}

struct Evaluation<T: Real> {
    market: Market<T>,
    residuals: Vec<T>,
}

fn evaluate_with_mode<T: ResidualScalar>(
    program: &SolverProgram<T>,
    parameters: &[f64],
    snapshot: &MarketSnapshot,
    context: &MarketContext,
    seed_parents: bool,
) -> Result<Evaluation<T>> {
    let scalars = seeded_scalars(&program.variables, parameters)?;
    let mut builder = Market::builder().with_fixings(snapshot.fixings().clone());
    if let Some(parent) = &program.parent {
        let parent_scalars: Vec<T> = if seed_parents {
            seeded_scalars(&parent.variables, &parent.values)?
        } else {
            parent.values.iter().map(|v| T::from_f64(*v)).collect()
        };
        build_objects(&parent.builders, &parent_scalars, &mut builder, context)?;
    }
    build_objects(&program.builders, &scalars, &mut builder, context)?;
    let market = builder.build()?;
    let residuals = parallel::try_map(&program.instruments, |instrument| {
        let quote = snapshot
            .quote(instrument.key())
            .ok_or_else(|| Error::MissingData(format!("quote {}", instrument.key())))?;
        Ok::<T, Error>(instrument.value(&market, context)? - T::from_f64(quote.value))
    })?;
    Ok(Evaluation { market, residuals })
}

fn seeded_scalars<T: ResidualScalar>(variables: &[VariableId], values: &[f64]) -> Result<Vec<T>> {
    if variables.len() != values.len() {
        return Err(Error::InvalidSpecification(
            "calibration variable and parameter dimensions differ".into(),
        ));
    }
    Ok(variables
        .iter()
        .zip(values)
        .map(|(id, value)| T::variable(id.clone(), *value))
        .collect())
}

fn build_objects<T: ResidualScalar>(
    builders: &[Arc<dyn MarketObjectBuilder<T>>],
    parameters: &[T],
    market: &mut MarketBuilder<T>,
    context: &MarketContext,
) -> Result<()> {
    let mut offset = 0_usize;
    for builder in builders {
        let end = offset
            .checked_add(builder.variables().len())
            .ok_or_else(|| {
                Error::InvalidSpecification("calibration parameter dimension overflow".into())
            })?;
        let slice = parameters.get(offset..end).ok_or_else(|| {
            Error::InvalidSpecification("calibration builder parameter slice is missing".into())
        })?;
        builder.build(slice, market, context)?;
        offset = end;
    }
    if offset != parameters.len() {
        return Err(Error::InvalidSpecification(
            "calibration builders did not consume every parameter".into(),
        ));
    }
    Ok(())
}

fn jacobian<T: ResidualScalar>(residuals: &[T], variables: &[VariableId]) -> Result<Matrix> {
    let mut values = Vec::new();
    for residual in residuals {
        for variable in variables {
            values.push(residual.derivative(variable));
        }
    }
    Ok(Matrix::new(residuals.len(), variables.len(), values)?)
}

fn hessians<T: ResidualScalar>(residuals: &[T], variables: &[VariableId]) -> Result<Vec<Matrix>> {
    let mut result = Vec::new();
    for residual in residuals {
        let mut values = Vec::new();
        for first in variables {
            for second in variables {
                values.push(residual.second_derivative(first, second));
            }
        }
        result.push(Matrix::new(variables.len(), variables.len(), values)?);
    }
    Ok(result)
}

fn bootstrap<T: ResidualScalar>(
    program: &SolverProgram<T>,
    initial: &[f64],
    snapshot: &MarketSnapshot,
    context: &MarketContext,
) -> Result<(Vec<f64>, usize)> {
    if program.variables.len() != program.instruments.len() {
        return Err(Error::InvalidSpecification(
            "bootstrap requires an exactly determined system".into(),
        ));
    }
    let mut parameters = initial.to_vec();
    let mut iterations = 0;
    for (index, variable) in program.variables.iter().enumerate() {
        let centre = parameters
            .get(index)
            .copied()
            .ok_or_else(|| Error::InvalidSpecification("bootstrap parameter is missing".into()))?;
        let mut width = 0.01_f64.max(centre.abs() * 0.1);
        let mut root = None;
        for _ in 0..20 {
            let left = centre - width;
            let right = centre + width;
            let result = brent(left, right, program.options.tolerance, 100, |value| {
                let mut trial = parameters.clone();
                *trial.get_mut(index).ok_or_else(|| {
                    tenorquant_core::Error::InvalidInput("bootstrap index is invalid".into())
                })? = value;
                evaluate_with_mode(program, &trial, snapshot, context, false)
                    .map_err(|error| tenorquant_core::Error::InvalidInput(error.to_string()))
                    .and_then(|evaluation| {
                        evaluation
                            .residuals
                            .get(index)
                            .map(|residual| residual.value())
                            .ok_or_else(|| {
                                tenorquant_core::Error::InvalidInput(
                                    "bootstrap residual is missing".into(),
                                )
                            })
                    })
            });
            if let Ok(result) = result {
                root = Some(result);
                break;
            }
            width *= 2.0;
        }
        let root = root.ok_or_else(|| {
            Error::NotConverged(format!("bootstrap could not bracket {variable}"))
        })?;
        *parameters.get_mut(index).ok_or_else(|| {
            Error::InvalidSpecification("bootstrap parameter is missing".into())
        })? = root.root;
        iterations += root.iterations;
    }
    Ok((parameters, iterations))
}

/// Builds a calibrated [`Market<Adjoint>`] on `scope` from ordered `MarketObjectBuilder<Adjoint>`s
/// and solved `f64` parameter values, registering each builder variable in deterministic order
/// (`D1/CO03`).
///
/// # Errors
///
/// Returns an error if `parameters` does not match the sum of builder variable counts or if any
/// builder fails.
pub fn build_adjoint_market(
    builders: &[Arc<dyn MarketObjectBuilder<Adjoint>>],
    parameters: &[f64],
    fixings: FixingStore,
    scope: &TapeScope,
    context: &MarketContext,
) -> Result<Market<Adjoint>> {
    let mut market = MarketBuilder::<Adjoint>::new().with_fixings(fixings);
    let mut offset = 0_usize;
    for builder in builders {
        let vars = builder.variables();
        let end = offset.checked_add(vars.len()).ok_or_else(|| {
            Error::InvalidSpecification("adjoint parameter offset overflow".into())
        })?;
        let slice = parameters.get(offset..end).ok_or_else(|| {
            Error::InvalidSpecification(
                "adjoint parameter slice length does not match builder variables".into(),
            )
        })?;
        let mut adj_params = Vec::with_capacity(vars.len());
        for (id, &val) in vars.iter().zip(slice) {
            adj_params.push(scope.variable(id.clone(), val)?);
        }
        builder.build(&adj_params, &mut market, context)?;
        offset = end;
    }
    if offset != parameters.len() {
        return Err(Error::InvalidSpecification(
            "builders did not consume all adjoint parameters".into(),
        ));
    }
    market.build()
}

impl SolverProgram<Adjoint> {
    /// Constructs a [`Market<Adjoint>`] for this program (including any attached [`ParentMarket`])
    /// on `scope` from solved own-stage `parameters`.
    ///
    /// # Errors
    ///
    /// Propagates dimension or builder errors.
    pub fn build_market_on_tape(
        &self,
        parameters: &[f64],
        fixings: FixingStore,
        scope: &TapeScope,
        context: &MarketContext,
    ) -> Result<Market<Adjoint>> {
        let mut all_builders: Vec<Arc<dyn MarketObjectBuilder<Adjoint>>> = Vec::new();
        let mut all_values: Vec<f64> = Vec::new();
        if let Some(parent) = &self.parent {
            all_builders.extend(parent.builders.iter().cloned());
            all_values.extend_from_slice(&parent.values);
        }
        all_builders.extend(self.builders.iter().cloned());
        all_values.extend_from_slice(parameters);
        build_adjoint_market(&all_builders, &all_values, fixings, scope, context)
    }
}

/// Maps a reverse-mode [`AdjointGradient`] over `variables` (`∂V/∂p`) into canonical quote-space
/// derivatives (`∂V/∂q = S^T ∂V/∂p`) using `parameter_sensitivity` (`S = ∂p/∂q`, `rows = |p|`,
/// `columns = |q|`) from [`SolveResult`] or [`ChainSolveResult`] (`D1/CO03`).
///
/// # Errors
///
/// Returns an error if `parameter_sensitivity.rows() != variables.len()`.
pub fn map_adjoint_gradient_to_quotes(
    gradient: &AdjointGradient,
    variables: &[VariableId],
    parameter_sensitivity: &Matrix,
) -> Result<Vec<f64>> {
    if parameter_sensitivity.rows() != variables.len() {
        return Err(Error::InvalidSpecification(format!(
            "parameter_sensitivity row count {} does not match variable count {}",
            parameter_sensitivity.rows(),
            variables.len()
        )));
    }
    let param_grad: Vec<f64> = variables.iter().map(|id| gradient.derivative(id)).collect();
    let num_quotes = parameter_sensitivity.columns();
    let mut quote_grad = vec![0.0; num_quotes];
    for (q_idx, q_slot) in quote_grad.iter_mut().enumerate() {
        let mut acc = 0.0_f64;
        for (p_idx, &dp) in param_grad.iter().enumerate() {
            if dp != 0.0 {
                acc += parameter_sensitivity.get(p_idx, q_idx)? * dp;
            }
        }
        *q_slot = acc;
    }
    Ok(quote_grad)
}
