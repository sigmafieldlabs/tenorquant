//! Hedge sets, minimum-norm/minimum-variance hedge solvers, risk-based bid-offer charges, and
//! pre-trade impact analytics (`AN07`).

use std::collections::{BTreeMap, BTreeSet};

use tenorquant_core::{Currency, Dual, Matrix};
use tenorquant_data::QuoteKey;
use tenorquant_market::{ChainSolveResult, Error, MarketContext, Result, SolveResult};

use crate::{Portfolio, RiskMatrix, RiskUnit, RiskVector, Trade, VarResult, covariance_var};

/// Specification of one liquid hedging instrument in a [`HedgeSet`].
#[derive(Debug, Clone, PartialEq)]
pub struct HedgeInstrumentSpec {
    /// Stable hedge instrument identifier (e.g. `"OIS-2Y"`, `"OIS-10Y"`, `"SR3-Z7"`).
    pub id: String,
    /// First-order quote-bucketed delta (`PV / +1bp`) per `+1.0` unit quantity of this hedge.
    pub sensitivities: RiskVector,
    /// Non-negative half-spread execution cost in reporting currency per `1.0` unit quantity.
    pub unit_half_spread_cost: f64,
    /// Optional lower bound on executable hedge quantity.
    pub min_quantity: Option<f64>,
    /// Optional upper bound on executable hedge quantity.
    pub max_quantity: Option<f64>,
    /// Optional discrete lot/contract rounding increment (`> 0.0`).
    pub lot_size: Option<f64>,
}

impl HedgeInstrumentSpec {
    /// Creates an unconstrained hedge instrument specification with unit half-spread cost `0.0`.
    pub fn new(id: impl Into<String>, sensitivities: RiskVector) -> Self {
        Self {
            id: id.into(),
            sensitivities,
            unit_half_spread_cost: 0.0,
            min_quantity: None,
            max_quantity: None,
            lot_size: None,
        }
    }

    /// Sets the per-unit half-spread execution cost (`>= 0.0`).
    pub fn with_half_spread_cost(mut self, cost: f64) -> Self {
        self.unit_half_spread_cost = cost;
        self
    }

    /// Sets `[min_quantity, max_quantity]` bounds on executable quantity.
    pub fn with_bounds(mut self, min_quantity: Option<f64>, max_quantity: Option<f64>) -> Self {
        self.min_quantity = min_quantity;
        self.max_quantity = max_quantity;
        self
    }

    /// Sets a positive discrete contract/notional lot size.
    pub fn with_lot_size(mut self, lot_size: f64) -> Self {
        self.lot_size = Some(lot_size);
        self
    }

    fn validate(&self) -> Result<()> {
        if self.id.trim().is_empty()
            || !self.unit_half_spread_cost.is_finite()
            || self.unit_half_spread_cost < 0.0
            || self.sensitivities.values.values().any(|v| !v.is_finite())
        {
            return Err(Error::InvalidSpecification(format!(
                "invalid hedge instrument spec {:?}",
                self.id
            )));
        }
        if let Some(lot) = self.lot_size
            && (!lot.is_finite() || lot <= 0.0)
        {
            return Err(Error::InvalidSpecification(format!(
                "hedge instrument {} lot_size must be positive and finite",
                self.id
            )));
        }
        if let (Some(lo), Some(hi)) = (self.min_quantity, self.max_quantity)
            && (!lo.is_finite() || !hi.is_finite() || lo > hi)
        {
            return Err(Error::InvalidSpecification(format!(
                "hedge instrument {} bounds [{lo}, {hi}] are invalid",
                self.id
            )));
        }
        Ok(())
    }

    fn apply_execution_constraints(&self, raw_qty: f64) -> f64 {
        let rounded = match self.lot_size {
            Some(lot) if lot > 0.0 => (raw_qty / lot).round() * lot,
            _ => raw_qty,
        };
        let lo = self.min_quantity.unwrap_or(f64::NEG_INFINITY);
        let hi = self.max_quantity.unwrap_or(f64::INFINITY);
        rounded.clamp(lo, hi)
    }
}

