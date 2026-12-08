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
    /// Constant-Maturity Swap (`CMS`) or CMS cap/floor with Hagan replication (`RT06`).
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
    },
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
    /// Economic product payload.
    pub payload: TradePayloadSpec,
}

impl TradeEnvelope {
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
                trade_date,
                ..
            } => TradePayloadSpec::CmsSwap {
                convention: convention.clone(),
                swap_tenor: swap_tenor.clone(),
                cms_swap_tenor: cms_swap_tenor.clone(),
                notional: *notional,
                fixed_rate: *fixed_rate,
                pay_cms: *pay_cms,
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
                ))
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
                        trade_date,
                    } => TradeKind::CmsSwap {
                        convention,
                        swap_tenor,
                        cms_swap_tenor,
                        notional,
                        fixed_rate,
                        pay_cms,
                        replication: CmsReplicationConfig::default(),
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
                Ok(Trade::from_parts(id, qty, conv, Vec::new(), meta, kind))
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
