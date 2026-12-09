//! Versioned structured-product templates, stochastic-model templates, and rates/FX observable
//! registration (`AP02` & `AP03`).
//!
//! Keeps all payoff parsing, static analysis, model instantiation, and numerical engine dispatch
//! inside the Rust facade so Python (`PyO3`) and WebAssembly (`wasm-bindgen`) bindings remain thin
//! JSON/string pass-throughs with zero engine logic.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_analytics::{HullWhiteWwrSpec, StrategyLinkedNote, compute_hull_white_wwr_cva};
use tenorquant_commodity::{CommodityDocument, CommodityLinkedNote, commodity_forward_curve};
use tenorquant_core::{ContractMonth, Currency, Date, DayCount, DayCountContext, Real};
use tenorquant_credit::{
    CdsIndexTranche, ClnCouponKind, CopulaConstituent, CreditCurveKey, CreditDocument,
    CreditLinkedNote, NthToDefaultBasket, OneFactorGaussianCopula, ProtectionSide,
    TrancheCorrelationSpec, survival_curve,
};
use tenorquant_data::{CreditTierId, CurrencyPair, DocClauseId, EntityId, IndexId};
use tenorquant_equity::{
    AutocallableNote, EquityBlackScholesModel, EquityDocument, EquityHestonModel,
    EquityHestonParams, equity_spot,
};
use tenorquant_fx::{
    DupireLocalVol, FxAccumulatorTemplate, FxBarrierOption, FxDocument, FxKikoTemplate,
    FxPivotTemplate, FxTarfTemplate, FxTouchKind, FxTouchOption, GarmanKohlhagenModel, HestonModel,
    HestonParams, LocalStochasticVol, fx_vol_surface,
};
use tenorquant_hybrids::{
    AssetStochasticRatesModel, AssetStochasticRatesParams, CallablePrdc, CompositeOption,
    ConvertibleBond, ConvertibleCallPutEvent, QuantoMarketInputs, QuantoOption,
    ThreeFactorCorrelation, TwoCurrencyRatesFxModel, TwoCurrencyRatesFxParams,
};
use tenorquant_market::{
    CurveId, Market as EngineMarket, MarketContext, OptionType, VolatilityId, fx_spot,
};
use tenorquant_pricing::{
    BarrierSpec, EngineSpec, Model, ModelId, ModelStore, MonteCarloEngine, ObservableKind,
    ObservableRegistry, ObservableSpec, Payoff, PayoffTemplate, Priceable, PricingResult,
    PricingSetup, ProductState, analyse_payoff, format_payoff, parse_payoff,
    price_vanilla_with_engine,
};
use tenorquant_rates::{
    BermudanSwaption, CallableBond, CheyetteModel, G2Parameters, G2PlusPlus, HullWhite1F,
    JarrowYildirimModel, JarrowYildirimParams, ModelSwaptionSpec, RangeAccrualPeriod,
    RangeAccrualTemplate, RateIndexKind, RatesDocument, SnowballTemplate,
    TargetRedemptionNoteTemplate,
};

use crate::conventions::parse_currency_pair;
use crate::{CustomTradeBuilder, Error, Market, Result, Trade, ValidationReport};

/// Current schema version for [`ModelTemplate`] and [`StructuredTemplate`].
pub const STRUCTURED_TEMPLATE_SCHEMA_VERSION: u32 = 1;

/// Registers all rates, CMS, and inflation observables from `document` into `registry` (`AP02`).
///
/// For each [`tenorquant_rates::RateIndex`] `idx` in `document.indices`:
/// - Registers canonical ID `<idx.id>` and `"RATE.<idx.id>"` as `RateFixing` (or `SwapRate` when `kind == Cms`);
/// - For each `.OIS` swap convention in `document.instruments`, registers CMS swap-rate observables
///   `"CMS.<CONVENTION>.<TENOR>"` for `1Y`, `2Y`, `5Y`, `10Y`, `20Y`, and `30Y`.
/// - Also registers standard G10 CPI indices (`US.CPI.U`, `UK.RPI`, `EU.HICP.EX.TOBACCO`, `FR.CPI.EX.TOBACCO`).
pub fn register_rates_observables(registry: &mut ObservableRegistry, document: &RatesDocument) {
    for idx in &document.indices {
        let obs_kind = match idx.kind {
            RateIndexKind::Cms => ObservableKind::SwapRate,
            RateIndexKind::Rfr | RateIndexKind::TermRfr | RateIndexKind::Ibor => {
                ObservableKind::RateFixing
            }
        };
        registry.register(ObservableSpec {
            id: idx.id.to_string(),
            kind: obs_kind,
            index_id: Some(idx.id.clone()),
            currency: Some(idx.currency),
        });
        registry.register(ObservableSpec {
            id: format!("RATE.{}", idx.id),
            kind: obs_kind,
            index_id: Some(idx.id.clone()),
            currency: Some(idx.currency),
        });
    }

    for conv in &document.instruments {
        if conv.id.as_str().ends_with(".OIS") {
            let ccy = document
                .indices
                .iter()
                .find(|i| i.id == conv.index)
                .map(|i| i.currency);
            for tenor_label in ["1Y", "2Y", "5Y", "10Y", "20Y", "30Y"] {
                registry.register(ObservableSpec {
                    id: format!("CMS.{}.{tenor_label}", conv.id),
                    kind: ObservableKind::SwapRate,
                    index_id: Some(conv.index.clone()),
                    currency: ccy,
                });
            }
        }
    }

    for (cpi_code, ccy_code) in [
        ("US.CPI.U", "USD"),
        ("UK.RPI", "GBP"),
        ("EU.HICP.EX.TOBACCO", "EUR"),
        ("FR.CPI.EX.TOBACCO", "EUR"),
    ] {
        if let (Ok(idx_id), Ok(ccy)) = (cpi_code.parse::<IndexId>(), Currency::new(ccy_code)) {
            registry.register(ObservableSpec {
                id: cpi_code.to_owned(),
                kind: ObservableKind::InflationIndex,
                index_id: Some(idx_id.clone()),
                currency: Some(ccy),
            });
            registry.register(ObservableSpec {
                id: format!("CPI.{cpi_code}"),
                kind: ObservableKind::InflationIndex,
                index_id: Some(idx_id),
                currency: Some(ccy),
            });
        }
    }
}

/// Registers deliverable and NDF FX spot observables from `document` and `extra_pairs` into `registry` (`AP03`).
///
/// Each currency pair `BASE/QUOTE` is registered under both `"FX.<BASE><QUOTE>"` and `"<BASE><QUOTE>"`
/// (with fixing `IndexId("<BASE><QUOTE>")` and quote currency `QUOTE`). Also registers `"SPOT"` as a
/// convenience alias for single-underlying FX payoff templates.
pub fn register_fx_observables(
    registry: &mut ObservableRegistry,
    document: &FxDocument,
    extra_pairs: &[CurrencyPair],
) {
    let mut pairs: Vec<CurrencyPair> = document.option_conventions.iter().map(|c| c.pair).collect();
    for &p in extra_pairs {
        if !pairs.contains(&p) {
            pairs.push(p);
        }
    }

    for pair in pairs {
        let code = pair.code();
        let idx_opt = code.parse::<IndexId>().ok();
        registry.register(ObservableSpec {
            id: format!("FX.{code}"),
            kind: ObservableKind::FxRate,
            index_id: idx_opt.clone(),
            currency: Some(pair.quote),
        });
        registry.register(ObservableSpec {
            id: code,
            kind: ObservableKind::FxRate,
            index_id: idx_opt,
            currency: Some(pair.quote),
        });
    }

    registry.register(ObservableSpec {
        id: "SPOT".into(),
        kind: ObservableKind::Spot,
        index_id: None,
        currency: None,
    });
}

/// Registers single-name default-indicator and CDS-index spread observables from `document` and
/// `extra_keys` into `registry` (`AP04`).
pub fn register_credit_observables(
    registry: &mut ObservableRegistry,
    document: &CreditDocument,
    extra_keys: &[CreditCurveKey],
) {
    let mut keys: Vec<CreditCurveKey> = document
        .entities
        .iter()
        .map(tenorquant_credit::EntityCreditFact::default_curve_key)
        .collect();
    for k in extra_keys {
        if !keys.contains(k) {
            keys.push(k.clone());
        }
    }
    for key in keys {
        registry.register(ObservableSpec {
            id: format!("CREDIT.{}.DEFAULT", key.entity),
            kind: ObservableKind::DefaultIndicator,
            index_id: None,
            currency: Some(key.currency),
        });
    }
    for series in &document.index_series {
        registry.register(ObservableSpec {
            id: format!("CREDIT.{}.S{}.SPREAD", series.family, series.series),
            kind: ObservableKind::Custom,
            index_id: Some(series.family.clone()),
            currency: Some(series.currency),
        });
    }
}

/// Registers equity index and single-stock spot observables from `document` into `registry` (`AP05`).
pub fn register_equity_observables(registry: &mut ObservableRegistry, document: &EquityDocument) {
    for idx in &document.indices {
        registry.register(ObservableSpec {
            id: idx.id.to_string(),
            kind: ObservableKind::Spot,
            index_id: Some(idx.id.clone()),
            currency: Some(idx.currency),
        });
        registry.register(ObservableSpec {
            id: format!("EQUITY.{}", idx.id),
            kind: ObservableKind::Spot,
            index_id: Some(idx.id.clone()),
            currency: Some(idx.currency),
        });
    }
    for stk in &document.stocks {
        registry.register(ObservableSpec {
            id: stk.id.to_string(),
            kind: ObservableKind::Spot,
            index_id: Some(stk.id.clone()),
            currency: Some(stk.currency),
        });
        registry.register(ObservableSpec {
            id: format!("EQUITY.{}", stk.id),
            kind: ObservableKind::Spot,
            index_id: Some(stk.id.clone()),
            currency: Some(stk.currency),
        });
    }
}

/// Registers commodity index and listed futures observables from `document` into `registry` (`AP06`).
pub fn register_commodity_observables(
    registry: &mut ObservableRegistry,
    document: &CommodityDocument,
) {
    for idx in &document.indices {
        registry.register(ObservableSpec {
            id: idx.id.to_string(),
            kind: ObservableKind::Spot,
            index_id: Some(idx.id.clone()),
            currency: Some(idx.currency),
        });
        registry.register(ObservableSpec {
            id: format!("COMMODITY.{}", idx.id),
            kind: ObservableKind::Spot,
            index_id: Some(idx.id.clone()),
            currency: Some(idx.currency),
        });
    }
    for fut in &document.future_contracts {
        registry.register(ObservableSpec {
            id: fut.id.to_string(),
            kind: ObservableKind::Spot,
            index_id: Some(fut.underlying_index.clone()),
            currency: Some(fut.currency),
        });
    }
}

/// Registers cross-asset hybrid observables (`HYBRID.FX.*`, `QUANTO.*`, `COMPOSITE.*`) into `registry` (`AP07`).
pub fn register_hybrid_observables(registry: &mut ObservableRegistry) {
    for (pair_code, dom_code) in [("USDJPY", "JPY"), ("EURUSD", "USD"), ("GBPUSD", "USD")] {
        if let Ok(dom) = Currency::new(dom_code) {
            registry.register(ObservableSpec {
                id: format!("HYBRID.FX.{pair_code}"),
                kind: ObservableKind::FxRate,
                index_id: pair_code.parse().ok(),
                currency: Some(dom),
            });
        }
    }
    for (asset_code, dom_code) in [
        ("NKY", "USD"),
        ("SX5E", "USD"),
        ("SPX", "EUR"),
        ("WTI", "EUR"),
    ] {
        if let (Ok(idx), Ok(dom)) = (asset_code.parse::<IndexId>(), Currency::new(dom_code)) {
            registry.register(ObservableSpec {
                id: format!("QUANTO.{asset_code}.{dom_code}"),
                kind: ObservableKind::Spot,
                index_id: Some(idx.clone()),
                currency: Some(dom),
            });
            registry.register(ObservableSpec {
                id: format!("COMPOSITE.{asset_code}.{dom_code}"),
                kind: ObservableKind::Spot,
                index_id: Some(idx),
                currency: Some(dom),
            });
        }
    }
}

