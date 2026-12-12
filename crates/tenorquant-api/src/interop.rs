//! Pure-library, zero-I/O product interoperability (`AN02` / `AP01`–`AP04`): versioned
//! [`TradeEnvelope`] / [`BookEnvelope`] JSON import & export (`schema/trade-envelope.schema.json`),
//! ISDA / FINOS Common Domain Model (`CDM`) JSON subset import (`import_cdm_trade_json`), and
//! pure-Rust FpML 5.x XML subset import (`import_fpml_trade_xml`).
//!
//! Deliberately excludes any trade-booking workflow, lifecycle database, or workstation state
//! (`D22` / `ADR-0021`).

use serde::{Deserialize, Serialize};
use tenorquant_core::{Date, DayCount, Frequency};
use tenorquant_fx::{DigitalReplication, FxDigitalPayoff};
use tenorquant_rates::{CapFloorKind, CmsReplicationConfig};

use crate::trade::TradeKind;
use crate::{
    Book, Error, ModelTemplate, Result, StructuredTemplate, SwaptionSettlement, Trade,
    TradeMetadata, ValidationReport,
};

/// Current schema version for [`TradeEnvelope`] and [`BookEnvelope`].
pub const TRADE_ENVELOPE_SCHEMA_VERSION: u32 = 1;

/// Serializable desk, strategy, counterparty, and CSA metadata inside [`TradeEnvelope`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TradeMetadataSpec {
    /// Trading desk identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desk: Option<String>,
    /// Strategy tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy: Option<String>,
    /// Legal counterparty code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterparty: Option<String>,
    /// CSA / collateral agreement identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub csa: Option<String>,
}

impl From<&TradeMetadata> for TradeMetadataSpec {
    fn from(m: &TradeMetadata) -> Self {
        Self {
            desk: m.desk.clone(),
            strategy: m.strategy.clone(),
            counterparty: m.counterparty.clone(),
            csa: m.csa.clone(),
        }
    }
}

impl From<TradeMetadataSpec> for TradeMetadata {
    fn from(s: TradeMetadataSpec) -> Self {
        Self {
            desk: s.desk,
            strategy: s.strategy,
            counterparty: s.counterparty,
            csa: s.csa,
        }
    }
}

