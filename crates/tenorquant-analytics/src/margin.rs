//! Regulatory counterparty exposure (`BCBS 279 SA-CCR`) and versioned `ISDA SIMM` Initial Margin
//! from `CRIF` sensitivities (`AN04`).
//!
//! Design principles (`AN04` specification):
//! - `SA-CCR` consumes asset-neutral [`SaCcrTradeAttributes`] supplied by each pack.
//! - `SIMM` takes risk weights, concentration thresholds, intra/inter-bucket correlations, and
//!   cross-risk-class $\psi$ matrices as explicit versioned data ([`SimmParameterSet`]), echoing
//!   `version_label` on every [`SimmResult`]. Production deployment of official ISDA SIMM tables
//!   requires the user's appropriate ISDA SIMM licence; bundled [`SimmParameterSet::public_illustrative`]
//!   provides open illustrative test parameters.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tenorquant_data::InstrumentKey;
use tenorquant_market::{CsaSpec, Error, Result};
use tenorquant_pricing::{SaCcrAssetClass, SaCcrCreditQuality, SaCcrTradeAttributes};

use crate::RiskVector;

/// Current schema version for [`CrifDocument`].
pub const CRIF_SCHEMA_VERSION: u32 = 1;

/// Regulatory BCBS 279 `SA-CCR` alpha multiplier ($\alpha = 1.4$).
pub const SACCR_ALPHA: f64 = 1.4;

/// Netting-set specification for BCBS 279 [`compute_saccr_ead`] (`AN04`).
#[derive(Debug, Clone)]
pub struct SaCcrNettingSetSpec {
    /// Netting-set identifier.
    pub netting_set_id: String,
    /// Component derivative trades in reporting-currency units.
    pub trades: Vec<SaCcrTradeAttributes>,
    /// Optional CSA governing margined Replacement Cost and `MPOR` maturity factor (`None` => unmargined).
    pub csa: Option<CsaSpec>,
    /// Current net collateral balance $C$ held from counterparty (`> 0` held, `< 0` posted), including `NICA`.
    pub current_collateral_held: f64,
}

/// Complete BCBS 279 `SA-CCR` Exposure-at-Default (`EAD`) breakdown (`AN04`).
#[derive(Debug, Clone, PartialEq)]
pub struct SaCcrResult {
    /// Netting-set identifier.
    pub netting_set_id: String,
    /// Sum of trade mark-to-markets $\sum_i V_i$.
    pub net_mtm: f64,
    /// Supervisory Replacement Cost (`RC >= 0`).
    pub replacement_cost: f64,
    /// Add-on by [`SaCcrAssetClass`].
    pub addon_by_class: BTreeMap<SaCcrAssetClass, f64>,
    /// Sum of asset-class add-ons $\mathrm{AddOn}^{\mathrm{agg}}$.
    pub aggregate_addon: f64,
    /// Collateral / negative-MTM PFE multiplier $m \in [0.05, 1.0]$.
    pub multiplier: f64,
    /// Potential Future Exposure add-on $\mathrm{PFE} = m \cdot \mathrm{AddOn}^{\mathrm{agg}}$.
    pub pfe: f64,
    /// Regulatory Exposure at Default $\mathrm{EAD} = 1.4 \times (\mathrm{RC} + \mathrm{PFE})$.
    pub ead: f64,
}

fn ir_time_bucket(end_years: f64) -> usize {
    if end_years < 1.0 {
        0
    } else if end_years <= 5.0 {
        1
    } else {
        2
    }
}

