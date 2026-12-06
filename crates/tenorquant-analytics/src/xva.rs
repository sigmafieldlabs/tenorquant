//! Asset-neutral counterparty valuation adjustments (`CVA`, `DVA`, `FVA`, `ColVA`, `MVA`, `KVA`),
//! survival-curve `Adjoint` sensitivities, and pre-trade incremental XVA (`AN04`).
//!
//! Survival curves are read from [`Market`] by [`CurveId`] as ordinary `MK01` curves (`S(t) = curve.value(date)`),
//! keeping `AN04` completely independent of any asset-class pack.

use std::collections::BTreeMap;

use tenorquant_core::{
    Adjoint, AdjointTape, Date, Diagnostic, Diagnostics, Real, Severity, VariableId,
    diagnostic_code,
};
use tenorquant_market::{Curve, CurveId, Error, Market, MarketContext, NodeCurve, Result};
use tenorquant_pricing::{
    ExposureCube, ExposureMarketBinding, ExposurePosition, ExposureSimulationConfig, Model,
    simulate_exposure_cube,
};

/// Diagnostic code noting the standard independent credit-exposure assumption prior to `P7` WWR models.
pub const XVA_INDEPENDENT_CREDIT_DIAGNOSTIC: &str = "analytics.xva.independent-credit-assumption";

/// Counterparty and own credit parameters for [`compute_xva`] (`AN04`).
#[derive(Debug, Clone)]
pub struct XvaCreditSpec {
    /// Counterparty survival-probability curve ID in `Market` (`S_C(t) in (0, 1]`).
    pub cpty_survival_curve: CurveId,
    /// Counterparty recovery rate $R_C \in [0, 1)$ (`LGD_C = 1 - R_C`).
    pub cpty_recovery_rate: f64,
    /// Optional own (bank) survival-probability curve ID for bilateral CVA/DVA/FVA (`None` => risk-free own credit `S_B(t) = 1`).
    pub own_survival_curve: Option<CurveId>,
    /// Own recovery rate $R_B \in [0, 1)$ (`LGD_B = 1 - R_B`).
    pub own_recovery_rate: f64,
}

/// Funding, collateral-spread, initial-margin (`MVA`), and regulatory-capital (`KVA`) inputs (`AN04`).
#[derive(Debug, Clone)]
pub struct XvaFundingAndCapitalSpec {
    /// Unsecured treasury borrowing spread $s_{\mathrm{borrow}} \ge 0$ over risk-free discounting (drives `FCA`).
    pub borrowing_spread: f64,
    /// Unsecured treasury lending / placement spread $s_{\mathrm{lend}}$ over risk-free discounting (drives `FBA`).
    pub lending_spread: f64,
    /// Spread paid on posted/received VM collateral above risk-free rate (drives `ColVA`).
    pub collateral_spread: f64,
    /// Spread cost of funding posted segregated Initial Margin (drives `MVA`).
    pub im_funding_spread: f64,
    /// Optional deterministic / dynamic Initial Margin profile $\mathrm{IM}(t_k)$ at `cube.dates` (`len == cube.dates.len()` or empty).
    pub projected_im_profile: Vec<f64>,
    /// Optional projected regulatory capital profile $K_{\mathrm{reg}}(t_k)$ (e.g. `8% * RWA_SACCR(t_k)`) at `cube.dates`.
    pub projected_capital_profile: Vec<f64>,
    /// Shareholder hurdle rate $h_{\mathrm{KVA}} \ge 0$ applied to projected regulatory capital (e.g. `0.10` for 10%).
    pub capital_hurdle_rate: f64,
}

impl Default for XvaFundingAndCapitalSpec {
    fn default() -> Self {
        Self {
            borrowing_spread: 0.0,
            lending_spread: 0.0,
            collateral_spread: 0.0,
            im_funding_spread: 0.0,
            projected_im_profile: Vec::new(),
            projected_capital_profile: Vec::new(),
            capital_hurdle_rate: 0.0,
        }
    }
}