/// Builds the bundled standard [`ObservableRegistry`] covering all registered rates, CMS, CPI, FX,
/// credit, equity, commodity, and hybrid observables (`AP02`–`AP07`).
///
/// # Errors
///
/// Propagates bundled reference-document parsing errors.
pub fn standard_observable_registry() -> Result<ObservableRegistry> {
    let rates_doc = RatesDocument::from_json(include_str!("../data/reference/rates.json"))?;
    let fx_doc = FxDocument::from_json(include_str!("../data/reference/fx.json"))?;
    let credit_doc = CreditDocument::from_json(include_str!("../data/reference/credit.json"))?;
    let equity_doc = EquityDocument::from_json(include_str!("../data/reference/equity.json"))?;
    let commodity_doc =
        CommodityDocument::from_json(include_str!("../data/reference/commodity.json"))?;
    let mut registry = ObservableRegistry::new();
    register_rates_observables(&mut registry, &rates_doc);
    register_fx_observables(&mut registry, &fx_doc, &[]);
    register_credit_observables(&mut registry, &credit_doc, &[]);
    register_equity_observables(&mut registry, &equity_doc);
    register_commodity_observables(&mut registry, &commodity_doc);
    register_hybrid_observables(&mut registry);
    Ok(registry)
}

/// Schema-friendly serializable representation of [`CreditCurveKey`] inside [`StructuredTemplateSpec`] (`AP04`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CreditKeyTemplateSpec {
    /// Reference entity ID (`"ACME.CORP"`).
    pub entity: EntityId,
    /// Seniority tier (`"SNRFOR"`).
    pub tier: CreditTierId,
    /// Documentation clause (`"XR14"`, `"MM14"`).
    pub doc_clause: DocClauseId,
    /// Contract currency.
    pub currency: Currency,
}

impl CreditKeyTemplateSpec {
    /// Converts into an engine [`CreditCurveKey`].
    pub fn to_key(&self) -> CreditCurveKey {
        CreditCurveKey {
            entity: self.entity.clone(),
            tier: self.tier.clone(),
            doc_clause: self.doc_clause.clone(),
            currency: self.currency,
        }
    }
}

/// Schema-friendly constituent weight + recovery entry for basket and tranche templates (`AP04`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CopulaConstituentSpec {
    /// Constituent survival-curve key.
    pub credit: CreditKeyTemplateSpec,
    /// Portfolio weight (`> 0`).
    pub weight: f64,
    /// Recovery assumption in `[0, 1)`.
    pub recovery_rate: f64,
}

impl CopulaConstituentSpec {
    /// Converts into an engine [`CopulaConstituent`].
    pub fn to_constituent(&self) -> CopulaConstituent {
        CopulaConstituent {
            credit: self.credit.to_key(),
            weight: self.weight,
            recovery_rate: self.recovery_rate,
        }
    }
}

/// Versioned stochastic-model parameter specification (`AP02`–`AP07`, `ADR-0021`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ModelTemplateSpec {
    /// 1-factor Gaussian Hull–White short-rate model (`RT07` / `AP02`).
    HullWhite1F {
        /// Discount curve currency (`collateral = currency` when `discount_curve` is omitted).
        currency: Currency,
        /// Optional explicit discount [`CurveId`] override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        discount_curve: Option<CurveId>,
        /// Mean-reversion speed `a > 0`.
        mean_reversion: f64,
        /// Short-rate normal volatility `sigma > 0`.
        volatility: f64,
        /// Terminal forward-measure horizon $T^* > 0$ in years.
        terminal_horizon: f64,
    },
    /// 2-factor Gaussian additive short-rate model (`G2++`, `RT07` / `AP02`).
    G2PlusPlus {
        /// Discount curve currency.
        currency: Currency,
        /// Optional explicit discount [`CurveId`] override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        discount_curve: Option<CurveId>,
        /// Factor-1 mean reversion `a > 0`.
        a: f64,
        /// Factor-1 volatility `sigma > 0`.
        sigma: f64,
        /// Factor-2 mean reversion `b > 0`.
        b: f64,
        /// Factor-2 volatility `eta > 0`.
        eta: f64,
        /// Instantaneous correlation `rho in (-1, 1)`.
        rho: f64,
        /// Terminal forward-measure horizon $T^* > 0$ in years.
        terminal_horizon: f64,
    },
    /// 2D Markovian HJM Cheyette model with linear local-volatility skew (`RT07` / `AP02`).
    Cheyette {
        /// Discount curve currency.
        currency: Currency,
        /// Optional explicit discount [`CurveId`] override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        discount_curve: Option<CurveId>,
        /// Mean-reversion speed `a > 0`.
        mean_reversion: f64,
        /// Base short-rate volatility `sigma_0 > 0`.
        base_volatility: f64,
        /// Linear local-volatility skew slope `b_skew`.
        skew_slope: f64,
        /// Terminal forward-measure horizon $T^* > 0$ in years.
        terminal_horizon: f64,
    },
    /// 3-factor Jarrow–Yildirim nominal/real/CPI inflation model (`RT05` / `AP02`).
    JarrowYildirim {
        /// Nominal curve ID.
        nominal_curve: CurveId,
        /// Real curve ID.
        real_curve: CurveId,
        /// Base CPI level $I_0 > 0$.
        base_cpi: f64,
        /// Nominal mean reversion `a_n > 0`.
        a_n: f64,
        /// Nominal volatility `sigma_n > 0`.
        sigma_n: f64,
        /// Real mean reversion `a_r > 0`.
        a_r: f64,
        /// Real volatility `sigma_r > 0`.
        sigma_r: f64,
        /// CPI spot lognormal volatility `sigma_i > 0`.
        sigma_i: f64,
        /// Nominal–real correlation.
        rho_nr: f64,
        /// Nominal–CPI correlation.
        rho_ni: f64,
        /// Real–CPI correlation.
        rho_ri: f64,
    },
    /// Garman–Kohlhagen curve-aware lognormal FX model (`FX04` / `AP03`).
    GarmanKohlhagen {
        /// FX currency pair (`"EURUSD"` or `"EUR/USD"`).
        pair: String,
        /// Flat annualised FX volatility `sigma > 0`.
        volatility: f64,
    },
    /// Heston stochastic-volatility FX model with Little-Heston-Trap characteristic function (`FX04` / `AP03`).
    Heston {
        /// FX currency pair (`"EURUSD"` or `"EUR/USD"`).
        pair: String,
        /// Initial variance `v0 > 0`.
        v0: f64,
        /// Variance mean-reversion speed `kappa > 0`.
        kappa: f64,
        /// Long-run variance `theta > 0`.
        theta: f64,
        /// Vol-of-vol `xi > 0`.
        xi: f64,
        /// Spot-variance correlation `rho in (-1, 1)`.
        rho: f64,
    },
    /// Gatheral Dupire local-volatility FX model backed by an [`tenorquant_fx::FxVolatilitySurface`] (`FX04` / `AP03`).
    DupireLocalVol {
        /// FX currency pair (`"EURUSD"` or `"EUR/USD"`).
        pair: String,
        /// Optional explicit [`VolatilityId`] override (`None` resolves the routed surface for `pair`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface_id: Option<VolatilityId>,
    },
    /// FX Local-Stochastic Volatility (`LSV`) model blending Dupire leverage with Heston variance (`FX04` / `AP03`).
    LocalStochasticVol {
        /// FX currency pair (`"EURUSD"` or `"EUR/USD"`).
        pair: String,
        /// Optional explicit [`VolatilityId`] override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface_id: Option<VolatilityId>,
        /// Initial variance `v0 > 0`.
        v0: f64,
        /// Mean reversion `kappa > 0`.
        kappa: f64,
        /// Long-run variance `theta > 0`.
        theta: f64,
        /// Base vol-of-vol `xi >= 0`.
        xi: f64,
        /// Spot-variance correlation `rho in (-1, 1)`.
        rho: f64,
        /// Mixing factor `eta_mix in [0, 1]` (`0` = pure Dupire, `1` = full stochastic vol).
        mixing_factor: f64,
    },
    /// Equity Black–Scholes–Merton model (`EQ05` / `AP05`).
    EquityBlackScholes {
        /// Underlying stock or equity index (`"SPX"`, `"AAPL"`, `"HSI"`).
        underlying: IndexId,
        /// Settlement currency.
        currency: Currency,
        /// Annualised diffusive volatility (`> 0`).
        volatility: f64,
        /// Continuous dividend + borrow leakage rate (`q + b`).
        #[serde(default)]
        dividend_plus_borrow_rate: f64,
    },
    /// Equity Heston (1993) stochastic-volatility model (`EQ05` / `AP05`).
    EquityHeston {
        /// Underlying stock or equity index.
        underlying: IndexId,
        /// Settlement currency.
        currency: Currency,
        /// Continuous dividend + borrow leakage rate (`q + b`).
        #[serde(default)]
        dividend_plus_borrow_rate: f64,
        /// Initial variance `v0 > 0`.
        v0: f64,
        /// Mean-reversion speed `kappa > 0`.
        kappa: f64,
        /// Long-run variance `theta > 0`.
        theta: f64,
        /// Vol-of-vol `xi > 0`.
        xi: f64,
        /// Spot-variance correlation `rho in (-1, 1)`.
        rho: f64,
    },
    /// Joint three-factor Two-Currency Hull–White 1F + Spot FX model (`HY01` / `AP07`).
    TwoCurrencyRatesFx {
        /// FX pair `"BASEQUOTE"` (`BASE = FOR`, `QUOTE = DOM`, e.g. `"USDJPY"` or `"EURUSD"`).
        pair: String,
        /// Domestic Hull–White mean reversion `a_dom > 0`.
        a_dom: f64,
        /// Domestic short-rate volatility `sigma_dom >= 0`.
        sigma_dom: f64,
        /// Foreign Hull–White mean reversion `a_for > 0`.
        a_for: f64,
        /// Foreign short-rate volatility `sigma_for >= 0`.
        sigma_for: f64,
        /// Spot FX volatility `sigma_fx > 0`.
        sigma_fx: f64,
        /// Domestic–foreign rate correlation `rho_df in (-1, 1)`.
        rho_df: f64,
        /// Domestic rate–spot FX correlation `rho_dx in (-1, 1)`.
        rho_dx: f64,
        /// Foreign rate–spot FX correlation `rho_fx in (-1, 1)`.
        rho_fx: f64,
    },
    /// Joint Equity-or-Commodity + `HullWhite1F` Stochastic Domestic Interest-Rates model (`HY01` / `AP07`).
    AssetStochasticRates {
        /// Equity or commodity index identifier (`"SPX"`, `"WTI"`).
        underlying: IndexId,
        /// Domestic settlement currency.
        currency: Currency,
        /// Continuous dividend or convenience yield `q`.
        #[serde(default)]
        dividend_or_convenience_yield: f64,
        /// Asset diffusive volatility `sigma_asset > 0`.
        sigma_asset: f64,
        /// Domestic Hull–White mean reversion `a_rate > 0`.
        a_rate: f64,
        /// Domestic short-rate volatility `sigma_rate >= 0`.
        sigma_rate: f64,
        /// Asset–short-rate correlation `rho_asset_rate in (-1, 1)`.
        rho_asset_rate: f64,
    },
}

/// Versioned, JSON-serializable stochastic model template (`AP02` & `AP03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ModelTemplate {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Model identifier registered in [`ModelStore`].
    pub id: ModelId,
    /// Concrete rates or FX model specification.
    pub spec: ModelTemplateSpec,
}

impl ModelTemplate {
    /// Creates a version-1 [`ModelTemplate`].
    pub fn new(id: ModelId, spec: ModelTemplateSpec) -> Self {
        Self {
            schema_version: STRUCTURED_TEMPLATE_SCHEMA_VERSION,
            id,
            spec,
        }
    }