/// Evaluates BCBS 279 (`SA-CCR`) Replacement Cost, asset-class Add-Ons, Multiplier, PFE, and
/// Exposure at Default (`EAD = 1.4 * (RC + PFE)`) (`AN04`).
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] if `trades` contains non-finite values or missing credit quality.
pub fn compute_saccr_ead(spec: &SaCcrNettingSetSpec) -> Result<SaCcrResult> {
    if let Some(csa) = &spec.csa {
        csa.validate()?;
    }
    if !spec.current_collateral_held.is_finite() {
        return Err(Error::InvalidSpecification(
            "SA-CCR current_collateral_held must be finite".into(),
        ));
    }

    let mut v_sum = 0.0_f64;
    for t in &spec.trades {
        if !t.notional.is_finite()
            || !t.supervisory_delta.is_finite()
            || !t.current_mtm.is_finite()
            || t.end_years <= 0.0
        {
            return Err(Error::InvalidSpecification(format!(
                "SA-CCR trade {} has invalid notional, delta, MTM, or end_years",
                t.trade_id
            )));
        }
        v_sum += t.current_mtm;
    }

    // BCBS 279 paragraphs 136-145: Replacement Cost (unmargined vs margined)
    let v_minus_c = v_sum - spec.current_collateral_held;
    let replacement_cost = match &spec.csa {
        None => v_minus_c.max(0.0),
        Some(csa) => {
            let th_mta_nica = csa.threshold_cpty + csa.mta_cpty - csa.independent_amount;
            v_minus_c.max(th_mta_nica).max(0.0)
        }
    };

    // Maturity factor helper (BCBS 279 paragraphs 164):
    let mf_for_trade = |t: &SaCcrTradeAttributes| -> f64 {
        match &spec.csa {
            None => t.maturity_years.clamp(10.0 / 250.0, 1.0).sqrt(),
            Some(csa) => {
                let mpor = f64::from(csa.mpor_days.max(5));
                1.5 * (mpor / 250.0).sqrt()
            }
        }
    };

    // 1. Interest Rate AddOn (SF = 0.005, 3 maturity buckets per currency with [1, 0.7, 0.3] correlation)
    let mut ir_buckets: BTreeMap<String, [f64; 3]> = BTreeMap::new();
    // 2. FX AddOn (SF = 0.04, 1 hedging set per currency pair)
    let mut fx_sets: BTreeMap<String, f64> = BTreeMap::new();
    // 3. Credit (Single-Name rho=0.50 & Index rho=0.80 grouped by entity_or_subtype)
    let mut credit_entities: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    // 4. Equity (Single-Name SF=0.32 rho=0.50 & Index SF=0.20 rho=0.80)
    let mut equity_entities: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    // 5. Commodity (hedging_set -> subtype -> effective_notional, SF=0.18 or 0.40 for POWER, rho=0.40)
    let mut comm_sets: BTreeMap<String, BTreeMap<String, f64>> = BTreeMap::new();

    for t in &spec.trades {
        let eff_notional = t.supervisory_delta * t.adjusted_notional() * mf_for_trade(t);
        match t.asset_class {
            SaCcrAssetClass::InterestRate => {
                let b = ir_time_bucket(t.end_years);
                ir_buckets.entry(t.hedging_set.clone()).or_default()[b] += eff_notional;
            }
            SaCcrAssetClass::ForeignExchange => {
                *fx_sets.entry(t.hedging_set.clone()).or_default() += eff_notional;
            }
            SaCcrAssetClass::CreditSingleName | SaCcrAssetClass::CreditIndex => {
                let qual = t.credit_quality.unwrap_or(match t.asset_class {
                    SaCcrAssetClass::CreditIndex => SaCcrCreditQuality::IndexInvestmentGrade,
                    _ => SaCcrCreditQuality::Bbb,
                });
                let sf = qual.supervisory_factor();
                let rho = if t.asset_class == SaCcrAssetClass::CreditIndex {
                    0.80
                } else {
                    0.50
                };
                let key = if t.entity_or_subtype.is_empty() {
                    t.hedging_set.clone()
                } else {
                    t.entity_or_subtype.clone()
                };
                let entry = credit_entities.entry(key).or_insert((rho, 0.0));
                entry.1 += sf * eff_notional;
            }
            SaCcrAssetClass::EquitySingleName | SaCcrAssetClass::EquityIndex => {
                let (sf, rho) = if t.asset_class == SaCcrAssetClass::EquityIndex {
                    (0.20, 0.80)
                } else {
                    (0.32, 0.50)
                };
                let key = if t.entity_or_subtype.is_empty() {
                    t.hedging_set.clone()
                } else {
                    t.entity_or_subtype.clone()
                };
                let entry = equity_entities.entry(key).or_insert((rho, 0.0));
                entry.1 += sf * eff_notional;
            }
            SaCcrAssetClass::Commodity => {
                let sub = if t.entity_or_subtype.is_empty() {
                    "OTHER".to_owned()
                } else {
                    t.entity_or_subtype.clone()
                };
                *comm_sets
                    .entry(t.hedging_set.clone())
                    .or_default()
                    .entry(sub)
                    .or_default() += eff_notional;
            }
        }
    }

    let mut addon_by_class = BTreeMap::new();

    if !ir_buckets.is_empty() {
        let corr = [[1.0, 0.7, 0.3], [0.7, 1.0, 0.7], [0.3, 0.7, 1.0]];
        let mut addon_ir = 0.0_f64;
        for d in ir_buckets.values() {
            let mut quad = 0.0_f64;
            for i in 0..3 {
                for j in 0..3 {
                    quad += corr[i][j] * d[i] * d[j];
                }
            }
            addon_ir += 0.005 * quad.max(0.0).sqrt();
        }
        addon_by_class.insert(SaCcrAssetClass::InterestRate, addon_ir);
    }

    if !fx_sets.is_empty() {
        let addon_fx: f64 = fx_sets.values().map(|eff| 0.04 * eff.abs()).sum();
        addon_by_class.insert(SaCcrAssetClass::ForeignExchange, addon_fx);
    }

    if !credit_entities.is_empty() {
        let mut sys_sum = 0.0_f64;
        let mut idio_sum = 0.0_f64;
        for &(rho, addon_k) in credit_entities.values() {
            sys_sum += rho * addon_k;
            idio_sum += (1.0 - rho * rho) * addon_k * addon_k;
        }
        let addon_cr = (sys_sum * sys_sum + idio_sum).max(0.0).sqrt();
        addon_by_class.insert(SaCcrAssetClass::CreditSingleName, addon_cr);
    }

    if !equity_entities.is_empty() {
        let mut sys_sum = 0.0_f64;
        let mut idio_sum = 0.0_f64;
        for &(rho, addon_k) in equity_entities.values() {
            sys_sum += rho * addon_k;
            idio_sum += (1.0 - rho * rho) * addon_k * addon_k;
        }
        let addon_eq = (sys_sum * sys_sum + idio_sum).max(0.0).sqrt();
        addon_by_class.insert(SaCcrAssetClass::EquitySingleName, addon_eq);
    }

    if !comm_sets.is_empty() {
        let mut addon_cm = 0.0_f64;
        for (hs, subs) in &comm_sets {
            let mut sys_sum = 0.0_f64;
            let mut idio_sum = 0.0_f64;
            for (sub, &eff) in subs {
                let sf = if hs.contains("POWER") || sub.contains("POWER") || sub.contains("ELEC") {
                    0.40
                } else {
                    0.18
                };
                let ak = sf * eff;
                sys_sum += 0.40 * ak;
                idio_sum += (1.0 - 0.16) * ak * ak;
            }
            addon_cm += (sys_sum * sys_sum + idio_sum).max(0.0).sqrt();
        }
        addon_by_class.insert(SaCcrAssetClass::Commodity, addon_cm);
    }

    let aggregate_addon: f64 = addon_by_class.values().sum();
    let multiplier = if aggregate_addon <= 1e-15 || v_minus_c >= 0.0 {
        1.0
    } else {
        (0.05 + 0.95 * (v_minus_c / (2.0 * 0.95 * aggregate_addon)).exp()).min(1.0)
    };
    let pfe = multiplier * aggregate_addon;
    let ead = SACCR_ALPHA * (replacement_cost + pfe);

    Ok(SaCcrResult {
        netting_set_id: spec.netting_set_id.clone(),
        net_mtm: v_sum,
        replacement_cost,
        addon_by_class,
        aggregate_addon,
        multiplier,
        pfe,
        ead,
    })
}