/// Complete XVA valuation breakdown (`AN04`).
///
/// Sign convention follows Gregory (2020) / ORE cost convention:
/// - `unilateral_cva >= 0`, `bilateral_cva >= 0`: positive charge (cost to the desk);
/// - `bilateral_dva >= 0`: positive benefit magnitude (`net_cva_dva = bilateral_cva - bilateral_dva`);
/// - `fca >= 0` (funding cost), `fba >= 0` (funding benefit), `fva_asymmetric = fca - fba`,
///   `fva_symmetric = borrowing_spread * integral(DiscEPE - DiscENE)`;
/// - `mva >= 0`, `kva >= 0`: positive initial-margin and capital costs;
/// - `total_xva = bilateral_cva - bilateral_dva + fva_asymmetric + colva + mva + kva` (net XVA charge to deduct from risk-free PV).
#[derive(Debug, Clone)]
pub struct XvaResult<T: Real = f64> {
    /// Unilateral CVA (ignoring own default).
    pub unilateral_cva: T,
    /// Bilateral CVA weighted by own survival $S_B(t)$.
    pub bilateral_cva: T,
    /// Bilateral DVA magnitude weighted by counterparty survival $S_C(t)$.
    pub bilateral_dva: T,
    /// Funding Cost Adjustment (`FCA`).
    pub fca: T,
    /// Funding Benefit Adjustment (`FBA`).
    pub fba: T,
    /// Symmetric FVA using `borrowing_spread` on both `FCA` and `FBA`.
    pub fva_symmetric: T,
    /// Asymmetric FVA (`FCA - FBA`).
    pub fva_asymmetric: T,
    /// Collateral Valuation Adjustment (`ColVA`) on expected discounted collateral balance.
    pub colva: T,
    /// Margin Valuation Adjustment (`MVA`) on segregated Initial Margin.
    pub mva: T,
    /// Capital Valuation Adjustment (`KVA`) on projected regulatory capital.
    pub kva: T,
    /// Net total XVA cost (`bilateral_cva - bilateral_dva + fva_asymmetric + colva + mva + kva`).
    pub total_xva: T,
    /// Calculation diagnostics (including the explicit independent credit/market assumption note).
    pub diagnostics: Diagnostics,
}