    /// Parses and validates a [`ModelTemplate`] from JSON text, rejecting unsupported `schema_version`s.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if JSON parsing fails or `schema_version != 1`.
    pub fn from_json(json: &str) -> Result<Self> {
        let parsed: Self = serde_json::from_str(json).map_err(|e| {
            let mut r = ValidationReport::new();
            r.push("model_template", e.to_string());
            Error::Validation(r)
        })?;
        if parsed.schema_version != STRUCTURED_TEMPLATE_SCHEMA_VERSION {
            let mut r = ValidationReport::new();
            r.push(
                "schema_version",
                format!(
                    "unsupported ModelTemplate schema_version {} (expected {})",
                    parsed.schema_version, STRUCTURED_TEMPLATE_SCHEMA_VERSION
                ),
            );
            return Err(Error::Validation(r));
        }
        Ok(parsed)
    }

    /// Serializes this [`ModelTemplate`] to pretty JSON text.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if serialization fails.
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self).map_err(|e| {
            let mut r = ValidationReport::new();
            r.push("model_template", e.to_string());
            Error::Validation(r)
        })
    }

    /// Instantiates a scalar-generic `Arc<dyn Model<T>>` from `market` (`f64`, `Dual`, `Dual2`, `DenseDual`, `Adjoint`).
    ///
    /// # Errors
    ///
    /// Propagates curve, FX spot, volatility surface, or model parameter errors.
    pub fn instantiate<T: Real>(
        &self,
        market: &EngineMarket<T>,
    ) -> tenorquant_market::Result<Arc<dyn Model<T>>> {
        let resolve_disc = |ccy: Currency, cid: &Option<CurveId>| match cid {
            Some(id) => market.curve(id),
            None => market.discount(ccy, ccy),
        };
        type ResolvedFxCurves<S> = (
            CurrencyPair,
            S,
            Arc<dyn tenorquant_market::Curve<S>>,
            Arc<dyn tenorquant_market::Curve<S>>,
        );
        let resolve_fx = |pair_str: &str| -> tenorquant_market::Result<ResolvedFxCurves<T>> {
            let pair = parse_currency_pair(pair_str)
                .map_err(tenorquant_market::Error::InvalidSpecification)?;
            let spot = fx_spot(market, &pair)?;
            let dom = market.discount(pair.quote, pair.quote)?;
            let for_c = market.discount(pair.base, pair.base)?;
            Ok((pair, spot, dom, for_c))
        };

        match &self.spec {
            ModelTemplateSpec::HullWhite1F {
                currency,
                discount_curve,
                mean_reversion,
                volatility,
                terminal_horizon,
            } => {
                let disc = resolve_disc(*currency, discount_curve)?;
                Ok(Arc::new(HullWhite1F::new(
                    self.id.clone(),
                    disc,
                    T::from_f64(*mean_reversion),
                    T::from_f64(*volatility),
                    *terminal_horizon,
                )?))
            }
            ModelTemplateSpec::G2PlusPlus {
                currency,
                discount_curve,
                a,
                sigma,
                b,
                eta,
                rho,
                terminal_horizon,
            } => {
                let disc = resolve_disc(*currency, discount_curve)?;
                Ok(Arc::new(G2PlusPlus::new(
                    self.id.clone(),
                    disc,
                    G2Parameters {
                        a: T::from_f64(*a),
                        sigma: T::from_f64(*sigma),
                        b: T::from_f64(*b),
                        eta: T::from_f64(*eta),
                        rho: T::from_f64(*rho),
                    },
                    *terminal_horizon,
                )?))
            }
            ModelTemplateSpec::Cheyette {
                currency,
                discount_curve,
                mean_reversion,
                base_volatility,
                skew_slope,
                terminal_horizon,
            } => {
                let disc = resolve_disc(*currency, discount_curve)?;
                Ok(Arc::new(CheyetteModel::new(
                    self.id.clone(),
                    disc,
                    T::from_f64(*mean_reversion),
                    T::from_f64(*base_volatility),
                    T::from_f64(*skew_slope),
                    *terminal_horizon,
                )?))
            }
            ModelTemplateSpec::JarrowYildirim {
                nominal_curve,
                real_curve,
                base_cpi,
                a_n,
                sigma_n,
                a_r,
                sigma_r,
                sigma_i,
                rho_nr,
                rho_ni,
                rho_ri,
            } => {
                let nom = market.curve(nominal_curve)?;
                let real = market.curve(real_curve)?;
                Ok(Arc::new(JarrowYildirimModel::new(
                    self.id.clone(),
                    nom,
                    real,
                    *base_cpi,
                    JarrowYildirimParams {
                        a_n: T::from_f64(*a_n),
                        sigma_n: T::from_f64(*sigma_n),
                        a_r: T::from_f64(*a_r),
                        sigma_r: T::from_f64(*sigma_r),
                        sigma_i: T::from_f64(*sigma_i),
                        rho_nr: T::from_f64(*rho_nr),
                        rho_ni: T::from_f64(*rho_ni),
                        rho_ri: T::from_f64(*rho_ri),
                    },
                )?))
            }
            ModelTemplateSpec::GarmanKohlhagen { pair, volatility } => {
                let (_, spot, dom, for_c) = resolve_fx(pair)?;
                Ok(Arc::new(GarmanKohlhagenModel::new(
                    self.id.clone(),
                    spot,
                    dom,
                    for_c,
                    T::from_f64(*volatility),
                )?))
            }
            ModelTemplateSpec::Heston {
                pair,
                v0,
                kappa,
                theta,
                xi,
                rho,
            } => {
                let (_, spot, dom, for_c) = resolve_fx(pair)?;
                Ok(Arc::new(HestonModel::new(
                    self.id.clone(),
                    spot,
                    dom,
                    for_c,
                    HestonParams {
                        v0: T::from_f64(*v0),
                        kappa: T::from_f64(*kappa),
                        theta: T::from_f64(*theta),
                        xi: T::from_f64(*xi),
                        rho: T::from_f64(*rho),
                    },
                )?))
            }
            ModelTemplateSpec::DupireLocalVol { pair, surface_id } => {
                let (p, spot, dom, for_c) = resolve_fx(pair)?;
                let surf = match surface_id {
                    Some(vid) => tenorquant_fx::fx_vol_surface_by_id(market, vid)?,
                    None => fx_vol_surface(market, &p)?,
                };
                Ok(Arc::new(DupireLocalVol::new(
                    self.id.clone(),
                    spot,
                    dom,
                    for_c,
                    surf,
                )?))
            }
            ModelTemplateSpec::LocalStochasticVol {
                pair,
                surface_id,
                v0,
                kappa,
                theta,
                xi,
                rho,
                mixing_factor,
            } => {
                let (p, spot, dom, for_c) = resolve_fx(pair)?;
                let surf = match surface_id {
                    Some(vid) => tenorquant_fx::fx_vol_surface_by_id(market, vid)?,
                    None => fx_vol_surface(market, &p)?,
                };
                let dupire = DupireLocalVol::new(self.id.clone(), spot, dom, for_c, surf)?;
                Ok(Arc::new(LocalStochasticVol::new(
                    self.id.clone(),
                    dupire,
                    HestonParams {
                        v0: T::from_f64(*v0),
                        kappa: T::from_f64(*kappa),
                        theta: T::from_f64(*theta),
                        xi: T::from_f64(*xi),
                        rho: T::from_f64(*rho),
                    },
                    *mixing_factor,
                )?))
            }
            ModelTemplateSpec::EquityBlackScholes {
                underlying,
                currency,
                volatility,
                dividend_plus_borrow_rate,
            } => {
                let disc = market.discount(*currency, *currency)?;
                let spot = equity_spot(market, underlying)?;
                let carry = Arc::new(tenorquant_market::ConstantCurve::new(
                    disc.valuation_date(),
                    T::from_f64(*dividend_plus_borrow_rate),
                    DayCount::Act365F,
                ));
                Ok(Arc::new(EquityBlackScholesModel::new(
                    self.id.clone(),
                    spot,
                    disc,
                    carry,
                    T::from_f64(*volatility),
                    Vec::new(),
                )?))
            }
            ModelTemplateSpec::EquityHeston {
                underlying,
                currency,
                dividend_plus_borrow_rate,
                v0,
                kappa,
                theta,
                xi,
                rho,
            } => {
                let disc = market.discount(*currency, *currency)?;
                let spot = equity_spot(market, underlying)?;
                let carry = Arc::new(tenorquant_market::ConstantCurve::new(
                    disc.valuation_date(),
                    T::from_f64(*dividend_plus_borrow_rate),
                    DayCount::Act365F,
                ));
                Ok(Arc::new(EquityHestonModel::new(
                    self.id.clone(),
                    spot,
                    disc,
                    carry,
                    EquityHestonParams {
                        v0: *v0,
                        kappa: *kappa,
                        theta: *theta,
                        xi: *xi,
                        rho: *rho,
                    },
                    Vec::new(),
                )?))
            }
            ModelTemplateSpec::TwoCurrencyRatesFx {
                pair,
                a_dom,
                sigma_dom,
                a_for,
                sigma_for,
                sigma_fx,
                rho_df,
                rho_dx,
                rho_fx,
            } => {
                let (_, spot, dom, for_c) = resolve_fx(pair)?;
                let corr = ThreeFactorCorrelation::new(*rho_df, *rho_dx, *rho_fx)?;
                Ok(Arc::new(TwoCurrencyRatesFxModel::new(
                    self.id.clone(),
                    spot,
                    dom,
                    for_c,
                    TwoCurrencyRatesFxParams {
                        a_dom: T::from_f64(*a_dom),
                        sigma_dom: T::from_f64(*sigma_dom),
                        a_for: T::from_f64(*a_for),
                        sigma_for: T::from_f64(*sigma_for),
                        sigma_fx: T::from_f64(*sigma_fx),
                        correlation: corr,
                    },
                )?))
            }
            ModelTemplateSpec::AssetStochasticRates {
                underlying,
                currency,
                dividend_or_convenience_yield,
                sigma_asset,
                a_rate,
                sigma_rate,
                rho_asset_rate,
            } => {
                let disc = market.discount(*currency, *currency)?;
                let spot = equity_spot(market, underlying)?;
                Ok(Arc::new(AssetStochasticRatesModel::new(
                    self.id.clone(),
                    spot,
                    disc,
                    AssetStochasticRatesParams {
                        dividend_or_convenience_yield: T::from_f64(*dividend_or_convenience_yield),
                        sigma_asset: T::from_f64(*sigma_asset),
                        a_rate: T::from_f64(*a_rate),
                        sigma_rate: T::from_f64(*sigma_rate),
                        rho_asset_rate: T::from_f64(*rho_asset_rate),
                    },
                )?))
            }
        }
    }
}

/// Instantiates a [`ModelStore`] containing all `templates` bound to `market`.
///
/// # Errors
///
/// Propagates individual [`ModelTemplate::instantiate`] errors.
pub fn build_model_store<T: Real>(
    templates: &[ModelTemplate],
    market: &EngineMarket<T>,
) -> tenorquant_market::Result<ModelStore<T>> {
    let mut store = ModelStore::new();
    for tpl in templates {
        store.insert(tpl.instantiate(market)?);
    }
    Ok(store)
}

