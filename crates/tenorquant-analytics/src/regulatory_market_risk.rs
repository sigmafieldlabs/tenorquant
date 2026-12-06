//! Historical/EWMA correlation matrix estimation for `MK01` [`CorrelationMatrix`] and Basel III /
//! `FRTB` Sensitivities-Based Method (`SBM`, BCBS d457 MAR21) regulatory capital (`AN03`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tenorquant_core::Matrix;
use tenorquant_data::{MarketHistory, QuoteKey};
use tenorquant_market::{CorrelationMatrix, Error, FactorId, Result};

use crate::{ShockType, ewma_covariance, pca_covariance, sample_covariance};

/// Estimates a strictly SPD `MK01` [`CorrelationMatrix`] from historical quote changes in `history`
/// (`AN03`), using either equal-weighted sample covariance (`ewma_lambda = None`) or EWMA covariance
/// (`ewma_lambda = Some(lambda)`).
///
/// When sample noise or collinearity produces near-zero eigenvalues, eigenvalues are floored at
/// `1e-8` via spectral reconstruction and re-normalised to unit diagonal so downstream Cholesky
/// factorisations (`CompositeModel`, `XVA`) succeed deterministically.
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] if fewer than 2 quotes or 3 observations are present.
pub fn estimate_history_correlation(
    history: &MarketHistory,
    keys_and_shocks: &[(QuoteKey, FactorId, ShockType)],
    ewma_lambda: Option<f64>,
) -> Result<CorrelationMatrix<f64>> {
    let d = keys_and_shocks.len();
    if d < 2 {
        return Err(Error::InvalidSpecification(
            "estimate_history_correlation requires at least 2 quote keys".into(),
        ));
    }
    let snaps = history.snapshots();
    if snaps.len() < 3 {
        return Err(Error::InvalidSpecification(
            "estimate_history_correlation requires at least 3 historical snapshots".into(),
        ));
    }

    let n_obs = snaps.len() - 1;
    let mut obs_rows = Vec::with_capacity(n_obs);
    for t in 0..n_obs {
        let s0 = &snaps[t];
        let s1 = &snaps[t + 1];
        let mut row = Vec::with_capacity(d);
        for (qk, _, shock_type) in keys_and_shocks {
            let v0 = s0
                .quote(qk)
                .ok_or_else(|| Error::MissingData(format!("missing quote {qk} at step {t}")))?
                .value;
            let v1 = s1
                .quote(qk)
                .ok_or_else(|| Error::MissingData(format!("missing quote {qk} at step {}", t + 1)))?
                .value;
            let ret = match shock_type {
                ShockType::Absolute => v1 - v0,
                ShockType::Relative => {
                    if v0.abs() <= 1e-15 {
                        0.0
                    } else {
                        (v1 - v0) / v0
                    }
                }
                ShockType::ShiftedLog { shift } => {
                    let a = v0 + shift;
                    let b = v1 + shift;
                    if a <= 1e-15 || b <= 1e-15 {
                        0.0
                    } else {
                        (b / a).ln()
                    }
                }
            };
            row.push(ret);
        }
        obs_rows.push(row);
    }

    let (_, cov) = match ewma_lambda {
        Some(lam) => ewma_covariance(&obs_rows, lam)?,
        None => sample_covariance(&obs_rows)?,
    };

    // Standardize to correlation matrix `R_ij = C_ij / sqrt(C_ii * C_jj)`
    let mut stds = Vec::with_capacity(d);
    for i in 0..d {
        stds.push(cov.get(i, i)?.max(1e-18).sqrt());
    }
    let mut raw_corr = vec![0.0_f64; d * d];
    for i in 0..d {
        raw_corr[i * d + i] = 1.0;
        for j in (i + 1)..d {
            let r = (cov.get(i, j)? / (stds[i] * stds[j])).clamp(-0.999_999, 0.999_999);
            raw_corr[i * d + j] = r;
            raw_corr[j * d + i] = r;
        }
    }

    let factors: Vec<FactorId> = keys_and_shocks.iter().map(|(_, f, _)| f.clone()).collect();
    if let Ok(valid) = CorrelationMatrix::new(factors.clone(), raw_corr.clone()) {
        return Ok(valid);
    }

    // Spectral SPD projection (`eig_k = max(eig_k, 1e-6)`) + unit-diagonal rescaling
    let mat = Matrix::new(d, d, raw_corr)?;
    let pca = pca_covariance(&mat)?;
    let mut recon = vec![0.0_f64; d * d];
    for i in 0..d {
        for j in 0..d {
            let mut s = 0.0_f64;
            for k in 0..d {
                let lam_k = pca.eigenvalues[k].max(1e-6);
                s += pca.loadings.get(i, k)? * lam_k * pca.loadings.get(j, k)?;
            }
            recon[i * d + j] = s;
        }
    }
    let mut diag_scale = Vec::with_capacity(d);
    for i in 0..d {
        diag_scale.push(recon[i * d + i].max(1e-12).sqrt());
    }
    let mut spd_entries = vec![0.0_f64; d * d];
    for i in 0..d {
        spd_entries[i * d + i] = 1.0;
        for j in (i + 1)..d {
            let r =
                (recon[i * d + j] / (diag_scale[i] * diag_scale[j])).clamp(-0.999_999, 0.999_999);
            spd_entries[i * d + j] = r;
            spd_entries[j * d + i] = r;
        }
    }
    CorrelationMatrix::new(factors, spd_entries)
}