/// Evaluates generic `T: Real` XVA integrals over a simulated [`ExposureCube`] and survival curves
/// read from `market` (`AN04`).
///
/// Supports `f64`, `Dual`, `Dual2`, `DenseDual`, and `Adjoint` survival curves so credit-spread /
/// hazard sensitivities of CVA, DVA, FVA, and MVA propagate analytically!
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] on invalid recovery rates or mismatched profile lengths,
/// or propagates missing survival-curve errors.
pub fn compute_xva_generic<T: Real>(
    cube: &ExposureCube,
    market: &Market<T>,
    discount_curve_id: &CurveId,
    credit: &XvaCreditSpec,
    funding: &XvaFundingAndCapitalSpec,
) -> Result<XvaResult<T>> {
    if !(0.0..1.0).contains(&credit.cpty_recovery_rate)
        || !(0.0..1.0).contains(&credit.own_recovery_rate)
    {
        return Err(Error::InvalidSpecification(
            "XVA recovery rates must lie in [0, 1)".into(),
        ));
    }
    let n_obs = cube.dates.len();
    if (!funding.projected_im_profile.is_empty() && funding.projected_im_profile.len() != n_obs)
        || (!funding.projected_capital_profile.is_empty()
            && funding.projected_capital_profile.len() != n_obs)
    {
        return Err(Error::InvalidSpecification(
            "projected IM / capital profiles must either be empty or match cube.dates.len()".into(),
        ));
    }

    let disc = market.curve(discount_curve_id)?;
    let cpty_surv = market.curve(&credit.cpty_survival_curve)?;
    let own_surv: Option<std::sync::Arc<dyn Curve<T>>> = match &credit.own_survival_curve {
        Some(id) => Some(market.curve(id)?),
        None => None,
    };

    // Expected discounted collateral balance at each step `E[C_m(t_k) / N_m(t_k)]`
    let inv_m = 1.0 / (cube.mtm_cube.len().max(1) as f64);
    let mut disc_coll = Vec::with_capacity(n_obs);
    for j in 0..n_obs {
        let mut s_c = 0.0_f64;
        for p in 0..cube.mtm_cube.len() {
            let num = cube.numeraire_cube[p][j].max(1e-16);
            s_c += cube.collateral_cube[p][j] / num;
        }
        disc_coll.push(s_c * inv_m);
    }

    // Build integration knots `[t_0 = 0, t_1, ..., t_K]`
    let mut knot_dates: Vec<Date> = Vec::with_capacity(n_obs + 1);
    let mut knot_times: Vec<f64> = Vec::with_capacity(n_obs + 1);
    let mut depe: Vec<f64> = Vec::with_capacity(n_obs + 1);
    let mut dene: Vec<f64> = Vec::with_capacity(n_obs + 1);
    let mut dcol: Vec<f64> = Vec::with_capacity(n_obs + 1);
    let mut dim_prof: Vec<f64> = Vec::with_capacity(n_obs + 1);
    let mut dcap_prof: Vec<f64> = Vec::with_capacity(n_obs + 1);

    knot_dates.push(cube.valuation_date);
    knot_times.push(0.0);
    let init_net = cube.initial_mtm - cube.initial_collateral;
    depe.push(init_net.max(0.0));
    dene.push((-init_net).max(0.0));
    dcol.push(0.0);
    dim_prof.push(funding.projected_im_profile.first().copied().unwrap_or(0.0));
    dcap_prof.push(
        funding
            .projected_capital_profile
            .first()
            .copied()
            .unwrap_or(0.0),
    );

    for (j, &dc_j) in disc_coll.iter().enumerate().take(n_obs) {
        knot_dates.push(cube.dates[j]);
        knot_times.push(cube.times[j]);
        depe.push(cube.discounted_epe[j]);
        dene.push(cube.discounted_ene[j]);
        dcol.push(dc_j);
        let df_j = disc.value(cube.dates[j])?.value();
        dim_prof.push(funding.projected_im_profile.get(j).copied().unwrap_or(0.0) * df_j);
        dcap_prof.push(
            funding
                .projected_capital_profile
                .get(j)
                .copied()
                .unwrap_or(0.0)
                * df_j,
        );
    }

    let lgd_c = T::from_f64(1.0 - credit.cpty_recovery_rate);
    let lgd_o = T::from_f64(1.0 - credit.own_recovery_rate);

    let mut u_cva = T::from_f64(0.0);
    let mut b_cva = T::from_f64(0.0);
    let mut b_dva = T::from_f64(0.0);
    let mut fca = T::from_f64(0.0);
    let mut fba = T::from_f64(0.0);
    let mut fba_sym = T::from_f64(0.0);
    let mut colva = T::from_f64(0.0);
    let mut mva = T::from_f64(0.0);
    let mut kva = T::from_f64(0.0);

    for k in 0..n_obs {
        let d0 = knot_dates[k];
        let d1 = knot_dates[k + 1];
        let dt = knot_times[k + 1] - knot_times[k];

        let sc0 = if k == 0 {
            T::from_f64(1.0)
        } else {
            cpty_surv.value(d0)?
        };
        let sc1 = cpty_surv.value(d1)?;
        let so0 = match &own_surv {
            Some(c) if k > 0 => c.value(d0)?,
            _ => T::from_f64(1.0),
        };
        let so1 = match &own_surv {
            Some(c) => c.value(d1)?,
            None => T::from_f64(1.0),
        };

        let dpd_c = (sc0.clone() - sc1.clone()).max(T::from_f64(0.0));
        let dpd_o = (so0.clone() - so1.clone()).max(T::from_f64(0.0));
        let sc_mid = (sc0 + sc1) * T::from_f64(0.5);
        let so_mid = (so0 + so1) * T::from_f64(0.5);
        let joint_surv_dt = sc_mid.clone() * so_mid.clone() * T::from_f64(dt);

        let avg_depe = T::from_f64(0.5 * (depe[k] + depe[k + 1]));
        let avg_dene = T::from_f64(0.5 * (dene[k] + dene[k + 1]));
        let avg_dcol = T::from_f64(0.5 * (dcol[k] + dcol[k + 1]));
        let avg_dim = T::from_f64(0.5 * (dim_prof[k] + dim_prof[k + 1]));
        let avg_dcap = T::from_f64(0.5 * (dcap_prof[k] + dcap_prof[k + 1]));

        u_cva = u_cva + lgd_c.clone() * avg_depe.clone() * dpd_c.clone();
        b_cva = b_cva + lgd_c.clone() * avg_depe.clone() * so_mid * dpd_c;
        b_dva = b_dva + lgd_o.clone() * avg_dene.clone() * sc_mid * dpd_o;

        fca = fca + avg_depe * joint_surv_dt.clone() * T::from_f64(funding.borrowing_spread);
        fba = fba + avg_dene.clone() * joint_surv_dt.clone() * T::from_f64(funding.lending_spread);
        fba_sym =
            fba_sym + avg_dene * joint_surv_dt.clone() * T::from_f64(funding.borrowing_spread);
        colva = colva + avg_dcol * joint_surv_dt.clone() * T::from_f64(funding.collateral_spread);
        mva = mva + avg_dim * joint_surv_dt.clone() * T::from_f64(funding.im_funding_spread);
        kva = kva + avg_dcap * joint_surv_dt * T::from_f64(funding.capital_hurdle_rate);
    }

    let fva_symmetric = fca.clone() - fba_sym;
    let fva_asymmetric = fca.clone() - fba.clone();
    let total_xva = b_cva.clone() - b_dva.clone()
        + fva_asymmetric.clone()
        + colva.clone()
        + mva.clone()
        + kva.clone();

    let mut diagnostics = Diagnostics::new();
    if let Ok(code) = diagnostic_code(XVA_INDEPENDENT_CREDIT_DIAGNOSTIC) {
        diagnostics.add(Diagnostic::new(
            Severity::Info,
            code,
            "XVA integrates independent exposure and survival curves; wrong-way risk requires a joint default-exposure hybrid model (P7)",
            None,
        ));
    }

    Ok(XvaResult {
        unilateral_cva: u_cva,
        bilateral_cva: b_cva,
        bilateral_dva: b_dva,
        fca,
        fba,
        fva_symmetric,
        fva_asymmetric,
        colva,
        mva,
        kva,
        total_xva,
        diagnostics,
    })
}

