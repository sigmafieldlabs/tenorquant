//! Multi-currency Credit Support Annex (`CSA`) specifications, Piterbarg / Fujii–Shimada–Takahashi
//! cheapest-to-deliver (`CTD`) collateral discount curves, and onshore/offshore EM FX routing (`MK03`).

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{
    Currency, Date, DayCount, DayCountContext, Diagnostic, Diagnostics, Real, Severity, StrongId,
    diagnostic_code,
};
use tenorquant_data::{CurrencyPair, IndexId};

use crate::{Curve, Error, Market, MarketObjectKind, Result};

/// Current schema version for [`CsaSpec`].
pub const CSA_SCHEMA_VERSION: u32 = 1;

/// Standard market-extension object ID for [`CsaStore`].
pub const CSA_STORE_ID: &str = "MARKET.CSAS";

/// Standard market-extension object ID for [`EmFxRouteStore`].
pub const EM_FX_ROUTES_ID: &str = "FX.EM.ROUTES";

/// Diagnostic code emitted when evaluating a deterministic [`CheapestToDeliverCsaCurve`].
pub const CTD_CSA_APPROXIMATION_DIAGNOSTIC: &str = "market.csa.ctd-deterministic-approximation";

/// Type tag for [`CsaId`].
#[derive(Debug)]
pub struct CsaIdTag;

/// Strongly typed Credit Support Annex (`CSA`) identifier (`MK03` / `AN04`).
pub type CsaId = StrongId<CsaIdTag>;

/// Versioned multi-currency Credit Support Annex (`CSA`) specification (`MK03` / `AN04`).
///
/// Governs both collateralised discounting (`CheapestToDeliverCsaCurve`) and variation-margin (`VM`)
/// simulation in `AN04` (`thresholds`, `minimum_transfer_amounts`, `independent_amount`, `mpor_days`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CsaSpec {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Stable CSA agreement identifier.
    pub id: CsaId,
    /// Base / valuation currency in which thresholds, MTAs, and independent amounts are denominated.
    pub base_currency: Currency,
    /// Non-empty set of eligible variation-margin collateral currencies.
    pub eligible_currencies: Vec<Currency>,
    /// Optional contractual spread (in decimal rate units, e.g. `0.0010` for `+10bp`) paid above
    /// each eligible currency's overnight benchmark rate.
    #[serde(default)]
    pub collateral_spreads: BTreeMap<Currency, f64>,
    /// Counterparty unsecured threshold $H_C \ge 0$ in `base_currency` (`0.0` for zero-threshold VM CSA).
    pub threshold_cpty: f64,
    /// Own (bank) unsecured threshold $H_B \ge 0$ in `base_currency`.
    pub threshold_own: f64,
    /// Counterparty minimum transfer amount $\mathrm{MTA}_C \ge 0$ in `base_currency`.
    pub mta_cpty: f64,
    /// Own minimum transfer amount $\mathrm{MTA}_B \ge 0$ in `base_currency`.
    pub mta_own: f64,
    /// Net independent collateral amount (`NICA`) held from counterparty (`> 0`) or posted (`< 0`).
    #[serde(default)]
    pub independent_amount: f64,
    /// Margin Period of Risk (`MPOR`) in business days (e.g. `10` for bilateral OTC, `5` for cleared).
    pub mpor_days: u32,
    /// Whether received collateral can be rehypothecated freely for funding.
    pub rehypothecable: bool,
}

impl CsaSpec {
    /// Creates a standard zero-threshold, daily-margined (`MPOR = 10` days) single- or multi-currency CSA.
    pub fn zero_threshold(
        id: CsaId,
        base_currency: Currency,
        eligible_currencies: Vec<Currency>,
    ) -> Self {
        Self {
            schema_version: CSA_SCHEMA_VERSION,
            id,
            base_currency,
            eligible_currencies,
            collateral_spreads: BTreeMap::new(),
            threshold_cpty: 0.0,
            threshold_own: 0.0,
            mta_cpty: 0.0,
            mta_own: 0.0,
            independent_amount: 0.0,
            mpor_days: 10,
            rehypothecable: true,
        }
    }