/// Basel III `FRTB` Sensitivities-Based Method (`SBM`, BCBS d457 MAR21) risk class (`AN03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FrtbRiskClass {
    /// General Interest Rate Risk (`GIRR`).
    Girr,
    /// Credit Spread Risk: non-securitisations (`CSR`).
    CsrNonSec,
    /// Foreign Exchange Risk (`FX`).
    Fx,
    /// Equity Risk (`EQ`).
    Equity,
    /// Commodity Risk (`COMM`).
    Commodity,
}

/// `FRTB` regulatory correlation scenario (`BCBS d457 MAR21.6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FrtbCorrelationScenario {
    /// Correlations scaled by `0.75`.
    Low,
    /// Unscaled supervisory correlations (`1.00`).
    Medium,
    /// Correlations scaled by `min(1.0, 1.25 * rho)`.
    High,
}

impl FrtbCorrelationScenario {
    fn scale_corr(self, base_corr: f64) -> f64 {
        match self {
            Self::Low => (0.75 * base_corr).clamp(-1.0, 1.0),
            Self::Medium => base_corr.clamp(-1.0, 1.0),
            Self::High => (1.25 * base_corr).clamp(-1.0, 1.0),
        }
    }
}

/// Weighted sensitivity input `(risk_class, bucket, vertex, weighted_sensitivity)` for [`compute_frtb_sbm`] (`AN03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FrtbWeightedSensitivity {
    /// FRTB risk class.
    pub risk_class: FrtbRiskClass,
    /// Regulatory bucket (e.g. `"USD"`, `"EUR"`, `"1"`).
    pub bucket: String,
    /// Vertex / risk-factor identifier within the bucket.
    pub factor: String,
    /// Risk-weighted sensitivity $WS_k = RW_k \cdot s_k$ in reporting-currency units.
    pub weighted_sensitivity: f64,
}

/// Curvature risk input (`CVR+` and `CVR-` upward/downward non-linear P&L residuals) per risk factor (`AN03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FrtbCurvatureInput {
    /// FRTB risk class.
    pub risk_class: FrtbRiskClass,
    /// Regulatory bucket.
    pub bucket: String,
    /// Risk-factor key.
    pub factor: String,
    /// Upward curvature loss $-\left(V(x + RW) - V(x) - RW \cdot s_k\right)$.
    pub cvr_up: f64,
    /// Downward curvature loss $-\left(V(x - RW) - V(x) + RW \cdot s_k\right)$.
    pub cvr_down: f64,
}

/// Correlation specification for [`compute_frtb_sbm`] (`AN03`).
#[derive(Debug, Clone)]
pub struct FrtbCorrelationSpec {
    /// Base intra-bucket correlation $\rho_{kl}$ by `(FrtbRiskClass, factor_k, factor_l)` + class fallback.
    pub intra_bucket: BTreeMap<(FrtbRiskClass, String, String), f64>,
    /// Default base intra-bucket correlation per [`FrtbRiskClass`].
    pub default_intra: BTreeMap<FrtbRiskClass, f64>,
    /// Base inter-bucket correlation $\gamma_{bc}$ per [`FrtbRiskClass`].
    pub default_inter: BTreeMap<FrtbRiskClass, f64>,
}

impl Default for FrtbCorrelationSpec {
    fn default() -> Self {
        Self {
            intra_bucket: BTreeMap::new(),
            default_intra: BTreeMap::from([
                (FrtbRiskClass::Girr, 0.80),
                (FrtbRiskClass::CsrNonSec, 0.65),
                (FrtbRiskClass::Fx, 0.60),
                (FrtbRiskClass::Equity, 0.55),
                (FrtbRiskClass::Commodity, 0.55),
            ]),
            default_inter: BTreeMap::from([
                (FrtbRiskClass::Girr, 0.50),
                (FrtbRiskClass::CsrNonSec, 0.35),
                (FrtbRiskClass::Fx, 0.60),
                (FrtbRiskClass::Equity, 0.25),
                (FrtbRiskClass::Commodity, 0.20),
            ]),
        }
    }
}

