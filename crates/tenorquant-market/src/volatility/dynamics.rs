//! Shared `SmileSection` / `VolSurface` traits, explicit `SmileDynamics` (`StickyStrike`,
//! `StickyMoneyness`, `StickyDelta`), and Breeden–Litzenberger butterfly/calendar arbitrage
//! checks (`MK04`).

use serde::{Deserialize, Serialize};
use tenorquant_core::{Diagnostic, Diagnostics, Real, Severity};

use crate::{Error, OptionType, Result, VolatilityModel, forward_option_price};

/// Explicit assumption governing how an implied-volatility smile moves when the underlying forward
/// shifts during delta/gamma sensitivity calculations (`MK04`, Derman 1999).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SmileDynamics {
    /// Implied volatility at each fixed strike $K$ remains unchanged when $F$ moves
    /// ($\partial \sigma_{\mathrm{imp}}(K)/\partial F = 0$).
    #[default]
    StickyStrike,
    /// Implied volatility translates with relative moneyness $K/F$ (or additive $K - F$ under
    /// `VolatilityModel::Normal`), so ATM volatility stays pinned to the moving forward.
    StickyMoneyness,
    /// Implied volatility remains constant at fixed standardized log-moneyness / Black delta
    /// $d_1(F, K, \sigma_{\mathrm{ATM}})$, incorporating both forward translation and variance
    /// drift.
    StickyDelta,
}

/// Single-expiry implied-volatility smile $\sigma(F, K)$ (`MK04`).
pub trait SmileSection<T: Real>: Send + Sync {
    /// Quotation convention (`Normal`, `Black76`, or `ShiftedBlack76`).
    fn model(&self) -> VolatilityModel;

    /// Volatility time to expiry in years ($T > 0$).
    fn expiry(&self) -> f64;

    /// Evaluates implied volatility at `(forward, strike)`.
    ///
    /// # Errors
    ///
    /// Propagates domain or interpolation errors.
    fn volatility(&self, forward: T, strike: T) -> Result<T>;
}

/// Shared asset-neutral volatility-surface interface (`MK04`).
pub trait VolSurface<T: Real>: Send + Sync {
    /// Quotation convention (`Normal`, `Black76`, or `ShiftedBlack76`).
    fn model(&self) -> VolatilityModel;

    /// Declared [`SmileDynamics`] used when differentiating with respect to the underlying forward.
    fn dynamics(&self) -> SmileDynamics {
        SmileDynamics::StickyStrike
    }

    /// Evaluates implied volatility at `(expiry_years, forward, strike)`.
    ///
    /// # Errors
    ///
    /// Propagates domain or interpolation errors.
    fn volatility_at(&self, expiry_years: f64, forward: T, strike: T) -> Result<T>;
}

/// Evaluates `surface` at `(expiry_years, strike)` as the underlying forward moves from its
/// unperturbed `anchor_forward` ($F_0$) to `forward` ($F \in T$), honouring `dynamics`.
///
/// # Errors
///
/// Returns an error for non-positive `expiry_years` or surface domain failures.
pub fn evaluate_with_smile_dynamics<T, S>(
    surface: &S,
    dynamics: SmileDynamics,
    expiry_years: f64,
    anchor_forward: f64,
    forward: T,
    strike: T,
) -> Result<T>
where
    T: Real,
    S: VolSurface<T> + ?Sized,
{
    if !expiry_years.is_finite() || expiry_years <= 0.0 || !anchor_forward.is_finite() {
        return Err(Error::InvalidSpecification(
            "evaluate_with_smile_dynamics requires positive expiry_years and finite anchor_forward"
                .into(),
        ));
    }
    let f0 = T::from_f64(anchor_forward);
    match dynamics {
        SmileDynamics::StickyStrike => surface.volatility_at(expiry_years, f0, strike),
        SmileDynamics::StickyMoneyness => {
            // Additive ATM-spread invariance: `K_eff = K + (F_0 - F)` so `K_eff - F_0 = K - F`
            let eff_strike = strike + (f0.clone() - forward);
            surface.volatility_at(expiry_years, f0, eff_strike)
        }
        SmileDynamics::StickyDelta => {
            let eff_strike = match surface.model() {
                VolatilityModel::Normal => {
                    // Under Bachelier, `d = (F - K) / (sigma_N * sqrt(T))` stays invariant under `K_eff = K + (F_0 - F)`.
                    strike + (f0.clone() - forward)
                }
                VolatilityModel::Black76 => {
                    if anchor_forward <= 0.0 || forward.value() <= 0.0 {
                        return Err(Error::InvalidSpecification(
                            "lognormal StickyDelta requires positive forwards".into(),
                        ));
                    }
                    // Proportional strike `K_eff = K * (F_0 / F)` keeps `F / K == F_0 / K_eff` and
                    // therefore preserves Black `d_1` and Black delta `N(d_1)` identically.
                    strike * f0.clone() / forward
                }
                VolatilityModel::ShiftedBlack76 { shift } => {
                    let s = T::from_f64(shift);
                    let f0_s = f0.clone() + s.clone();
                    let f_s = forward + s.clone();
                    if f0_s.value() <= 0.0 || f_s.value() <= 0.0 {
                        return Err(Error::InvalidSpecification(
                            "shifted StickyDelta requires positive shifted forwards".into(),
                        ));
                    }
                    (strike + s.clone()) * f0_s / f_s - s
                }
            };
            surface.volatility_at(expiry_years, f0, eff_strike)
        }
    }
}