/// Versioned structured-product / payoff specification (`AP02`–`AP07`, `PR02` DSL, `ADR-0021`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StructuredTemplateSpec {
    /// Bermudan swaption (`RT08` / `AP02`).
    BermudanSwaption {
        /// Valuation & settlement currency.
        currency: Currency,
        /// True for payer swaption, false for receiver.
        is_payer: bool,
        /// Swap notional.
        notional: f64,
        /// Fixed rate $K$.
        fixed_rate: f64,
        /// Swap start date (`exercise_dates[0] >= start_date`).
        start_date: Date,
        /// Fixed-leg coupon payment dates (`len >= 1`).
        payment_dates: Vec<Date>,
        /// Fixed-leg accrual fractions (`len == payment_dates.len()`).
        accruals: Vec<f64>,
        /// Bermudan exercise dates (`len >= 1`).
        exercise_dates: Vec<Date>,
    },
    /// Issuer-callable fixed-rate bond (`RT08` / `AP02`).
    CallableBond {
        /// Bond denomination currency.
        currency: Currency,
        /// Face amount.
        face_amount: f64,
        /// Annualized coupon rate.
        coupon_rate: f64,
        /// Coupon payment dates.
        payment_dates: Vec<Date>,
        /// Coupon accrual year fractions.
        accruals: Vec<f64>,
        /// Call dates and clean call price ratios `(call_date, clean_price_per_unit_face)`.
        call_schedule: Vec<(Date, f64)>,
    },
    /// Single- or dual-index corridor range-accrual note (`RT08` / `AP02`).
    RangeAccrual {
        /// Denomination currency.
        currency: Currency,
        /// Principal notional.
        notional: f64,
        /// Annualized max coupon rate inside corridor(s).
        max_coupon_rate: f64,
        /// Primary observable `(observable_id, lower_bound, upper_bound)`.
        primary_corridor: (String, f64, f64),
        /// Optional second observable `(observable_id, lower_bound, upper_bound)`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        secondary_corridor: Option<(String, f64, f64)>,
        /// Scheduled range-accrual periods.
        periods: Vec<RangeAccrualPeriod>,
    },
    /// Path-dependent ratcheting snowball note (`RT08` / `AP02`).
    Snowball {
        /// Denomination currency.
        currency: Currency,
        /// Principal notional.
        notional: f64,
        /// Rate observable ID.
        rate_observable: String,
        /// Initial coupon rate.
        initial_coupon: f64,
        /// Gearing multiplier.
        gearing: f64,
        /// Schedule `(fixing_date, payment_date, year_fraction, additive_spread)`.
        schedule: Vec<(Date, Date, f64, f64)>,
    },
    /// Target Redemption Note (`TARN`, `RT08` / `AP02`).
    TargetRedemptionNote {
        /// Denomination currency.
        currency: Currency,
        /// Principal notional.
        notional: f64,
        /// Rate observable ID.
        rate_observable: String,
        /// Inverse-floater strike rate.
        strike_rate: f64,
        /// Gearing multiplier.
        gearing: f64,
        /// Cumulative target coupon amount in currency units.
        target_coupon_amount: f64,
        /// Whether to include par principal repayment on knock-out / maturity.
        include_principal_redemption: bool,
        /// Schedule `(fixing_date, payment_date, year_fraction)`.
        schedule: Vec<(Date, Date, f64)>,
    },
    /// Single- or double-barrier FX option (`FX05` / `AP03`).
    FxBarrierOption {
        /// FX currency pair (`"EURUSD"` or `"EUR/USD"`).
        pair: String,
        /// Call or Put.
        option_type: OptionType,
        /// Strike FX rate.
        strike: f64,
        /// Base-currency notional.
        base_notional: f64,
        /// Expiry date.
        expiry_date: Date,
        /// Barrier specification.
        barrier: BarrierSpec,
    },
    /// FX single- or double-touch option (`FX05` / `AP03`).
    FxTouchOption {
        /// FX currency pair (`"EURUSD"` or `"EUR/USD"`).
        pair: String,
        /// Touch payoff kind (`OneTouch`, `NoTouch`, `DoubleNoTouch`, `DoubleOneTouch`).
        touch_kind: FxTouchKind,
        /// Cash payout in quote currency.
        payout: f64,
        /// Expiry date.
        expiry_date: Date,
    },
    /// Dual Currency Investment (`DCI`) structured deposit (`FX05` / `AP03`).
    DualCurrencyInvestment {
        /// FX currency pair (`"EURUSD"` or `"EUR/USD"`).
        pair: String,
        /// Principal invested in quote currency.
        principal_quote: f64,
        /// Annualized enhanced coupon rate.
        enhanced_coupon_rate: f64,
        /// Accrual year fraction.
        accrual_fraction: f64,
        /// Conversion strike.
        conversion_strike: f64,
        /// Deposit start date.
        start_date: Date,
        /// Option expiry date.
        expiry_date: Date,
        /// Delivery date (`>= expiry_date`).
        delivery_date: Date,
        /// Optional flat volatility override (`None` queries the FX vol surface).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volatility_override: Option<f64>,
    },
    /// FX Accumulator with downside leverage and knock-out barrier (`FX05` / `AP03`).
    FxAccumulator {
        /// FX observable ID (e.g. `"SPOT"` or `"FX.EURUSD"`).
        fx_observable: String,
        /// Quote/settlement currency.
        settlement_currency: Currency,
        /// Base notional per fixing.
        base_notional: f64,
        /// Forward accumulation strike.
        forward_strike: f64,
        /// Downside leverage multiplier (`>= 1.0`, e.g. `2.0`).
        downside_gearing: f64,
        /// Knock-out barrier level.
        knock_out_barrier: f64,
        /// Schedule `(fixing_date, delivery_date)`.
        schedule: Vec<(Date, Date)>,
    },
    /// FX Target Accrual Redemption Forward (`TARF`, `FX05` / `AP03`).
    FxTarf {
        /// FX observable ID.
        fx_observable: String,
        /// Quote/settlement currency.
        settlement_currency: Currency,
        /// Base notional per fixing.
        base_notional: f64,
        /// Strike FX rate.
        strike: f64,
        /// Downside gearing multiplier.
        downside_gearing: f64,
        /// Target cumulative client profit in quote currency.
        target_profit: f64,
        /// Exact target cap (`true`) vs full-coupon knock-out (`false`).
        exact_cap: bool,
        /// Schedule `(fixing_date, delivery_date)`.
        schedule: Vec<(Date, Date)>,
    },
    /// FX Target Pivot Forward (`FX05` / `AP03`).
    FxPivot {
        /// FX observable ID.
        fx_observable: String,
        /// Quote/settlement currency.
        settlement_currency: Currency,
        /// Base notional per fixing.
        base_notional: f64,
        /// Lower buy strike.
        lower_strike: f64,
        /// Pivot level.
        pivot: f64,
        /// Upper sell strike.
        upper_strike: f64,
        /// Target cumulative profit in quote currency.
        target_profit: f64,
        /// Schedule `(fixing_date, delivery_date)`.
        schedule: Vec<(Date, Date)>,
    },
    /// FX Knock-In Knock-Out (`KIKO`) option or forward (`FX05` / `AP03`).
    FxKiko {
        /// FX observable ID.
        fx_observable: String,
        /// Quote/settlement currency.
        settlement_currency: Currency,
        /// Base notional.
        base_notional: f64,
        /// Strike FX rate.
        strike: f64,
        /// Knock-in lower barrier.
        knock_in_lower: f64,
        /// Knock-out upper barrier.
        knock_out_upper: f64,
        /// Synthetic forward (`true`) vs call (`false`) once knocked in.
        is_forward_payoff: bool,
        /// Window observation dates.
        observation_dates: Vec<Date>,
        /// Delivery date (`>= last observation_date`).
        delivery_date: Date,
    },
    /// Funded Credit-Linked Note (`CLN`, `CR06` / `AP04`).
    CreditLinkedNote {
        /// Reference credit entity.
        reference_credit: CreditKeyTemplateSpec,
        /// Reference recovery rate in `[0, 1)`.
        reference_recovery: f64,
        /// Optional note issuer `(issuer_credit, issuer_recovery)`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issuer_credit: Option<(CreditKeyTemplateSpec, f64)>,
        /// Funded principal notional.
        notional: f64,
        /// Fixed annual coupon (`is_floating_spread = false`) or spread over risk-free forward (`true`).
        coupon_or_spread: f64,
        /// Whether `coupon_or_spread` is a floating spread (`true`) or fixed rate (`false`).
        is_floating_spread: bool,
        /// Schedule boundary dates `[effective_date, ..., maturity_date]`.
        schedule_dates: Vec<Date>,
    },
    /// $k$-th-to-default credit basket swap (`CR06` / `AP04`).
    NthToDefaultBasket {
        /// Basket identifier.
        basket_id: String,
        /// Ordered basket constituents.
        constituents: Vec<CopulaConstituentSpec>,
        /// Default order $k \ge 1$.
        k: usize,
        /// Pairwise Gaussian-copula correlation $\rho \in [0, 0.9995]$.
        correlation: f64,
        /// Protected notional.
        notional: f64,
        /// Running annual coupon spread.
        coupon: f64,
        /// Settlement currency.
        currency: Currency,
        /// Schedule boundary dates.
        schedule_dates: Vec<Date>,
        /// Protection buyer (`true`) vs seller (`false`).
        is_protection_buyer: bool,
    },
    /// Synthetic CDS index tranche (`CR06` / `AP04`).
    CdsIndexTranche {
        /// Index family/series label.
        index_name: String,
        /// Index constituents.
        constituents: Vec<CopulaConstituentSpec>,
        /// Attachment point $K_1 \in [0, 1)$.
        attach: f64,
        /// Detachment point $K_2 \in (K_1, 1]$.
        detach: f64,
        /// Tranche notional.
        notional: f64,
        /// Contractual running coupon.
        running_coupon: f64,
        /// Upfront fee fraction.
        upfront_fee_fraction: f64,
        /// Tranche compound correlation $\rho \in [0, 0.9995]$.
        compound_correlation: f64,
        /// Settlement currency.
        currency: Currency,
        /// Schedule boundary dates.
        schedule_dates: Vec<Date>,
        /// Protection buyer (`true`) vs seller (`false`).
        is_protection_buyer: bool,
    },
    /// Generic structured payoff expressed in the `PR02` human-readable DSL (`parse_payoff`).
    PayoffDsl {
        /// Canonical `PR02` payoff script.
        script: String,
    },
    /// Generic structured payoff expressed directly as a `PR02` [`Payoff`] AST.
    PayoffAst {
        /// Closed `PR02` payoff AST.
        payoff: Payoff,
    },
    /// Step-down Phoenix / Athena Equity Autocallable Note (`EQ06` / `AP05`).
    EquityAutocallable {
        /// Settlement currency.
        currency: Currency,
        /// Face notional.
        notional: f64,
        /// Initial fixing spot (`S_0 > 0`).
        initial_spot: f64,
        /// Observation dates.
        observation_dates: Vec<Date>,
        /// Step-down autocall barrier ratios (`len == observation_dates.len()`).
        autocall_barrier_ratios: Vec<f64>,
        /// Conditional coupon barrier ratio.
        coupon_barrier_ratio: f64,
        /// Periodic coupon rate.
        periodic_coupon: f64,
        /// Snowball memory coupon toggle.
        memory_coupon: bool,
        /// Terminal European knock-in put barrier ratio.
        put_knock_in_ratio: f64,
        /// Terminal put strike ratio.
        put_strike_ratio: f64,
        /// Relative fuzzy smoothing width (`0.01` = `1%` of `S_0`).
        #[serde(default)]
        smoothing_width_ratio: f64,
    },
    /// Principal-protected or capped Commodity-Linked Note (`CM06` / `AP06`).
    CommodityLinkedNote {
        /// Commodity benchmark index (`"WTI"`, `"BRENT"`, `"GOLD"`).
        index: IndexId,
        /// Settlement currency.
        currency: Currency,
        /// Reference contract month (`"Z27"`).
        contract_month: ContractMonth,
        /// Maturity / payment date.
        maturity_date: Date,
        /// Face notional.
        notional: f64,
        /// Principal protection floor (`1.0` for `100%`).
        redemption_floor_pct: f64,
        /// Upside participation (`> 0`).
        participation: f64,
        /// Initial reference futures level (`> 0`).
        reference_price: f64,
        /// Call strike fraction of `reference_price`.
        call_strike_pct: f64,
        /// Optional bull-spread cap strike fraction.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cap_strike_pct: Option<f64>,
        /// Black-76 implied volatility (`> 0`).
        volatility: f64,
    },
    /// Strategy-Linked Participation Note on a Volatility-Target Index (`AN06` / `AP05` / `AP06`).
    StrategyLinkedNote {
        /// Settlement currency (e.g. `"HKD"` or `"USD"`).
        currency: Currency,
        /// Face notional.
        notional: f64,
        /// Principal floor fraction (`1.0` for `100%`).
        redemption_floor_pct: f64,
        /// Call participation (`> 0`).
        participation: f64,
        /// Strike ratio (`1.0` for ATM).
        strike_ratio: f64,
        /// Maturity / payment date.
        maturity_date: Date,
        /// Target volatility of the strategy index (`> 0`).
        target_volatility: f64,
        /// Annualised strategy index fee rate (`>= 0`).
        annual_fee_rate: f64,
    },
    /// European Quanto Option settled in domestic currency at fixed conversion multiplier (`HY02` / `AP07`).
    QuantoOption {
        /// Foreign asset underlying (`"NKY"`, `"SX5E"`).
        underlying: IndexId,
        /// FX pair `"FORDOM"` (`BASE = FOR`, `QUOTE = DOM`, e.g. `"JPYUSD"` or `"EURUSD"`).
        fx_pair: String,
        /// Call or Put.
        option_type: OptionType,
        /// Strike in foreign asset units (`> 0`).
        strike_foreign: f64,
        /// Fixed domestic conversion multiplier (`> 0`).
        quanto_multiplier: f64,
        /// Option expiry date.
        expiry_date: Date,
        /// Asset diffusive volatility (`> 0`).
        sigma_asset: f64,
        /// FX (`DOM / FOR`) diffusive volatility (`>= 0`).
        sigma_fx: f64,
        /// Correlation between `ln(S)` and `ln(X)` in `(-1, 1)`.
        rho_asset_fx: f64,
        /// Continuous dividend yield on `underlying`.
        #[serde(default)]
        dividend_yield: f64,
        /// Long (`true`) vs short (`false`).
        #[serde(default = "default_true_flag")]
        long: bool,
    },
    /// European Composite Option (`max(±(X_T * S_T - K_dom), 0)`) settled in domestic currency (`HY02` / `AP07`).
    CompositeOption {
        /// Foreign asset underlying (`"NKY"`, `"SX5E"`).
        underlying: IndexId,
        /// FX pair `"FORDOM"` (`BASE = FOR`, `QUOTE = DOM`, e.g. `"EURUSD"`).
        fx_pair: String,
        /// Call or Put.
        option_type: OptionType,
        /// Strike in domestic currency units (`> 0`).
        strike_domestic: f64,
        /// Contract notional multiplier (`> 0`).
        notional_units: f64,
        /// Option expiry date.
        expiry_date: Date,
        /// Asset diffusive volatility (`> 0`).
        sigma_asset: f64,
        /// FX (`DOM / FOR`) diffusive volatility (`>= 0`).
        sigma_fx: f64,
        /// Correlation between `ln(S)` and `ln(X)` in `(-1, 1)`.
        rho_asset_fx: f64,
        /// Continuous dividend yield on `underlying`.
        #[serde(default)]
        dividend_yield: f64,
        /// Long (`true`) vs short (`false`).
        #[serde(default = "default_true_flag")]
        long: bool,
    },
    /// Power Reverse Dual Currency (`PRDC`) structured hybrid note (`HY03` / `AP07`).
    CallablePrdc {
        /// FX pair (`BASE = FOR`, `QUOTE = DOM`, e.g. `"USDJPY"`).
        pair: String,
        /// Domestic notional (`> 0`).
        notional: f64,
        /// Initial reference FX rate (`> 0`).
        initial_fx: f64,
        /// Foreign coupon gearing (`> 0`).
        foreign_gearing: f64,
        /// Domestic coupon deduction (`> 0`).
        domestic_deduction: f64,
        /// Optional per-period coupon cap.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        coupon_cap: Option<f64>,
        /// Coupon payment dates (`len >= 1`).
        coupon_dates: Vec<Date>,
        /// Coupon accrual fractions (`len == coupon_dates.len()`).
        accruals: Vec<f64>,
        /// Optional first callable coupon index (`None` => exact analytical strip!).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        callable_from_index: Option<usize>,
        /// Optional cumulative structured coupon target cap (`TARN-PRDC`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tarn_cap: Option<f64>,
    },
    /// Tsiveriotis–Fernandes / Goldman Sachs Defaultable Convertible Bond (`HY03` / `AP07`).
    ConvertibleBond {
        /// Equity underlying (`"AAPL"`, `"SPX"`).
        underlying: IndexId,
        /// Bond denomination currency (`"USD"`).
        currency: Currency,
        /// Optional issuer credit survival curve key (`None` uses `credit_spread`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issuer_credit: Option<(CreditKeyTemplateSpec, f64)>,
        /// Fallback flat credit spread (`>= 0`).
        #[serde(default)]
        credit_spread: f64,
        /// Face redemption principal (`100.0`).
        face_amount: f64,
        /// Shares per bond (`> 0`).
        conversion_ratio: f64,
        /// Bond maturity date.
        maturity_date: Date,
        /// Scheduled `(coupon_date, cash_amount)` pairs.
        coupon_schedule: Vec<(Date, f64)>,
        /// Optional call/put events `(time_years, clean_call, soft_call_trigger, clean_put)`.
        #[serde(default)]
        call_put_events: Vec<ConvertibleCallPutEvent>,
        /// `true` for American conversion, `false` for European maturity conversion.
        #[serde(default)]
        american_conversion: bool,
        /// Equity volatility (`> 0`).
        volatility: f64,
        /// Continuous dividend yield.
        #[serde(default)]
        dividend_yield: f64,
        /// CRR lattice step count (`>= 16`).
        lattice_steps: usize,
    },
}