/// Scalar `f64` entry point for [`compute_xva_generic`] (`AN04`).
///
/// # Errors
///
/// Propagates [`compute_xva_generic`] errors.
pub fn compute_xva(
    cube: &ExposureCube,
    market: &Market<f64>,
    discount_curve_id: &CurveId,
    credit: &XvaCreditSpec,
    funding: &XvaFundingAndCapitalSpec,
) -> Result<XvaResult<f64>> {
    compute_xva_generic(cube, market, discount_curve_id, credit, funding)
}

/// Computes exact reverse-mode `AdjointTape` sensitivities $\partial \mathrm{CVA} / \partial S(T_i)$
/// with respect to counterparty survival-curve node values (`AN04` + `CO03`).
///
/// # Errors
///
/// Propagates curve construction or XVA evaluation errors.
pub fn adjoint_cva_survival_node_sensitivities(
    cube: &ExposureCube,
    discount_curve: std::sync::Arc<dyn Curve<f64>>,
    cpty_spec: &tenorquant_market::CurveSpec,
    cpty_survival_nodes: &[f64],
    cpty_recovery_rate: f64,
) -> Result<BTreeMap<Date, f64>> {
    if cpty_spec.nodes.len() != cpty_survival_nodes.len() || cpty_survival_nodes.len() < 2 {
        return Err(Error::InvalidSpecification(
            "cpty_spec.nodes and cpty_survival_nodes must match with length >= 2".into(),
        ));
    }
    struct LiftConstCurve(std::sync::Arc<dyn Curve<f64>>);
    impl Curve<Adjoint> for LiftConstCurve {
        fn valuation_date(&self) -> Date {
            self.0.valuation_date()
        }
        fn value(&self, date: Date) -> Result<Adjoint> {
            Ok(Adjoint::from_f64(self.0.value(date)?))
        }
    }

    let n_vars = cpty_survival_nodes.len() - 1;
    let mut seeds = Vec::with_capacity(n_vars);
    let mut var_ids = Vec::with_capacity(n_vars);
    for (idx, &v) in cpty_survival_nodes.iter().skip(1).enumerate() {
        let vid = VariableId::new(format!("SURV.NODE.{}", idx + 1))?;
        seeds.push((vid.clone(), v));
        var_ids.push((cpty_spec.nodes[idx + 1], vid));
    }

    let disc_id = CurveId::new("XVA.DISC.INTERNAL")?;
    let cpty_id = cpty_spec.id.clone();
    let mut tape = AdjointTape::with_capacity(n_vars, 2048);
    let (_, grad) = tape.value_and_gradient(&seeds, |vars| {
        let mut vals = Vec::with_capacity(cpty_survival_nodes.len());
        vals.push(Adjoint::from_f64(cpty_survival_nodes[0]));
        vals.extend_from_slice(vars);
        let surv_curve = NodeCurve::new(cpty_spec.clone(), vals)
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
        let mkt = tenorquant_market::MarketBuilder::<Adjoint>::new()
            .with_curve(
                disc_id.clone(),
                std::sync::Arc::new(LiftConstCurve(std::sync::Arc::clone(&discount_curve))),
            )
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?
            .with_curve(cpty_id.clone(), std::sync::Arc::new(surv_curve))
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?
            .build()
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
        let res = compute_xva_generic(
            cube,
            &mkt,
            &disc_id,
            &XvaCreditSpec {
                cpty_survival_curve: cpty_id.clone(),
                cpty_recovery_rate,
                own_survival_curve: None,
                own_recovery_rate: 0.40,
            },
            &XvaFundingAndCapitalSpec::default(),
        )
        .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
        Ok(res.unilateral_cva)
    })?;

    let mut out = BTreeMap::new();
    for (node_date, vid) in var_ids {
        out.insert(node_date, grad.derivative(&vid));
    }
    Ok(out)
}