/// Summary of a discrete Breeden–Litzenberger butterfly density check on a strike grid (`MK04`).
#[derive(Debug, Clone)]
pub struct SmileArbitrageReport {
    /// Interior strike points evaluated (`strikes[1 .. len - 1]`).
    pub interior_strikes: Vec<f64>,
    /// Discrete risk-neutral density $p(K_i) \approx \partial^2 C / \partial K^2$ at each interior strike.
    pub densities: Vec<f64>,
    /// Minimum discrete density across all interior strikes.
    pub min_density: f64,
    /// Integral of negative density mass $\int \max(-p(K), 0)\,dK$.
    pub negative_density_mass: f64,
    /// Structured warnings emitted if any interior density falls below `-tolerance`.
    pub diagnostics: Diagnostics,
}

impl SmileArbitrageReport {
    /// Whether no butterfly arbitrage violation was detected.
    pub fn is_arbitrage_free(&self) -> bool {
        self.diagnostics.is_empty()
    }
}

/// Checks discrete Breeden–Litzenberger call convexity ($p(K_i) = \partial^2 C / \partial K^2 \ge 0$)
/// for `smile` across strictly ascending `strikes` (`len >= 3`).
///
/// # Errors
///
/// Returns an error if `strikes.len() < 3`, `strikes` is not strictly increasing, or option
/// pricing fails.
pub fn check_smile_butterfly_arbitrage<S>(
    smile: &S,
    forward: f64,
    strikes: &[f64],
    tolerance: f64,
) -> Result<SmileArbitrageReport>
where
    S: SmileSection<f64> + ?Sized,
{
    if strikes.len() < 3
        || strikes.iter().any(|k| !k.is_finite())
        || strikes.windows(2).any(|w| w[0] >= w[1])
        || !tolerance.is_finite()
        || tolerance < 0.0
    {
        return Err(Error::InvalidSpecification(
            "check_smile_butterfly_arbitrage requires >= 3 strictly increasing finite strikes"
                .into(),
        ));
    }
    let model = smile.model();
    let expiry = smile.expiry();
    let mut calls = Vec::with_capacity(strikes.len());
    for &k in strikes {
        let vol = smile.volatility(forward, k)?;
        calls.push(forward_option_price(
            model,
            forward,
            k,
            1.0,
            vol,
            expiry,
            OptionType::Call,
        )?);
    }

    let bfly_code = tenorquant_core::diagnostic_code("market.vol.butterfly-arbitrage")?;
    let mut interior_strikes = Vec::with_capacity(strikes.len() - 2);
    let mut densities = Vec::with_capacity(strikes.len() - 2);
    let mut min_density = f64::INFINITY;
    let mut neg_mass = 0.0_f64;
    let mut diagnostics = Diagnostics::new();

    for i in 1..(strikes.len() - 1) {
        let h_prev = strikes[i] - strikes[i - 1];
        let h_next = strikes[i + 1] - strikes[i];
        let avg_h = 0.5 * (h_prev + h_next);
        let d2c = ((calls[i + 1] - calls[i]) / h_next - (calls[i] - calls[i - 1]) / h_prev) / avg_h;
        interior_strikes.push(strikes[i]);
        densities.push(d2c);
        min_density = min_density.min(d2c);
        if d2c < 0.0 {
            neg_mass += (-d2c) * avg_h;
        }
        if d2c < -tolerance {
            diagnostics.add(Diagnostic::new(
                Severity::Warning,
                bfly_code.clone(),
                format!(
                    "negative Breeden-Litzenberger density {d2c:.3e} at strike {:.6} (T={expiry:.4})",
                    strikes[i]
                ),
                None,
            ));
        }
    }

    Ok(SmileArbitrageReport {
        interior_strikes,
        densities,
        min_density,
        negative_density_mass: neg_mass,
        diagnostics,
    })
}