fn default_true_flag() -> bool {
    true
}

/// Versioned structured-product envelope combining product spec, [`PricingSetup`], and optional
/// mid-life [`ProductState`] (`AP02` & `AP03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StructuredTemplate {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Stable trade identifier.
    pub trade_id: String,
    /// Product category key used when resolving `(ModelId, EngineSpec)` from `setup`.
    pub product_category: String,
    /// Explicit model and numerical-engine routing (`PR01`).
    pub setup: PricingSetup,
    /// Optional mid-life path-dependent state (`paid_to_date`, `knocked_in`, `alive`, etc.).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<ProductState>,
    /// Concrete structured product or `PR02` payoff specification.
    pub spec: StructuredTemplateSpec,
}

impl StructuredTemplate {
    /// Creates a version-1 [`StructuredTemplate`].
    pub fn new(
        trade_id: impl Into<String>,
        product_category: impl Into<String>,
        setup: PricingSetup,
        spec: StructuredTemplateSpec,
    ) -> Self {
        Self {
            schema_version: STRUCTURED_TEMPLATE_SCHEMA_VERSION,
            trade_id: trade_id.into(),
            product_category: product_category.into(),
            setup,
            state: None,
            spec,
        }
    }

    /// Attaches an explicit mid-life [`ProductState`].
    pub fn with_state(mut self, state: ProductState) -> Self {
        self.state = Some(state);
        self
    }

    /// Parses and validates a [`StructuredTemplate`] from JSON text, rejecting unsupported `schema_version`s.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if JSON parsing fails or `schema_version != 1`.
    pub fn from_json(json: &str) -> Result<Self> {
        let parsed: Self = serde_json::from_str(json).map_err(|e| {
            let mut r = ValidationReport::new();
            r.push("structured_template", e.to_string());
            Error::Validation(r)
        })?;
        if parsed.schema_version != STRUCTURED_TEMPLATE_SCHEMA_VERSION {
            let mut r = ValidationReport::new();
            r.push(
                "schema_version",
                format!(
                    "unsupported StructuredTemplate schema_version {} (expected {})",
                    parsed.schema_version, STRUCTURED_TEMPLATE_SCHEMA_VERSION
                ),
            );
            return Err(Error::Validation(r));
        }
        Ok(parsed)
    }