/// Validated ordered set of liquid hedging instruments (`AN07`).
#[derive(Debug, Clone, PartialEq)]
pub struct HedgeSet {
    /// Ordered hedge instrument specs.
    pub instruments: Vec<HedgeInstrumentSpec>,
}

impl HedgeSet {
    /// Validates uniqueness and bounds across `instruments`.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty set, duplicate IDs, or invalid bounds/costs.
    pub fn new(instruments: Vec<HedgeInstrumentSpec>) -> Result<Self> {
        if instruments.is_empty() {
            return Err(Error::InvalidSpecification(
                "HedgeSet requires at least one hedge instrument".into(),
            ));
        }
        let mut ids = BTreeSet::new();
        for inst in &instruments {
            inst.validate()?;
            if !ids.insert(inst.id.clone()) {
                return Err(Error::InvalidSpecification(format!(
                    "duplicate hedge instrument ID {}",
                    inst.id
                )));
            }
        }
        Ok(Self { instruments })
    }

    /// Builds a [`HedgeSet`] directly from `(unit_trade, unit_half_spread_cost)` pairs on a
    /// single-stage [`SolveResult<Dual>`], converting sensitivities into `reporting_currency`.
    ///
    /// # Errors
    ///
    /// Propagates pricing, FX conversion, or [`HedgeSet::new`] validation errors.
    pub fn from_solved_trades(
        trades: &[(Trade, f64)],
        solved: &SolveResult<Dual>,
        context: &MarketContext,
        reporting_currency: Currency,
    ) -> Result<Self> {
        let mut specs = Vec::with_capacity(trades.len());
        for (trade, cost) in trades {
            let single = Portfolio::new(vec![trade.clone()])?;
            let total_pv = single
                .pv(&solved.market, context, reporting_currency)?
                .total;
            let values = quote_delta_from_dual(
                &total_pv,
                &solved.variables,
                &solved.parameter_sensitivity,
                &solved.quote_keys,
            )?;
            specs.push(
                HedgeInstrumentSpec::new(
                    trade.id.clone(),
                    RiskVector {
                        unit: RiskUnit::PvPerBasisPoint,
                        values,
                    },
                )
                .with_half_spread_cost(*cost),
            );
        }
        Self::new(specs)
    }

    /// Builds a [`HedgeSet`] directly from `(unit_trade, unit_half_spread_cost)` pairs on a
    /// multi-stage [`ChainSolveResult<Dual>`].
    ///
    /// # Errors
    ///
    /// Propagates pricing, FX conversion, or [`HedgeSet::new`] validation errors.
    pub fn from_chain_solved_trades(
        trades: &[(Trade, f64)],
        solved: &ChainSolveResult<Dual>,
        context: &MarketContext,
        reporting_currency: Currency,
    ) -> Result<Self> {
        let mut specs = Vec::with_capacity(trades.len());
        for (trade, cost) in trades {
            let single = Portfolio::new(vec![trade.clone()])?;
            let total_pv = single
                .pv(&solved.market, context, reporting_currency)?
                .total;
            let values = quote_delta_from_dual(
                &total_pv,
                &solved.variables,
                &solved.parameter_sensitivity,
                &solved.quote_keys,
            )?;
            specs.push(
                HedgeInstrumentSpec::new(
                    trade.id.clone(),
                    RiskVector {
                        unit: RiskUnit::PvPerBasisPoint,
                        values,
                    },
                )
                .with_half_spread_cost(*cost),
            );
        }
        Self::new(specs)
    }
}

fn quote_delta_from_dual(
    pv: &Dual,
    variables: &[tenorquant_core::VariableId],
    parameter_sensitivity: &Matrix,
    quote_keys: &[QuoteKey],
) -> Result<BTreeMap<QuoteKey, f64>> {
    if variables.len() != parameter_sensitivity.rows()
        || quote_keys.len() != parameter_sensitivity.columns()
    {
        return Err(dim_error());
    }
    let mut values = BTreeMap::new();
    for (col, key) in quote_keys.iter().enumerate() {
        let mut sens = 0.0_f64;
        for (row, var) in variables.iter().enumerate() {
            sens += pv.derivative(var) * parameter_sensitivity.get(row, col)?;
        }
        values.insert(key.clone(), sens * 1e-4);
    }
    Ok(values)
}