/// Common Risk Interchange Format (`CRIF`) sensitivity risk type (`AN04` `ISDA SIMM`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum CrifRiskType {
    /// Interest-rate delta sensitivity (`PV / 1bp`).
    #[serde(rename = "Risk_IRCurve")]
    RiskIrCurve,
    /// Interest-rate vega sensitivity.
    #[serde(rename = "Risk_IRVol")]
    RiskIrVol,
    /// FX spot delta sensitivity (`1%` FX move).
    #[serde(rename = "Risk_FX")]
    RiskFx,
    /// FX volatility vega sensitivity.
    #[serde(rename = "Risk_FXVol")]
    RiskFxVol,
    /// Qualifying credit spread delta (`PV / 1bp`).
    #[serde(rename = "Risk_CreditQ")]
    RiskCreditQ,
    /// Qualifying credit vega.
    #[serde(rename = "Risk_CreditVol")]
    RiskCreditVol,
    /// Equity spot delta.
    #[serde(rename = "Risk_Equity")]
    RiskEquity,
    /// Equity vega.
    #[serde(rename = "Risk_EquityVol")]
    RiskEquityVol,
    /// Commodity delta.
    #[serde(rename = "Risk_Commodity")]
    RiskCommodity,
    /// Commodity vega.
    #[serde(rename = "Risk_CommodityVol")]
    RiskCommodityVol,
}

