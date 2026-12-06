//! Reverse-mode `Adjoint` quote risk, checkpointed Monte Carlo Greeks (with CRN bump-and-revalue
//! cross-checks), and multi-setup `ModelRiskReport` dispersion analytics (`AN01`).

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_core::{Adjoint, AdjointTape, Currency, Real, SampleStats, VariableId};
use tenorquant_data::FixingStore;
use tenorquant_market::{
    ChainSolveResult, Error, MarketContext, MarketObjectBuilder, Result, SolveResult,
    build_adjoint_market, map_adjoint_gradient_to_quotes,
};
use tenorquant_pricing::{
    EngineSpec, Model, ModelId, MonteCarloEngine, Priceable, VanillaOptionSpec,
    price_vanilla_with_engine,
};

use crate::{Portfolio, RiskUnit, RiskVector};

/// Computes quote-coordinate `RiskVector` (`PvPerBasisPoint`) of `instrument` in a **single**
/// reverse-mode `AdjointTape` sweep composed with `solved.parameter_sensitivity` (`AN01`).
///
/// # Errors
///
/// Propagates builder, pricing, or matrix-dimension errors.
pub fn adjoint_delta<P: Priceable>(
    instrument: &P,
    builders: &[Arc<dyn MarketObjectBuilder<Adjoint>>],
    solved_parameters: &[f64],
    solved_meta: (
        &[VariableId],
        &tenorquant_core::Matrix,
        &[tenorquant_data::QuoteKey],
    ),
    fixings: FixingStore,
    context: &MarketContext,
    tape: &mut AdjointTape,
) -> Result<RiskVector> {
    let (variables, parameter_sensitivity, quote_keys) = solved_meta;
    let pv = tape.record(|scope| {
        let mkt = build_adjoint_market(builders, solved_parameters, fixings, scope, context)
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
        instrument
            .price(&mkt, context)
            .map(|r| *r.pv())
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))
    })?;
    let adj_grad = tape.gradient(pv)?;
    let quote_derivs = map_adjoint_gradient_to_quotes(&adj_grad, variables, parameter_sensitivity)?;
    let values = quote_keys
        .iter()
        .zip(quote_derivs)
        .map(|(k, v)| (k.clone(), v * 1e-4))
        .collect();
    Ok(RiskVector {
        unit: RiskUnit::PvPerBasisPoint,
        values,
    })
}

/// Convenience wrapper computing single-stage `adjoint_delta` from a solved [`SolveResult`] (`AN01`).
///
/// # Errors
///
/// Propagates builder, pricing, or sensitivity errors.
pub fn adjoint_solve_delta<P, T>(
    instrument: &P,
    builders: &[Arc<dyn MarketObjectBuilder<Adjoint>>],
    solved: &SolveResult<T>,
    fixings: FixingStore,
    context: &MarketContext,
) -> Result<RiskVector>
where
    P: Priceable,
    T: tenorquant_core::Real,
{
    let mut tape = AdjointTape::with_capacity(solved.variables.len().max(4), 4096);
    adjoint_delta(
        instrument,
        builders,
        &solved.parameters,
        (
            &solved.variables,
            &solved.parameter_sensitivity,
            &solved.quote_keys,
        ),
        fixings,
        context,
        &mut tape,
    )
}

/// Convenience wrapper computing multi-stage chained `adjoint_delta` from a [`ChainSolveResult`] (`AN01`).
///
/// # Errors
///
/// Propagates builder, pricing, or sensitivity errors.
pub fn adjoint_chain_delta<P, T>(
    instrument: &P,
    all_stage_builders: &[Arc<dyn MarketObjectBuilder<Adjoint>>],
    solved: &ChainSolveResult<T>,
    fixings: FixingStore,
    context: &MarketContext,
) -> Result<RiskVector>
where
    P: Priceable,
    T: tenorquant_core::Real,
{
    let mut tape = AdjointTape::with_capacity(solved.variables.len().max(4), 8192);
    adjoint_delta(
        instrument,
        all_stage_builders,
        &solved.parameters,
        (
            &solved.variables,
            &solved.parameter_sensitivity,
            &solved.quote_keys,
        ),
        fixings,
        context,
        &mut tape,
    )
}

/// Evaluates an entire [`Portfolio`] on one `Market<Adjoint>` and sweeps portfolio-level quote
/// sensitivities in a **single** reverse pass (`AN01`).
///
/// # Errors
///
/// Propagates builder, portfolio-pricing, or mapping errors.
pub fn adjoint_portfolio_delta<T: tenorquant_core::Real>(
    portfolio: &Portfolio,
    reporting_currency: Currency,
    builders: &[Arc<dyn MarketObjectBuilder<Adjoint>>],
    solved: &SolveResult<T>,
    fixings: FixingStore,
    context: &MarketContext,
) -> Result<RiskVector> {
    let mut tape = AdjointTape::with_capacity(solved.variables.len().max(4), 8192);
    let pv = tape.record(|scope| {
        let mkt = build_adjoint_market(builders, &solved.parameters, fixings, scope, context)
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
        portfolio
            .pv(&mkt, context, reporting_currency)
            .map(|r| r.total)
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))
    })?;
    let adj_grad = tape.gradient(pv)?;
    let quote_derivs = map_adjoint_gradient_to_quotes(
        &adj_grad,
        &solved.variables,
        &solved.parameter_sensitivity,
    )?;
    let values = solved
        .quote_keys
        .iter()
        .zip(quote_derivs)
        .map(|(k, v)| (k.clone(), v * 1e-4))
        .collect();
    Ok(RiskVector {
        unit: RiskUnit::PvPerBasisPoint,
        values,
    })
}