/// Optimization objective for [`solve_hedge`].
#[derive(Debug, Clone, PartialEq)]
pub enum HedgeObjective {
    /// Minimizes `||target_delta + J_H * h||_2^2 + damping * ||h||_2^2` across the union of all
    /// active quote keys (Moore–Penrose minimum-norm exact cancellation when `damping == 0.0`).
    MinimumResidualNorm {
        /// Non-negative Tikhonov regularisation weight.
        damping: f64,
    },
    /// Minimizes `(g_0 + G_H * h)^T * covariance * (g_0 + G_H * h) + cost_penalty * ||h||_2^2`
    /// where `g = 1e4 * delta` maps bp sensitivities onto `covariance` (in decimal quote units²).
    MinimumVariance {
        /// Ordered quote universe indexing rows/columns of `covariance`.
        quote_keys: Vec<QuoteKey>,
        /// Symmetric PSD quote-change covariance matrix.
        covariance: Matrix,
        /// Non-negative L2 quadratic trade-size penalty.
        cost_penalty: f64,
    },
}

/// Recommended hedge trade quantity and execution cost for one [`HedgeInstrumentSpec`].
#[derive(Debug, Clone, PartialEq)]
pub struct HedgeOrder {
    /// Hedge instrument ID.
    pub instrument_id: String,
    /// Continuous unconstrained optimal quantity.
    pub raw_quantity: f64,
    /// Lot-rounded and box-clamped executable quantity.
    pub executable_quantity: f64,
    /// Half-spread transaction cost `|executable_quantity| * unit_half_spread_cost`.
    pub bid_offer_cost: f64,
}

/// Deterministic hedge construction and residual-risk report (`AN07`).
#[derive(Debug, Clone, PartialEq)]
pub struct HedgeSolution {
    /// Recommended hedge orders in [`HedgeSet`] order.
    pub orders: Vec<HedgeOrder>,
    /// Unhedged target quote delta.
    pub unhedged_delta: RiskVector,
    /// Post-hedge residual quote delta (`unhedged_delta + sum_j executable_quantity_j * delta_j`).
    pub residual_delta: RiskVector,
    /// Euclidean norm of `unhedged_delta` across all quote buckets.
    pub unhedged_l2_norm: f64,
    /// Euclidean norm of `residual_delta` across all quote buckets.
    pub residual_l2_norm: f64,
    /// Sum of `bid_offer_cost` across all orders.
    pub total_bid_offer_cost: f64,
    /// Fraction of portfolio factor variance eliminated (`1 - post_var / pre_var`) under
    /// [`HedgeObjective::MinimumVariance`].
    pub variance_reduction_ratio: Option<f64>,
}

fn transpose_matrix(matrix: &Matrix) -> Result<Matrix> {
    let mut out = Matrix::zeros(matrix.columns(), matrix.rows());
    for r in 0..matrix.rows() {
        for c in 0..matrix.columns() {
            out.set(c, r, matrix.get(r, c)?)?;
        }
    }
    Ok(out)
}

fn general_pseudo_inverse(matrix: &Matrix) -> Result<Matrix> {
    if matrix.rows() >= matrix.columns() {
        Ok(matrix.pseudo_inverse()?)
    } else {
        let t = transpose_matrix(matrix)?;
        let pinv_t = t.pseudo_inverse()?;
        transpose_matrix(&pinv_t)
    }
}