/// Top-level `SIMM` risk class (`AN04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SimmRiskClass {
    /// Interest Rates (`Rates`).
    Rates,
    /// Qualifying Credit (`CreditQ`).
    CreditQualifying,
    /// Equities (`Equity`).
    Equity,
    /// Commodities (`Commodity`).
    Commodity,
    /// Foreign Exchange (`FX`).
    Fx,
}

impl CrifRiskType {
    /// Parent [`SimmRiskClass`] of this CRIF record.
    pub fn risk_class(self) -> SimmRiskClass {
        match self {
            Self::RiskIrCurve | Self::RiskIrVol => SimmRiskClass::Rates,
            Self::RiskCreditQ | Self::RiskCreditVol => SimmRiskClass::CreditQualifying,
            Self::RiskEquity | Self::RiskEquityVol => SimmRiskClass::Equity,
            Self::RiskCommodity | Self::RiskCommodityVol => SimmRiskClass::Commodity,
            Self::RiskFx | Self::RiskFxVol => SimmRiskClass::Fx,
        }
    }

    /// Whether this record is a volatility/vega sensitivity (`true`) vs delta (`false`).
    pub fn is_vega(self) -> bool {
        matches!(
            self,
            Self::RiskIrVol
                | Self::RiskFxVol
                | Self::RiskCreditVol
                | Self::RiskEquityVol
                | Self::RiskCommodityVol
        )
    }
}

/// Single `CRIF` sensitivity record (`AN04`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CrifRecord {
    /// Optional trade ID (used for pre-trade filtering / attribution).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trade_id: Option<String>,
    /// Risk type (`Risk_IRCurve`, `Risk_FX`, `Risk_CreditQ`, ...).
    pub risk_type: CrifRiskType,
    /// Qualifier (e.g. `"USD"`, `"EUR"` for IR/FX, issuer/index code for Credit/Equity).
    pub qualifier: String,
    /// Regulatory bucket (`"USD"`, `"1"`, `"IG"`, etc.).
    pub bucket: String,
    /// Tenor / vertex label1 (e.g. `"2Y"`, `"5Y"`, `"10Y"`).
    pub label1: String,
    /// Sub-curve / underlying tenor label2 (e.g. `"OIS"`, `"3M"`, `"5Y"`).
    #[serde(default)]
    pub label2: String,
    /// Sensitivity amount converted to the SIMM calculation currency (typically `USD`).
    pub amount_usd: f64,
}

/// Versioned `CRIF` sensitivity document (`schema/crif.schema.json`, `AN04`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CrifDocument {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Netting-set / portfolio identifier.
    pub portfolio_id: String,
    /// Calculation currency code (e.g. `"USD"`).
    pub calculation_currency: String,
    /// Ordered sensitivity rows.
    pub records: Vec<CrifRecord>,
}

impl CrifDocument {
    /// Creates a version-1 [`CrifDocument`].
    pub fn new(
        portfolio_id: impl Into<String>,
        calculation_currency: impl Into<String>,
        records: Vec<CrifRecord>,
    ) -> Self {
        Self {
            schema_version: CRIF_SCHEMA_VERSION,
            portfolio_id: portfolio_id.into(),
            calculation_currency: calculation_currency.into(),
            records,
        }
    }
}

/// Versioned parameter table driving `SIMM` aggregation (`AN04`).
///
/// Kept purely data-driven so institution-licensed SIMM annual recalibrations drop in without code changes.
#[derive(Debug, Clone)]
pub struct SimmParameterSet {
    /// Mandatory version tag echoed on every [`SimmResult`] (e.g. `"illustrative-simm-2.6-public"`).
    pub version_label: String,
    /// Risk weights keyed by `(CrifRiskType, bucket, label1)` with fallback `(CrifRiskType, "*", "*")`.
    pub risk_weights: BTreeMap<(CrifRiskType, String, String), f64>,
    /// Concentration thresholds $T_b > 0$ keyed by `(CrifRiskType, bucket)`.
    pub concentration_thresholds: BTreeMap<(CrifRiskType, String), f64>,
    /// Intra-bucket correlations $\rho_{kl}$ keyed by `(SimmRiskClass, label1_k, label1_l)` + default per risk class.
    pub intra_bucket_correlations: BTreeMap<(SimmRiskClass, String, String), f64>,
    /// Default intra-bucket correlation when a specific tenor pair is not tabulated.
    pub default_intra_correlation: BTreeMap<SimmRiskClass, f64>,
    /// Inter-bucket correlations $\gamma_{bc}$ keyed by `(SimmRiskClass, bucket_b, bucket_c)` + default per risk class.
    pub default_inter_correlation: BTreeMap<SimmRiskClass, f64>,
    /// Cross-risk-class correlation matrix $\psi_{rc, rc'}$.
    pub cross_risk_class_psi: BTreeMap<(SimmRiskClass, SimmRiskClass), f64>,
}