/// Pre-trade incremental XVA report comparing a base netting set against `base + candidate_trade` (`AN04` / `AN07`).
#[derive(Debug, Clone)]
pub struct PreTradeXvaReport {
    /// Base netting-set XVA before adding the candidate trade.
    pub base: XvaResult<f64>,
    /// Post-trade netting-set XVA after adding the candidate trade.
    pub post_trade: XvaResult<f64>,
    /// Incremental bilateral CVA (`post - base`).
    pub incremental_cva: f64,
    /// Incremental bilateral DVA (`post - base`).
    pub incremental_dva: f64,
    /// Incremental asymmetric FVA (`post - base`).
    pub incremental_fva: f64,
    /// Incremental net XVA charge (`post.total_xva - base.total_xva`) to include in client pricing.
    pub incremental_total_xva: f64,
}

/// Bundles model, market, discount-curve, credit, and funding inputs for [`evaluate_pre_trade_xva`].
pub struct PreTradeXvaInputs<'a> {
    /// Stochastic exposure model.
    pub model: &'a dyn Model<f64>,
    /// Base market.
    pub base_market: &'a Market<f64>,
    /// Base context.
    pub base_context: &'a MarketContext,
    /// Exposure bindings.
    pub bindings: &'a [ExposureMarketBinding<f64>],
    /// Discount curve ID for XVA integration.
    pub discount_curve_id: &'a CurveId,
    /// Credit specification.
    pub credit: &'a XvaCreditSpec,
    /// Funding and capital specification.
    pub funding: &'a XvaFundingAndCapitalSpec,
}