/// Solves for optimal hedge quantities neutralizing `target_delta` using `hedge_set` under
/// `objective`.
///
/// # Errors
///
/// Returns an error for non-finite target sensitivities, negative regularisation weights,
/// incompatible covariance dimensions, or SVD failure.
pub fn solve_hedge(
    target_delta: &RiskVector,
    hedge_set: &HedgeSet,
    objective: &HedgeObjective,
) -> Result<HedgeSolution> {
    if target_delta.values.values().any(|v| !v.is_finite()) {
        return Err(Error::InvalidSpecification(
            "target_delta contains non-finite values".into(),
        ));
    }
    let m = hedge_set.instruments.len();

    let raw_h = match objective {
        HedgeObjective::MinimumResidualNorm { damping } => {
            if !damping.is_finite() || *damping < 0.0 {
                return Err(Error::InvalidSpecification(
                    "MinimumResidualNorm damping must be finite and non-negative".into(),
                ));
            }
            let mut key_set = BTreeSet::new();
            key_set.extend(target_delta.values.keys().cloned());
            for inst in &hedge_set.instruments {
                key_set.extend(inst.sensitivities.values.keys().cloned());
            }
            let keys: Vec<QuoteKey> = key_set.into_iter().collect();
            if keys.is_empty() {
                vec![0.0; m]
            } else {
                let q = keys.len();
                let mut j_mat = Matrix::zeros(q, m);
                let mut d0 = Vec::with_capacity(q);
                for (r, key) in keys.iter().enumerate() {
                    d0.push(target_delta.get(key));
                    for (c, inst) in hedge_set.instruments.iter().enumerate() {
                        j_mat.set(r, c, inst.sensitivities.get(key))?;
                    }
                }
                if *damping == 0.0 {
                    let pinv = general_pseudo_inverse(&j_mat)?;
                    let mut sol = vec![0.0; m];
                    for (i, out) in sol.iter_mut().enumerate() {
                        for (k, &val) in d0.iter().enumerate() {
                            *out -= pinv.get(i, k)? * val;
                        }
                    }
                    sol
                } else {
                    let mut normal = Matrix::zeros(m, m);
                    let mut rhs = vec![0.0; m];
                    for i in 0..m {
                        let mut b_i = 0.0_f64;
                        for r in 0..q {
                            b_i -= j_mat.get(r, i)? * d0.get(r).copied().unwrap_or(0.0);
                        }
                        *rhs.get_mut(i).ok_or_else(dim_error)? = b_i;
                        for j in 0..m {
                            let mut s = if i == j { *damping } else { 0.0 };
                            for r in 0..q {
                                s += j_mat.get(r, i)? * j_mat.get(r, j)?;
                            }
                            normal.set(i, j, s)?;
                        }
                    }
                    let inv = normal.pseudo_inverse()?;
                    let mut sol = vec![0.0; m];
                    for (i, out) in sol.iter_mut().enumerate() {
                        for (j, &b_j) in rhs.iter().enumerate() {
                            *out += inv.get(i, j)? * b_j;
                        }
                    }
                    sol
                }
            }
        }
        HedgeObjective::MinimumVariance {
            quote_keys,
            covariance,
            cost_penalty,
        } => {
            let q = quote_keys.len();
            if q == 0
                || covariance.rows() != q
                || covariance.columns() != q
                || !cost_penalty.is_finite()
                || *cost_penalty < 0.0
            {
                return Err(Error::InvalidSpecification(
                    "MinimumVariance quote_keys, covariance, or cost_penalty is invalid".into(),
                ));
            }
            let mut g_mat = Matrix::zeros(q, m);
            let mut g0 = Vec::with_capacity(q);
            for (r, key) in quote_keys.iter().enumerate() {
                g0.push(target_delta.get(key) * 1e4);
                for (c, inst) in hedge_set.instruments.iter().enumerate() {
                    g_mat.set(r, c, inst.sensitivities.get(key) * 1e4)?;
                }
            }
            // Form normal equations `(G^T * Sigma * G + penalty * I) h = -G^T * Sigma * g0`
            let mut sigma_g = Matrix::zeros(q, m);
            let mut sigma_g0 = vec![0.0; q];
            for r in 0..q {
                let mut sg0 = 0.0_f64;
                for k in 0..q {
                    let cik = covariance.get(r, k)?;
                    sg0 += cik * g0.get(k).copied().unwrap_or(0.0);
                }
                *sigma_g0.get_mut(r).ok_or_else(dim_error)? = sg0;
                for c in 0..m {
                    let mut sgc = 0.0_f64;
                    for k in 0..q {
                        sgc += covariance.get(r, k)? * g_mat.get(k, c)?;
                    }
                    sigma_g.set(r, c, sgc)?;
                }
            }
            let mut normal = Matrix::zeros(m, m);
            let mut rhs = vec![0.0; m];
            for i in 0..m {
                let mut b_i = 0.0_f64;
                for r in 0..q {
                    b_i -= g_mat.get(r, i)? * sigma_g0.get(r).copied().unwrap_or(0.0);
                }
                *rhs.get_mut(i).ok_or_else(dim_error)? = b_i;
                for j in 0..m {
                    let mut s = if i == j { *cost_penalty } else { 0.0 };
                    for r in 0..q {
                        s += g_mat.get(r, i)? * sigma_g.get(r, j)?;
                    }
                    normal.set(i, j, s)?;
                }
            }
            let inv = normal.pseudo_inverse()?;
            let mut sol = vec![0.0; m];
            for (i, out) in sol.iter_mut().enumerate() {
                for (j, &b_j) in rhs.iter().enumerate() {
                    *out += inv.get(i, j)? * b_j;
                }
            }
            sol
        }
    };

    let mut all_keys = BTreeSet::new();
    all_keys.extend(target_delta.values.keys().cloned());
    for inst in &hedge_set.instruments {
        all_keys.extend(inst.sensitivities.values.keys().cloned());
    }

    let mut orders = Vec::with_capacity(m);
    let mut total_cost = 0.0_f64;
    for (inst, &raw_qty) in hedge_set.instruments.iter().zip(&raw_h) {
        let exec_qty = inst.apply_execution_constraints(raw_qty);
        let cost = exec_qty.abs() * inst.unit_half_spread_cost;
        total_cost += cost;
        orders.push(HedgeOrder {
            instrument_id: inst.id.clone(),
            raw_quantity: raw_qty,
            executable_quantity: exec_qty,
            bid_offer_cost: cost,
        });
    }

    let mut residual_map = BTreeMap::new();
    let mut unhedged_sq = 0.0_f64;
    let mut residual_sq = 0.0_f64;
    for key in &all_keys {
        let u = target_delta.get(key);
        let mut r = u;
        for (inst, order) in hedge_set.instruments.iter().zip(&orders) {
            r += order.executable_quantity * inst.sensitivities.get(key);
        }
        unhedged_sq += u * u;
        residual_sq += r * r;
        residual_map.insert(key.clone(), r);
    }
    let residual_delta = RiskVector {
        unit: target_delta.unit,
        values: residual_map,
    };

    let variance_reduction_ratio = match objective {
        HedgeObjective::MinimumVariance {
            quote_keys,
            covariance,
            ..
        } => {
            let pre_var = delta_quadratic_variance(target_delta, quote_keys, covariance)?;
            let post_var = delta_quadratic_variance(&residual_delta, quote_keys, covariance)?;
            if pre_var > 1e-16 {
                Some(1.0 - post_var / pre_var)
            } else {
                Some(0.0)
            }
        }
        HedgeObjective::MinimumResidualNorm { .. } => None,
    };

    Ok(HedgeSolution {
        orders,
        unhedged_delta: target_delta.clone(),
        residual_delta,
        unhedged_l2_norm: unhedged_sq.sqrt(),
        residual_l2_norm: residual_sq.sqrt(),
        total_bid_offer_cost: total_cost,
        variance_reduction_ratio,
    })
}