/// Pathwise Monte Carlo present value, sensitivities, and standard errors (`AN01`).
#[derive(Debug, Clone)]
pub struct MonteCarloGreeks {
    /// Mean pathwise present value.
    pub present_value: f64,
    /// Monte Carlo standard error of `present_value`.
    pub pv_standard_error: f64,
    /// Mean pathwise partial derivatives keyed by [`VariableId`].
    pub sensitivities: BTreeMap<VariableId, f64>,
    /// Sample standard errors of each pathwise partial derivative keyed by [`VariableId`].
    pub sensitivity_standard_errors: BTreeMap<VariableId, f64>,
}

/// Computes pathwise `Adjoint` Monte Carlo Greeks and per-Greek standard errors for `spec` on a
/// parameterized model builder `build_model(&[Adjoint])` (`AN01`).
///
/// Reuses one `AdjointTape` per path (`O(1 path)` arena memory) so both the exact pathwise gradient
/// mean AND the path-by-path sample standard error of every Greek are reported!
///
/// # Errors
///
/// Propagates model construction or path simulation errors.
pub fn compute_mc_adjoint_greeks<B>(
    engine: &MonteCarloEngine,
    inputs: &[(VariableId, f64)],
    spec: &VanillaOptionSpec<f64>,
    build_model: B,
) -> Result<MonteCarloGreeks>
where
    B: Fn(&[Adjoint]) -> Result<Box<dyn Model<Adjoint>>>,
{
    if engine.paths < 2 {
        return Err(Error::InvalidSpecification(
            "compute_mc_adjoint_greeks requires engine.paths >= 2".into(),
        ));
    }
    let n_vars = inputs.len();
    let mut pv_stats = SampleStats::new();
    let mut greek_stats: Vec<SampleStats> = vec![SampleStats::new(); n_vars];
    let mut tape = AdjointTape::with_capacity(n_vars.max(4), 1024);

    for p_idx in 0..engine.paths {
        let (pv_val, grad) = tape.value_and_gradient(inputs, |vars| {
            let model = build_model(vars)
                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
            let adj_spec = VanillaOptionSpec {
                option_type: spec.option_type,
                strike: Adjoint::from_f64(spec.strike),
                notional: spec.notional,
                exercise: spec.exercise.clone(),
                barrier: spec.barrier.clone(),
            };
            engine
                .price_single_path_vanilla(p_idx, model.as_ref(), &adj_spec)
                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))
        })?;
        pv_stats.push(pv_val)?;
        for (i, (var_id, _)) in inputs.iter().enumerate() {
            greek_stats[i].push(grad.derivative(var_id))?;
        }
    }

    let mut sensitivities = BTreeMap::new();
    let mut sensitivity_standard_errors = BTreeMap::new();
    for ((var_id, _), st) in inputs.iter().zip(&greek_stats) {
        sensitivities.insert(var_id.clone(), st.mean());
        sensitivity_standard_errors.insert(var_id.clone(), st.standard_error());
    }

    Ok(MonteCarloGreeks {
        present_value: pv_stats.mean(),
        pv_standard_error: pv_stats.standard_error(),
        sensitivities,
        sensitivity_standard_errors,
    })
}

/// Computes common-random-number (`CRN`) central finite-difference Monte Carlo sensitivities to
/// independently cross-validate [`compute_mc_adjoint_greeks`] (`AN01`).
///
/// # Errors
///
/// Propagates model construction or Monte Carlo errors.
pub fn crn_bump_and_revalue_mc_greeks<B>(
    engine: &MonteCarloEngine,
    inputs: &[(VariableId, f64)],
    bump_size: f64,
    spec: &VanillaOptionSpec<f64>,
    build_model: B,
) -> Result<BTreeMap<VariableId, f64>>
where
    B: Fn(&[f64]) -> Result<Box<dyn Model<f64>>>,
{
    if !bump_size.is_finite() || bump_size <= 0.0 {
        return Err(Error::InvalidSpecification(
            "crn_bump_and_revalue_mc_greeks requires positive bump_size".into(),
        ));
    }
    let base_vals: Vec<f64> = inputs.iter().map(|(_, v)| *v).collect();
    let mut out = BTreeMap::new();
    for (idx, (var_id, _)) in inputs.iter().enumerate() {
        let mut up = base_vals.clone();
        let mut dn = base_vals.clone();
        let h = bump_size * base_vals[idx].abs().max(1.0);
        up[idx] += h;
        dn[idx] -= h;
        let m_up = build_model(&up)?;
        let m_dn = build_model(&dn)?;
        let pv_up = engine.price_vanilla_generic(m_up.as_ref(), spec)?;
        let pv_dn = engine.price_vanilla_generic(m_dn.as_ref(), spec)?;
        out.insert(var_id.clone(), (pv_up - pv_dn) / (2.0 * h));
    }
    Ok(out)
}