/// Evaluates pre-trade incremental XVA of adding `candidate` to `existing_positions` under
/// identical common-random-number exposure paths (`AN04` / `AN07`).
///
/// # Errors
///
/// Propagates exposure simulation or XVA integration errors.
pub fn evaluate_pre_trade_xva(
    inputs: &PreTradeXvaInputs<'_>,
    existing_positions: &[ExposurePosition],
    candidate: ExposurePosition,
    sim_config: &ExposureSimulationConfig,
) -> Result<PreTradeXvaReport> {
    let base_cube = simulate_exposure_cube(
        inputs.model,
        inputs.base_market,
        inputs.base_context,
        inputs.bindings,
        existing_positions,
        sim_config,
    )?;
    let mut combined = existing_positions.to_vec();
    combined.push(candidate);
    let post_cube = simulate_exposure_cube(
        inputs.model,
        inputs.base_market,
        inputs.base_context,
        inputs.bindings,
        &combined,
        sim_config,
    )?;

    let base_xva = compute_xva(
        &base_cube,
        inputs.base_market,
        inputs.discount_curve_id,
        inputs.credit,
        inputs.funding,
    )?;
    let post_xva = compute_xva(
        &post_cube,
        inputs.base_market,
        inputs.discount_curve_id,
        inputs.credit,
        inputs.funding,
    )?;

    Ok(PreTradeXvaReport {
        incremental_cva: post_xva.bilateral_cva - base_xva.bilateral_cva,
        incremental_dva: post_xva.bilateral_dva - base_xva.bilateral_dva,
        incremental_fva: post_xva.fva_asymmetric - base_xva.fva_asymmetric,
        incremental_total_xva: post_xva.total_xva - base_xva.total_xva,
        base: base_xva,
        post_trade: post_xva,
    })
}

/// Inputs for Hull–White (2012) hazard-exposure Wrong-Way-Risk (`WWR`) CVA (`AN04`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HullWhiteWwrSpec {
    /// Strictly increasing horizon year fractions $0 < t_1 < \dots < t_K$.
    pub times: Vec<f64>,
    /// Positive exposure trajectories `exposures[path][step]` (`P x K`, all `>= 0`).
    pub exposures: Vec<Vec<f64>>,
    /// Risk-free discount factors $D(0, t_k) \in (0, 1]$ (`len == K`).
    pub discount_factors: Vec<f64>,
    /// Market CDS-calibrated marginal counterparty survival probabilities $S_{\mathrm{mkt}}(t_k) \in (0, 1]$ (`len == K`, non-increasing).
    pub market_survival_probabilities: Vec<f64>,
    /// Counterparty Loss Given Default $\mathrm{LGD} = 1 - R \in [0, 1]$.
    pub lgd: f64,
    /// Hull–White (2012) wrong-way-risk slope parameter $b$ in $\lambda_p(t_k) = \exp(a(t_k) + b V_{p, k})$
    /// (`b > 0` wrong-way risk, `b == 0` independent credit, `b < 0` right-way risk).
    pub wwr_slope_b: f64,
}

/// Result of [`compute_hull_white_wwr_cva`] (`AN04`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HullWhiteWwrResult {
    /// Unilateral Wrong-Way-Risk CVA preserving exact market marginal default probabilities.
    pub cva: f64,
    /// Step-by-step calibrated baseline log-hazard intercepts $a(t_k)$ matching $S_{\mathrm{mkt}}(t_k)$.
    pub fitted_log_hazard_intercepts: Vec<f64>,
    /// Realised path-averaged survival probabilities at each grid time (`max |model - market| < 1e-10`).
    pub model_survival_probabilities: Vec<f64>,
}