    /// Validates schema version, non-empty eligible currencies, and non-negative thresholds/MTAs.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] on invalid parameters.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != CSA_SCHEMA_VERSION {
            return Err(Error::InvalidSpecification(format!(
                "unsupported CsaSpec schema_version {} (expected {})",
                self.schema_version, CSA_SCHEMA_VERSION
            )));
        }
        if self.eligible_currencies.is_empty() {
            return Err(Error::InvalidSpecification(format!(
                "CSA {} must list at least one eligible collateral currency",
                self.id
            )));
        }
        if !self.threshold_cpty.is_finite()
            || self.threshold_cpty < 0.0
            || !self.threshold_own.is_finite()
            || self.threshold_own < 0.0
            || !self.mta_cpty.is_finite()
            || self.mta_cpty < 0.0
            || !self.mta_own.is_finite()
            || self.mta_own < 0.0
            || !self.independent_amount.is_finite()
        {
            return Err(Error::InvalidSpecification(format!(
                "CSA {} thresholds and MTAs must be finite and non-negative",
                self.id
            )));
        }
        for (&ccy, &sp) in &self.collateral_spreads {
            if !sp.is_finite() {
                return Err(Error::InvalidSpecification(format!(
                    "CSA {} has non-finite collateral spread for {ccy}",
                    self.id
                )));
            }
        }
        Ok(())
    }

    /// Computes the variation-margin + independent-amount collateral balance $C(t)$ held at an
    /// exposure date given the MPOR-lagged netting-set mark-to-market $V(t - \Delta_{\mathrm{MPOR}})$
    /// and previous collateral balance `prev_vm_balance`.
    ///
    /// Target VM required from counterparty when $V > H_C$ is $V - H_C$; target VM posted by bank
    /// when $V < -H_B$ is $V + H_B$ (negative). Transfers occur only when $|C_{\mathrm{target}} - C_{\mathrm{prev}}| \ge \mathrm{MTA}$.
    pub fn collateral_balance(&self, lagged_mtm: f64, prev_vm_balance: f64) -> f64 {
        let target_vm = if lagged_mtm > self.threshold_cpty {
            lagged_mtm - self.threshold_cpty
        } else if lagged_mtm < -self.threshold_own {
            lagged_mtm + self.threshold_own
        } else {
            0.0
        };
        let transfer = target_vm - prev_vm_balance;
        let eff_mta = if transfer >= 0.0 {
            self.mta_cpty
        } else {
            self.mta_own
        };
        let new_vm = if transfer.abs() >= eff_mta {
            target_vm
        } else {
            prev_vm_balance
        };
        new_vm + self.independent_amount
    }
}

/// Piterbarg (2010) / Fujii–Shimada–Takahashi (2010) piecewise-forward Cheapest-to-Deliver (`CTD`)
/// multi-currency CSA discount curve (`MK03`).
///
/// Over a tenor grid $t_0 < t_1 < \dots < t_K$, the collateral poster switches at each interval
/// $[t_{k-1}, t_k]$ into whichever eligible collateral currency $c \in \mathcal{C}$ maximises the
/// effective instantaneous collateral return $r_{cf, c}(t) + s_c$, yielding the piecewise-minimum
/// forward discount factor:
/// $$D_{\mathrm{CTD}}(0, T) = \prod_{k} \min_{c \in \mathcal{C}} \left(\frac{D_{cf, c}(0, u_k)}{D_{cf, c}(0, u_{k-1})} e^{-s_c \Delta \tau_k}\right).$$
///
/// Preserves smooth `T: Real` sensitivities across all five scalars (`f64`, `Dual`, `Dual2`,
/// `DenseDual`, `Adjoint`).
#[derive(Clone)]
pub struct CheapestToDeliverCsaCurve<T: Real> {
    valuation_date: Date,
    day_count: DayCount,
    switch_dates: Vec<Date>,
    legs: Vec<(Currency, Arc<dyn Curve<T>>, f64)>,
}

impl<T: Real> std::fmt::Debug for CheapestToDeliverCsaCurve<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheapestToDeliverCsaCurve")
            .field("valuation_date", &self.valuation_date)
            .field("switch_dates", &self.switch_dates)
            .field("leg_count", &self.legs.len())
            .finish()
    }
}