/// Versioned economic payload inside a [`TradeEnvelope`] (`AN02` / `ADR-0021`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TradePayloadSpec {
    /// Overnight indexed swap (`"USD.SOFR.OIS"`, `"EUR.ESTR.OIS"`, etc.).
    Ois {
        /// Convention ID.
        convention: String,
        /// Tenor string (`"5Y"`, `"10Y"`).
        tenor: String,
        /// Principal notional.
        notional: f64,
        /// Fixed rate (`None` = par at market valuation).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed_rate: Option<f64>,
        /// Pay-fixed (`true`) vs receive-fixed (`false`).
        pay_fixed: bool,
        /// Optional trade date override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
        /// Optional CCP clearing profile ID.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clearing_profile: Option<String>,
    },
    /// Forward rate agreement.
    Fra {
        /// Convention ID.
        convention: String,
        /// Start tenor (`"3M"`).
        start_tenor: String,
        /// Length tenor (`"3M"`).
        length_tenor: String,
        /// Principal notional.
        notional: f64,
        /// Fixed FRA rate.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed_rate: Option<f64>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Fixed-rate bond.
    FixedBond {
        /// Currency code.
        currency: String,
        /// Issue date.
        issue_date: Date,
        /// Maturity date.
        maturity_date: Date,
        /// Annual coupon rate.
        coupon_rate: f64,
        /// Face notional.
        notional: f64,
        /// Coupon frequency.
        frequency: Frequency,
        /// Accrual day count.
        day_count: DayCount,
    },
    /// Deliverable FX forward.
    FxForward {
        /// Currency pair (`"EURUSD"` or `"EUR/USD"`).
        pair: String,
        /// Settlement date or tenor (`"6M"`, `"2026-07-15"`).
        settlement_or_tenor: String,
        /// Base-currency notional.
        base_notional: f64,
        /// Contracted forward rate (`None` = par outright).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed_forward: Option<f64>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Deliverable FX swap.
    FxSwap {
        /// Currency pair.
        pair: String,
        /// Near leg tenor.
        near_tenor: String,
        /// Far leg tenor.
        far_tenor: String,
        /// Base-currency notional.
        base_notional: f64,
        /// Near exchange rate.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        near_rate: Option<f64>,
        /// Far exchange rate.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        far_rate: Option<f64>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Interdealer RFR/RFR cross-currency swap.
    CrossCurrencySwap {
        /// Base-currency OIS convention (`"EUR.ESTR.OIS"`).
        base_ois_convention: String,
        /// Quote-currency OIS convention (`"USD.SOFR.OIS"`).
        quote_ois_convention: String,
        /// Swap tenor (`"5Y"`).
        tenor: String,
        /// Base-currency notional.
        base_notional: f64,
        /// Base-leg spread (`None` = par basis).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_spread: Option<f64>,
        /// Initial FX rate (`None` = current spot).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial_fx_rate: Option<f64>,
        /// Pay base leg (`true`) vs receive base leg (`false`).
        pay_base: bool,
        /// Clearing/interdealer settlement profile.
        clearing_profile: String,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// ISDA standard quarterly IMM single-name CDS.
    StandardCds {
        /// Canonical credit key (`"ACME.SNRFOR.USD.XR14"`).
        credit_id: String,
        /// Maturity date or tenor (`"5Y"`).
        maturity_or_tenor: String,
        /// Protected notional.
        notional: f64,
        /// Running coupon decimal (`0.01` = 100bp).
        coupon: f64,
        /// Assumed recovery rate in `[0, 1)`.
        recovery_rate: f64,
        /// Protection buyer (`true`) vs seller (`false`).
        protection_buyer: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// European swaption.
    Swaption {
        /// Underlying OIS convention.
        convention: String,
        /// Option expiry tenor (`"1Y"`).
        expiry_tenor: String,
        /// Underlying swap tenor (`"5Y"`).
        swap_tenor: String,
        /// Underlying notional.
        notional: f64,
        /// Strike rate (`None` = ATM).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strike: Option<f64>,
        /// Payer (`true`) vs receiver (`false`).
        payer: bool,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Settlement convention.
        settlement: SwaptionSettlement,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// European FX vanilla option.
    FxOption {
        /// Currency pair.
        pair: String,
        /// Expiry date or tenor (`"6M"`).
        expiry_or_tenor: String,
        /// Strike FX rate.
        strike: f64,
        /// Base-currency notional.
        base_notional: f64,
        /// Call (`true`) vs Put (`false`) on base currency.
        call: bool,
        /// Optional settlement currency override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settlement_currency: Option<String>,
        /// Optional flat volatility override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volatility: Option<f64>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// OTC cash-settled equity/single-stock forward (`EQ03` / `AP05`).
    IndexForward {
        /// Equity index or single-stock identifier (`"SPX"`, `"AAPL"`).
        index: String,
        /// Expiry date or tenor (`"6M"`, `"2027-06-18"`).
        expiry_or_tenor: String,
        /// Forward strike price.
        strike: f64,
        /// Multiplier / share count (`> 0`).
        multiplier: f64,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Optional cash settlement date override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settlement_date: Option<Date>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Exchange-listed equity-index future (`EQ03` / `AP05`).
    IndexFuture {
        /// Contract specification ID (`"CME.ES.FUT"`, `"HKEX.HSI.FUT"`).
        contract_id: String,
        /// Expiry date or contract-month code (`"Z27"`).
        expiry_or_month: String,
        /// Trade futures price (`> 0`).
        quoted_price: f64,
        /// Number of contracts (`> 0`).
        contracts: f64,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Exchange-listed European equity-index option (`EQ04` / `AP05`).
    IndexOption {
        /// Contract specification ID (`"CBOE.SPX.OPT"`, `"HKEX.HSI.OPT"`).
        contract_id: String,
        /// Expiry date or contract-month code.
        expiry_or_month: String,
        /// Option strike (`> 0`).
        strike: f64,
        /// Call (`true`) vs Put (`false`).
        call: bool,
        /// Number of contracts (`> 0`).
        contracts: f64,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Optional flat Black-76 volatility override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volatility: Option<f64>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Structured rates, FX, credit, equity, commodity, or hybrid template (`AP02`–`AP07`).
    Structured {
        /// Structured product template.
        template: Box<StructuredTemplate>,
        /// Associated model templates.
        #[serde(default)]
        models: Vec<ModelTemplate>,
    },
    /// Money-market term deposit.
    Deposit {
        /// Rate convention ID (`"USD.SOFR.OIS"`).
        convention: String,
        /// Deposit tenor (`"3M"`).
        tenor: String,
        /// Principal notional.
        notional: f64,
        /// Fixed deposit rate (`None` = par).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rate: Option<f64>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Zero-coupon Treasury bill / discount paper.
    Bill {
        /// Currency code.
        currency: String,
        /// Settlement date.
        settlement_date: Date,
        /// Maturity date.
        maturity_date: Date,
        /// Face notional.
        notional: f64,
        /// Discount day count.
        day_count: DayCount,
    },
    /// Floating-rate note (`FRN`).
    Frn {
        /// Floating rate convention ID (`"USD.SOFR.OIS"`).
        convention: String,
        /// Issue date.
        issue_date: Date,
        /// Maturity date.
        maturity_date: Date,
        /// Quoted margin over floating index (decimal).
        quoted_margin: f64,
        /// Face notional.
        notional: f64,
        /// Coupon frequency.
        frequency: Frequency,
    },
    /// Defaultable corporate or sovereign bond (`CR03`).
    RiskyBond {
        /// Canonical credit curve key (`"ACME.SNRFOR.USD.XR14"`).
        credit_id: String,
        /// Issue date.
        issue_date: Date,
        /// Maturity date.
        maturity_date: Date,
        /// Annual coupon rate.
        coupon_rate: f64,
        /// Face notional.
        notional: f64,
        /// Assumed recovery rate in `[0, 1)`.
        recovery_rate: f64,
    },
    /// Interest-rate cap, floor, or collar (`RT06`).
    CapFloor {
        /// Rate convention ID.
        convention: String,
        /// Term tenor (`"2Y"`, `"5Y"`).
        tenor: String,
        /// Principal notional.
        notional: f64,
        /// Cap strike (`Some` for Cap or Collar).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cap_strike: Option<f64>,
        /// Floor strike (`Some` for Floor or Collar).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        floor_strike: Option<f64>,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Constant-Maturity Swap (`CMS`) with Hagan replication (`RT06`).
    CmsSwap {
        /// Underlying OIS convention ID.
        convention: String,
        /// Swap maturity tenor (`"5Y"`).
        swap_tenor: String,
        /// Referenced CMS rate tenor (`"10Y"`).
        cms_swap_tenor: String,
        /// Principal notional.
        notional: f64,
        /// Fixed leg rate (`None` = par CMS swap rate).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed_rate: Option<f64>,
        /// Pay CMS leg (`true`) vs receive CMS leg (`false`).
        pay_cms: bool,
        /// Optional Hagan static swaption replication bounds and quadrature settings.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replication: Option<CmsReplicationConfig>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// European FX cash-or-nothing / asset-or-nothing digital option (`FX03`).
    FxDigital {
        /// Currency pair (`"EURUSD"`).
        pair: String,
        /// Expiry date or tenor (`"6M"`).
        expiry_or_tenor: String,
        /// Strike FX rate.
        strike: f64,
        /// Digital payout amount (`quote` currency when `cash_or_nothing = true`, `base` otherwise).
        payout: f64,
        /// Digital call (`true`) vs digital put (`false`).
        call: bool,
        /// Cash-or-nothing in quote currency (`true`) vs asset-or-nothing in base currency (`false`).
        cash_or_nothing: bool,
        /// Optional tight call-spread overhedge width (`None` = exact analytical digital).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        call_spread_width: Option<f64>,
        /// Optional settlement currency override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settlement_currency: Option<String>,
        /// Optional flat volatility override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volatility: Option<f64>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Fixed-vs-IBOR interest-rate swap or float-vs-float IBOR/RFR basis swap (`RT03`).
    IborSwap {
        /// Primary rate convention (`"EUR.EURIBOR.6M.IRS"` or `"USD.SOFR.OIS"`).
        convention: String,
        /// Optional second floating convention for float/float basis swaps (`None` = fixed-vs-float).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        second_convention: Option<String>,
        /// Swap tenor (`"5Y"`).
        tenor: String,
        /// Principal notional.
        notional: f64,
        /// Fixed rate (fixed-float) or basis spread (float-float), `None` = par.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed_or_spread: Option<f64>,
        /// Pay fixed / pay first leg (`true`) vs receive (`false`).
        pay_first: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Short-Term Interest-Rate (`STIR`) future (`CME SR3`, `ICE ER`, `RT03`).
    StirFuture {
        /// Underlying rate convention (`"USD.SOFR.OIS"`, `"EUR.ESTR.OIS"`).
        convention: String,
        /// Forward start tenor (`"3M"`, `"6M"`).
        start_tenor: String,
        /// Accrual length tenor (`"3M"`).
        length_tenor: String,
        /// Traded IMM price (`e.g. 95.85`).
        quoted_price: f64,
        /// Number of contracts (`> 0`).
        contracts: f64,
        /// Reference notional per contract (`1_000_000.0` for 3M `$25`/bp STIR).
        contract_notional: f64,
        /// Futures-vs-forward convexity adjustment in price points (`e.g. 0.015`).
        #[serde(default)]
        convexity_adjustment: f64,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Deliverable Treasury bond future (`TY`, `US`, `FGBL`) with conversion-factor basis (`RT04`).
    BondFuture {
        /// Bond currency (`"USD"`, `"EUR"`, `"GBP"`).
        currency: String,
        /// Futures delivery date.
        delivery_date: Date,
        /// Quoted futures price (`e.g. 109.75`).
        futures_price: f64,
        /// Number of contracts (`> 0`).
        contracts: f64,
        /// Face notional per contract (`100_000.0`).
        contract_notional: f64,
        /// CTD deliverable bond issue date.
        bond_issue_date: Date,
        /// CTD deliverable bond maturity date.
        bond_maturity_date: Date,
        /// CTD deliverable bond annual coupon rate.
        bond_coupon_rate: f64,
        /// Exchange conversion factor (`> 0`).
        conversion_factor: f64,
        /// Long (`true`) vs short (`false`).
        long: bool,
    },
    /// Par-par, market-value, or geared fixed-rate bond asset swap (`RT04`).
    BondAssetSwap {
        /// Bond currency.
        currency: String,
        /// Underlying bond issue date.
        issue_date: Date,
        /// Underlying bond maturity date.
        maturity_date: Date,
        /// Bond annual coupon rate.
        coupon_rate: f64,
        /// Face notional.
        notional: f64,
        /// Observed clean market price per `100` face (`e.g. 98.40`).
        bond_clean_price: f64,
        /// Asset-swap spread over floating index (`None` = solve par ASW spread).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spread: Option<f64>,
        /// Floating leg OIS convention (`"USD.SOFR.OIS"`).
        float_convention: String,
        /// `true` = market-value (proceeds) ASW, `false` = seasoned par-par ASW.
        #[serde(default)]
        market_value_mode: bool,
    },
    /// Zero-Coupon Inflation-Indexed Swap (`ZCIIS`, `RT05`).
    ZcInflationSwap {
        /// Calibrated CPI curve index (`"US.CPI.U"`, `"EU.HICP.EX.TOBACCO"`, `"UK.RPI"`).
        cpi_index: String,
        /// Swap currency (`"USD"`, `"EUR"`, `"GBP"`).
        currency: String,
        /// Swap tenor (`"5Y"`, `"10Y"`).
        tenor: String,
        /// Principal notional.
        notional: f64,
        /// Compounded fixed inflation rate (`None` = par breakeven).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed_rate: Option<f64>,
        /// Base CPI fixing (`> 0`).
        base_cpi: f64,
        /// Observation lag in months (`3` US/EU, `2` UK).
        observation_lag_months: u32,
        /// Pay fixed / receive inflation (`true`) vs receive fixed (`false`).
        pay_fixed: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Year-on-Year Inflation-Indexed Swap (`YoYIIS`, `RT05`).
    YoyInflationSwap {
        /// Calibrated CPI curve index.
        cpi_index: String,
        /// Swap currency.
        currency: String,
        /// Swap tenor (`"5Y"`).
        tenor: String,
        /// Principal notional.
        notional: f64,
        /// Fixed annual YoY rate (`None` = par YoY rate).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed_rate: Option<f64>,
        /// Observation lag in months.
        observation_lag_months: u32,
        /// Pay fixed / receive YoY inflation (`true`) vs receive fixed (`false`).
        pay_fixed: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Inflation-linked sovereign bond (`TIPS`, `OATi`, `Linker`, `RT05`).
    InflationLinkedBond {
        /// Calibrated CPI curve index.
        cpi_index: String,
        /// Bond currency.
        currency: String,
        /// Issue date.
        issue_date: Date,
        /// Maturity date.
        maturity_date: Date,
        /// Annual real coupon rate.
        real_coupon_rate: f64,
        /// Real face notional.
        notional: f64,
        /// Base reference CPI at issue (`> 0`).
        base_cpi: f64,
        /// Observation lag in months (`3` TIPS).
        observation_lag_months: u32,
        /// `true` = `100%` original-principal deflation floor (`TIPS` standard).
        deflation_floor: bool,
    },
    /// Zero-Coupon or Year-on-Year Inflation Cap / Floor (`RT05`).
    InflationCapFloor {
        /// Calibrated CPI curve index.
        cpi_index: String,
        /// Currency.
        currency: String,
        /// Option/cap tenor (`"5Y"`).
        tenor: String,
        /// Notional.
        notional: f64,
        /// Annualized inflation strike (`e.g. 0.00` for 0% deflation floor or `0.03` for 3% cap).
        strike: f64,
        /// Cap (`true`) vs Floor (`false`).
        is_cap: bool,
        /// Multi-period YoY (`true`) vs bullet Zero-Coupon (`false`).
        is_yoy: bool,
        /// Annualized CPI / YoY volatility (`> 0`).
        cpi_volatility: f64,
        /// Base CPI (`> 0`).
        base_cpi: f64,
        /// Observation lag in months.
        observation_lag_months: u32,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Emerging-markets Non-Deliverable FX Forward (`NDF`, `FX02`).
    FxNdf {
        /// Non-deliverable pair (`"USDCNY"`, `"USDBRL"`, `"USDKRW"`, or `"EURUSD"`).
        pair: String,
        /// Optional EMTA / benchmark FX fixing index (`None` projects off forward curve).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixing_index: Option<String>,
        /// Settlement date or tenor (`"3M"`).
        settlement_or_tenor: String,
        /// Base-currency notional.
        base_notional: f64,
        /// Contracted NDF rate (`None` = par forward).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed_forward: Option<f64>,
        /// Long base / short quote (`true`) vs short base (`false`).
        long_base: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Mark-to-Market (`MTM`) principal-resetting cross-currency basis swap (`FX02`).
    MtmCrossCurrencySwap {
        /// Resetting leg OIS convention (`"EUR.ESTR.OIS"`).
        base_ois_convention: String,
        /// Constant-notional leg OIS convention (`"USD.SOFR.OIS"`).
        quote_ois_convention: String,
        /// Swap tenor (`"5Y"`).
        tenor: String,
        /// Constant quote-leg notional (or initial base notional).
        base_notional: f64,
        /// Basis spread on base leg (`None` = par basis).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_spread: Option<f64>,
        /// Pay base leg (`true`) vs receive base leg (`false`).
        pay_base: bool,
        /// Interdealer clearing profile (`"INTERDEALER.RFR.XCS.2D"`).
        clearing_profile: String,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Single-name knock-out or index Front-End-Protected (`FEP`) CDS swaption (`CR04`).
    CdsOption {
        /// Canonical credit curve key (`"ACME.SNRFOR.USD.XR14"`).
        credit_id: String,
        /// Option expiry date or tenor (`"6M"`).
        expiry_or_tenor: String,
        /// Underlying CDS maturity date or tenor (`"5Y"`).
        cds_maturity_or_tenor: String,
        /// Underlying protected notional.
        notional: f64,
        /// Strike credit spread in decimal (`0.0105` = 105bp).
        strike_spread: f64,
        /// Standard running coupon (`0.01` = 100bp).
        running_coupon: f64,
        /// Recovery rate in `[0, 1)`.
        recovery_rate: f64,
        /// Lognormal spread volatility (`e.g. 0.45`).
        spread_volatility: f64,
        /// Payer = option to buy protection (`true`) vs Receiver = sell protection (`false`).
        payer: bool,
        /// Include pre-expiry Front-End Protection (`true` for index options, `false` for single-name KO).
        front_end_protection: bool,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Resettable Equity Total-Return Swap (`TRS`, `EQ03`).
    EquityTrs {
        /// Underlying equity index or single stock (`"SPX"`, `"AAPL"`).
        underlying: String,
        /// Funding rate convention (`"USD.SOFR.OIS"`).
        funding_convention: String,
        /// Swap tenor (`"1Y"`).
        tenor: String,
        /// Number of shares / units (`> 0`).
        shares: f64,
        /// Initial reference equity price (`None` = current spot).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial_price: Option<f64>,
        /// Annualized funding spread over RFR (`None` = par TRS spread).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        funding_spread: Option<f64>,
        /// Dividend pass-through fraction (`1.0` for Total Return, `0.0` for Price Return).
        dividend_pass_through: f64,
        /// Receive equity total return (`true`) vs pay equity total return (`false`).
        receive_equity: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Single-stock or equity-index Dividend Swap (`EQ03`).
    DividendSwap {
        /// Underlying equity index or single stock (`"SPX"`, `"AAPL"`).
        underlying: String,
        /// Accrual window start date.
        start_date: Date,
        /// Accrual window maturity date.
        maturity_date: Date,
        /// Notional multiplier / shares (`> 0`).
        multiplier: f64,
        /// Fixed dividend strike in index/currency points (`None` = par dividend strike).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dividend_strike: Option<f64>,
        /// Realised cumulative dividends accrued to date (`>= 0`).
        #[serde(default)]
        realised_dividends: f64,
        /// Long realised dividends (`true`) vs short (`false`).
        long_dividends: bool,
    },
    /// Discrete-dividend American single-stock option (`EQ04`).
    AmericanStockOption {
        /// Single-stock or index underlying (`"AAPL"`, `"MSFT"`, `"NVDA"`, `"SPX"`).
        underlying: String,
        /// Optional calibrated SSVI surface contract ID (`"OCC.AAPL.OPT"`, `"CBOE.SPX.OPT"`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        surface_contract_id: Option<String>,
        /// Expiry date or tenor (`"6M"`, `"2027-06-18"`).
        expiry_or_tenor: String,
        /// Strike price per share (`> 0`).
        strike: f64,
        /// Call (`true`) vs Put (`false`).
        call: bool,
        /// Number of contracts (`> 0`).
        contracts: f64,
        /// Shares per contract (`100.0`).
        multiplier: f64,
        /// Flat volatility override (`> 0` when no `surface_contract_id` is calibrated).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flat_volatility: Option<f64>,
        /// Use Vellekoop–Nieuwenhuis trinomial tree (`true`) vs Crank–Nicolson 1D PDE (`false`).
        #[serde(default)]
        use_tree: bool,
        /// Optional trinomial tree step count (`160` default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tree_steps: Option<usize>,
        /// Optional 1D PDE `(space_steps, time_steps)` grid (`(180, 140)` default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pde_grid: Option<(usize, usize)>,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Model-free Carr–Madan SSVI Variance Swap or Broadie–Jain Volatility Swap (`EQ04`).
    VarianceSwap {
        /// Equity index underlying (`"SPX"`, `"HSI"`).
        underlying: String,
        /// Calibrated SSVI option surface contract ID (`"CBOE.SPX.OPT"`).
        surface_contract_id: String,
        /// Expiry date, contract month (`"Z27"`), or tenor (`"1Y"`).
        expiry_or_month: String,
        /// Volatility strike in decimal (`0.185` = 18.5 vol pts).
        strike_vol: f64,
        /// Vega notional in currency per `1.0` (`100%`) volatility point (`e.g. 50_000.0` per vol pt = `5_000_000.0` per `1.0`).
        vega_notional: f64,
        /// `true` = Volatility Swap, `false` = Variance Swap.
        #[serde(default)]
        is_volatility_swap: bool,
        /// Vol-of-vol convexity parameter (`>= 0`, used when `is_volatility_swap = true`).
        #[serde(default)]
        vol_of_vol: f64,
        /// Realised annualised variance accrued to date (`>= 0`).
        #[serde(default)]
        realised_variance: f64,
        /// Elapsed observation days (`0` when unseasoned).
        #[serde(default)]
        elapsed_days: u32,
        /// Total observation days (`252` default).
        total_days: u32,
        /// Long variance/vol (`true`) vs short (`false`).
        long_variance: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Index-vs-constituents Variance-Swap Dispersion package (`EQ07`).
    DispersionSwap {
        /// Index underlying (`"SPX"`).
        index_underlying: String,
        /// Calibrated index SSVI surface ID (`"CBOE.SPX.OPT"`).
        index_surface_id: String,
        /// Expiry date, contract month (`"Z27"`), or tenor (`"1Y"`).
        expiry_or_month: String,
        /// Index volatility strike (`0.18`).
        index_strike_vol: f64,
        /// Constituent `(stock_id, weight, flat_vol, strike_vol)` legs.
        constituents: Vec<(String, f64, f64, f64)>,
        /// Index leg vega notional in currency per `1.0` decimal vol.
        vega_notional: f64,
        /// Long dispersion = short index variance / long constituent variance (`true`).
        long_dispersion: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// OTC commodity forward or exchange-listed commodity future (`CM03`).
    CommodityForward {
        /// Commodity benchmark index (`"WTI"`, `"BRENT"`, `"HENRY_HUB"`, `"GOLD"`).
        index: String,
        /// Delivery contract month (`"H27"`, `"M27"`, `"Z27"`).
        contract_month: String,
        /// Physical quantity in index units (barrels, MMBtu, troy oz) or contract count when `contract_id` is set.
        quantity: f64,
        /// Fixed forward / trade price (`> 0`).
        strike: f64,
        /// Optional listed futures contract ID (`"NYMEX.CL.FUT"`, `"ICE.BRN.FUT"`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contract_id: Option<String>,
        /// Long (`true`) vs short (`false`).
        long: bool,
    },
    /// Seasoned or unseasoned Commodity Calendar-Month Average Price Swap (`APS` / `CMA`, `CM03`).
    AveragePriceSwap {
        /// Commodity benchmark index (`"WTI"`, `"BRENT"`).
        index: String,
        /// Averaging period start date.
        start_date: Date,
        /// Averaging period end date.
        end_date: Date,
        /// Cash settlement date (`>= end_date`).
        payment_date: Date,
        /// Total volume across the averaging period in index units (`> 0`).
        quantity: f64,
        /// Fixed swap strike price (`> 0`).
        fixed_price: f64,
        /// Pay fixed / receive floating average (`true`) vs receive fixed (`false`).
        pay_fixed: bool,
    },
    /// Turnbull–Wakeman Commodity Average Price Option (`APO`, `CM04`).
    AveragePriceOption {
        /// Commodity benchmark index (`"WTI"`, `"BRENT"`).
        index: String,
        /// Averaging period start date.
        start_date: Date,
        /// Averaging period end date.
        end_date: Date,
        /// Cash settlement date (`>= end_date`).
        payment_date: Date,
        /// Physical quantity in index units (`> 0`).
        quantity: f64,
        /// Asian strike price (`> 0`).
        strike: f64,
        /// Call (`true`) vs Put (`false`).
        call: bool,
        /// Black-76 implied volatility (`> 0`).
        volatility: f64,
        /// Number of already-settled historical fixings (`0` when unseasoned).
        #[serde(default)]
        past_fixing_count: usize,
        /// Sum of already-settled historical fixings (`0.0` when unseasoned).
        #[serde(default)]
        past_running_sum: f64,
        /// Long (`true`) vs short (`false`).
        long: bool,
    },
    /// Crack, spark, location, or calendar Commodity Spread Option (`Kirk` / `Gauss–Hermite`, `CM04`).
    CommoditySpreadOption {
        /// Leg-1 commodity index (`"BRENT"`, `"RBOB"`).
        leg1_index: String,
        /// Leg-1 contract month (`"M27"`).
        leg1_month: String,
        /// Leg-1 annualised volatility (`> 0`).
        leg1_vol: f64,
        /// Leg-2 commodity index (`"WTI"`).
        leg2_index: String,
        /// Leg-2 contract month (`"M27"` or `"Z27"` for calendar spread).
        leg2_month: String,
        /// Leg-2 annualised volatility (`> 0`).
        leg2_vol: f64,
        /// Option expiry date.
        expiry_date: Date,
        /// Physical quantity in leg-1 index units (`> 0`).
        quantity: f64,
        /// Spread strike $K$ (`F_1 - F_2 - K`).
        strike: f64,
        /// Log-return correlation $\rho \in [-1, 1]$.
        correlation: f64,
        /// Call on spread (`true`) vs Put on spread (`false`).
        call: bool,
        /// Use exact 32-node Gauss–Hermite quadrature (`true`) vs Kirk approximation (`false`).
        #[serde(default)]
        use_exact_quadrature: bool,
        /// Long (`true`) vs short (`false`).
        long: bool,
    },
    /// Decoupled daily/monthly gas & power Swing / Take-or-Pay contract with `CM06` volume-coupling guard.
    CommoditySwing {
        /// Commodity benchmark index (`"HENRY_HUB"`, `"WTI"`).
        index: String,
        /// Reference contract month (`"F27"`).
        contract_month: String,
        /// Delivery/option expiry date.
        maturity_date: Date,
        /// Contract offtake strike price (`> 0`).
        strike: f64,
        /// Black-76 implied volatility (`> 0`).
        volatility: f64,
        /// Minimum daily offtake (`DCQ_min >= 0`).
        min_daily_quantity: f64,
        /// Maximum daily offtake (`DCQ_max >= DCQ_min`).
        max_daily_quantity: f64,
        /// Minimum cumulative period volume (`ACQ_min`).
        min_cumulative_quantity: f64,
        /// Maximum cumulative period volume (`ACQ_max`).
        max_cumulative_quantity: f64,
        /// Number of exercise dates (`>= 1`).
        exercise_dates_count: usize,
        /// Long offtake flexibility (`true`) vs short (`false`).
        long: bool,
    },
    /// Quanto Credit Default Swap with default-contingent FX jump (`QuantoCds`, `HY02`).
    QuantoCds {
        /// Liquid benchmark credit curve key (`"ACME.SNRFOR.USD.XR14"`).
        credit_id: String,
        /// Protection settlement currency (`"EUR"`, `"JPY"`).
        settlement_currency: String,
        /// Protection maturity date or tenor (`"5Y"`).
        maturity_or_tenor: String,
        /// Protected notional in `settlement_currency` (`> 0`).
        notional_settle_ccy: f64,
        /// Contractual running spread (`0.01` = 100bp).
        running_coupon: f64,
        /// Assumed recovery rate in `[0, 1)`.
        recovery_rate: f64,
        /// Relative FX jump $\gamma_{\mathrm{FX}} \in (-0.95, 0.95)$ upon credit default.
        fx_jump_on_default: f64,
        /// Protection buyer (`true`) vs seller (`false`).
        protection_buyer: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Multi-asset or cross-asset Worst-Of participation / reverse-convertible note (`EQ06` / `HY03`).
    CrossAssetWorstOf {
        /// Note denomination currency (`"USD"`, `"EUR"`).
        currency: String,
        /// Face notional (`> 0`).
        notional: f64,
        /// Note maturity date.
        maturity_date: Date,
        /// Principal redemption floor (`1.0` for `100%` protected worst-of call).
        redemption_floor_pct: f64,
        /// Upside participation on the worst-performing asset (`>= 0`).
        upside_participation: f64,
        /// Worst-of call strike ratio (`1.0` = ATM).
        strike_ratio: f64,
        /// Basket legs `(asset_id, initial_spot, volatility, quanto_fx_vol, quanto_corr)` where
        /// `asset_id` is an equity spot (`"SPX"`, `"AAPL"`), `"FX:<PAIR>"`, or `"CM:<INDEX>:<MONTH>"`.
        legs: Vec<(String, f64, f64, f64, f64)>,
        /// Pairwise equicorrelation $\rho \in (-0.49, 0.99)$ across basket legs.
        correlation: f64,
        /// Optional Monte Carlo simulation path count (`512` default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mc_paths: Option<usize>,
        /// Optional Monte Carlo PRNG seed (`42` default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mc_seed: Option<u64>,
    },
    /// Dated intrinsic CDS Index (`CDX.NA.IG`, `ITRAXX.EUROPE`, `CR04` / `CR05`).
    CreditIndex {
        /// Index family identifier (`"CDX.NA.IG"`, `"ITRAXX.EUROPE"`).
        family: String,
        /// Positive series number (`45`).
        series: u32,
        /// Constituent version number (`1`).
        version: u32,
        /// Index settlement currency (`"USD"`, `"EUR"`).
        currency: String,
        /// Optional explicit effective date (`None` = valuation / IMM start).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effective_date: Option<Date>,
        /// Maturity date or tenor (`"5Y"`).
        maturity_or_tenor: String,
        /// Protected index notional (`> 0`).
        notional: f64,
        /// Standard running coupon (`0.01` = 100bp).
        coupon: f64,
        /// Optional market-quoted index spread for intrinsic basis analysis.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quoted_index_spread: Option<f64>,
        /// Constituent `(credit_id, weight, recovery_rate)` rows summing to `1.0`.
        constituents: Vec<(String, f64, f64)>,
        /// Protection buyer (`true`) vs seller (`false`).
        protection_buyer: bool,
        /// Settle accrued premium upon constituent default (`true` standard).
        #[serde(default = "default_true_interop")]
        settles_accrual: bool,
        /// Pay protection at period-midpoint default time (`true` standard).
        #[serde(default = "default_true_interop")]
        pays_at_default_time: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Defaultable Corporate Bond Par / Market-Value Asset Swap & Bond–CDS Basis (`CR03` / `CR05`).
    CreditAssetSwap {
        /// Canonical issuer survival curve key (`"ACME.SNRFOR.USD.XR14"`).
        credit_id: String,
        /// Bond issue / effective date.
        issue_date: Date,
        /// Bond maturity date.
        maturity_date: Date,
        /// Bond annual coupon rate.
        coupon_rate: f64,
        /// Face notional (`> 0`).
        notional: f64,
        /// Assumed issuer recovery rate in `[0, 1)`.
        recovery_rate: f64,
        /// Optional market clean price per 100 face (`None` = model-implied risky clean price from credit curve).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bond_clean_price: Option<f64>,
        /// Asset-swap spread over floating leg (`None` = solve par ASW spread).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spread: Option<f64>,
        /// Floating leg OIS/IBOR convention (`"USD.SOFR.OIS"`).
        float_convention: String,
        /// Optional fixed-leg coupon frequency (`SemiAnnual` default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frequency: Option<Frequency>,
        /// Optional fixed-leg accrual day count (`ActActIcma` default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        day_count: Option<DayCount>,
        /// `true` = market-value (proceeds) ASW, `false` = par-par ASW.
        #[serde(default)]
        market_value_mode: bool,
    },
    /// Compounded Zero-Coupon Interest-Rate Swap (`ZCS`, `RT03`).
    ZeroCouponSwap {
        /// Swap currency (`"USD"`, `"EUR"`, `"GBP"`, `"JPY"`).
        currency: String,
        /// Swap tenor (`"5Y"`, `"10Y"`) or ISO maturity date.
        tenor_or_maturity: String,
        /// Optional explicit effective start date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effective_date: Option<Date>,
        /// Principal notional (`> 0`).
        notional: f64,
        /// Annually compounded fixed rate (`None` = solve par ZCS rate).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed_rate: Option<f64>,
        /// Compounding day-count convention (`Act365F` or `Act360`).
        day_count: DayCount,
        /// Pay fixed at maturity (`true`) vs receive fixed (`false`).
        pay_fixed: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Classic / Reverse Bond Repurchase Agreement (`Repo`, `RT04`).
    BondRepo {
        /// Collateral bond currency (`"USD"`, `"EUR"`, `"GBP"`).
        currency: String,
        /// Collateral bond issue date.
        bond_issue_date: Date,
        /// Collateral bond maturity date.
        bond_maturity_date: Date,
        /// Collateral bond annual coupon rate.
        bond_coupon_rate: f64,
        /// Collateral bond coupon frequency.
        bond_frequency: Frequency,
        /// Collateral bond accrual day count.
        bond_day_count: DayCount,
        /// Collateral bond face notional (`> 0`).
        notional: f64,
        /// Repo purchase / start date.
        start_date: Date,
        /// Repo repurchase / end date (`> start_date`).
        end_date: Date,
        /// Contracted simple annualised repo rate (`None` = curve-implied break-even repo rate).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo_rate: Option<f64>,
        /// Fractional collateral haircut in `[0, 1)` (`0.02` = 2%).
        haircut: f64,
        /// Repo money-market day count (`Act360` US/EUR, `Act365F` GBP/JPY).
        repo_day_count: DayCount,
        /// Reverse repo / cash lender (`true`) vs classic repo / cash borrower (`false`).
        reverse_repo: bool,
    },
    /// Multi-period Constant-Maturity Swap (`CMS`) Cap, Floor, or Collar (`RT06`).
    CmsCapFloor {
        /// Underlying OIS convention (`"USD.SOFR.OIS"`, `"EUR.ESTR.OIS"`).
        convention: String,
        /// Option strip maturity tenor (`"5Y"`).
        tenor: String,
        /// Referenced CMS swap rate tenor (`"10Y"`).
        cms_swap_tenor: String,
        /// Principal notional (`> 0`).
        notional: f64,
        /// CMS rate gearing multiplier (`1.0` default).
        #[serde(default = "default_one_f64")]
        gearing: f64,
        /// Optional CMS cap strike (`Some` for Cap or Collar).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cap_strike: Option<f64>,
        /// Optional CMS floor strike (`Some` for Floor or Collar).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        floor_strike: Option<f64>,
        /// Optional coupon frequency override (`Annual` or `SemiAnnual`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frequency: Option<Frequency>,
        /// Optional coupon accrual day-count override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        day_count: Option<DayCount>,
        /// Optional Hagan static swaption replication bounds and quadrature intervals.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replication: Option<CmsReplicationConfig>,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// European or Multi-Period CMS Curve Spread Cap/Floor (`w_1 * CMS_1 - w_2 * CMS_2`, `RT08`).
    CmsSpreadOption {
        /// Underlying OIS swaption convention (`"USD.SOFR.OIS"`, `"EUR.ESTR.OIS"`).
        convention: String,
        /// Option expiry or multi-period strip tenor (`"2Y"`, `"5Y"`).
        option_tenor: String,
        /// Long-end CMS tenor (`"10Y"`).
        cms_tenor_1: String,
        /// Weight on first CMS rate (`1.0` default).
        #[serde(default = "default_one_f64")]
        weight_1: f64,
        /// Short-end CMS tenor (`"2Y"`).
        cms_tenor_2: String,
        /// Weight on second CMS rate (`1.0` default).
        #[serde(default = "default_one_f64")]
        weight_2: f64,
        /// Principal notional (`> 0`).
        notional: f64,
        /// Spread strike (`0.0025` = 25bp).
        strike: f64,
        /// Instantaneous correlation $\rho \in (-1, 1)$ between the two CMS rates.
        correlation: f64,
        /// Call / Cap on spread (`true`) vs Put / Floor on spread (`false`).
        is_cap: bool,
        /// Multi-period strip (`true`) vs single bullet expiry (`false`).
        #[serde(default = "default_true_interop")]
        multi_period: bool,
        /// Use 24x16 Gauss–Hermite lognormal copula (`true`) vs Bachelier normal closed-form (`false`).
        #[serde(default)]
        use_lognormal_copula: bool,
        /// Optional flat normal/lognormal volatility override for leg 1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vol_1_override: Option<f64>,
        /// Optional flat normal/lognormal volatility override for leg 2.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vol_2_override: Option<f64>,
        /// Optional Hagan CMS convexity replication settings.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replication: Option<CmsReplicationConfig>,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Exchange-Traded Option on a STIR Future (`CME SR3`, `ICE ER`, `RT06`).
    StirFutureOption {
        /// Underlying rate convention (`"USD.SOFR.OIS"`, `"EUR.ESTR.OIS"`).
        convention: String,
        /// Underlying future start tenor (`"6M"`).
        start_tenor: String,
        /// Underlying future accrual length (`"3M"`).
        length_tenor: String,
        /// Optional explicit option expiry date (`None` = start of future accrual).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expiry_date: Option<Date>,
        /// Strike in IMM futures price points (`96.25` = 3.75% rate strike).
        price_strike: f64,
        /// Call on futures price (`true`) vs Put on futures price (`false`).
        call: bool,
        /// Number of option contracts (`> 0`).
        contracts: f64,
        /// Currency value per `1.00` futures price point per contract (`2500.0` for 3M `$1M` SR3).
        point_value: f64,
        /// Futures convexity adjustment in price points (`0.015`).
        #[serde(default)]
        convexity_adjustment: f64,
        /// Variation-margined futures-style option (`true`) vs discounted upfront premium (`false`).
        #[serde(default)]
        futures_margined: bool,
        /// Optional flat normal rate volatility override (`None` = calibrated CapletSurface).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        normal_vol_override: Option<f64>,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Exchange-Traded Option on a Deliverable Bond Future (`CME ZN/ZB`, `Eurex FGBL`, `RT06`).
    BondFutureOption {
        /// Bond currency (`"USD"`, `"EUR"`, `"GBP"`).
        currency: String,
        /// Option expiry date (`<= delivery_date`).
        expiry_date: Date,
        /// Underlying bond future delivery date.
        delivery_date: Date,
        /// Reference futures price (`109.75`).
        futures_price: f64,
        /// Option strike in 100-face futures price points (`110.0`).
        price_strike: f64,
        /// Call (`true`) vs Put (`false`).
        call: bool,
        /// Number of contracts (`> 0`).
        contracts: f64,
        /// Face notional per contract (`100_000.0`).
        contract_notional: f64,
        /// CTD deliverable bond issue date.
        bond_issue_date: Date,
        /// CTD deliverable bond maturity date.
        bond_maturity_date: Date,
        /// CTD deliverable bond annual coupon rate.
        bond_coupon_rate: f64,
        /// Exchange conversion factor (`> 0`).
        conversion_factor: f64,
        /// Black-76 futures price volatility (`0.065` = 6.5%).
        price_volatility: f64,
        /// American early exercise (`true` via CRR binomial tree) vs European Black-76 (`false`).
        #[serde(default = "default_true_interop")]
        is_american: bool,
        /// Binomial tree steps when `is_american = true` (`128` default).
        #[serde(default = "default_crr_steps")]
        tree_steps: usize,
        /// Eurex futures-style variation margining (`true`) vs CME upfront discounting (`false`).
        #[serde(default)]
        futures_margined: bool,
        /// Long (`true`) vs short (`false`).
        long: bool,
    },
    /// Offshore / Eurocurrency Money-Market FX Term Deposit (`FX02`).
    FxDeposit {
        /// Deposit currency (`"USD"`, `"EUR"`, `"GBP"`, `"JPY"`).
        currency: String,
        /// Optional explicit accrual start date (`None` = spot/valuation date).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_date: Option<Date>,
        /// Maturity tenor (`"3M"`, `"6M"`) or ISO maturity date.
        end_or_tenor: String,
        /// Principal notional (`> 0`).
        notional: f64,
        /// Simple annualised deposit rate (`None` = curve-implied par deposit rate).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rate: Option<f64>,
        /// Money-market day count (`Act360` or `Act365F`).
        day_count: DayCount,
        /// Cash placer / lender (`true`) vs borrower / taker (`false`).
        #[serde(default = "default_true_interop")]
        placer: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Fixed/Floating Non-Deliverable Interest-Rate / Cross-Currency Swap settled in quote currency (`NDS`, `FX02`).
    NonDeliverableSwap {
        /// Base/settlement currency pair (`"EURUSD"`, `"JPYUSD"`).
        pair: String,
        /// Base-currency rate convention (`"EUR.ESTR.OIS"`, `"JPY.TONA.OIS"`).
        base_ois_convention: String,
        /// Optional EMTA / WMR FX fixing index (`None` = standard pair fixing).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixing_index: Option<String>,
        /// Swap tenor (`"2Y"`, `"5Y"`).
        tenor: String,
        /// Non-deliverable base-currency notional (`> 0`).
        base_notional: f64,
        /// Fixed coupon rate (`None` = solve par NDS fixed rate).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed_rate: Option<f64>,
        /// Additive floating-leg spread (`0.0` default).
        #[serde(default)]
        floating_spread: f64,
        /// Pay fixed / receive floating (`true`) vs receive fixed (`false`).
        pay_fixed: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Principal-Protected Shark-Fin / Capped Participation / Reverse-Convertible Equity-Linked Note (`ELN`, `EQ06`).
    EquityLinkedNote {
        /// Underlying index or single stock (`"SPX"`, `"AAPL"`, `"NVDA"`).
        underlying: String,
        /// Principal face notional (`> 0`).
        notional: f64,
        /// Optional initial reference spot (`None` = current spot).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial_spot: Option<f64>,
        /// Maturity tenor (`"1Y"`, `"2Y"`) or ISO date.
        expiry_or_tenor: String,
        /// Guaranteed fixed coupon fraction paid at maturity (`>= 0`).
        fixed_coupon: f64,
        /// Upside call strike ratio (`1.0` = ATM).
        upside_strike_ratio: f64,
        /// Upside participation factor (`1.25` = 125%).
        participation: f64,
        /// Optional upside return cap (`Some(0.25)` = +25% shark-fin cap; `None` = uncapped).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        upside_cap_return: Option<f64>,
        /// Optional short downside put strike ratio (`None` = 100% principal protected; `Some(0.85)` = 85% reverse convertible).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        downside_put_strike_ratio: Option<f64>,
        /// Optional flat Black–Scholes volatility override (`None` = calibrated SSVI ATM vol or `0.20`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volatility_override: Option<f64>,
        /// Continuous dividend + borrow yield (`0.015` default).
        #[serde(default)]
        dividend_yield: f64,
        /// Optional Heston stochastic-volatility parameters `(v0, kappa, theta, xi, rho)` (`Some` uses COS Fourier Heston!).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        heston_params: Option<(f64, f64, f64, f64, f64)>,
        /// Optional COS Fourier series expansion terms (`128` default when Heston is active).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cos_terms: Option<usize>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Equity Accumulator / Decumulator with Guaranteed Periods, Double-Up Gearing & Smooth AD Barrier (`EQ06`).
    EquityAccumulator {
        /// Underlying index or single stock (`"AAPL"`, `"NVDA"`, `"SPX"`).
        underlying: String,
        /// Base shares accumulated per fixing period (`> 0`).
        shares_per_period: f64,
        /// Discounted accumulation strike price (`> 0`).
        accumulation_strike: f64,
        /// Up-and-out knock-out barrier price (`> accumulation_strike`).
        knock_out_barrier: f64,
        /// Downside leverage multiplier below strike (`2.0` standard double-up).
        downside_gearing: f64,
        /// Initial periods guaranteed regardless of knock-out (`0..=N`).
        guaranteed_periods: usize,
        /// Strictly ascending fixing times in years (`e.g. [0.0833, 0.1667, ..., 1.0]`).
        observation_times: Vec<f64>,
        /// Fuzzy barrier smoothing half-width in share price units for smooth AD Greeks.
        smoothing_half_width: f64,
        /// Optional flat volatility override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volatility_override: Option<f64>,
        /// Continuous dividend + borrow yield.
        #[serde(default)]
        dividend_yield: f64,
        /// Optional Heston parameters `(v0, kappa, theta, xi, rho)`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        heston_params: Option<(f64, f64, f64, f64, f64)>,
        /// Monte Carlo path count (`2048` default).
        #[serde(default = "default_mc_paths")]
        mc_paths: usize,
        /// Monte Carlo PRNG seed (`42` default).
        #[serde(default = "default_mc_seed")]
        mc_seed: u64,
        /// Investor long accumulation (`true`) vs dealer short (`false`).
        #[serde(default = "default_true_interop")]
        long: bool,
    },
    /// Single- or Double-Barrier Continuous/Discrete Equity Option (`EQ06`).
    EquityBarrierOption {
        /// Underlying index or single stock (`"SPX"`, `"AAPL"`, `"NVDA"`).
        underlying: String,
        /// Call (`true`) vs Put (`false`).
        call: bool,
        /// Option strike price (`> 0`).
        strike: f64,
        /// Share / notional multiplier (`> 0`).
        multiplier: f64,
        /// Expiry tenor (`"1Y"`) or ISO date.
        expiry_or_tenor: String,
        /// Up barrier (`true`) vs Down barrier (`false`).
        barrier_direction_up: bool,
        /// Knock-In (`true`) vs Knock-Out (`false`).
        barrier_knock_in: bool,
        /// Primary (or lower, when `upper_barrier_level` is set) barrier price (`> 0`).
        barrier_level: f64,
        /// Optional upper barrier price for double-barrier knock-in / knock-out options.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        upper_barrier_level: Option<f64>,
        /// Cash rebate paid on knock-out / un-triggered knock-in (`0.0` default).
        #[serde(default)]
        rebate: f64,
        /// Optional discrete observation count (`None` = continuous barrier; `Some(n)` = `n` equally spaced fixings).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        discrete_monitoring_count: Option<usize>,
        /// Optional flat volatility override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volatility_override: Option<f64>,
        /// Continuous dividend + borrow yield.
        #[serde(default)]
        dividend_yield: f64,
        /// Optional Heston parameters `(v0, kappa, theta, xi, rho)`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        heston_params: Option<(f64, f64, f64, f64, f64)>,
        /// Use Monte Carlo engine (`true`) vs Crank–Nicolson 1D PDE (`false`).
        #[serde(default)]
        use_mc: bool,
        /// 1D PDE spatial grid steps (`180` default).
        #[serde(default = "default_pde_space")]
        pde_space_steps: usize,
        /// 1D PDE time steps (`140` default).
        #[serde(default = "default_pde_time")]
        pde_time_steps: usize,
        /// Monte Carlo path count (`2048` default).
        #[serde(default = "default_mc_paths")]
        mc_paths: usize,
        /// Monte Carlo PRNG seed (`42` default).
        #[serde(default = "default_mc_seed")]
        mc_seed: u64,
        /// Long (`true`) vs short (`false`).
        #[serde(default = "default_true_interop")]
        long: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Forward-Starting Ratchet / Napoleon Equity Cliquet Option (`EQ06`).
    EquityCliquet {
        /// Underlying index or single stock (`"SPX"`, `"HSI"`).
        underlying: String,
        /// Principal notional (`> 0`).
        notional: f64,
        /// Strictly ascending reset times in years (`e.g. [0.25, 0.50, 0.75, 1.00]`).
        reset_times: Vec<f64>,
        /// Periodic local return floor (`e.g. -0.05` or `0.0`).
        local_floor: f64,
        /// Periodic local return cap (`e.g. 0.04`).
        local_cap: f64,
        /// Cumulative global payoff floor (`0.0` standard).
        global_floor: f64,
        /// Optional cumulative global payoff cap.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        global_cap: Option<f64>,
        /// Fixed base coupon (`0.0` for ratchet cliquet; `0.08` for Napoleon cliquet).
        #[serde(default)]
        base_coupon: f64,
        /// Optional flat volatility override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volatility_override: Option<f64>,
        /// Continuous dividend + borrow yield.
        #[serde(default)]
        dividend_yield: f64,
        /// Optional Heston parameters `(v0, kappa, theta, xi, rho)` exposing forward-smile sensitivity!
        #[serde(default, skip_serializing_if = "Option::is_none")]
        heston_params: Option<(f64, f64, f64, f64, f64)>,
        /// Monte Carlo path count (`2048` default).
        #[serde(default = "default_mc_paths")]
        mc_paths: usize,
        /// Sub-steps per reset period (`12` default).
        #[serde(default = "default_cliquet_steps")]
        steps_per_period: usize,
        /// Monte Carlo PRNG seed (`42` default).
        #[serde(default = "default_mc_seed")]
        mc_seed: u64,
        /// Long (`true`) vs short (`false`).
        #[serde(default = "default_true_interop")]
        long: bool,
    },
    /// Listed European or American Option on Commodity Futures (`NYMEX LO/LN`, `ICE BRN`, `CM04`).
    CommodityFutureOption {
        /// Commodity benchmark index (`"WTI"`, `"BRENT"`, `"HENRY_HUB"`, `"GOLD"`).
        index: String,
        /// Optional listed option contract convention (`"NYMEX.LO.OPT"`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        option_contract_id: Option<String>,
        /// Delivery contract month (`"M27"`, `"Z27"`).
        contract_month: String,
        /// Option strike in commodity price units (`> 0`).
        strike: f64,
        /// Call (`true`) vs Put (`false`).
        call: bool,
        /// Number of option contracts (`> 0`).
        contracts: f64,
        /// Optional lot size per contract (`1000.0` bbl default when `option_contract_id` is omitted).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lot_size_override: Option<f64>,
        /// Black-76 implied futures volatility (`> 0`).
        volatility: f64,
        /// American early exercise (`true`) vs European Black-76 (`false`).
        #[serde(default)]
        is_american: bool,
        /// Use recombining tree (`true`) vs 1D Crank–Nicolson PDE (`false`) when `is_american = true`.
        #[serde(default)]
        use_tree: bool,
        /// Recombining tree steps (`160` default).
        #[serde(default = "default_crr_steps")]
        tree_steps: usize,
        /// Long (`true`) vs short (`false`).
        long: bool,
    },
    /// Zero-Cost Producer/Consumer Commodity Collar or 3-Way Seagull Producer Hedge (`CM06`).
    CommodityCollar {
        /// Commodity benchmark index (`"WTI"`, `"BRENT"`, `"HENRY_HUB"`).
        index: String,
        /// Delivery contract month (`"Z27"`).
        contract_month: String,
        /// Physical hedged volume in index units (`> 0`).
        quantity: f64,
        /// Primary put floor strike (`> 0`).
        put_strike: f64,
        /// Call ceiling strike (`None` = solve exact zero-cost ceiling call strike!).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        call_strike: Option<f64>,
        /// Optional sub-floor short put strike (`Some(k_sub)` with `k_sub < put_strike` creates a 3-Way Producer Seagull!).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sub_put_strike: Option<f64>,
        /// Put floor Black-76 volatility (`> 0`).
        vol_put: f64,
        /// Call ceiling Black-76 volatility (`> 0`).
        vol_call: f64,
        /// Optional sub-put wing Black-76 volatility (`None` = `vol_put + 0.03`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vol_sub_put: Option<f64>,
        /// Producer hedge = long put / short call (`true`) vs consumer hedge = long call / short put (`false`).
        #[serde(default = "default_true_interop")]
        producer_hedge: bool,
    },
    /// Consumer or Producer Commodity Accumulator / Decumulator with Smooth AD Barrier (`CM06`).
    CommodityAccumulator {
        /// Commodity benchmark index (`"WTI"`, `"BRENT"`, `"HENRY_HUB"`).
        index: String,
        /// Reference contract month (`"Z27"`).
        contract_month: String,
        /// Consumer buy accumulator (`true`) vs producer sell decumulator (`false`).
        is_consumer_buy: bool,
        /// Accumulation strike price (`> 0`).
        strike: f64,
        /// Knock-out barrier (`> strike` for consumer, `< strike` for producer).
        knock_out_barrier: f64,
        /// Base physical volume per fixing period (`> 0`).
        base_quantity_per_period: f64,
        /// Gearing multiplier when price moves against client (`2.0` standard).
        gearing_ratio: f64,
        /// Strictly ascending fixing times in years (`[0.0833, ..., 1.0]`).
        fixing_times: Vec<f64>,
        /// Black-76 volatility (`> 0`).
        volatility: f64,
        /// Smooth AD barrier half-width (`0.25` price units default).
        #[serde(default = "default_cmd_smooth")]
        smoothing_half_width: f64,
        /// Monte Carlo path count (`2048` default).
        #[serde(default = "default_mc_paths")]
        mc_paths: usize,
        /// Monte Carlo PRNG seed (`42` default).
        #[serde(default = "default_mc_seed")]
        mc_seed: u64,
    },
    /// Cross-Currency Quanto Equity / Index Forward settled at a fixed domestic multiplier (`HY02`).
    QuantoForward {
        /// Foreign asset index or stock (`"NKY"`, `"SX5E"`, `"HSI"`, `"SPX"`).
        underlying: String,
        /// FX pair `"FORDOM"` (`BASE = FOR`, `QUOTE = DOM`, e.g. `"EURUSD"`, `"JPYUSD"`).
        fx_pair: String,
        /// Maturity tenor (`"1Y"`) or ISO date.
        expiry_or_tenor: String,
        /// Contracted strike in foreign asset units (`None` = solve fair quanto-adjusted forward!).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strike_foreign: Option<f64>,
        /// Fixed domestic currency conversion multiplier (`> 0`).
        quanto_multiplier: f64,
        /// Foreign asset volatility (`> 0`).
        sigma_asset: f64,
        /// FX (`DOM/FOR`) volatility (`>= 0`).
        sigma_fx: f64,
        /// Correlation $\rho_{SX} \in (-1, 1)$ between foreign asset and FX rate.
        rho_asset_fx: f64,
        /// Continuous foreign asset dividend yield.
        #[serde(default)]
        dividend_yield: f64,
        /// Long (`true`) vs short (`false`).
        #[serde(default = "default_true_interop")]
        long: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Contingent Credit Default Swap (`CCDS`) on Stochastic Swap/FX MTM with Wrong-Way Risk (`HY03`).
    ContingentCds {
        /// Optional calibrated counterparty survival curve key (`"ACME.SNRFOR.USD.XR14"`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        credit_id: Option<String>,
        /// Settlement currency (`"USD"`, `"EUR"`).
        currency: String,
        /// Reference derivative notional (`> 0`).
        notional: f64,
        /// Initial reference derivative mark-to-market (`0.0` for at-market swap).
        initial_mtm: f64,
        /// Annualised normal MTM volatility per unit notional (`0.045` = 4.5%/yr).
        mtm_normal_vol: f64,
        /// Baseline counterparty hazard intensity (`0.0150` = 150bp when `credit_id` is omitted).
        base_hazard: f64,
        /// Ornstein–Uhlenbeck log-hazard volatility (`0.45`).
        hazard_vol: f64,
        /// Exposure–hazard correlation $\rho \in (-1, 1)$ (`> 0` = Wrong-Way Risk).
        rho_exposure_hazard: f64,
        /// Counterparty recovery rate in `[0, 1)`.
        recovery_rate: f64,
        /// Protection horizon in years (`> 0`).
        maturity_years: f64,
        /// Simulation time steps (`40` default).
        #[serde(default = "default_ccds_steps")]
        mc_steps: usize,
        /// Simulation path count (`2048` default).
        #[serde(default = "default_mc_paths")]
        mc_paths: usize,
        /// Simulation PRNG seed (`42` default).
        #[serde(default = "default_mc_seed")]
        mc_seed: u64,
        /// Protection buyer (`true`) vs seller (`false`).
        #[serde(default = "default_true_interop")]
        protection_buyer: bool,
    },
}

fn default_true_interop() -> bool {
    true
}

fn default_one_f64() -> f64 {
    1.0
}

fn default_crr_steps() -> usize {
    128
}

fn default_pde_space() -> usize {
    180
}

fn default_pde_time() -> usize {
    140
}

fn default_mc_paths() -> usize {
    2048
}

fn default_mc_seed() -> u64 {
    42
}

fn default_cliquet_steps() -> usize {
    12
}

fn default_cmd_smooth() -> f64 {
    0.25
}

fn default_ccds_steps() -> usize {
    40
}

/// Versioned single-trade portability envelope (`schema/trade-envelope.schema.json`, `AN02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TradeEnvelope {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Unique trade identifier.
    pub trade_id: String,
    /// Position quantity multiplier (`1.0` default).
    pub quantity: f64,
    /// Optional explicit reporting-currency conversion pair (`"EUR/USD"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversion_pair: Option<String>,
    /// Desk, strategy, counterparty, and CSA tags.
    #[serde(default)]
    pub metadata: TradeMetadataSpec,
    /// Optional deal-level curve routing (`mono_curve`, `bi_curve`, `multi_curve_csa`, `custom_curves`) and treasury funding policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valuation_policy: Option<crate::policy::ValuationPolicySpec>,
    /// Optional deal-level convention, schedule, amortization, fixing, and equity dividend/repo overrides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub convention_overrides: Option<crate::policy::ConventionOverridesSpec>,
    /// Economic product payload.
    pub payload: TradePayloadSpec,
}

impl TradeEnvelope {
    /// Creates a version-1 [`TradeEnvelope`] with unit quantity and default routing.
    pub fn new(trade_id: impl Into<String>, payload: TradePayloadSpec) -> Self {
        Self {
            schema_version: TRADE_ENVELOPE_SCHEMA_VERSION,
            trade_id: trade_id.into(),
            quantity: 1.0,
            conversion_pair: None,
            metadata: TradeMetadataSpec::default(),
            valuation_policy: None,
            convention_overrides: None,
            payload,
        }
    }
    /// Serializes this [`TradeEnvelope`] to pretty-printed JSON.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if serialization fails.
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self).map_err(|e| {
            let mut r = ValidationReport::new();
            r.push("trade_envelope", e.to_string());
            Error::Validation(r)
        })
    }

    /// Exports a convention-backed [`Trade`] into a portable [`TradeEnvelope`].
    ///
    /// Type-erased `Trade::from_instrument` custom closures cannot be serialized without a
    /// [`StructuredTemplate`] and return [`Error::Validation`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if `trade` wraps an opaque custom Rust closure.
    pub fn from_trade(trade: &Trade) -> Result<Self> {
        let payload = match trade.kind() {
            TradeKind::Ois {
                convention,
                tenor,
                notional,
                fixed_rate,
                pay_fixed,
                trade_date,
                clearing_profile,
            } => TradePayloadSpec::Ois {
                convention: convention.clone(),
                tenor: tenor.clone(),
                notional: *notional,
                fixed_rate: *fixed_rate,
                pay_fixed: *pay_fixed,
                trade_date: *trade_date,
                clearing_profile: clearing_profile.clone(),
            },
            TradeKind::Fra {
                convention,
                start_tenor,
                length_tenor,
                notional,
                fixed_rate,
                trade_date,
            } => TradePayloadSpec::Fra {
                convention: convention.clone(),
                start_tenor: start_tenor.clone(),
                length_tenor: length_tenor.clone(),
                notional: *notional,
                fixed_rate: *fixed_rate,
                trade_date: *trade_date,
            },
            TradeKind::FixedBond {
                currency,
                issue_date,
                maturity_date,
                coupon_rate,
                notional,
                frequency,
                day_count,
            } => TradePayloadSpec::FixedBond {
                currency: currency.clone(),
                issue_date: *issue_date,
                maturity_date: *maturity_date,
                coupon_rate: *coupon_rate,
                notional: *notional,
                frequency: *frequency,
                day_count: *day_count,
            },
            TradeKind::FxForward {
                pair,
                settlement_or_tenor,
                base_notional,
                fixed_forward,
                trade_date,
            } => TradePayloadSpec::FxForward {
                pair: pair.clone(),
                settlement_or_tenor: settlement_or_tenor.clone(),
                base_notional: *base_notional,
                fixed_forward: *fixed_forward,
                trade_date: *trade_date,
            },
            TradeKind::FxSwap {
                pair,
                near_tenor,
                far_tenor,
                base_notional,
                near_rate,
                far_rate,
                trade_date,
            } => TradePayloadSpec::FxSwap {
                pair: pair.clone(),
                near_tenor: near_tenor.clone(),
                far_tenor: far_tenor.clone(),
                base_notional: *base_notional,
                near_rate: *near_rate,
                far_rate: *far_rate,
                trade_date: *trade_date,
            },
            TradeKind::CrossCurrencySwap {
                base_ois_convention,
                quote_ois_convention,
                tenor,
                base_notional,
                base_spread,
                initial_fx_rate,
                pay_base,
                clearing_profile,
                trade_date,
            } => TradePayloadSpec::CrossCurrencySwap {
                base_ois_convention: base_ois_convention.clone(),
                quote_ois_convention: quote_ois_convention.clone(),
                tenor: tenor.clone(),
                base_notional: *base_notional,
                base_spread: *base_spread,
                initial_fx_rate: *initial_fx_rate,
                pay_base: *pay_base,
                clearing_profile: clearing_profile.clone(),
                trade_date: *trade_date,
            },
            TradeKind::StandardCds {
                credit_id,
                maturity_or_tenor,
                notional,
                coupon,
                recovery_rate,
                protection_buyer,
                trade_date,
            } => TradePayloadSpec::StandardCds {
                credit_id: credit_id.clone(),
                maturity_or_tenor: maturity_or_tenor.clone(),
                notional: *notional,
                coupon: *coupon,
                recovery_rate: *recovery_rate,
                protection_buyer: *protection_buyer,
                trade_date: *trade_date,
            },
            TradeKind::Swaption {
                convention,
                expiry_tenor,
                swap_tenor,
                notional,
                strike,
                payer,
                long,
                settlement,
                trade_date,
            } => TradePayloadSpec::Swaption {
                convention: convention.clone(),
                expiry_tenor: expiry_tenor.clone(),
                swap_tenor: swap_tenor.clone(),
                notional: *notional,
                strike: *strike,
                payer: *payer,
                long: *long,
                settlement: *settlement,
                trade_date: *trade_date,
            },
            TradeKind::FxOption {
                pair,
                expiry_or_tenor,
                strike,
                base_notional,
                call,
                settlement_currency,
                volatility,
                trade_date,
            } => TradePayloadSpec::FxOption {
                pair: pair.clone(),
                expiry_or_tenor: expiry_or_tenor.clone(),
                strike: *strike,
                base_notional: *base_notional,
                call: *call,
                settlement_currency: settlement_currency.clone(),
                volatility: *volatility,
                trade_date: *trade_date,
            },
            TradeKind::IndexForward {
                index,
                expiry_or_tenor,
                strike,
                multiplier,
                long,
                settlement_date,
                trade_date,
            } => TradePayloadSpec::IndexForward {
                index: index.clone(),
                expiry_or_tenor: expiry_or_tenor.clone(),
                strike: *strike,
                multiplier: *multiplier,
                long: *long,
                settlement_date: *settlement_date,
                trade_date: *trade_date,
            },
            TradeKind::IndexFuture {
                contract_id,
                expiry_or_month,
                quoted_price,
                contracts,
                long,
                trade_date,
            } => TradePayloadSpec::IndexFuture {
                contract_id: contract_id.clone(),
                expiry_or_month: expiry_or_month.clone(),
                quoted_price: *quoted_price,
                contracts: *contracts,
                long: *long,
                trade_date: *trade_date,
            },
            TradeKind::IndexOption {
                contract_id,
                expiry_or_month,
                strike,
                call,
                contracts,
                long,
                volatility,
                trade_date,
            } => TradePayloadSpec::IndexOption {
                contract_id: contract_id.clone(),
                expiry_or_month: expiry_or_month.clone(),
                strike: *strike,
                call: *call,
                contracts: *contracts,
                long: *long,
                volatility: *volatility,
                trade_date: *trade_date,
            },
            TradeKind::Custom {
                structured: Some(boxed),
                ..
            } => TradePayloadSpec::Structured {
                template: Box::new(boxed.0.clone()),
                models: boxed.1.clone(),
            },
            TradeKind::Deposit {
                convention,
                tenor,
                notional,
                rate,
                trade_date,
            } => TradePayloadSpec::Deposit {
                convention: convention.clone(),
                tenor: tenor.clone(),
                notional: *notional,
                rate: *rate,
                trade_date: *trade_date,
            },
            TradeKind::Bill {
                currency,
                settlement_date,
                maturity_date,
                notional,
                day_count,
            } => TradePayloadSpec::Bill {
                currency: currency.clone(),
                settlement_date: *settlement_date,
                maturity_date: *maturity_date,
                notional: *notional,
                day_count: *day_count,
            },
            TradeKind::Frn {
                convention,
                issue_date,
                maturity_date,
                quoted_margin,
                notional,
                frequency,
            } => TradePayloadSpec::Frn {
                convention: convention.clone(),
                issue_date: *issue_date,
                maturity_date: *maturity_date,
                quoted_margin: *quoted_margin,
                notional: *notional,
                frequency: *frequency,
            },
            TradeKind::RiskyBond {
                credit_id,
                issue_date,
                maturity_date,
                coupon_rate,
                notional,
                recovery_rate,
            } => TradePayloadSpec::RiskyBond {
                credit_id: credit_id.clone(),
                issue_date: *issue_date,
                maturity_date: *maturity_date,
                coupon_rate: *coupon_rate,
                notional: *notional,
                recovery_rate: *recovery_rate,
            },
            TradeKind::CapFloor {
                convention,
                tenor,
                notional,
                kind,
                long,
                trade_date,
            } => {
                let (cap_strike, floor_strike) = match kind {
                    CapFloorKind::Cap { strike } => (Some(*strike), None),
                    CapFloorKind::Floor { strike } => (None, Some(*strike)),
                    CapFloorKind::Collar {
                        cap_strike,
                        floor_strike,
                    } => (Some(*cap_strike), Some(*floor_strike)),
                };
                TradePayloadSpec::CapFloor {
                    convention: convention.clone(),
                    tenor: tenor.clone(),
                    notional: *notional,
                    cap_strike,
                    floor_strike,
                    long: *long,
                    trade_date: *trade_date,
                }
            }
            TradeKind::CmsSwap {
                convention,
                swap_tenor,
                cms_swap_tenor,
                notional,
                fixed_rate,
                pay_cms,
                replication,
                trade_date,
            } => TradePayloadSpec::CmsSwap {
                convention: convention.clone(),
                swap_tenor: swap_tenor.clone(),
                cms_swap_tenor: cms_swap_tenor.clone(),
                notional: *notional,
                fixed_rate: *fixed_rate,
                pay_cms: *pay_cms,
                replication: if *replication == CmsReplicationConfig::default() {
                    None
                } else {
                    Some(*replication)
                },
                trade_date: *trade_date,
            },
            TradeKind::FxDigital {
                pair,
                expiry_or_tenor,
                strike,
                payout,
                call,
                payoff,
                replication,
                settlement_currency,
                volatility,
                trade_date,
            } => TradePayloadSpec::FxDigital {
                pair: pair.clone(),
                expiry_or_tenor: expiry_or_tenor.clone(),
                strike: *strike,
                payout: *payout,
                call: *call,
                cash_or_nothing: matches!(payoff, FxDigitalPayoff::DomesticCashOrNothing),
                call_spread_width: match replication {
                    DigitalReplication::Analytic => None,
                    DigitalReplication::CallSpread {
                        relative_half_width,
                    } => Some(*relative_half_width * 2.0),
                },
                settlement_currency: settlement_currency.clone(),
                volatility: *volatility,
                trade_date: *trade_date,
            },
            TradeKind::EnvelopePayload(spec) => (**spec).clone(),
            _ => {
                let mut r = ValidationReport::new();
                r.push(
                    "trade.kind",
                    format!(
                        "trade {:?} uses an unserializable custom or specialised TradeKind; use TradePayloadSpec::Structured for custom payoffs",
                        trade.id()
                    ),
                );
                return Err(Error::Validation(r));
            }
        };

        Ok(Self {
            schema_version: TRADE_ENVELOPE_SCHEMA_VERSION,
            trade_id: trade.id().to_owned(),
            quantity: trade.quantity(),
            conversion_pair: trade
                .conversion()
                .map(|p| format!("{}/{}", p.base, p.quote)),
            metadata: TradeMetadataSpec::from(trade.metadata()),
            valuation_policy: trade.valuation_policy().cloned(),
            convention_overrides: trade.convention_overrides().cloned(),
            payload,
        })
    }

    /// Validates schema version and converts this [`TradeEnvelope`] into an immutable [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if `schema_version != 1`, `trade_id` is empty, `quantity` is
    /// non-finite, or payload validation fails.
    pub fn into_trade(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if self.schema_version != TRADE_ENVELOPE_SCHEMA_VERSION {
            report.push(
                "schema_version",
                format!(
                    "unsupported TradeEnvelope schema_version {} (expected {})",
                    self.schema_version, TRADE_ENVELOPE_SCHEMA_VERSION
                ),
            );
        }
        if self.trade_id.trim().is_empty() {
            report.push("trade_id", "trade_id cannot be empty");
        }
        if !self.quantity.is_finite() {
            report.push("quantity", "quantity must be finite");
        }
        let conv = match &self.conversion_pair {
            Some(s) => match crate::conventions::parse_currency_pair(s) {
                Ok(p) => Some(p),
                Err(msg) => {
                    report.push("conversion_pair", msg);
                    None
                }
            },
            None => None,
        };
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }

        let meta = TradeMetadata::from(self.metadata);
        let id = self.trade_id;
        let qty = self.quantity;
        let val_policy = self.valuation_policy;
        let conv_overrides = self.convention_overrides;

        match self.payload {
            TradePayloadSpec::Structured { template, models } => {
                let built = Trade::structured(*template, models)?.build()?;
                Ok(Trade::from_parts(
                    id,
                    qty,
                    conv,
                    Vec::new(),
                    meta,
                    built.kind().clone(),
                )
                .with_optional_policy_and_overrides(val_policy, conv_overrides))
            }
            other => {
                let kind = match other {
                    TradePayloadSpec::Ois {
                        convention,
                        tenor,
                        notional,
                        fixed_rate,
                        pay_fixed,
                        trade_date,
                        clearing_profile,
                    } => TradeKind::Ois {
                        convention,
                        tenor,
                        notional,
                        fixed_rate,
                        pay_fixed,
                        trade_date,
                        clearing_profile,
                    },
                    TradePayloadSpec::Fra {
                        convention,
                        start_tenor,
                        length_tenor,
                        notional,
                        fixed_rate,
                        trade_date,
                    } => TradeKind::Fra {
                        convention,
                        start_tenor,
                        length_tenor,
                        notional,
                        fixed_rate,
                        trade_date,
                    },
                    TradePayloadSpec::FixedBond {
                        currency,
                        issue_date,
                        maturity_date,
                        coupon_rate,
                        notional,
                        frequency,
                        day_count,
                    } => TradeKind::FixedBond {
                        currency,
                        issue_date,
                        maturity_date,
                        coupon_rate,
                        notional,
                        frequency,
                        day_count,
                    },
                    TradePayloadSpec::FxForward {
                        pair,
                        settlement_or_tenor,
                        base_notional,
                        fixed_forward,
                        trade_date,
                    } => TradeKind::FxForward {
                        pair,
                        settlement_or_tenor,
                        base_notional,
                        fixed_forward,
                        trade_date,
                    },
                    TradePayloadSpec::FxSwap {
                        pair,
                        near_tenor,
                        far_tenor,
                        base_notional,
                        near_rate,
                        far_rate,
                        trade_date,
                    } => TradeKind::FxSwap {
                        pair,
                        near_tenor,
                        far_tenor,
                        base_notional,
                        near_rate,
                        far_rate,
                        trade_date,
                    },
                    TradePayloadSpec::CrossCurrencySwap {
                        base_ois_convention,
                        quote_ois_convention,
                        tenor,
                        base_notional,
                        base_spread,
                        initial_fx_rate,
                        pay_base,
                        clearing_profile,
                        trade_date,
                    } => TradeKind::CrossCurrencySwap {
                        base_ois_convention,
                        quote_ois_convention,
                        tenor,
                        base_notional,
                        base_spread,
                        initial_fx_rate,
                        pay_base,
                        clearing_profile,
                        trade_date,
                    },
                    TradePayloadSpec::StandardCds {
                        credit_id,
                        maturity_or_tenor,
                        notional,
                        coupon,
                        recovery_rate,
                        protection_buyer,
                        trade_date,
                    } => TradeKind::StandardCds {
                        credit_id,
                        maturity_or_tenor,
                        notional,
                        coupon,
                        recovery_rate,
                        protection_buyer,
                        trade_date,
                    },
                    TradePayloadSpec::Swaption {
                        convention,
                        expiry_tenor,
                        swap_tenor,
                        notional,
                        strike,
                        payer,
                        long,
                        settlement,
                        trade_date,
                    } => TradeKind::Swaption {
                        convention,
                        expiry_tenor,
                        swap_tenor,
                        notional,
                        strike,
                        payer,
                        long,
                        settlement,
                        trade_date,
                    },
                    TradePayloadSpec::FxOption {
                        pair,
                        expiry_or_tenor,
                        strike,
                        base_notional,
                        call,
                        settlement_currency,
                        volatility,
                        trade_date,
                    } => TradeKind::FxOption {
                        pair,
                        expiry_or_tenor,
                        strike,
                        base_notional,
                        call,
                        settlement_currency,
                        volatility,
                        trade_date,
                    },
                    TradePayloadSpec::IndexForward {
                        index,
                        expiry_or_tenor,
                        strike,
                        multiplier,
                        long,
                        settlement_date,
                        trade_date,
                    } => TradeKind::IndexForward {
                        index,
                        expiry_or_tenor,
                        strike,
                        multiplier,
                        long,
                        settlement_date,
                        trade_date,
                    },
                    TradePayloadSpec::IndexFuture {
                        contract_id,
                        expiry_or_month,
                        quoted_price,
                        contracts,
                        long,
                        trade_date,
                    } => TradeKind::IndexFuture {
                        contract_id,
                        expiry_or_month,
                        quoted_price,
                        contracts,
                        long,
                        trade_date,
                    },
                    TradePayloadSpec::IndexOption {
                        contract_id,
                        expiry_or_month,
                        strike,
                        call,
                        contracts,
                        long,
                        volatility,
                        trade_date,
                    } => TradeKind::IndexOption {
                        contract_id,
                        expiry_or_month,
                        strike,
                        call,
                        contracts,
                        long,
                        volatility,
                        trade_date,
                    },
                    TradePayloadSpec::Deposit {
                        convention,
                        tenor,
                        notional,
                        rate,
                        trade_date,
                    } => TradeKind::Deposit {
                        convention,
                        tenor,
                        notional,
                        rate,
                        trade_date,
                    },
                    TradePayloadSpec::Bill {
                        currency,
                        settlement_date,
                        maturity_date,
                        notional,
                        day_count,
                    } => TradeKind::Bill {
                        currency,
                        settlement_date,
                        maturity_date,
                        notional,
                        day_count,
                    },
                    TradePayloadSpec::Frn {
                        convention,
                        issue_date,
                        maturity_date,
                        quoted_margin,
                        notional,
                        frequency,
                    } => TradeKind::Frn {
                        convention,
                        issue_date,
                        maturity_date,
                        quoted_margin,
                        notional,
                        frequency,
                    },
                    TradePayloadSpec::RiskyBond {
                        credit_id,
                        issue_date,
                        maturity_date,
                        coupon_rate,
                        notional,
                        recovery_rate,
                    } => TradeKind::RiskyBond {
                        credit_id,
                        issue_date,
                        maturity_date,
                        coupon_rate,
                        notional,
                        recovery_rate,
                    },
                    TradePayloadSpec::CapFloor {
                        convention,
                        tenor,
                        notional,
                        cap_strike,
                        floor_strike,
                        long,
                        trade_date,
                    } => {
                        let kind = match (cap_strike, floor_strike) {
                            (Some(cap), Some(floor)) => CapFloorKind::Collar {
                                cap_strike: cap,
                                floor_strike: floor,
                            },
                            (Some(cap), None) => CapFloorKind::Cap { strike: cap },
                            (None, Some(floor)) => CapFloorKind::Floor { strike: floor },
                            (None, None) => {
                                let mut r = ValidationReport::new();
                                r.push(
                                    "payload.cap_floor",
                                    "cap_floor requires cap_strike and/or floor_strike",
                                );
                                return Err(Error::Validation(r));
                            }
                        };
                        TradeKind::CapFloor {
                            convention,
                            tenor,
                            notional,
                            kind,
                            long,
                            trade_date,
                        }
                    }
                    TradePayloadSpec::CmsSwap {
                        convention,
                        swap_tenor,
                        cms_swap_tenor,
                        notional,
                        fixed_rate,
                        pay_cms,
                        replication,
                        trade_date,
                    } => TradeKind::CmsSwap {
                        convention,
                        swap_tenor,
                        cms_swap_tenor,
                        notional,
                        fixed_rate,
                        pay_cms,
                        replication: replication.unwrap_or_default(),
                        trade_date,
                    },
                    TradePayloadSpec::FxDigital {
                        pair,
                        expiry_or_tenor,
                        strike,
                        payout,
                        call,
                        cash_or_nothing,
                        call_spread_width,
                        settlement_currency,
                        volatility,
                        trade_date,
                    } => TradeKind::FxDigital {
                        pair,
                        expiry_or_tenor,
                        strike,
                        payout,
                        call,
                        payoff: if cash_or_nothing {
                            FxDigitalPayoff::DomesticCashOrNothing
                        } else {
                            FxDigitalPayoff::ForeignCashOrNothing
                        },
                        replication: match call_spread_width {
                            Some(w) if w > 0.0 => DigitalReplication::CallSpread {
                                relative_half_width: w * 0.5,
                            },
                            _ => DigitalReplication::Analytic,
                        },
                        settlement_currency,
                        volatility,
                        trade_date,
                    },
                    TradePayloadSpec::Structured { .. } => {
                        return Err(Error::Validation(ValidationReport::new()));
                    }
                    specialized => {
                        crate::specialized::validate_payload_static(&specialized)?;
                        TradeKind::EnvelopePayload(Box::new(specialized))
                    }
                };
                Ok(Trade::from_parts(id, qty, conv, Vec::new(), meta, kind)
                    .with_optional_policy_and_overrides(val_policy, conv_overrides))
            }
        }
    }
}

/// Versioned multi-trade [`Book`] envelope (`AN02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BookEnvelope {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Ordered trade envelopes.
    pub trades: Vec<TradeEnvelope>,
}

/// Exports a single [`Trade`] to pretty-printed versioned [`TradeEnvelope`] JSON (`AN02`).
///
/// # Errors
///
/// Propagates validation or serialization errors.
pub fn export_trade_json(trade: &Trade) -> Result<String> {
    let env = TradeEnvelope::from_trade(trade)?;
    serde_json::to_string_pretty(&env).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("trade_envelope", e.to_string());
        Error::Validation(r)
    })
}

/// Imports and validates a single [`Trade`] from [`TradeEnvelope`] JSON (`AN02`).
///
/// # Errors
///
/// Returns [`Error::Validation`] on malformed JSON, unsupported schema version, or invalid fields.
pub fn import_trade_json(json: &str) -> Result<Trade> {
    let env: TradeEnvelope = serde_json::from_str(json).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("trade_envelope", e.to_string());
        Error::Validation(r)
    })?;
    env.into_trade()
}

/// Exports an entire [`Book`] to pretty-printed versioned [`BookEnvelope`] JSON (`AN02`).
///
/// # Errors
///
/// Propagates trade export errors.
pub fn export_book_json(book: &Book) -> Result<String> {
    let mut trades = Vec::with_capacity(book.len());
    for t in book.trades() {
        trades.push(TradeEnvelope::from_trade(t)?);
    }
    let env = BookEnvelope {
        schema_version: TRADE_ENVELOPE_SCHEMA_VERSION,
        trades,
    };
    serde_json::to_string_pretty(&env).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("book_envelope", e.to_string());
        Error::Validation(r)
    })
}

/// Imports and validates an entire [`Book`] from [`BookEnvelope`] JSON (`AN02`).
///
/// # Errors
///
/// Returns [`Error::Validation`] on malformed JSON, schema mismatch, or duplicate trade IDs.
pub fn import_book_json(json: &str) -> Result<Book> {
    let env: BookEnvelope = serde_json::from_str(json).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("book_envelope", e.to_string());
        Error::Validation(r)
    })?;
    if env.schema_version != TRADE_ENVELOPE_SCHEMA_VERSION {
        let mut r = ValidationReport::new();
        r.push(
            "schema_version",
            format!(
                "unsupported BookEnvelope schema_version {} (expected {})",
                env.schema_version, TRADE_ENVELOPE_SCHEMA_VERSION
            ),
        );
        return Err(Error::Validation(r));
    }
    let mut out = Vec::with_capacity(env.trades.len());
    for te in env.trades {
        out.push(te.into_trade()?);
    }
    Book::new(out)
}

// ---------------------------------------------------------------------------
// ISDA / FINOS Common Domain Model (`CDM`) JSON Subset Importer (`AN02`)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CdmTradeDocument {
    trade_id: String,
    #[serde(default)]
    trade_date: Option<Date>,
    #[serde(default)]
    counterparty: Option<String>,
    payout: CdmPayoutSpec,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "payoutType", rename_all = "camelCase")]
enum CdmPayoutSpec {
    #[serde(rename_all = "camelCase")]
    InterestRateSwap {
        convention: String,
        tenor: String,
        notional: f64,
        fixed_rate: f64,
        pay_fixed: bool,
    },
    #[serde(rename_all = "camelCase")]
    CrossCurrencySwap {
        base_ois_convention: String,
        quote_ois_convention: String,
        tenor: String,
        base_notional: f64,
        base_spread: f64,
        pay_base: bool,
    },
    #[serde(rename_all = "camelCase")]
    FxForward {
        pair: String,
        settlement_or_tenor: String,
        base_notional: f64,
        forward_rate: f64,
    },
    #[serde(rename_all = "camelCase")]
    CreditDefaultSwap {
        credit_id: String,
        maturity_or_tenor: String,
        notional: f64,
        running_coupon: f64,
        #[serde(default = "default_cds_recovery")]
        recovery_rate: f64,
        protection_buyer: bool,
    },
}

fn default_cds_recovery() -> f64 {
    0.40
}

/// Imports a validated [`Trade`] from an ISDA / FINOS Common Domain Model (`CDM`) JSON subset
/// document (`AN02`), covering `interestRateSwap`, `crossCurrencySwap`, `fxForward`, and
/// `creditDefaultSwap` payouts with zero external I/O or booking side-effects.
///
/// # Errors
///
/// Returns [`Error::Validation`] on malformed JSON, empty `tradeId`, non-positive notionals, or
/// unsupported payout structures.
pub fn import_cdm_trade_json(cdm_json: &str) -> Result<Trade> {
    if cdm_json.len() > 1_048_576 {
        let mut r = ValidationReport::new();
        r.push("cdm_json", "CDM JSON payload exceeds 1 MiB safety limit");
        return Err(Error::Validation(r));
    }
    let doc: CdmTradeDocument = serde_json::from_str(cdm_json).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("cdm_json", e.to_string());
        Error::Validation(r)
    })?;

    if doc.trade_id.trim().is_empty() {
        let mut r = ValidationReport::new();
        r.push("tradeId", "CDM tradeId cannot be empty");
        return Err(Error::Validation(r));
    }

    let meta = TradeMetadataSpec {
        desk: None,
        strategy: None,
        counterparty: doc.counterparty,
        csa: None,
    };

    let payload = match doc.payout {
        CdmPayoutSpec::InterestRateSwap {
            convention,
            tenor,
            notional,
            fixed_rate,
            pay_fixed,
        } => {
            if !notional.is_finite() || notional <= 0.0 || !fixed_rate.is_finite() {
                let mut r = ValidationReport::new();
                r.push(
                    "payout",
                    "IRS notional must be positive and fixedRate finite",
                );
                return Err(Error::Validation(r));
            }
            TradePayloadSpec::Ois {
                convention,
                tenor,
                notional,
                fixed_rate: Some(fixed_rate),
                pay_fixed,
                trade_date: doc.trade_date,
                clearing_profile: None,
            }
        }
        CdmPayoutSpec::CrossCurrencySwap {
            base_ois_convention,
            quote_ois_convention,
            tenor,
            base_notional,
            base_spread,
            pay_base,
        } => {
            if !base_notional.is_finite() || base_notional <= 0.0 || !base_spread.is_finite() {
                let mut r = ValidationReport::new();
                r.push(
                    "payout",
                    "XCS baseNotional must be positive and baseSpread finite",
                );
                return Err(Error::Validation(r));
            }
            TradePayloadSpec::CrossCurrencySwap {
                base_ois_convention,
                quote_ois_convention,
                tenor,
                base_notional,
                base_spread: Some(base_spread),
                initial_fx_rate: None,
                pay_base,
                clearing_profile: "INTERDEALER.RFR.XCS.2D".into(),
                trade_date: doc.trade_date,
            }
        }
        CdmPayoutSpec::FxForward {
            pair,
            settlement_or_tenor,
            base_notional,
            forward_rate,
        } => {
            if !base_notional.is_finite()
                || base_notional <= 0.0
                || !forward_rate.is_finite()
                || forward_rate <= 0.0
            {
                let mut r = ValidationReport::new();
                r.push(
                    "payout",
                    "FX forward baseNotional and forwardRate must be positive",
                );
                return Err(Error::Validation(r));
            }
            TradePayloadSpec::FxForward {
                pair,
                settlement_or_tenor,
                base_notional,
                fixed_forward: Some(forward_rate),
                trade_date: doc.trade_date,
            }
        }
        CdmPayoutSpec::CreditDefaultSwap {
            credit_id,
            maturity_or_tenor,
            notional,
            running_coupon,
            recovery_rate,
            protection_buyer,
        } => {
            if !notional.is_finite()
                || notional <= 0.0
                || !running_coupon.is_finite()
                || running_coupon < 0.0
                || !(0.0..1.0).contains(&recovery_rate)
            {
                let mut r = ValidationReport::new();
                r.push(
                    "payout",
                    "invalid CDS notional, runningCoupon, or recoveryRate",
                );
                return Err(Error::Validation(r));
            }
            TradePayloadSpec::StandardCds {
                credit_id,
                maturity_or_tenor,
                notional,
                coupon: running_coupon,
                recovery_rate,
                protection_buyer,
                trade_date: doc.trade_date,
            }
        }
    };

    TradeEnvelope {
        schema_version: TRADE_ENVELOPE_SCHEMA_VERSION,
        trade_id: doc.trade_id,
        quantity: 1.0,
        conversion_pair: None,
        metadata: meta,
        valuation_policy: None,
        convention_overrides: None,
        payload,
    }
    .into_trade()
}

// ---------------------------------------------------------------------------
// Pure-Rust Fuzz-Safe FpML 5.x XML Subset Importer (`AN02`)
// ---------------------------------------------------------------------------

fn extract_xml_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start_pos = xml.find(&open)? + open.len();
    let rest = xml.get(start_pos..)?;
    let end_rel = rest.find(&close)?;
    rest.get(..end_rel).map(str::trim)
}

fn fpml_err(field: &str, msg: impl Into<String>) -> Error {
    let mut r = ValidationReport::new();
    r.push(field, msg);
    Error::Validation(r)
}

/// Imports a validated [`Trade`] from an FpML 5.x XML subset document (`<swap>`, `<fxSingleLeg>`,
/// or `<creditDefaultSwap>`) using a bounded pure-Rust tag scanner (`AN02`).
///
/// # Errors
///
/// Returns [`Error::Validation`] on oversized/malformed XML, missing required FpML elements, or
/// invalid numeric/date fields.
pub fn import_fpml_trade_xml(fpml_xml: &str) -> Result<Trade> {
    if fpml_xml.len() > 1_048_576 {
        return Err(fpml_err("fpml_xml", "FpML XML exceeds 1 MiB safety limit"));
    }
    let Some(trade_block) = extract_xml_tag(fpml_xml, "trade") else {
        return Err(fpml_err(
            "trade",
            "missing <trade>...</trade> element in FpML XML",
        ));
    };
    let trade_id = extract_xml_tag(trade_block, "tradeId")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| fpml_err("tradeId", "missing or empty <tradeId>"))?
        .to_owned();
    let trade_date = match extract_xml_tag(trade_block, "tradeDate") {
        Some(ds) => Some(
            ds.parse::<Date>()
                .map_err(|e| fpml_err("tradeDate", e.to_string()))?,
        ),
        None => None,
    };

    let payload = if let Some(swap_blk) = extract_xml_tag(trade_block, "swap") {
        let conv = extract_xml_tag(swap_blk, "convention")
            .ok_or_else(|| fpml_err("swap.convention", "missing <convention>"))?
            .to_owned();
        let tenor = extract_xml_tag(swap_blk, "tenor")
            .ok_or_else(|| fpml_err("swap.tenor", "missing <tenor>"))?
            .to_owned();
        let notional: f64 = extract_xml_tag(swap_blk, "notional")
            .ok_or_else(|| fpml_err("swap.notional", "missing <notional>"))?
            .parse()
            .map_err(|_| fpml_err("swap.notional", "invalid <notional> float"))?;
        let fixed_rate: f64 = extract_xml_tag(swap_blk, "fixedRate")
            .ok_or_else(|| fpml_err("swap.fixedRate", "missing <fixedRate>"))?
            .parse()
            .map_err(|_| fpml_err("swap.fixedRate", "invalid <fixedRate> float"))?;
        let pay_fixed = match extract_xml_tag(swap_blk, "payFixed") {
            Some("true" | "1") | None => true,
            Some("false" | "0") => false,
            Some(other) => {
                return Err(fpml_err(
                    "swap.payFixed",
                    format!("invalid boolean {other:?}"),
                ));
            }
        };
        if !notional.is_finite() || notional <= 0.0 || !fixed_rate.is_finite() {
            return Err(fpml_err(
                "swap",
                "swap notional must be positive and fixedRate finite",
            ));
        }
        TradePayloadSpec::Ois {
            convention: conv,
            tenor,
            notional,
            fixed_rate: Some(fixed_rate),
            pay_fixed,
            trade_date,
            clearing_profile: None,
        }
    } else if let Some(fx_blk) = extract_xml_tag(trade_block, "fxSingleLeg") {
        let pair = extract_xml_tag(fx_blk, "currencyPair")
            .ok_or_else(|| fpml_err("fxSingleLeg.currencyPair", "missing <currencyPair>"))?
            .to_owned();
        let value_date = extract_xml_tag(fx_blk, "valueDate")
            .ok_or_else(|| fpml_err("fxSingleLeg.valueDate", "missing <valueDate>"))?
            .to_owned();
        let base_notional: f64 = extract_xml_tag(fx_blk, "baseNotional")
            .ok_or_else(|| fpml_err("fxSingleLeg.baseNotional", "missing <baseNotional>"))?
            .parse()
            .map_err(|_| fpml_err("fxSingleLeg.baseNotional", "invalid float"))?;
        let rate: f64 = extract_xml_tag(fx_blk, "exchangeRate")
            .ok_or_else(|| fpml_err("fxSingleLeg.exchangeRate", "missing <exchangeRate>"))?
            .parse()
            .map_err(|_| fpml_err("fxSingleLeg.exchangeRate", "invalid float"))?;
        if !base_notional.is_finite() || base_notional <= 0.0 || !rate.is_finite() || rate <= 0.0 {
            return Err(fpml_err(
                "fxSingleLeg",
                "baseNotional and exchangeRate must be positive",
            ));
        }
        TradePayloadSpec::FxForward {
            pair,
            settlement_or_tenor: value_date,
            base_notional,
            fixed_forward: Some(rate),
            trade_date,
        }
    } else if let Some(cds_blk) = extract_xml_tag(trade_block, "creditDefaultSwap") {
        let credit_id = extract_xml_tag(cds_blk, "referenceEntity")
            .ok_or_else(|| {
                fpml_err(
                    "creditDefaultSwap.referenceEntity",
                    "missing <referenceEntity>",
                )
            })?
            .to_owned();
        let mat = extract_xml_tag(cds_blk, "scheduledTerminationDate")
            .ok_or_else(|| {
                fpml_err(
                    "creditDefaultSwap.scheduledTerminationDate",
                    "missing <scheduledTerminationDate>",
                )
            })?
            .to_owned();
        let notional: f64 = extract_xml_tag(cds_blk, "notional")
            .ok_or_else(|| fpml_err("creditDefaultSwap.notional", "missing <notional>"))?
            .parse()
            .map_err(|_| fpml_err("creditDefaultSwap.notional", "invalid float"))?;
        let coupon: f64 = extract_xml_tag(cds_blk, "fixedRate")
            .ok_or_else(|| fpml_err("creditDefaultSwap.fixedRate", "missing <fixedRate>"))?
            .parse()
            .map_err(|_| fpml_err("creditDefaultSwap.fixedRate", "invalid float"))?;
        let buyer = match extract_xml_tag(cds_blk, "protectionBuyer") {
            Some("true" | "1") | None => true,
            Some("false" | "0") => false,
            Some(other) => {
                return Err(fpml_err(
                    "creditDefaultSwap.protectionBuyer",
                    format!("invalid boolean {other:?}"),
                ));
            }
        };
        if !notional.is_finite() || notional <= 0.0 || !coupon.is_finite() || coupon < 0.0 {
            return Err(fpml_err(
                "creditDefaultSwap",
                "notional must be positive and fixedRate non-negative",
            ));
        }
        TradePayloadSpec::StandardCds {
            credit_id,
            maturity_or_tenor: mat,
            notional,
            coupon,
            recovery_rate: 0.40,
            protection_buyer: buyer,
            trade_date,
        }
    } else {
        return Err(fpml_err(
            "trade",
            "unsupported FpML product element (expected <swap>, <fxSingleLeg>, or <creditDefaultSwap>)",
        ));
    };

    TradeEnvelope {
        schema_version: TRADE_ENVELOPE_SCHEMA_VERSION,
        trade_id,
        quantity: 1.0,
        conversion_pair: None,
        metadata: TradeMetadataSpec::default(),
        valuation_policy: None,
        convention_overrides: None,
        payload,
    }
    .into_trade()
}

// ---------------------------------------------------------------------------
// Thin JSON Pass-Through Entrypoints for WASM & Python Bindings (`AN02`/`AN04`)
// ---------------------------------------------------------------------------

/// Validates a versioned [`tenorquant_analytics::CrifDocument`] JSON payload and returns its total
/// initial margin under [`tenorquant_analytics::SimmParameterSet::public_illustrative`] (`AN04`).
///
/// # Errors
///
/// Returns [`Error::Validation`] if `crif_json` is malformed or fails SIMM validation.
pub fn compute_simm_public_json(crif_json: &str) -> Result<f64> {
    if crif_json.len() > 1_048_576 {
        let mut r = ValidationReport::new();
        r.push("crif_json", "CRIF JSON exceeds 1 MiB safety limit");
        return Err(Error::Validation(r));
    }
    let doc: tenorquant_analytics::CrifDocument = serde_json::from_str(crif_json).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("crif_json", e.to_string());
        Error::Validation(r)
    })?;
    let res = tenorquant_analytics::compute_simm(
        &doc,
        &tenorquant_analytics::SimmParameterSet::public_illustrative(),
    )
    .map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("simm", e.to_string());
        Error::Validation(r)
    })?;
    Ok(res.total_initial_margin)
}

/// Validates and imports a single [`Trade`] from `"envelope"`, `"cdm"`, or `"fpml"` text and
/// returns its canonical versioned [`TradeEnvelope`] JSON (`AN02`).
///
/// # Errors
///
/// Returns [`Error::Validation`] on unknown `format` or invalid trade payload.
pub fn validate_trade_import_json(format: &str, payload: &str) -> Result<String> {
    let trade = match format.trim().to_ascii_lowercase().as_str() {
        "envelope" => import_trade_json(payload)?,
        "cdm" => import_cdm_trade_json(payload)?,
        "fpml" => import_fpml_trade_xml(payload)?,
        other => {
            let mut r = ValidationReport::new();
            r.push(
                "format",
                format!(
                    "unsupported trade import format {other:?}; expected 'envelope', 'cdm', or 'fpml'"
                ),
            );
            return Err(Error::Validation(r));
        }
    };
    export_trade_json(&trade)
}
