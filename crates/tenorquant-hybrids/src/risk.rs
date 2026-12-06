//! Cross-asset PSD-safe correlation sensitivity (`AN01`) and hybrid Wrong-Way-Risk CVA wrappers (`AN04`).

use serde::{Deserialize, Serialize};
use tenorquant_market::{Error, Result};

use crate::ThreeFactorCorrelation;

/// Pairwise correlation sensitivities (`dPV / d rho`, per `+0.01` = `+1%` correlation point move)
/// computed via PSD-projected central finite differences on [`ThreeFactorCorrelation`] (`AN01`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HybridCorrelationRiskReport {
    /// Base present value at unperturbed correlations.
    pub base_pv: f64,
    /// Sensitivity per `+0.01` move in $\rho_{12}$ (e.g. domestic–foreign short rates $\rho_{df}$).
    pub d_pv_per_pct_rho_12: f64,
    /// Sensitivity per `+0.01` move in $\rho_{13}$ (e.g. domestic rate–FX $\rho_{dx}$).
    pub d_pv_per_pct_rho_13: f64,
    /// Sensitivity per `+0.01` move in $\rho_{23}$ (e.g. foreign rate–FX $\rho_{fx}$).
    pub d_pv_per_pct_rho_23: f64,
}

/// Evaluates PSD-projected central-difference correlation sensitivities (`per +0.01` correlation
/// move) for any hybrid pricer consuming a [`ThreeFactorCorrelation`] (`AN01`).
///
/// # Errors
///
/// Propagates pricer or invalid `bump_size` errors.
pub fn compute_three_factor_correlation_risk<F>(
    base: ThreeFactorCorrelation,
    bump_size: f64,
    mut pricer: F,
) -> Result<HybridCorrelationRiskReport>
where
    F: FnMut(ThreeFactorCorrelation) -> Result<f64>,
{
    if !bump_size.is_finite() || bump_size <= 0.0 || bump_size > 0.25 {
        return Err(Error::InvalidSpecification(
            "compute_three_factor_correlation_risk requires bump_size in (0, 0.25]".into(),
        ));
    }
    let base_pv = pricer(base)?;

    let up_12 =
        ThreeFactorCorrelation::psd_projected(base.rho_12 + bump_size, base.rho_13, base.rho_23);
    let dn_12 =
        ThreeFactorCorrelation::psd_projected(base.rho_12 - bump_size, base.rho_13, base.rho_23);
    let step_12 = (up_12.rho_12 - dn_12.rho_12).max(1e-8);
    let sens_12 = 0.01 * (pricer(up_12)? - pricer(dn_12)?) / step_12;

    let up_13 =
        ThreeFactorCorrelation::psd_projected(base.rho_12, base.rho_13 + bump_size, base.rho_23);
    let dn_13 =
        ThreeFactorCorrelation::psd_projected(base.rho_12, base.rho_13 - bump_size, base.rho_23);
    let step_13 = (up_13.rho_13 - dn_13.rho_13).max(1e-8);
    let sens_13 = 0.01 * (pricer(up_13)? - pricer(dn_13)?) / step_13;

    let up_23 =
        ThreeFactorCorrelation::psd_projected(base.rho_12, base.rho_13, base.rho_23 + bump_size);
    let dn_23 =
        ThreeFactorCorrelation::psd_projected(base.rho_12, base.rho_13, base.rho_23 - bump_size);
    let step_23 = (up_23.rho_23 - dn_23.rho_23).max(1e-8);
    let sens_23 = 0.01 * (pricer(up_23)? - pricer(dn_23)?) / step_23;

    Ok(HybridCorrelationRiskReport {
        base_pv,
        d_pv_per_pct_rho_12: sens_12,
        d_pv_per_pct_rho_13: sens_13,
        d_pv_per_pct_rho_23: sens_23,
    })
}