fn delta_quadratic_variance(
    delta_vec: &RiskVector,
    quote_keys: &[QuoteKey],
    covariance: &Matrix,
) -> Result<f64> {
    let q = quote_keys.len();
    let mut g = Vec::with_capacity(q);
    for k in quote_keys {
        g.push(delta_vec.get(k) * 1e4);
    }
    let mut var = 0.0_f64;
    for i in 0..q {
        for j in 0..q {
            var += g.get(i).copied().unwrap_or(0.0)
                * covariance.get(i, j)?
                * g.get(j).copied().unwrap_or(0.0);
        }
    }
    if var < -1e-8 {
        return Err(Error::InvalidSpecification(
            "covariance produced negative portfolio variance".into(),
        ));
    }
    Ok(var.max(0.0))
}

/// Computes a covariance-netted risk-based bid-offer / liquidation charge
/// `risk_multiplier * sqrt((1e4 * delta)^T * covariance * (1e4 * delta))`.
///
/// Accounts for natural correlation offsets across curve tenors (e.g. a 2s10s spread or 2s5s10s
/// butterfly incurs a fraction of the naive sum of gross leg bid-offer spreads).
///
/// # Errors
///
/// Returns an error for negative `risk_multiplier` or invalid covariance dimensions.
pub fn risk_based_bid_offer_charge(
    delta_vec: &RiskVector,
    quote_keys: &[QuoteKey],
    covariance: &Matrix,
    risk_multiplier: f64,
) -> Result<f64> {
    if !risk_multiplier.is_finite()
        || risk_multiplier < 0.0
        || covariance.rows() != quote_keys.len()
        || covariance.columns() != quote_keys.len()
    {
        return Err(Error::InvalidSpecification(
            "risk_based_bid_offer_charge requires non-negative multiplier and matching covariance"
                .into(),
        ));
    }
    let var = delta_quadratic_variance(delta_vec, quote_keys, covariance)?;
    Ok(risk_multiplier * var.sqrt())
}