impl<T: Real> CheapestToDeliverCsaCurve<T> {
    /// Builds a [`CheapestToDeliverCsaCurve`] for `cashflow_currency` under `csa` from `market`,
    /// returning `(curve, diagnostics)` with an explicit deterministic-CTD approximation note.
    ///
    /// `switch_dates` defines the collateral-switching grid (if empty, defaults to quarterly steps
    /// out to 30 years).
    ///
    /// # Errors
    ///
    /// Propagates CSA validation or missing `(cashflow_currency, collateral_currency)` discount routes.
    pub fn from_market(
        market: &Market<T>,
        cashflow_currency: Currency,
        csa: &CsaSpec,
        switch_dates: Vec<Date>,
    ) -> Result<(Self, Diagnostics)> {
        csa.validate()?;
        let mut legs = Vec::with_capacity(csa.eligible_currencies.len());
        let mut val_opt: Option<Date> = None;
        for &coll_ccy in &csa.eligible_currencies {
            let curve = market.discount(cashflow_currency, coll_ccy)?;
            let vd = curve.valuation_date();
            if let Some(prev) = val_opt
                && prev != vd
            {
                return Err(Error::InvalidSpecification(
                    "all eligible CSA discount curves must share the same valuation date".into(),
                ));
            }
            val_opt = Some(vd);
            let spread = csa
                .collateral_spreads
                .get(&coll_ccy)
                .copied()
                .unwrap_or(0.0);
            legs.push((coll_ccy, curve, spread));
        }
        let valuation_date = val_opt.ok_or_else(|| {
            Error::InvalidSpecification("CSA requires at least one eligible currency".into())
        })?;

        let grid = if switch_dates.is_empty() {
            let mut g = Vec::with_capacity(60);
            for step in 1..=60_i32 {
                g.push(valuation_date.add_days(step * 182)?);
            }
            g
        } else {
            let mut g: Vec<Date> = switch_dates
                .into_iter()
                .filter(|&d| d > valuation_date)
                .collect();
            g.sort();
            g.dedup();
            g
        };

        let mut diagnostics = Diagnostics::new();
        if legs.len() > 1
            && let Ok(code) = diagnostic_code(CTD_CSA_APPROXIMATION_DIAGNOSTIC)
        {
            diagnostics.add(Diagnostic::new(
                Severity::Info,
                code,
                format!(
                    "CSA {} ({} eligible currencies) uses deterministic piecewise-forward CTD discounting; stochastic collateral-switch convexity requires a joint hybrid model",
                    csa.id,
                    legs.len()
                ),
                Some(csa.id.to_string()),
            ));
        }

        Ok((
            Self {
                valuation_date,
                day_count: DayCount::Act365F,
                switch_dates: grid,
                legs,
            },
            diagnostics,
        ))
    }

    /// Returns the winning cheapest-to-deliver [`Currency`] on the forward interval `[start, end]`.
    ///
    /// # Errors
    ///
    /// Propagates curve evaluation errors.
    pub fn cheapest_currency_on_interval(&self, start: Date, end: Date) -> Result<Currency> {
        if end <= start {
            return Ok(self.legs[0].0);
        }
        let tau = self
            .day_count
            .year_fraction(start, end, DayCountContext::default())?;
        let mut best_ccy = self.legs[0].0;
        let mut best_fwd_df = f64::INFINITY;
        for (ccy, curve, spread) in &self.legs {
            let d0 = if start <= self.valuation_date {
                1.0
            } else {
                curve.value(start)?.value()
            };
            let d1 = curve.value(end)?.value();
            let fwd_df = (d1 / d0) * (-spread * tau).exp();
            if fwd_df < best_fwd_df {
                best_fwd_df = fwd_df;
                best_ccy = *ccy;
            }
        }
        Ok(best_ccy)
    }
}

impl<T: Real> Curve<T> for CheapestToDeliverCsaCurve<T> {
    fn valuation_date(&self) -> Date {
        self.valuation_date
    }

    fn value(&self, date: Date) -> Result<T> {
        if date <= self.valuation_date {
            return Ok(T::from_f64(1.0));
        }
        let mut knots = Vec::with_capacity(self.switch_dates.len() + 2);
        knots.push(self.valuation_date);
        for &sd in &self.switch_dates {
            if sd < date {
                knots.push(sd);
            } else {
                break;
            }
        }
        knots.push(date);

        let mut acc_df = T::from_f64(1.0);
        for pair in knots.windows(2) {
            let d0 = pair[0];
            let d1 = pair[1];
            let tau = self
                .day_count
                .year_fraction(d0, d1, DayCountContext::default())?;
            let mut min_step: Option<T> = None;
            for (_, curve, spread) in &self.legs {
                let df0 = if d0 == self.valuation_date {
                    T::from_f64(1.0)
                } else {
                    curve.value(d0)?
                };
                let df1 = curve.value(d1)?;
                let step = (df1 / df0) * T::from_f64((-spread * tau).exp());
                min_step = Some(match min_step {
                    None => step,
                    Some(cur) => cur.min(step),
                });
            }
            if let Some(s) = min_step {
                acc_df = acc_df * s;
            }
        }
        Ok(acc_df)
    }
}

/// Typed store of [`CsaSpec`] agreements inside [`Market`] (`MK03`).
#[derive(Debug, Clone, Default)]
pub struct CsaStore {
    specs: BTreeMap<CsaId, CsaSpec>,
}

impl CsaStore {
    /// Creates an empty [`CsaStore`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates and inserts `csa`.
    ///
    /// # Errors
    ///
    /// Propagates [`CsaSpec::validate`].
    pub fn insert(&mut self, csa: CsaSpec) -> Result<()> {
        csa.validate()?;
        self.specs.insert(csa.id.clone(), csa);
        Ok(())
    }