/// Complete `FRTB` Sensitivities-Based Method (`SBM`) capital report across Low, Medium, and High
/// correlation scenarios (`AN03`, BCBS d457 MAR21).
#[derive(Debug, Clone, PartialEq)]
pub struct FrtbSbmResult {
    /// Total capital charge under [`FrtbCorrelationScenario::Low`] (`0.75x`).
    pub charge_low: f64,
    /// Total capital charge under [`FrtbCorrelationScenario::Medium`] (`1.00x`).
    pub charge_medium: f64,
    /// Total capital charge under [`FrtbCorrelationScenario::High`] (`min(1, 1.25x)`).
    pub charge_high: f64,
    /// Binding correlation scenario attaining the maximum capital charge.
    pub binding_scenario: FrtbCorrelationScenario,
    /// Binding regulatory `FRTB SBM` capital charge `max(Low, Medium, High)`.
    pub binding_capital_charge: f64,
    /// Medium-scenario capital breakdown by [`FrtbRiskClass`].
    pub by_risk_class_medium: BTreeMap<FrtbRiskClass, f64>,
}

/// Evaluates `FRTB SBM` delta/vega + curvature capital across Low (`0.75x`), Medium (`1.00x`), and
/// High (`min(1.0, 1.25x)`) correlation scenarios (`AN03`, BCBS d457 MAR21.6).
///
/// Implements the exact BCBS MAR21.8 alternative $S_b$ cap whenever $K_b^2 + \sum \gamma_{bc} S_b S_c < 0$.
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] if any input sensitivity is non-finite.
pub fn compute_frtb_sbm(
    sensitivities: &[FrtbWeightedSensitivity],
    curvatures: &[FrtbCurvatureInput],
    corr_spec: &FrtbCorrelationSpec,
) -> Result<FrtbSbmResult> {
    for s in sensitivities {
        if !s.weighted_sensitivity.is_finite() {
            return Err(Error::InvalidSpecification(
                "FRTB weighted_sensitivity must be finite".into(),
            ));
        }
    }
    for c in curvatures {
        if !c.cvr_up.is_finite() || !c.cvr_down.is_finite() {
            return Err(Error::InvalidSpecification(
                "FRTB curvature inputs must be finite".into(),
            ));
        }
    }

    let eval_scenario = |scen: FrtbCorrelationScenario| -> (f64, BTreeMap<FrtbRiskClass, f64>) {
        let mut by_rc: BTreeMap<FrtbRiskClass, f64> = BTreeMap::new();

        // Group sensitivities by `(FrtbRiskClass, bucket) -> BTreeMap<factor, f64>`
        let mut grouped: BTreeMap<FrtbRiskClass, BTreeMap<String, BTreeMap<String, f64>>> =
            BTreeMap::new();
        for s in sensitivities {
            *grouped
                .entry(s.risk_class)
                .or_default()
                .entry(s.bucket.clone())
                .or_default()
                .entry(s.factor.clone())
                .or_default() += s.weighted_sensitivity;
        }

        for (rc, buckets) in grouped {
            let base_gamma = corr_spec.default_inter.get(&rc).copied().unwrap_or(0.50);
            let gamma = scen.scale_corr(base_gamma);
            let mut b_stats: Vec<(f64, f64)> = Vec::with_capacity(buckets.len());

            for (_b_name, factors) in buckets {
                let fac_vec: Vec<(String, f64)> = factors.into_iter().collect();
                let mut k2 = 0.0_f64;
                let mut s_sum = 0.0_f64;
                for (i, (f_i, ws_i)) in fac_vec.iter().enumerate() {
                    s_sum += *ws_i;
                    k2 += ws_i * ws_i;
                    for (f_j, ws_j) in fac_vec.iter().skip(i + 1) {
                        let base_rho = corr_spec
                            .intra_bucket
                            .get(&(rc, f_i.clone(), f_j.clone()))
                            .or_else(|| corr_spec.default_intra.get(&rc))
                            .copied()
                            .unwrap_or(0.50);
                        let rho = scen.scale_corr(base_rho);
                        k2 += 2.0 * rho * ws_i * ws_j;
                    }
                }
                let k_b = k2.max(0.0).sqrt();
                b_stats.push((k_b, s_sum));
            }

            let mut total2 = 0.0_f64;
            for (i, &(kb_i, sb_i)) in b_stats.iter().enumerate() {
                total2 += kb_i * kb_i;
                for &(_, sb_j) in b_stats.iter().skip(i + 1) {
                    total2 += 2.0 * gamma * sb_i * sb_j;
                }
            }
            // BCBS MAR21.8 alternative S_b fallback when cross-bucket sum goes negative
            if total2 < 0.0 {
                total2 = 0.0;
                for (i, &(kb_i, sb_i)) in b_stats.iter().enumerate() {
                    let alt_i = sb_i.clamp(-kb_i, kb_i);
                    total2 += kb_i * kb_i;
                    for &(kb_j, sb_j) in b_stats.iter().skip(i + 1) {
                        let alt_j = sb_j.clamp(-kb_j, kb_j);
                        total2 += 2.0 * gamma * alt_i * alt_j;
                    }
                }
            }
            *by_rc.entry(rc).or_default() += total2.max(0.0).sqrt();
        }

        // Curvature margin (BCBS MAR21.98: `K_b = max(K_b^+, K_b^-)` with `rho^2` & `gamma^2`)
        let mut curv_grouped: BTreeMap<FrtbRiskClass, BTreeMap<String, Vec<(f64, f64)>>> =
            BTreeMap::new();
        for c in curvatures {
            curv_grouped
                .entry(c.risk_class)
                .or_default()
                .entry(c.bucket.clone())
                .or_default()
                .push((c.cvr_up, c.cvr_down));
        }
        for (rc, buckets) in curv_grouped {
            let base_rho = corr_spec.default_intra.get(&rc).copied().unwrap_or(0.50);
            let rho2 = scen.scale_corr(base_rho).powi(2);
            let base_gamma = corr_spec.default_inter.get(&rc).copied().unwrap_or(0.50);
            let gamma2 = scen.scale_corr(base_gamma).powi(2);

            let mut b_curv = Vec::with_capacity(buckets.len());
            for (_b, pairs) in buckets {
                let eval_dir = |use_up: bool| -> (f64, f64) {
                    let vals: Vec<f64> = pairs
                        .iter()
                        .map(|&(u, d)| if use_up { u } else { d })
                        .collect();
                    let mut sum_pos2 = 0.0_f64;
                    let mut cross = 0.0_f64;
                    let mut s_raw = 0.0_f64;
                    for (i, &vi) in vals.iter().enumerate() {
                        s_raw += vi;
                        let vp = vi.max(0.0);
                        sum_pos2 += vp * vp;
                        for &vj in vals.iter().skip(i + 1) {
                            let psi_ij = if vi < 0.0 && vj < 0.0 { 0.0 } else { 1.0 };
                            cross += 2.0 * rho2 * psi_ij * vi * vj;
                        }
                    }
                    ((sum_pos2 + cross).max(0.0).sqrt(), s_raw)
                };
                let (ku, su) = eval_dir(true);
                let (kd, sd) = eval_dir(false);
                if ku >= kd {
                    b_curv.push((ku, su));
                } else {
                    b_curv.push((kd, sd));
                }
            }
            let mut c_tot2 = 0.0_f64;
            for (i, &(ki, si)) in b_curv.iter().enumerate() {
                c_tot2 += ki * ki;
                for &(_, sj) in b_curv.iter().skip(i + 1) {
                    let psi_bc = if si < 0.0 && sj < 0.0 { 0.0 } else { 1.0 };
                    c_tot2 += 2.0 * gamma2 * psi_bc * si * sj;
                }
            }
            *by_rc.entry(rc).or_default() += c_tot2.max(0.0).sqrt();
        }

        let total: f64 = by_rc.values().sum();
        (total, by_rc)
    };

    let (charge_low, _) = eval_scenario(FrtbCorrelationScenario::Low);
    let (charge_medium, by_rc_med) = eval_scenario(FrtbCorrelationScenario::Medium);
    let (charge_high, _) = eval_scenario(FrtbCorrelationScenario::High);

    let (binding_scenario, binding_capital_charge) =
        if charge_low >= charge_medium && charge_low >= charge_high {
            (FrtbCorrelationScenario::Low, charge_low)
        } else if charge_high >= charge_medium {
            (FrtbCorrelationScenario::High, charge_high)
        } else {
            (FrtbCorrelationScenario::Medium, charge_medium)
        };

    Ok(FrtbSbmResult {
        charge_low,
        charge_medium,
        charge_high,
        binding_scenario,
        binding_capital_charge,
        by_risk_class_medium: by_rc_med,
    })
}