/// Pre-trade book state passed to [`evaluate_pre_trade_impact`].
#[derive(Debug, Clone, PartialEq)]
pub struct PreTradeBookState {
    /// Current book PV in reporting currency.
    pub pv: f64,
    /// Current book quote-bucketed delta.
    pub delta: RiskVector,
    /// Optional current book quote gamma.
    pub gamma: Option<RiskMatrix>,
}

/// Candidate trade risk state passed to [`evaluate_pre_trade_impact`].
#[derive(Debug, Clone, PartialEq)]
pub struct PreTradeCandidate {
    /// Candidate standalone PV in reporting currency.
    pub pv: f64,
    /// Candidate standalone quote-bucketed delta.
    pub delta: RiskVector,
    /// Optional candidate standalone quote gamma.
    pub gamma: Option<RiskMatrix>,
}

/// Optional covariance and confidence inputs for pre-trade VaR and bid-offer impact.
#[derive(Debug, Clone, PartialEq)]
pub struct PreTradeRiskModel {
    /// Ordered quote universe indexing `covariance`.
    pub quote_keys: Vec<QuoteKey>,
    /// Horizon quote-change covariance matrix (in decimal quote units²).
    pub covariance: Matrix,
    /// VaR confidence level in `(0, 1)`.
    pub confidence: f64,
    /// Multiplier for [`risk_based_bid_offer_charge`].
    pub bid_offer_risk_multiplier: f64,
}

/// Pre-trade marginal PV, delta/gamma, VaR, and risk-based bid-offer impact report (`AN07`).
#[derive(Debug, Clone, PartialEq)]
pub struct PreTradeImpactReport {
    /// Pre-trade book PV.
    pub pre_trade_pv: f64,
    /// Candidate trade PV.
    pub candidate_pv: f64,
    /// Post-trade combined PV.
    pub post_trade_pv: f64,
    /// Candidate delta (`post_trade_delta - pre_trade_delta`).
    pub incremental_delta: RiskVector,
    /// Post-trade combined quote delta.
    pub post_trade_delta: RiskVector,
    /// Gross L1 norm of pre-trade delta (`sum |delta_i|`).
    pub pre_trade_l1_delta: f64,
    /// Gross L1 norm of post-trade delta (`sum |post_delta_i|`).
    pub post_trade_l1_delta: f64,
    /// Post-trade combined quote gamma when both pre-trade and candidate gammas are supplied.
    pub post_trade_gamma: Option<RiskMatrix>,
    /// Pre-trade parametric VaR/ES when `risk_model` is supplied.
    pub pre_trade_var: Option<VarResult>,
    /// Post-trade parametric VaR/ES when `risk_model` is supplied.
    pub post_trade_var: Option<VarResult>,
    /// Marginal VaR change `post_trade_var - pre_trade_var` (negative when risk-reducing!).
    pub incremental_var: Option<f64>,
    /// Marginal change in covariance-netted bid-offer charge (`post_charge - pre_charge`).
    pub incremental_bid_offer_charge: Option<f64>,
}