/// Evaluates Hull–White (2012) hazard-exposure Wrong-Way-Risk (`WWR`) CVA (`AN04`).
///
/// Calibrates $a(t_k)$ sequentially at every grid date so $\frac{1}{P}\sum_p \exp(-\int_0^{t_k} \lambda_p(u)\,\mathrm{d}u) = S_{\mathrm{mkt}}(t_k)$
/// identically while coupling pathwise hazard intensity $\lambda_p(t_k) = \exp(a(t_k) + b V_{p, k})$
/// to positive portfolio exposure $V_{p, k}$.
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] if dimensions mismatch, survival probabilities are
/// non-monotone or non-positive, or exposures are negative.
pub fn compute_hull_white_wwr_cva(spec: &HullWhiteWwrSpec) -> Result<HullWhiteWwrResult> {
    let k_steps = spec.times.len();
    let n_paths = spec.exposures.len();
    if k_steps == 0
        || n_paths == 0
        || spec.discount_factors.len() != k_steps
        || spec.market_survival_probabilities.len() != k_steps
        || !(0.0..=1.0).contains(&spec.lgd)
        || !spec.wwr_slope_b.is_finite()
    {
        return Err(Error::InvalidSpecification(
            "compute_hull_white_wwr_cva invalid dimensions, LGD, or wwr_slope_b".into(),
        ));
    }
    for (k, &t) in spec.times.iter().enumerate() {
        let s = spec.market_survival_probabilities[k];
        let df = spec.discount_factors[k];
        let s_prev = if k == 0 {
            1.0
        } else {
            spec.market_survival_probabilities[k - 1]
        };
        if !t.is_finite()
            || t <= 0.0
            || (k > 0 && t <= spec.times[k - 1])
            || !s.is_finite()
            || s <= 0.0
            || s > s_prev + 1e-12
            || !df.is_finite()
            || df <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "compute_hull_white_wwr_cva invalid times, discounts, or non-monotone survival curve"
                    .into(),
            ));
        }
    }
    for row in &spec.exposures {
        if row.len() != k_steps || row.iter().any(|&v| !v.is_finite() || v < 0.0) {
            return Err(Error::InvalidSpecification(
                "compute_hull_white_wwr_cva exposures must have length K and be finite >= 0".into(),
            ));
        }
    }

    let mut cum_haz = vec![0.0_f64; n_paths];
    let mut prev_surv = vec![1.0_f64; n_paths];
    let mut fitted_a = Vec::with_capacity(k_steps);
    let mut model_surv = Vec::with_capacity(k_steps);
    let mut cva = 0.0_f64;
    let inv_p = 1.0 / (n_paths as f64);

    for k in 0..k_steps {
        let dt = spec.times[k] - if k == 0 { 0.0 } else { spec.times[k - 1] };
        let target_s = spec.market_survival_probabilities[k];

        // Monotone decreasing `g(a) = (1/P) sum_p exp(-cum_haz[p] - dt * exp(a + b * V_{p,k}))`:
        let eval_avg_s = |a_try: f64| -> f64 {
            let mut sum = 0.0;
            for (&ch, row) in cum_haz.iter().zip(&spec.exposures) {
                let exponent = (a_try + spec.wwr_slope_b * row[k]).clamp(-60.0, 40.0);
                sum += (-ch - dt * exponent.exp()).exp();
            }
            sum * inv_p
        };

        let mut lo = -35.0_f64;
        let mut hi = 20.0_f64;
        for _ in 0..85 {
            let mid = 0.5 * (lo + hi);
            if eval_avg_s(mid) > target_s {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let a_k = 0.5 * (lo + hi);
        fitted_a.push(a_k);

        let mut step_loss = 0.0_f64;
        let mut surv_acc = 0.0_f64;
        for ((ch, ps), row) in cum_haz.iter_mut().zip(&mut prev_surv).zip(&spec.exposures) {
            let lam = (a_k + spec.wwr_slope_b * row[k]).clamp(-60.0, 40.0).exp();
            *ch += lam * dt;
            let s_new = (-*ch).exp();
            let dp = (*ps - s_new).max(0.0);
            *ps = s_new;
            surv_acc += s_new;
            step_loss += row[k] * dp;
        }
        model_surv.push(surv_acc * inv_p);
        cva += spec.lgd * spec.discount_factors[k] * (step_loss * inv_p);
    }

    Ok(HullWhiteWwrResult {
        cva,
        fitted_log_hazard_intercepts: fitted_a,
        model_survival_probabilities: model_surv,
    })
}