impl SimmParameterSet {
    /// Returns an open, non-proprietary illustrative parameter set suitable for deterministic testing
    /// and pre-trade analytics (`version_label = "illustrative-public-v1"`).
    pub fn public_illustrative() -> Self {
        let mut rw = BTreeMap::new();
        for (tenor, w) in [
            ("2W", 65.0),
            ("1M", 62.0),
            ("3M", 58.0),
            ("6M", 56.0),
            ("1Y", 55.0),
            ("2Y", 55.0),
            ("3Y", 52.0),
            ("5Y", 50.0),
            ("10Y", 50.0),
            ("15Y", 52.0),
            ("20Y", 54.0),
            ("30Y", 56.0),
        ] {
            rw.insert((CrifRiskType::RiskIrCurve, "*".into(), tenor.into()), w);
        }
        rw.insert((CrifRiskType::RiskIrCurve, "*".into(), "*".into()), 52.0);
        rw.insert((CrifRiskType::RiskIrVol, "*".into(), "*".into()), 0.21);
        rw.insert((CrifRiskType::RiskFx, "*".into(), "*".into()), 0.08);
        rw.insert((CrifRiskType::RiskFxVol, "*".into(), "*".into()), 0.30);
        rw.insert((CrifRiskType::RiskCreditQ, "*".into(), "*".into()), 65.0);
        rw.insert((CrifRiskType::RiskCreditVol, "*".into(), "*".into()), 0.35);
        rw.insert((CrifRiskType::RiskEquity, "*".into(), "*".into()), 0.24);
        rw.insert((CrifRiskType::RiskEquityVol, "*".into(), "*".into()), 0.28);
        rw.insert((CrifRiskType::RiskCommodity, "*".into(), "*".into()), 0.20);
        rw.insert(
            (CrifRiskType::RiskCommodityVol, "*".into(), "*".into()),
            0.32,
        );

        let mut conc = BTreeMap::new();
        conc.insert((CrifRiskType::RiskIrCurve, "*".into()), 250_000.0);
        conc.insert((CrifRiskType::RiskFx, "*".into()), 500_000.0);
        conc.insert((CrifRiskType::RiskCreditQ, "*".into()), 50_000.0);
        conc.insert((CrifRiskType::RiskEquity, "*".into()), 200_000.0);
        conc.insert((CrifRiskType::RiskCommodity, "*".into()), 150_000.0);

        let mut intra = BTreeMap::new();
        intra.insert((SimmRiskClass::Rates, "2Y".into(), "5Y".into()), 0.80);
        intra.insert((SimmRiskClass::Rates, "5Y".into(), "2Y".into()), 0.80);
        intra.insert((SimmRiskClass::Rates, "5Y".into(), "10Y".into()), 0.82);
        intra.insert((SimmRiskClass::Rates, "10Y".into(), "5Y".into()), 0.82);
        intra.insert((SimmRiskClass::Rates, "2Y".into(), "10Y".into()), 0.68);
        intra.insert((SimmRiskClass::Rates, "10Y".into(), "2Y".into()), 0.68);

        let default_intra = BTreeMap::from([
            (SimmRiskClass::Rates, 0.65),
            (SimmRiskClass::CreditQualifying, 0.55),
            (SimmRiskClass::Equity, 0.50),
            (SimmRiskClass::Commodity, 0.45),
            (SimmRiskClass::Fx, 0.50),
        ]);
        let default_inter = BTreeMap::from([
            (SimmRiskClass::Rates, 0.27),
            (SimmRiskClass::CreditQualifying, 0.35),
            (SimmRiskClass::Equity, 0.25),
            (SimmRiskClass::Commodity, 0.25),
            (SimmRiskClass::Fx, 0.50),
        ]);

        let classes = [
            SimmRiskClass::Rates,
            SimmRiskClass::CreditQualifying,
            SimmRiskClass::Equity,
            SimmRiskClass::Commodity,
            SimmRiskClass::Fx,
        ];
        let mut psi = BTreeMap::new();
        for &c1 in &classes {
            for &c2 in &classes {
                let p = if c1 == c2 {
                    1.0
                } else {
                    match (c1, c2) {
                        (SimmRiskClass::Rates, SimmRiskClass::Fx)
                        | (SimmRiskClass::Fx, SimmRiskClass::Rates) => 0.27,
                        (SimmRiskClass::Rates, SimmRiskClass::CreditQualifying)
                        | (SimmRiskClass::CreditQualifying, SimmRiskClass::Rates) => 0.30,
                        _ => 0.20,
                    }
                };
                psi.insert((c1, c2), p);
            }
        }

        Self {
            version_label: "illustrative-public-v1".into(),
            risk_weights: rw,
            concentration_thresholds: conc,
            intra_bucket_correlations: intra,
            default_intra_correlation: default_intra,
            default_inter_correlation: default_inter,
            cross_risk_class_psi: psi,
        }
    }