/// One row of a [`ModelRiskReport`] corresponding to one `(setup_name, model_id, engine)` run (`AN01`).
#[derive(Debug, Clone)]
pub struct SetupValuationRow {
    /// Human-readable setup label.
    pub setup_name: String,
    /// Model identifier evaluated.
    pub model_id: ModelId,
    /// Numerical engine configuration evaluated.
    pub engine: EngineSpec,
    /// Resulting present value.
    pub present_value: f64,
    /// First-order sensitivities wrt shared model/market [`VariableId`]s.
    pub sensitivities: BTreeMap<VariableId, f64>,
}

/// Cross-model / cross-engine dispersion report quantifying model risk (`AN01`).
#[derive(Debug, Clone)]
pub struct ModelRiskReport {
    /// Name of the primary (first) baseline setup.
    pub baseline_setup: String,
    /// Present value under `baseline_setup`.
    pub baseline_pv: f64,
    /// Minimum PV across all compared setups.
    pub pv_min: f64,
    /// Maximum PV across all compared setups.
    pub pv_max: f64,
    /// Peak-to-trough PV model-risk spread (`pv_max - pv_min`).
    pub max_pv_spread: f64,
    /// Peak-to-trough sensitivity spread `max(d_i) - min(d_i)` per [`VariableId`].
    pub sensitivity_spreads: BTreeMap<VariableId, f64>,
    /// Detailed per-setup valuation and sensitivity rows.
    pub rows: Vec<SetupValuationRow>,
}

/// Evaluates a [`VanillaOptionSpec`] across multiple `(setup_name, Adjoint-capable model builder, EngineSpec)`
/// candidates and builds a [`ModelRiskReport`] summarizing PV and Greek dispersion (`AN01`).
///
/// # Errors
///
/// Returns an error if `candidates` is empty or any candidate model/engine evaluation fails.
pub fn compare_model_setups<F>(
    inputs: &[(VariableId, f64)],
    spec: &VanillaOptionSpec<f64>,
    candidates: Vec<(String, EngineSpec, F)>,
) -> Result<ModelRiskReport>
where
    F: Fn(&[Adjoint]) -> Result<Box<dyn Model<Adjoint>>>,
{
    if candidates.is_empty() {
        return Err(Error::InvalidSpecification(
            "compare_model_setups requires at least one candidate setup".into(),
        ));
    }
    let mut tape = AdjointTape::with_capacity(inputs.len().max(4), 16_384);
    let mut rows = Vec::with_capacity(candidates.len());

    for (setup_name, engine, builder) in candidates {
        let mut captured_id: Option<ModelId> = None;
        let (pv, grad) = tape.value_and_gradient(inputs, |vars| {
            let model =
                builder(vars).map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
            captured_id = Some(model.id().clone());
            let adj_spec = VanillaOptionSpec {
                option_type: spec.option_type,
                strike: Adjoint::from_f64(spec.strike),
                notional: spec.notional,
                exercise: spec.exercise.clone(),
                barrier: spec.barrier.clone(),
            };
            price_vanilla_with_engine(model.as_ref(), &adj_spec, &engine)
                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))
        })?;
        let model_id = captured_id.ok_or_else(|| {
            Error::InvalidSpecification("candidate model ID was not captured".into())
        })?;
        let mut sensitivities = BTreeMap::new();
        for (var_id, _) in inputs {
            sensitivities.insert(var_id.clone(), grad.derivative(var_id));
        }
        rows.push(SetupValuationRow {
            setup_name,
            model_id,
            engine,
            present_value: pv,
            sensitivities,
        });
    }

    let baseline_setup = rows[0].setup_name.clone();
    let baseline_pv = rows[0].present_value;
    let pv_min = rows
        .iter()
        .map(|r| r.present_value)
        .fold(f64::INFINITY, f64::min);
    let pv_max = rows
        .iter()
        .map(|r| r.present_value)
        .fold(f64::NEG_INFINITY, f64::max);

    let mut sensitivity_spreads = BTreeMap::new();
    for (var_id, _) in inputs {
        let lo = rows
            .iter()
            .map(|r| r.sensitivities.get(var_id).copied().unwrap_or(0.0))
            .fold(f64::INFINITY, f64::min);
        let hi = rows
            .iter()
            .map(|r| r.sensitivities.get(var_id).copied().unwrap_or(0.0))
            .fold(f64::NEG_INFINITY, f64::max);
        sensitivity_spreads.insert(var_id.clone(), hi - lo);
    }

    Ok(ModelRiskReport {
        baseline_setup,
        baseline_pv,
        pv_min,
        pv_max,
        max_pv_spread: pv_max - pv_min,
        sensitivity_spreads,
        rows,
    })
}