    /// Serializes this [`StructuredTemplate`] to pretty JSON text.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if serialization fails.
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self).map_err(|e| {
            let mut r = ValidationReport::new();
            r.push("structured_template", e.to_string());
            Error::Validation(r)
        })
    }

    /// Resolves the reporting/settlement [`Currency`] of this template.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if an FX pair or DSL script is malformed.
    pub fn currency(&self) -> Result<Currency> {
        match &self.spec {
            StructuredTemplateSpec::BermudanSwaption { currency, .. }
            | StructuredTemplateSpec::CallableBond { currency, .. }
            | StructuredTemplateSpec::RangeAccrual { currency, .. }
            | StructuredTemplateSpec::Snowball { currency, .. }
            | StructuredTemplateSpec::TargetRedemptionNote { currency, .. }
            | StructuredTemplateSpec::NthToDefaultBasket { currency, .. }
            | StructuredTemplateSpec::CdsIndexTranche { currency, .. }
            | StructuredTemplateSpec::EquityAutocallable { currency, .. }
            | StructuredTemplateSpec::CommodityLinkedNote { currency, .. }
            | StructuredTemplateSpec::StrategyLinkedNote { currency, .. }
            | StructuredTemplateSpec::ConvertibleBond { currency, .. } => Ok(*currency),
            StructuredTemplateSpec::CreditLinkedNote {
                reference_credit, ..
            } => Ok(reference_credit.currency),
            StructuredTemplateSpec::FxAccumulator {
                settlement_currency,
                ..
            }
            | StructuredTemplateSpec::FxTarf {
                settlement_currency,
                ..
            }
            | StructuredTemplateSpec::FxPivot {
                settlement_currency,
                ..
            }
            | StructuredTemplateSpec::FxKiko {
                settlement_currency,
                ..
            } => Ok(*settlement_currency),
            StructuredTemplateSpec::FxBarrierOption { pair, .. }
            | StructuredTemplateSpec::FxTouchOption { pair, .. }
            | StructuredTemplateSpec::DualCurrencyInvestment { pair, .. }
            | StructuredTemplateSpec::CallablePrdc { pair, .. }
            | StructuredTemplateSpec::QuantoOption { fx_pair: pair, .. }
            | StructuredTemplateSpec::CompositeOption { fx_pair: pair, .. } => {
                let p = parse_currency_pair(pair).map_err(|m| {
                    let mut r = ValidationReport::new();
                    r.push("pair", m);
                    Error::Validation(r)
                })?;
                Ok(p.quote)
            }
            StructuredTemplateSpec::PayoffDsl { script } => {
                let ast = parse_payoff(script).map_err(|e| {
                    let mut r = ValidationReport::new();
                    r.push("script", e.to_string());
                    Error::Validation(r)
                })?;
                Ok(ast.collateral_currency)
            }
            StructuredTemplateSpec::PayoffAst { payoff } => Ok(payoff.collateral_currency),
        }
    }

    /// Expands `PR02`-backed structured templates into their canonical [`Payoff`] AST (`Some`), or
    /// returns `Ok(None)` for state-lattice/analytic products (`BermudanSwaption`, `CallableBond`,
    /// `FxBarrierOption`, `FxTouchOption`, `DualCurrencyInvestment`).
    ///
    /// # Errors
    ///
    /// Propagates template validation, DSL parse, or causal static-analysis errors.
    pub fn expand_payoff(&self) -> Result<Option<Payoff>> {
        let map_mkt_err = |e: tenorquant_market::Error| -> Error { e.into() };
        match &self.spec {
            StructuredTemplateSpec::BermudanSwaption { .. }
            | StructuredTemplateSpec::CallableBond { .. }
            | StructuredTemplateSpec::FxBarrierOption { .. }
            | StructuredTemplateSpec::FxTouchOption { .. }
            | StructuredTemplateSpec::DualCurrencyInvestment { .. }
            | StructuredTemplateSpec::CreditLinkedNote { .. }
            | StructuredTemplateSpec::NthToDefaultBasket { .. }
            | StructuredTemplateSpec::CdsIndexTranche { .. }
            | StructuredTemplateSpec::EquityAutocallable { .. }
            | StructuredTemplateSpec::CommodityLinkedNote { .. }
            | StructuredTemplateSpec::StrategyLinkedNote { .. }
            | StructuredTemplateSpec::QuantoOption { .. }
            | StructuredTemplateSpec::CompositeOption { .. }
            | StructuredTemplateSpec::CallablePrdc { .. }
            | StructuredTemplateSpec::ConvertibleBond { .. } => Ok(None),
            StructuredTemplateSpec::RangeAccrual {
                currency,
                notional,
                max_coupon_rate,
                primary_corridor,
                secondary_corridor,
                periods,
            } => Ok(Some(
                RangeAccrualTemplate {
                    name: self.trade_id.clone(),
                    currency: *currency,
                    notional: *notional,
                    max_coupon_rate: *max_coupon_rate,
                    primary_corridor: primary_corridor.clone(),
                    secondary_corridor: secondary_corridor.clone(),
                    periods: periods.clone(),
                }
                .expand_payoff()
                .map_err(map_mkt_err)?,
            )),
            StructuredTemplateSpec::Snowball {
                currency,
                notional,
                rate_observable,
                initial_coupon,
                gearing,
                schedule,
            } => Ok(Some(
                SnowballTemplate {
                    name: self.trade_id.clone(),
                    currency: *currency,
                    notional: *notional,
                    rate_observable: rate_observable.clone(),
                    initial_coupon: *initial_coupon,
                    gearing: *gearing,
                    schedule: schedule.clone(),
                }
                .expand_payoff()
                .map_err(map_mkt_err)?,
            )),
            StructuredTemplateSpec::TargetRedemptionNote {
                currency,
                notional,
                rate_observable,
                strike_rate,
                gearing,
                target_coupon_amount,
                include_principal_redemption,
                schedule,
            } => Ok(Some(
                TargetRedemptionNoteTemplate {
                    name: self.trade_id.clone(),
                    currency: *currency,
                    notional: *notional,
                    rate_observable: rate_observable.clone(),
                    strike_rate: *strike_rate,
                    gearing: *gearing,
                    target_coupon_amount: *target_coupon_amount,
                    include_principal_redemption: *include_principal_redemption,
                    schedule: schedule.clone(),
                }
                .expand_payoff()
                .map_err(map_mkt_err)?,
            )),
            StructuredTemplateSpec::FxAccumulator {
                fx_observable,
                settlement_currency,
                base_notional,
                forward_strike,
                downside_gearing,
                knock_out_barrier,
                schedule,
            } => Ok(Some(
                FxAccumulatorTemplate {
                    name: self.trade_id.clone(),
                    fx_observable: fx_observable.clone(),
                    settlement_currency: *settlement_currency,
                    base_notional: *base_notional,
                    forward_strike: *forward_strike,
                    downside_gearing: *downside_gearing,
                    knock_out_barrier: *knock_out_barrier,
                    schedule: schedule.clone(),
                }
                .expand_payoff()
                .map_err(map_mkt_err)?,
            )),
            StructuredTemplateSpec::FxTarf {
                fx_observable,
                settlement_currency,
                base_notional,
                strike,
                downside_gearing,
                target_profit,
                exact_cap,
                schedule,
            } => Ok(Some(
                FxTarfTemplate {
                    name: self.trade_id.clone(),
                    fx_observable: fx_observable.clone(),
                    settlement_currency: *settlement_currency,
                    base_notional: *base_notional,
                    strike: *strike,
                    downside_gearing: *downside_gearing,
                    target_profit: *target_profit,
                    exact_cap: *exact_cap,
                    schedule: schedule.clone(),
                }
                .expand_payoff()
                .map_err(map_mkt_err)?,
            )),
            StructuredTemplateSpec::FxPivot {
                fx_observable,
                settlement_currency,
                base_notional,
                lower_strike,
                pivot,
                upper_strike,
                target_profit,
                schedule,
            } => Ok(Some(
                FxPivotTemplate {
                    name: self.trade_id.clone(),
                    fx_observable: fx_observable.clone(),
                    settlement_currency: *settlement_currency,
                    base_notional: *base_notional,
                    lower_strike: *lower_strike,
                    pivot: *pivot,
                    upper_strike: *upper_strike,
                    target_profit: *target_profit,
                    schedule: schedule.clone(),
                }
                .expand_payoff()
                .map_err(map_mkt_err)?,
            )),
            StructuredTemplateSpec::FxKiko {
                fx_observable,
                settlement_currency,
                base_notional,
                strike,
                knock_in_lower,
                knock_out_upper,
                is_forward_payoff,
                observation_dates,
                delivery_date,
            } => Ok(Some(
                FxKikoTemplate {
                    name: self.trade_id.clone(),
                    fx_observable: fx_observable.clone(),
                    settlement_currency: *settlement_currency,
                    base_notional: *base_notional,
                    strike: *strike,
                    knock_in_lower: *knock_in_lower,
                    knock_out_upper: *knock_out_upper,
                    is_forward_payoff: *is_forward_payoff,
                    observation_dates: observation_dates.clone(),
                    delivery_date: *delivery_date,
                }
                .expand_payoff()
                .map_err(map_mkt_err)?,
            )),
            StructuredTemplateSpec::PayoffDsl { script } => {
                let payoff = parse_payoff(script).map_err(|e| {
                    let mut r = ValidationReport::new();
                    r.push("script", e.to_string());
                    Error::Validation(r)
                })?;
                let _ = analyse_payoff(&payoff)?;
                Ok(Some(payoff))
            }
            StructuredTemplateSpec::PayoffAst { payoff } => {
                if payoff.schema_version != tenorquant_pricing::PAYOFF_SCHEMA_VERSION {
                    let mut r = ValidationReport::new();
                    r.push(
                        "payoff.schema_version",
                        format!(
                            "unsupported Payoff schema_version {}",
                            payoff.schema_version
                        ),
                    );
                    return Err(Error::Validation(r));
                }
                let _ = analyse_payoff(payoff)?;
                Ok(Some(payoff.clone()))
            }
        }
    }

    /// Validates that every observable referenced by a `PR02` payoff template is registered in `registry`
    /// (or follows the dynamic `"RATE:<tenor>"` model-rate convention).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if any referenced observable is unregistered.
    pub fn validate_observables(&self, registry: &ObservableRegistry) -> Result<()> {
        if let Some(payoff) = self.expand_payoff()? {
            let analysis = analyse_payoff(&payoff)?;
            let mut report = ValidationReport::new();
            for obs_id in &analysis.observables {
                if !obs_id.starts_with("RATE:") && registry.get(obs_id).is_none() {
                    report.push(
                        "observables",
                        format!("observable {obs_id:?} is not registered in ObservableRegistry"),
                    );
                }
            }
            if !report.is_empty() {
                return Err(Error::Validation(report));
            }
        }
        Ok(())
    }
}

/// Scalar-generic [`Priceable`] adapter binding a [`StructuredTemplate`], [`ModelTemplate`]s, and
/// [`ObservableRegistry`] into [`Trade`] and [`crate::Book`] (`AP02` & `AP03`).
#[derive(Clone)]
pub struct StructuredTemplateInstrument {
    template: StructuredTemplate,
    models: Vec<ModelTemplate>,
    observables: ObservableRegistry,
    cached_payoff: Option<Payoff>,
}

impl StructuredTemplateInstrument {
    /// Validates `template` against `observables` and constructs a [`StructuredTemplateInstrument`].
    ///
    /// # Errors
    ///
    /// Returns an error if schema versions, payoff syntax/causality, or observable registrations fail.
    pub fn new(
        template: StructuredTemplate,
        models: Vec<ModelTemplate>,
        observables: ObservableRegistry,
    ) -> Result<Self> {
        template.setup.validate()?;
        template.validate_observables(&observables)?;
        let cached_payoff = template.expand_payoff()?;
        Ok(Self {
            template,
            models,
            observables,
            cached_payoff,
        })
    }
}