    /// Resolves a [`CsaSpec`] by ID.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingData`] if absent.
    pub fn get(&self, id: &CsaId) -> Result<&CsaSpec> {
        self.specs
            .get(id)
            .ok_or_else(|| Error::MissingData(format!("CSA {id}")))
    }
}

/// [`MarketObjectKind`] for [`CsaStore`].
#[derive(Debug)]
pub struct CsaStoreKind;

impl MarketObjectKind for CsaStoreKind {
    type Object<T: Real> = CsaStore;
}

/// Settlement venue classification distinguishing deliverable onshore, deliverable offshore, and
/// non-deliverable fixing routes (`MK03` EM hardening, e.g. `CNY` vs `CNH`, `KRW` onshore vs NDF).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "venue", rename_all = "snake_case")]
pub enum EmSettlementVenue {
    /// Regulated onshore deliverable settlement (e.g. `CNY` CFETS onshore).
    OnshoreDeliverable,
    /// Deliverable offshore settlement (e.g. `CNH` Hong Kong).
    OffshoreDeliverable,
    /// Non-deliverable offshore cash settlement against an official fixing index (e.g. `SAEC.USDCNY.0915.BEJ`, `KFTC.USDKRW.1530.SEL`).
    NonDeliverable {
        /// Official EMTA / central-bank FX fixing index ID.
        fixing_index: IndexId,
    },
}

/// Explicit curve routing entry for an EM or dual-pool currency pair (`MK03`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EmFxRoute {
    /// Currency pair (`BASE/QUOTE`, e.g. `USD/CNY`, `USD/CNH`, `USD/KRW`).
    pub pair: CurrencyPair,
    /// Settlement venue (`OnshoreDeliverable`, `OffshoreDeliverable`, or `NonDeliverable`).
    pub venue: EmSettlementVenue,
    /// Base-currency implied FX-forward discount curve ID (`D_base_implied`).
    pub base_curve: crate::CurveId,
    /// Quote-currency implied FX-forward discount curve ID (`D_quote_implied`, e.g. onshore implied CNY vs NDF implied CNY!).
    pub quote_curve: crate::CurveId,
}

/// Store of venue-gated EM FX forward curve routes (`MK03`), preventing accidental conflation of
/// onshore (`CNY`), offshore deliverable (`CNH`), and offshore NDF (`USDCNY NDF`) forward points.
#[derive(Debug, Clone, Default)]
pub struct EmFxRouteStore {
    routes: BTreeMap<(CurrencyPair, EmSettlementVenue), EmFxRoute>,
}

impl EmFxRouteStore {
    /// Creates an empty [`EmFxRouteStore`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `route`.
    pub fn insert(&mut self, route: EmFxRoute) {
        self.routes.insert((route.pair, route.venue.clone()), route);
    }

    /// Returns all registered [`EmFxRoute`]s for `pair` in deterministic order.
    pub fn routes_for_pair(&self, pair: &CurrencyPair) -> Vec<&EmFxRoute> {
        self.routes
            .iter()
            .filter(|((p, _), _)| p == pair)
            .map(|(_, r)| r)
            .collect()
    }

    /// Resolves the [`EmFxRoute`] for `(pair, venue)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingData`] if unregistered.
    pub fn resolve(&self, pair: &CurrencyPair, venue: &EmSettlementVenue) -> Result<&EmFxRoute> {
        self.routes.get(&(*pair, venue.clone())).ok_or_else(|| {
            Error::MissingData(format!("EM FX route for {} ({venue:?})", pair.code()))
        })
    }

    /// Computes the venue-specific outright FX forward $F_{\mathrm{venue}}(0, T) = S_0 \frac{D_{\mathrm{base}}(0, T)}{D_{\mathrm{quote,venue}}(0, T)}$
    /// on `market`.
    ///
    /// # Errors
    ///
    /// Propagates missing spot, route, or curve errors.
    pub fn forward_rate<T: Real>(
        &self,
        market: &Market<T>,
        pair: &CurrencyPair,
        venue: &EmSettlementVenue,
        settlement_date: Date,
    ) -> Result<T> {
        let route = self.resolve(pair, venue)?;
        let spot = crate::fx_spot(market, pair)?;
        let d_base = market.curve(&route.base_curve)?.value(settlement_date)?;
        let d_quote = market.curve(&route.quote_curve)?.value(settlement_date)?;
        crate::covered_interest_forward(spot, d_base, d_quote)
    }
}

/// [`MarketObjectKind`] for [`EmFxRouteStore`].
#[derive(Debug)]
pub struct EmFxRouteStoreKind;

impl MarketObjectKind for EmFxRouteStoreKind {
    type Object<T: Real> = EmFxRouteStore;
}