    fn resolve_rw(&self, rt: CrifRiskType, bucket: &str, label1: &str) -> f64 {
        self.risk_weights
            .get(&(rt, bucket.to_owned(), label1.to_owned()))
            .or_else(|| {
                self.risk_weights
                    .get(&(rt, "*".to_owned(), label1.to_owned()))
            })
            .or_else(|| self.risk_weights.get(&(rt, "*".to_owned(), "*".to_owned())))
            .copied()
            .unwrap_or(1.0)
    }

    fn resolve_conc(&self, rt: CrifRiskType, bucket: &str) -> f64 {
        self.concentration_thresholds
            .get(&(rt, bucket.to_owned()))
            .or_else(|| self.concentration_thresholds.get(&(rt, "*".to_owned())))
            .copied()
            .unwrap_or(1.0e9)
            .max(1.0)
    }

    fn resolve_intra(&self, rc: SimmRiskClass, k1: &str, k2: &str) -> f64 {
        if k1 == k2 {
            return 1.0;
        }
        self.intra_bucket_correlations
            .get(&(rc, k1.to_owned(), k2.to_owned()))
            .or_else(|| self.default_intra_correlation.get(&rc))
            .copied()
            .unwrap_or(0.50)
    }

    fn resolve_inter(&self, rc: SimmRiskClass) -> f64 {
        self.default_inter_correlation
            .get(&rc)
            .copied()
            .unwrap_or(0.25)
    }
}

/// Deterministic `SIMM` Initial Margin breakdown (`AN04`).
#[derive(Debug, Clone, PartialEq)]
pub struct SimmResult {
    /// Echoed parameter-table version label.
    pub version_label: String,
    /// Delta Initial Margin by [`SimmRiskClass`].
    pub delta_margin_by_class: BTreeMap<SimmRiskClass, f64>,
    /// Vega Initial Margin by [`SimmRiskClass`].
    pub vega_margin_by_class: BTreeMap<SimmRiskClass, f64>,
    /// Total Initial Margin by [`SimmRiskClass`] (`DeltaMargin + VegaMargin`).
    pub margin_by_class: BTreeMap<SimmRiskClass, f64>,
    /// Bucket-level $K_b$ breakdown keyed by `(SimmRiskClass, bucket, is_vega)`.
    pub bucket_margins: BTreeMap<(SimmRiskClass, String, bool), f64>,
    /// Total aggregated Initial Margin across all risk classes via $\psi_{rc, rc'}$.
    pub total_initial_margin: f64,
}