impl Priceable for StructuredTemplateInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        if let Some(st) = &self.template.state
            && !st.alive
        {
            return Ok(PricingResult::new(T::from_f64(0.0)));
        }

        // `DualCurrencyInvestment` prices directly off calibrated `Market<T>` curves + FX vol surface via `Note`!
        if let StructuredTemplateSpec::DualCurrencyInvestment {
            pair,
            principal_quote,
            enhanced_coupon_rate,
            accrual_fraction,
            conversion_strike,
            start_date,
            expiry_date,
            delivery_date,
            volatility_override,
        } = &self.template.spec
        {
            let parsed_pair = parse_currency_pair(pair)
                .map_err(tenorquant_market::Error::InvalidSpecification)?;
            let dci = tenorquant_fx::DualCurrencyInvestment {
                pair: parsed_pair,
                principal_quote: *principal_quote,
                enhanced_coupon_rate: *enhanced_coupon_rate,
                accrual_fraction: *accrual_fraction,
                conversion_strike: *conversion_strike,
                start_date: *start_date,
                expiry_date: *expiry_date,
                delivery_date: *delivery_date,
                volatility_override: *volatility_override,
            };
            let mut note = dci.to_note()?;
            if let Some(st) = &self.template.state {
                note = note.with_state(st.clone());
            }
            return note.price(market, context);
        }

        // `AP04` structured credit templates price directly off calibrated `Market<T>` survival & discount curves!
        let clamp_credit_dates = |dates: &[Date]| -> Vec<Date> {
            if dates.is_empty() || dates[0] >= context.valuation {
                return dates.to_vec();
            }
            let mut out = vec![context.valuation];
            for &d in dates {
                if d > context.valuation {
                    out.push(d);
                }
            }
            out
        };
        match &self.template.spec {
            StructuredTemplateSpec::CreditLinkedNote {
                reference_credit,
                reference_recovery,
                issuer_credit,
                notional,
                coupon_or_spread,
                is_floating_spread,
                schedule_dates,
            } => {
                let cln = CreditLinkedNote {
                    reference_credit: reference_credit.to_key(),
                    reference_recovery: *reference_recovery,
                    issuer_credit: issuer_credit.as_ref().map(|(ik, r)| (ik.to_key(), *r)),
                    notional: *notional,
                    coupon: if *is_floating_spread {
                        ClnCouponKind::FloatingSpread(*coupon_or_spread)
                    } else {
                        ClnCouponKind::Fixed(*coupon_or_spread)
                    },
                    schedule_dates: clamp_credit_dates(schedule_dates),
                    day_count: DayCount::Act360,
                    settles_accrual_on_default: true,
                    saccr_credit_quality: tenorquant_pricing::SaCcrCreditQuality::Bbb,
                };
                return cln.price(market, context);
            }
            StructuredTemplateSpec::NthToDefaultBasket {
                basket_id,
                constituents,
                k,
                correlation,
                notional,
                coupon,
                currency,
                schedule_dates,
                is_protection_buyer,
            } => {
                let ntd = NthToDefaultBasket {
                    basket_id: basket_id.clone(),
                    constituents: constituents
                        .iter()
                        .map(CopulaConstituentSpec::to_constituent)
                        .collect(),
                    k: *k,
                    correlation: *correlation,
                    notional: *notional,
                    coupon: *coupon,
                    currency: *currency,
                    schedule_dates: clamp_credit_dates(schedule_dates),
                    day_count: DayCount::Act365F,
                    side: if *is_protection_buyer {
                        ProtectionSide::Buyer
                    } else {
                        ProtectionSide::Seller
                    },
                    copula: OneFactorGaussianCopula::default(),
                };
                return ntd.price(market, context);
            }
            StructuredTemplateSpec::CdsIndexTranche {
                index_name,
                constituents,
                attach,
                detach,
                notional,
                running_coupon,
                upfront_fee_fraction,
                compound_correlation,
                currency,
                schedule_dates,
                is_protection_buyer,
            } => {
                let tranche = CdsIndexTranche {
                    index_name: index_name.clone(),
                    constituents: constituents
                        .iter()
                        .map(CopulaConstituentSpec::to_constituent)
                        .collect(),
                    attach: *attach,
                    detach: *detach,
                    notional: *notional,
                    running_coupon: *running_coupon,
                    upfront_fee_fraction: *upfront_fee_fraction,
                    currency: *currency,
                    schedule_dates: clamp_credit_dates(schedule_dates),
                    day_count: DayCount::Act365F,
                    side: if *is_protection_buyer {
                        ProtectionSide::Buyer
                    } else {
                        ProtectionSide::Seller
                    },
                    copula: OneFactorGaussianCopula::default(),
                    correlation: TrancheCorrelationSpec::Compound(*compound_correlation),
                };
                return tranche.price(market, context);
            }
            StructuredTemplateSpec::CommodityLinkedNote {
                index,
                currency,
                contract_month,
                maturity_date,
                notional,
                redemption_floor_pct,
                participation,
                reference_price,
                call_strike_pct,
                cap_strike_pct,
                volatility,
            } => {
                let mat = DayCount::Act365F.year_fraction(
                    context.valuation,
                    *maturity_date,
                    DayCountContext::default(),
                )?;
                let fwd = commodity_forward_curve(market, index)?
                    .price_for_month(*contract_month, *maturity_date)?;
                let df = market
                    .discount(*currency, *currency)?
                    .value(*maturity_date)?;
                let cln = CommodityLinkedNote {
                    notional: *notional,
                    redemption_floor_pct: *redemption_floor_pct,
                    participation: *participation,
                    reference_price: *reference_price,
                    call_strike_pct: *call_strike_pct,
                    cap_strike_pct: *cap_strike_pct,
                    maturity: mat,
                };
                return Ok(PricingResult::new(cln.price(
                    fwd,
                    T::from_f64(*volatility),
                    df,
                )?));
            }
            StructuredTemplateSpec::StrategyLinkedNote {
                currency,
                notional,
                redemption_floor_pct,
                participation,
                strike_ratio,
                maturity_date,
                target_volatility,
                annual_fee_rate,
            } => {
                let mat = DayCount::Act365F.year_fraction(
                    context.valuation,
                    *maturity_date,
                    DayCountContext::default(),
                )?;
                let df = market
                    .discount(*currency, *currency)?
                    .value(*maturity_date)?;
                let sln = StrategyLinkedNote {
                    notional: *notional,
                    redemption_floor_pct: *redemption_floor_pct,
                    participation: *participation,
                    strike_ratio: *strike_ratio,
                    maturity: mat,
                    target_volatility: *target_volatility,
                    annual_fee_rate: *annual_fee_rate,
                };
                return Ok(PricingResult::new(sln.price_analytical(df)?));
            }
            StructuredTemplateSpec::QuantoOption {
                underlying,
                fx_pair,
                option_type,
                strike_foreign,
                quanto_multiplier,
                expiry_date,
                sigma_asset,
                sigma_fx,
                rho_asset_fx,
                dividend_yield,
                long,
            } => {
                let p = parse_currency_pair(fx_pair)
                    .map_err(tenorquant_market::Error::InvalidSpecification)?;
                let mat = DayCount::Act365F.year_fraction(
                    context.valuation,
                    *expiry_date,
                    DayCountContext::default(),
                )?;
                let s_ast = equity_spot(market, underlying)?;
                let s_fx = fx_spot(market, &p)?;
                let df_dom = market.discount(p.quote, p.quote)?.value(*expiry_date)?;
                let df_for = market.discount(p.base, p.base)?.value(*expiry_date)?;
                let r_dom = -df_dom.ln()? / T::from_f64(mat);
                let r_for = -df_for.ln()? / T::from_f64(mat);
                let opt = QuantoOption {
                    option_type: *option_type,
                    strike_foreign: *strike_foreign,
                    quanto_multiplier: *quanto_multiplier,
                    maturity: mat,
                    long: *long,
                };
                let pv = opt.price(&QuantoMarketInputs {
                    spot_asset: s_ast,
                    spot_fx_dom_per_for: s_fx,
                    domestic_rate: r_dom,
                    foreign_rate: r_for,
                    dividend_yield: T::from_f64(*dividend_yield),
                    sigma_asset: T::from_f64(*sigma_asset),
                    sigma_fx: T::from_f64(*sigma_fx),
                    rho_asset_fx: T::from_f64(*rho_asset_fx),
                })?;
                return Ok(PricingResult::new(pv));
            }
            StructuredTemplateSpec::CompositeOption {
                underlying,
                fx_pair,
                option_type,
                strike_domestic,
                notional_units,
                expiry_date,
                sigma_asset,
                sigma_fx,
                rho_asset_fx,
                dividend_yield,
                long,
            } => {
                let p = parse_currency_pair(fx_pair)
                    .map_err(tenorquant_market::Error::InvalidSpecification)?;
                let mat = DayCount::Act365F.year_fraction(
                    context.valuation,
                    *expiry_date,
                    DayCountContext::default(),
                )?;
                let s_ast = equity_spot(market, underlying)?;
                let s_fx = fx_spot(market, &p)?;
                let df_dom = market.discount(p.quote, p.quote)?.value(*expiry_date)?;
                let df_for = market.discount(p.base, p.base)?.value(*expiry_date)?;
                let r_dom = -df_dom.ln()? / T::from_f64(mat);
                let r_for = -df_for.ln()? / T::from_f64(mat);
                let opt = CompositeOption {
                    option_type: *option_type,
                    strike_domestic: *strike_domestic,
                    notional_units: *notional_units,
                    maturity: mat,
                    long: *long,
                };
                let pv = opt.price(&QuantoMarketInputs {
                    spot_asset: s_ast,
                    spot_fx_dom_per_for: s_fx,
                    domestic_rate: r_dom,
                    foreign_rate: r_for,
                    dividend_yield: T::from_f64(*dividend_yield),
                    sigma_asset: T::from_f64(*sigma_asset),
                    sigma_fx: T::from_f64(*sigma_fx),
                    rho_asset_fx: T::from_f64(*rho_asset_fx),
                })?;
                return Ok(PricingResult::new(pv));
            }
            StructuredTemplateSpec::ConvertibleBond {
                underlying,
                currency,
                issuer_credit,
                credit_spread,
                face_amount,
                conversion_ratio,
                maturity_date,
                coupon_schedule,
                call_put_events,
                american_conversion,
                volatility,
                dividend_yield,
                lattice_steps,
            } => {
                let mat = DayCount::Act365F.year_fraction(
                    context.valuation,
                    *maturity_date,
                    DayCountContext::default(),
                )?;
                let s_eq = equity_spot(market, underlying)?;
                let df_rf = market
                    .discount(*currency, *currency)?
                    .value(*maturity_date)?;
                let r_rf = -df_rf.ln()? / T::from_f64(mat);
                let cs = match issuer_credit {
                    Some((ck, rec)) => {
                        let sc = survival_curve(market, &ck.to_key())?;
                        let s_prob = sc.value(*maturity_date)?;
                        let haz = -s_prob.ln()? / T::from_f64(mat);
                        haz * T::from_f64((1.0 - *rec).max(0.0))
                    }
                    None => T::from_f64(*credit_spread),
                };
                let mut cpn_times = Vec::with_capacity(coupon_schedule.len());
                for &(cd, amt) in coupon_schedule {
                    cpn_times.push((
                        DayCount::Act365F.year_fraction(
                            context.valuation,
                            cd,
                            DayCountContext::default(),
                        )?,
                        amt,
                    ));
                }
                let cb = ConvertibleBond {
                    face_amount: *face_amount,
                    conversion_ratio: *conversion_ratio,
                    maturity: mat,
                    coupon_schedule: cpn_times,
                    call_put_events: call_put_events.clone(),
                    american_conversion: *american_conversion,
                };
                let pv = cb.price_lattice(
                    s_eq,
                    r_rf,
                    T::from_f64(*dividend_yield),
                    T::from_f64(*volatility),
                    cs,
                    *lattice_steps,
                )?;
                return Ok(PricingResult::new(pv));
            }
            _ => {}
        }

        let assignment = self.template.setup.resolve(
            Some(&self.template.trade_id),
            &self.template.product_category,
        )?;
        let model_id = &assignment.model_id;
        let engine_spec = &assignment.engine;
        let store = build_model_store(&self.models, market)?;
        let model = store.get(model_id)?;
        let val = context.valuation;
        let dc = DayCount::Act365F;

        if let Some(payoff) = &self.cached_payoff {
            let mc = MonteCarloEngine::from_spec(engine_spec)?;
            let pv = mc.price_payoff(
                model.as_ref(),
                market,
                val,
                payoff,
                &self.observables,
                self.template.state.as_ref(),
            )?;
            return Ok(PricingResult::new(pv));
        }

        match &self.template.spec {
            StructuredTemplateSpec::BermudanSwaption {
                is_payer,
                notional,
                fixed_rate,
                start_date,
                payment_dates,
                accruals,
                exercise_dates,
                ..
            } => {
                let mut spec = ModelSwaptionSpec::from_dates(
                    val,
                    *is_payer,
                    *notional,
                    *fixed_rate,
                    *start_date,
                    payment_dates,
                    dc,
                )?;
                if accruals.len() == spec.accruals.len() {
                    spec.accruals.clone_from(accruals);
                }
                let mut ex_times = Vec::with_capacity(exercise_dates.len());
                for &d in exercise_dates {
                    ex_times.push(dc.year_fraction(val, d, DayCountContext::default())?);
                }
                let berm = BermudanSwaption::new(spec, ex_times)?;
                Ok(PricingResult::new(
                    berm.price_with_engine(model.as_ref(), engine_spec)?,
                ))
            }
            StructuredTemplateSpec::CallableBond {
                face_amount,
                coupon_rate,
                payment_dates,
                accruals,
                call_schedule,
                ..
            } => {
                let mut pay_times = Vec::with_capacity(payment_dates.len());
                for &d in payment_dates {
                    pay_times.push(dc.year_fraction(val, d, DayCountContext::default())?);
                }
                let mut calls = Vec::with_capacity(call_schedule.len());
                for &(cd, px) in call_schedule {
                    calls.push((dc.year_fraction(val, cd, DayCountContext::default())?, px));
                }
                let cb = CallableBond {
                    face_amount: *face_amount,
                    coupon_rate: *coupon_rate,
                    payment_times: pay_times,
                    accruals: accruals.clone(),
                    call_schedule: calls,
                };
                Ok(PricingResult::new(
                    cb.price_with_engine(model.as_ref(), engine_spec)?,
                ))
            }
            StructuredTemplateSpec::FxBarrierOption {
                pair,
                option_type,
                strike,
                base_notional,
                expiry_date,
                barrier,
            } => {
                let mat = dc.year_fraction(val, *expiry_date, DayCountContext::default())?;
                let bar_opt = FxBarrierOption {
                    option_type: *option_type,
                    strike: T::from_f64(*strike),
                    notional: *base_notional,
                    maturity: mat,
                    barrier: barrier.clone(),
                };
                if matches!(engine_spec, EngineSpec::ClosedForm) {
                    let tpl = self
                        .models
                        .iter()
                        .find(|m| &m.id == model_id)
                        .ok_or_else(|| {
                            tenorquant_market::Error::MissingData(format!("model {model_id}"))
                        })?;
                    if let ModelTemplateSpec::GarmanKohlhagen { volatility, .. } = &tpl.spec {
                        let p = parse_currency_pair(pair)
                            .map_err(tenorquant_market::Error::InvalidSpecification)?;
                        let gk = GarmanKohlhagenModel::new(
                            model_id.clone(),
                            fx_spot(market, &p)?,
                            market.discount(p.quote, p.quote)?,
                            market.discount(p.base, p.base)?,
                            T::from_f64(*volatility),
                        )?;
                        return Ok(PricingResult::new(bar_opt.price_reiner_rubinstein(&gk)?));
                    }
                }
                let v_spec = bar_opt.to_vanilla_spec();
                Ok(PricingResult::new(price_vanilla_with_engine(
                    model.as_ref(),
                    &v_spec,
                    engine_spec,
                )?))
            }
            StructuredTemplateSpec::FxTouchOption {
                pair,
                touch_kind,
                payout,
                expiry_date,
            } => {
                let mat = dc.year_fraction(val, *expiry_date, DayCountContext::default())?;
                let tpl = self
                    .models
                    .iter()
                    .find(|m| &m.id == model_id)
                    .ok_or_else(|| {
                        tenorquant_market::Error::MissingData(format!("model {model_id}"))
                    })?;
                if let ModelTemplateSpec::GarmanKohlhagen { volatility, .. } = &tpl.spec {
                    let p = parse_currency_pair(pair)
                        .map_err(tenorquant_market::Error::InvalidSpecification)?;
                    let gk = GarmanKohlhagenModel::new(
                        model_id.clone(),
                        fx_spot(market, &p)?,
                        market.discount(p.quote, p.quote)?,
                        market.discount(p.base, p.base)?,
                        T::from_f64(*volatility),
                    )?;
                    let touch = FxTouchOption {
                        kind: *touch_kind,
                        payout: *payout,
                        maturity: mat,
                    };
                    return Ok(PricingResult::new(touch.price_closed_form(&gk)?));
                }
                Err(tenorquant_market::Error::InvalidSpecification(
                    "FxTouchOption closed form requires a GarmanKohlhagen model template".into(),
                ))
            }
            StructuredTemplateSpec::EquityAutocallable {
                notional,
                initial_spot,
                observation_dates,
                autocall_barrier_ratios,
                coupon_barrier_ratio,
                periodic_coupon,
                memory_coupon,
                put_knock_in_ratio,
                put_strike_ratio,
                smoothing_width_ratio,
                ..
            } => {
                let mut obs_times = Vec::with_capacity(observation_dates.len());
                for &d in observation_dates {
                    obs_times.push(dc.year_fraction(val, d, DayCountContext::default())?);
                }
                let (paths, steps_per_period, seed) = match engine_spec {
                    EngineSpec::MonteCarlo { paths, seed, .. } => (*paths, 4usize, *seed),
                    _ => (1_024, 4, 42),
                };
                let note = AutocallableNote {
                    notional: *notional,
                    initial_spot: *initial_spot,
                    observation_times: obs_times,
                    autocall_barrier_ratios: autocall_barrier_ratios.clone(),
                    coupon_barrier_ratio: *coupon_barrier_ratio,
                    periodic_coupon: *periodic_coupon,
                    memory_coupon: *memory_coupon,
                    put_knock_in_ratio: *put_knock_in_ratio,
                    put_strike_ratio: *put_strike_ratio,
                    smoothing_width_ratio: *smoothing_width_ratio,
                };
                Ok(PricingResult::new(note.price_mc(
                    model.as_ref(),
                    paths,
                    steps_per_period,
                    seed,
                )?))
            }
            StructuredTemplateSpec::CallablePrdc {
                pair,
                notional,
                initial_fx,
                foreign_gearing,
                domestic_deduction,
                coupon_cap,
                coupon_dates,
                accruals,
                callable_from_index,
                tarn_cap,
            } => {
                let tpl = self
                    .models
                    .iter()
                    .find(|m| &m.id == model_id)
                    .ok_or_else(|| {
                        tenorquant_market::Error::MissingData(format!("model {model_id}"))
                    })?;
                let ModelTemplateSpec::TwoCurrencyRatesFx {
                    a_dom,
                    sigma_dom,
                    a_for,
                    sigma_for,
                    sigma_fx,
                    rho_df,
                    rho_dx,
                    rho_fx,
                    ..
                } = &tpl.spec
                else {
                    return Err(tenorquant_market::Error::InvalidSpecification(
                        "CallablePrdc requires a TwoCurrencyRatesFx model template".into(),
                    ));
                };
                let p = parse_currency_pair(pair)
                    .map_err(tenorquant_market::Error::InvalidSpecification)?;
                let mut cpn_times = Vec::with_capacity(coupon_dates.len());
                for &cd in coupon_dates {
                    cpn_times.push(dc.year_fraction(val, cd, DayCountContext::default())?);
                }
                let prdc = CallablePrdc {
                    notional: *notional,
                    initial_fx: *initial_fx,
                    foreign_gearing: *foreign_gearing,
                    domestic_deduction: *domestic_deduction,
                    coupon_cap: *coupon_cap,
                    coupon_times: cpn_times,
                    accruals: accruals.clone(),
                    callable_from_index: *callable_from_index,
                    tarn_cap: *tarn_cap,
                };
                let corr = ThreeFactorCorrelation::new(*rho_df, *rho_dx, *rho_fx)?;
                if callable_from_index.is_none() && tarn_cap.is_none() {
                    let hyb = TwoCurrencyRatesFxModel::new(
                        model_id.clone(),
                        fx_spot(market, &p)?,
                        market.discount(p.quote, p.quote)?,
                        market.discount(p.base, p.base)?,
                        TwoCurrencyRatesFxParams {
                            a_dom: T::from_f64(*a_dom),
                            sigma_dom: T::from_f64(*sigma_dom),
                            a_for: T::from_f64(*a_for),
                            sigma_for: T::from_f64(*sigma_for),
                            sigma_fx: T::from_f64(*sigma_fx),
                            correlation: corr,
                        },
                    )?;
                    return Ok(PricingResult::new(
                        prdc.price_non_callable_coupon_strip_analytical(&hyb)?,
                    ));
                }
                let spot_f = fx_spot(market, &p)?.value();
                let dom_c = market.discount(p.quote, p.quote)?;
                let for_c = market.discount(p.base, p.base)?;
                let mat_d = *coupon_dates.last().ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "CallablePrdc requires >= 1 coupon date".into(),
                    )
                })?;
                let t_end = dc
                    .year_fraction(val, mat_d, DayCountContext::default())?
                    .max(1e-6);
                let r_d = -dom_c.value(mat_d)?.value().ln() / t_end;
                let r_f = -for_c.value(mat_d)?.value().ln() / t_end;
                let dom_f64 = Arc::new(tenorquant_market::ConstantCurve::new(val, r_d, dc));
                let for_f64 = Arc::new(tenorquant_market::ConstantCurve::new(val, r_f, dc));
                let hyb_f64 = TwoCurrencyRatesFxModel::new(
                    model_id.clone(),
                    spot_f,
                    dom_f64,
                    for_f64,
                    TwoCurrencyRatesFxParams {
                        a_dom: *a_dom,
                        sigma_dom: *sigma_dom,
                        a_for: *a_for,
                        sigma_for: *sigma_for,
                        sigma_fx: *sigma_fx,
                        correlation: corr,
                    },
                )?;
                let (paths, seed) = match engine_spec {
                    EngineSpec::MonteCarlo { paths, seed, .. } => (*paths, *seed),
                    _ => (2_048, 42),
                };
                let (_nc_pv, pv) = prdc.price_lsmc(&hyb_f64, 4, paths, paths, seed)?;
                Ok(PricingResult::new(T::from_f64(pv)))
            }
            _ => Err(tenorquant_market::Error::InvalidSpecification(
                "unhandled StructuredTemplateSpec variant".into(),
            )),
        }
    }
}