/// Evaluates the exact marginal PV, delta, gamma, parametric VaR, and risk-based bid-offer impact
/// of adding `candidate` to `book`.
///
/// # Errors
///
/// Propagates non-finite input or covariance/VaR errors.
pub fn evaluate_pre_trade_impact(
    book: &PreTradeBookState,
    candidate: &PreTradeCandidate,
    risk_model: Option<&PreTradeRiskModel>,
) -> Result<PreTradeImpactReport> {
    if !book.pv.is_finite() || !candidate.pv.is_finite() {
        return Err(Error::InvalidSpecification(
            "pre-trade PV values must be finite".into(),
        ));
    }
    let mut keys = BTreeSet::new();
    keys.extend(book.delta.values.keys().cloned());
    keys.extend(candidate.delta.values.keys().cloned());

    let mut post_map = BTreeMap::new();
    let mut pre_l1 = 0.0_f64;
    let mut post_l1 = 0.0_f64;
    for key in keys {
        let b = book.delta.get(&key);
        let c = candidate.delta.get(&key);
        let p = b + c;
        pre_l1 += b.abs();
        post_l1 += p.abs();
        post_map.insert(key, p);
    }
    let post_trade_delta = RiskVector {
        unit: book.delta.unit,
        values: post_map,
    };

    let post_trade_gamma = match (&book.gamma, &candidate.gamma) {
        (Some(bg), Some(cg)) => {
            let mut g_keys = BTreeSet::new();
            g_keys.extend(bg.values.keys().cloned());
            g_keys.extend(cg.values.keys().cloned());
            let mut g_map = BTreeMap::new();
            for (k1, k2) in g_keys {
                g_map.insert(
                    (k1.clone(), k2.clone()),
                    bg.get(&k1, &k2) + cg.get(&k1, &k2),
                );
            }
            Some(RiskMatrix {
                unit: bg.unit,
                values: g_map,
            })
        }
        _ => None,
    };

    let (pre_var, post_var, inc_var, inc_bo) = if let Some(model) = risk_model {
        let q = model.quote_keys.len();
        let zeros = vec![0.0; q];
        let w_pre: Vec<f64> = model
            .quote_keys
            .iter()
            .map(|k| book.delta.get(k) * 1e4)
            .collect();
        let w_post: Vec<f64> = model
            .quote_keys
            .iter()
            .map(|k| post_trade_delta.get(k) * 1e4)
            .collect();
        let pv_pre = covariance_var(&zeros, &model.covariance, &w_pre, model.confidence)?;
        let pv_post = covariance_var(&zeros, &model.covariance, &w_post, model.confidence)?;
        let ivar = pv_post.value_at_risk - pv_pre.value_at_risk;

        let pre_charge = risk_based_bid_offer_charge(
            &book.delta,
            &model.quote_keys,
            &model.covariance,
            model.bid_offer_risk_multiplier,
        )?;
        let post_charge = risk_based_bid_offer_charge(
            &post_trade_delta,
            &model.quote_keys,
            &model.covariance,
            model.bid_offer_risk_multiplier,
        )?;
        (
            Some(pv_pre),
            Some(pv_post),
            Some(ivar),
            Some(post_charge - pre_charge),
        )
    } else {
        (None, None, None, None)
    };

    Ok(PreTradeImpactReport {
        pre_trade_pv: book.pv,
        candidate_pv: candidate.pv,
        post_trade_pv: book.pv + candidate.pv,
        incremental_delta: candidate.delta.clone(),
        post_trade_delta,
        pre_trade_l1_delta: pre_l1,
        post_trade_l1_delta: post_l1,
        post_trade_gamma,
        pre_trade_var: pre_var,
        post_trade_var: post_var,
        incremental_var: inc_var,
        incremental_bid_offer_charge: inc_bo,
    })
}

fn dim_error() -> Error {
    Error::InvalidSpecification("hedge solver vector dimension mismatch".into())
}