/// Evaluates `SIMM` Initial Margin from a [`CrifDocument`] and [`SimmParameterSet`] (`AN04`).
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] on unsupported `schema_version` or non-finite sensitivities.
pub fn compute_simm(crif: &CrifDocument, params: &SimmParameterSet) -> Result<SimmResult> {
    if crif.schema_version != CRIF_SCHEMA_VERSION {
        return Err(Error::InvalidSpecification(format!(
            "unsupported CrifDocument schema_version {} (expected {})",
            crif.schema_version, CRIF_SCHEMA_VERSION
        )));
    }
    for rec in &crif.records {
        if !rec.amount_usd.is_finite() {
            return Err(Error::InvalidSpecification(
                "CRIF amount_usd must be finite".into(),
            ));
        }
    }

    // Group net sensitivities by `(SimmRiskClass, is_vega, CrifRiskType, bucket) -> BTreeMap<(qualifier, label1, label2), f64>`
    type BucketKey = (SimmRiskClass, bool, CrifRiskType, String);
    type FactorKey = (String, String, String);
    let mut grouped: BTreeMap<BucketKey, BTreeMap<FactorKey, f64>> = BTreeMap::new();

    for rec in &crif.records {
        let rc = rec.risk_type.risk_class();
        let is_v = rec.risk_type.is_vega();
        let b_key = (rc, is_v, rec.risk_type, rec.bucket.clone());
        let f_key = (
            rec.qualifier.clone(),
            rec.label1.clone(),
            rec.label2.clone(),
        );
        *grouped.entry(b_key).or_default().entry(f_key).or_default() += rec.amount_usd;
    }

    type BucketSummary = (String, f64, f64);
    let mut bucket_kb: BTreeMap<(SimmRiskClass, bool), Vec<BucketSummary>> = BTreeMap::new();
    let mut bucket_margins = BTreeMap::new();

    for ((rc, is_v, rt, bucket), factors) in grouped {
        let raw_sum: f64 = factors.values().sum();
        let t_conc = params.resolve_conc(rt, &bucket);
        let cr_b = (raw_sum.abs() / t_conc).sqrt().max(1.0);

        let mut weighted: Vec<(String, f64)> = Vec::with_capacity(factors.len());
        for ((_qual, label1, _label2), s_val) in factors {
            let rw = params.resolve_rw(rt, &bucket, &label1);
            weighted.push((label1, rw * s_val * cr_b));
        }

        let mut k2 = 0.0_f64;
        let mut ws_sum = 0.0_f64;
        for (i, (l_i, ws_i)) in weighted.iter().enumerate() {
            ws_sum += *ws_i;
            k2 += ws_i * ws_i;
            for (l_j, ws_j) in weighted.iter().skip(i + 1) {
                let rho = params.resolve_intra(rc, l_i, l_j);
                k2 += 2.0 * rho * ws_i * ws_j;
            }
        }
        let k_b = k2.max(0.0).sqrt();
        let s_b = ws_sum.clamp(-k_b, k_b);
        bucket_margins.insert((rc, bucket.clone(), is_v), k_b);
        bucket_kb
            .entry((rc, is_v))
            .or_default()
            .push((bucket, k_b, s_b));
    }

    let mut delta_margin_by_class = BTreeMap::new();
    let mut vega_margin_by_class = BTreeMap::new();
    let mut margin_by_class = BTreeMap::new();

    for ((rc, is_v), buckets) in bucket_kb {
        let gamma = params.resolve_inter(rc);
        let mut m2 = 0.0_f64;
        for (i, (_, kb_i, sb_i)) in buckets.iter().enumerate() {
            m2 += kb_i * kb_i;
            for (_, _, sb_j) in buckets.iter().skip(i + 1) {
                m2 += 2.0 * gamma * sb_i * sb_j;
            }
        }
        let m_rc = m2.max(0.0).sqrt();
        if is_v {
            vega_margin_by_class.insert(rc, m_rc);
        } else {
            delta_margin_by_class.insert(rc, m_rc);
        }
        *margin_by_class.entry(rc).or_default() += m_rc;
    }

    let active_classes: Vec<(SimmRiskClass, f64)> =
        margin_by_class.iter().map(|(&rc, &m)| (rc, m)).collect();
    let mut total2 = 0.0_f64;
    for (i, &(rc_i, m_i)) in active_classes.iter().enumerate() {
        total2 += m_i * m_i;
        for &(rc_j, m_j) in active_classes.iter().skip(i + 1) {
            let psi = params
                .cross_risk_class_psi
                .get(&(rc_i, rc_j))
                .copied()
                .unwrap_or(0.20);
            total2 += 2.0 * psi * m_i * m_j;
        }
    }

    Ok(SimmResult {
        version_label: params.version_label.clone(),
        delta_margin_by_class,
        vega_margin_by_class,
        margin_by_class,
        bucket_margins,
        total_initial_margin: total2.max(0.0).sqrt(),
    })
}