impl Trade {
    /// Builds a front-door [`Trade`] from a versioned [`StructuredTemplate`] and [`ModelTemplate`]s
    /// using the standard rates/FX [`ObservableRegistry`] (`AP02` & `AP03`).
    ///
    /// Supports full `Trade::value`, `Trade::risk` (calibrated quote sensitivities!), and `Book`
    /// multi-currency aggregation!
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] or propagates setup/observable errors.
    pub fn structured(
        template: StructuredTemplate,
        models: Vec<ModelTemplate>,
    ) -> Result<CustomTradeBuilder> {
        let observables = standard_observable_registry()?;
        Self::structured_with_observables(template, models, observables)
    }

    /// Builds a front-door [`Trade`] from a [`StructuredTemplate`], [`ModelTemplate`]s, and a custom
    /// [`ObservableRegistry`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] or propagates setup/observable errors.
    pub fn structured_with_observables(
        template: StructuredTemplate,
        models: Vec<ModelTemplate>,
        observables: ObservableRegistry,
    ) -> Result<CustomTradeBuilder> {
        let ccy = template.currency()?;
        let id = template.trade_id.clone();
        let inst =
            StructuredTemplateInstrument::new(template.clone(), models.clone(), observables)?;
        Ok(Self::from_instrument(id, inst, ccy).with_structured_source(template, models))
    }
}

/// Parses, statically analyzes (causal no-lookahead + registered observables), and formats a `PR02`
/// payoff DSL script into canonical versioned [`Payoff`] JSON (`AP02` / `AP03` thin-binding helper).
///
/// # Errors
///
/// Propagates parse, causal-analysis, observable-registration, or JSON errors.
pub fn validate_payoff_dsl_to_json(script: &str) -> Result<String> {
    let payoff = parse_payoff(script).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("script", e.to_string());
        Error::Validation(r)
    })?;
    let analysis = analyse_payoff(&payoff)?;
    let reg = standard_observable_registry()?;
    let mut report = ValidationReport::new();
    for obs_id in &analysis.observables {
        if !obs_id.starts_with("RATE:") && reg.get(obs_id).is_none() {
            report.push(
                "observables",
                format!("observable {obs_id:?} is not registered in standard ObservableRegistry"),
            );
        }
    }
    if !report.is_empty() {
        return Err(Error::Validation(report));
    }
    let round_tripped = format_payoff(&payoff);
    let _ = parse_payoff(&round_tripped).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("format_roundtrip", e.to_string());
        Error::Validation(r)
    })?;
    serde_json::to_string_pretty(&payoff).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("payoff_json", e.to_string());
        Error::Validation(r)
    })
}

/// Validates a versioned [`StructuredTemplate`] JSON document and returns its expanded [`Payoff`]
/// JSON when payoff-backed (`Some`), or `Ok(None)` for lattice/analytic templates (`AP02` / `AP03`).
///
/// # Errors
///
/// Propagates schema-version, validation, or payoff expansion errors.
pub fn expand_structured_payoff_json(template_json: &str) -> Result<Option<String>> {
    let tpl = StructuredTemplate::from_json(template_json)?;
    match tpl.expand_payoff()? {
        Some(payoff) => serde_json::to_string_pretty(&payoff)
            .map(Some)
            .map_err(|e| {
                let mut r = ValidationReport::new();
                r.push("payoff_json", e.to_string());
                Error::Validation(r)
            }),
        None => Ok(None),
    }
}

/// Validates and prices a JSON-encoded [`StructuredTemplate`] + JSON array of [`ModelTemplate`]s
/// against `market`, returning the present value in the template's settlement currency.
///
/// Designed so WASM and Python bindings pass JSON strings straight into Rust without duplicating any
/// model, payoff, or engine logic.
///
/// # Errors
///
/// Propagates schema-version, validation, or pricing errors.
pub fn price_structured_template_json(
    template_json: &str,
    models_json: &str,
    market: &Market,
) -> Result<f64> {
    let template = StructuredTemplate::from_json(template_json)?;
    let models: Vec<ModelTemplate> = serde_json::from_str(models_json).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("models_json", e.to_string());
        Error::Validation(r)
    })?;
    for m in &models {
        if m.schema_version != STRUCTURED_TEMPLATE_SCHEMA_VERSION {
            let mut r = ValidationReport::new();
            r.push(
                "models_json.schema_version",
                format!(
                    "unsupported ModelTemplate schema_version {}",
                    m.schema_version
                ),
            );
            return Err(Error::Validation(r));
        }
    }
    let trade = Trade::structured(template, models)?.build()?;
    Ok(*trade.valuation(market)?.pv.amount())
}

/// Evaluates Hull–White (2012) hazard-exposure Wrong-Way-Risk (`WWR`) CVA from a JSON-serialized
/// [`HullWhiteWwrSpec`] and returns JSON-serialized [`tenorquant_analytics::HullWhiteWwrResult`] (`AP07`).
///
/// # Errors
///
/// Propagates JSON parsing or `compute_hull_white_wwr_cva` validation errors.
pub fn compute_hull_white_wwr_cva_json(spec_json: &str) -> Result<String> {
    let spec: HullWhiteWwrSpec = serde_json::from_str(spec_json).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("wwr_cva_spec", e.to_string());
        Error::Validation(r)
    })?;
    let res = compute_hull_white_wwr_cva(&spec)?;
    serde_json::to_string_pretty(&res).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("wwr_cva_result", e.to_string());
        Error::Validation(r)
    })
}