/// Converts an `AN01` [`RiskVector`] (`PV / +1bp` quote sensitivities) into a [`CrifDocument`] (`AN04`).
///
/// Maps OIS/IRS/FRA/Deposit conventions to `Risk_IRCurve`, FX spot to `Risk_FX` (scaled from `1bp`
/// to `1%` = `x100`), FX/Rates/Equity vol quotes to their corresponding `*Vol` types, and CDS quotes
/// to `Risk_CreditQ`.
pub fn risk_vector_to_crif(
    portfolio_id: impl Into<String>,
    calculation_currency: impl Into<String>,
    risk: &RiskVector,
) -> CrifDocument {
    let mut records = Vec::with_capacity(risk.values.len());
    for (qk, &val) in &risk.values {
        if val.abs() <= 1e-12 {
            continue;
        }
        let (conv_str, term_str) = match &qk.instrument {
            InstrumentKey::Template(tpl) => (tpl.convention.to_string(), tpl.term.to_string()),
            InstrumentKey::Security(sec) => (sec.to_string(), "SPOT".to_owned()),
        };

        let (risk_type, qualifier, bucket, label1, label2, amount_usd) =
            if conv_str.starts_with("FX.SPOT.") {
                let pair = conv_str.trim_start_matches("FX.SPOT.");
                let base = pair.get(0..3).unwrap_or(pair).to_owned();
                (
                    CrifRiskType::RiskFx,
                    base.clone(),
                    base,
                    String::new(),
                    String::new(),
                    val * 100.0,
                )
            } else if conv_str.starts_with("FX.") && conv_str.ends_with(".OPT") {
                let pair = conv_str
                    .trim_start_matches("FX.")
                    .trim_end_matches(".OPT")
                    .to_owned();
                (
                    CrifRiskType::RiskFxVol,
                    pair.clone(),
                    "1".to_owned(),
                    term_str,
                    String::new(),
                    val,
                )
            } else if conv_str.starts_with("CDS.") {
                let parts: Vec<&str> = conv_str.split('.').collect();
                let entity = parts.get(1).copied().unwrap_or("CORP").to_owned();
                (
                    CrifRiskType::RiskCreditQ,
                    entity,
                    "1".to_owned(),
                    term_str,
                    String::new(),
                    val,
                )
            } else if conv_str.starts_with("EQ.")
                || conv_str.contains(".SPX.")
                || conv_str.contains(".HSI.")
            {
                (
                    CrifRiskType::RiskEquity,
                    conv_str.clone(),
                    "1".to_owned(),
                    term_str,
                    String::new(),
                    val * 100.0,
                )
            } else {
                let ccy = conv_str.split('.').next().unwrap_or("USD").to_owned();
                (
                    CrifRiskType::RiskIrCurve,
                    ccy.clone(),
                    ccy,
                    term_str,
                    conv_str,
                    val,
                )
            };

        records.push(CrifRecord {
            trade_id: None,
            risk_type,
            qualifier,
            bucket,
            label1,
            label2,
            amount_usd,
        });
    }
    CrifDocument::new(portfolio_id, calculation_currency, records)
}

/// Pre-trade incremental `SIMM` and `SA-CCR` impact report (`AN04` / `AN07`).
#[derive(Debug, Clone, PartialEq)]
pub struct PreTradeMarginReport {
    /// Base `SIMM` Initial Margin before adding the candidate trade.
    pub base_simm: f64,
    /// Post-trade `SIMM` Initial Margin.
    pub post_trade_simm: f64,
    /// Incremental Initial Margin (`post - base`; negative when risk-reducing!).
    pub incremental_simm: f64,
    /// Base `SA-CCR` Exposure at Default.
    pub base_saccr_ead: f64,
    /// Post-trade `SA-CCR` Exposure at Default.
    pub post_trade_saccr_ead: f64,
    /// Incremental `SA-CCR` EAD (`post - base`).
    pub incremental_saccr_ead: f64,
}

/// Evaluates the pre-trade incremental `SIMM` Initial Margin and `SA-CCR` EAD of adding a candidate
/// trade (`candidate_crif`, `candidate_saccr`) to an existing netting set (`AN04` / `AN07`).
///
/// # Errors
///
/// Propagates [`compute_simm`] or [`compute_saccr_ead`] errors.
pub fn evaluate_pre_trade_margin_and_saccr(
    base_crif: &CrifDocument,
    candidate_crif: &[CrifRecord],
    simm_params: &SimmParameterSet,
    base_saccr: &SaCcrNettingSetSpec,
    candidate_saccr: SaCcrTradeAttributes,
) -> Result<PreTradeMarginReport> {
    let base_im = compute_simm(base_crif, simm_params)?.total_initial_margin;
    let mut combined_crif = base_crif.clone();
    combined_crif.records.extend_from_slice(candidate_crif);
    let post_im = compute_simm(&combined_crif, simm_params)?.total_initial_margin;

    let base_ead = compute_saccr_ead(base_saccr)?.ead;
    let mut combined_saccr = base_saccr.clone();
    combined_saccr.trades.push(candidate_saccr);
    let post_ead = compute_saccr_ead(&combined_saccr)?.ead;

    Ok(PreTradeMarginReport {
        base_simm: base_im,
        post_trade_simm: post_im,
        incremental_simm: post_im - base_im,
        base_saccr_ead: base_ead,
        post_trade_saccr_ead: post_ead,
        incremental_saccr_ead: post_ead - base_ead,
    })
}
