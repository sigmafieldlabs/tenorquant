//! Convention-aware single-instrument `Trade` builders, valuation, and risk workflows.

use tenorquant_analytics::{Portfolio, ScheduledCashflow, Trade as AnalyticsTrade};
use tenorquant_core::{
    BusinessDayConvention, Currency, Date, DayCount, DayCountContext, Diagnostics, Frequency,
    GenerationDirection, Money, RollConvention, ScheduleSpec, StubConvention, Tenor,
};
use tenorquant_credit::{
    ProtectionSide, RiskyBond, StandardCds, StandardCdsConvention, cds_legal_convention, cs01,
    entity_credit_fact, jump_to_default_pnl,
};
use tenorquant_data::{
    ConventionId, CurrencyPair, IndexId, InstrumentKey, Measure, QuoteKey, Side, Template, Term,
};
use tenorquant_equity::{
    IndexForward, IndexFuture, ListedIndexOption, equity_forward_price, equity_index,
    listed_future_contract, listed_option_contract, parse_contract_month_code, single_stock,
};
use tenorquant_fx::{
    CrossCurrencySwap, DigitalReplication, FxDigitalOption, FxDigitalPayoff, FxForward,
    FxOptionConventionCatalogue, FxSwap, FxVanillaOption, RfrXcsTrade,
};
use tenorquant_market::{Curve, OptionType, fx_forward_curve, fx_settlement_date, fx_spot};
use tenorquant_pricing::{Instrument, Priceable};
use tenorquant_rates::{
    CapFloorKind, ClearingProfileCatalogue, CmsFundingLeg, CmsLeg, CmsLegSpec, CmsPayoffKind,
    CmsReplicationConfig, CmsSwap, Deposit, FixedLeg, FixedRateBond, FloatingRateNote, Fra,
    FrnIndex, InstrumentConventionCatalogue, Ois, OisTrade, SpreadHandling, Swaption,
    SwaptionSettlement, SwaptionStrike, SwaptionTrade, ZeroCouponBill, forward_rate,
};

use crate::book::{portfolio_chain_delta, portfolio_chain_gamma};

use crate::conventions::{
    credit_convention_id, enforce_convention_verification, parse_credit_curve_key,
    parse_currency_pair, resolve_cds_maturity,
};
use crate::market::{
    Market, build_convention_cap_floor, default_calendar_for_currency,
    resolve_equity_contract_expiry,
};
use crate::quotes::{format_shorthand_key, parse_shorthand_key};
use crate::registration::{currency_from_index, spot_period_dates};
use crate::reports::{
    ChartKind, Report, ReportChart, ReportTable, fmt_money, fmt_num, fmt_pct, fmt_signed_money,
};
use crate::{Error, Result, ValidationReport};

/// Optional desk, strategy, counterparty, and collateral metadata attached to a [`Trade`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TradeMetadata {
    /// Trading desk identifier used for `Book` subtotals.
    pub desk: Option<String>,
    /// Strategy tag used for `Book` subtotals.
    pub strategy: Option<String>,
    /// Legal counterparty name or code.
    pub counterparty: Option<String>,
    /// Credit Support Annex / collateral agreement identifier.
    pub csa: Option<String>,
}

/// Options controlling sensitivity calculations on [`Trade::risk`] and [`Book::risk`](crate::Book::risk).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RiskOptions {
    /// Whether to lazily lift `Dual2` Hessians and compute analytical quote gamma / cross-gamma.
    pub gamma: bool,
}

impl RiskOptions {
    /// Creates default risk options (`gamma = false`).
    pub fn new() -> Self {
        Self::default()
    }

    /// Enables or disables second-order analytical quote gamma (`Dual2` Hessian lifting).
    pub fn with_gamma(mut self, gamma: bool) -> Self {
        self.gamma = gamma;
        self
    }
}

/// Present-value, fair-quote, and diagnostic outputs for a single [`Trade`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TradeValuation {
    /// Stable trade identifier.
    pub trade_id: String,
    /// Quantity-scaled present value in the trade's native valuation currency.
    pub pv: Money<f64>,
    /// Solved par fixed rate, fair FX forward, or fair spread when defined for this product.
    pub par_rate_or_spread: Option<f64>,
    /// Accrued coupon or premium in native currency units when defined for this product.
    pub accrued: Option<f64>,
    /// Explicit Funding Valuation Adjustment (`pv_clean - pv_funded`) when `funding_mode == ExplicitFva`.
    pub fva: Option<f64>,
    /// Resolved discount curve identifier used to value this trade.
    pub resolved_discount_curve: Option<String>,
    /// Resolved primary forecast curve identifier used to value this trade.
    pub resolved_forecast_curve: Option<String>,
    /// Calculation diagnostics and convention warnings.
    pub diagnostics: Diagnostics,
}

impl TradeValuation {
    /// Formats a deterministic 80-column text and HTML/SVG valuation report.
    pub fn report(&self) -> Report {
        let ccy = self.pv.currency().code();
        let mut report = Report::new(
            format!("Trade Valuation — {}", self.trade_id),
            format!("Valuation currency {ccy}"),
        )
        .with_kicker("SINGLE-TRADE VALUATION REPORT")
        .with_overview_lead("Present value, fair market quote, and accrued coupon")
        .with_metric_detail(
            format!("Present value ({ccy})"),
            fmt_money(*self.pv.amount(), &ccy),
            format!("Trade {}", self.trade_id),
        );
        if let Some(par) = self.par_rate_or_spread {
            let formatted_par = if par.abs() < 0.5 {
                fmt_pct(par, 3)
            } else {
                fmt_num(par, 4)
            };
            report = report.with_metric_detail(
                "Par / fair quote",
                formatted_par,
                "Break-even contractual level",
            );
        }
        if let Some(acc) = self.accrued {
            report = report.with_metric_detail(
                "Accrued amount",
                fmt_money(acc, &ccy),
                format!("Settled in {ccy}"),
            );
        }
        report
            .with_chart(ReportChart::new(
                format!("{} Present Value", self.trade_id),
                &ccy,
                ChartKind::HorizontalBar,
                vec![(self.trade_id.clone(), *self.pv.amount())],
            ))
            .with_diagnostics(self.diagnostics.clone())
    }

    /// Dispatches the self-contained HTML report to any installed [`crate::ShowHandler`].
    pub fn show(&self) -> bool {
        self.report().show()
    }
}

impl std::fmt::Display for TradeValuation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.report())
    }
}

/// Analytical quote-bucketed risk outputs for a single [`Trade`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct TradeRisk {
    /// Stable trade identifier.
    pub trade_id: String,
    /// Quantity-scaled present value in the trade's native valuation currency.
    pub pv: Money<f64>,
    /// First-order quote delta (`PV / +1bp`).
    pub delta: tenorquant_analytics::RiskVector,
    /// Optional second-order quote gamma (`PV / +1bp²`) computed when `options.gamma` is `true`.
    pub gamma: Option<tenorquant_analytics::RiskMatrix>,
    /// Optional 1bp parallel hazard-rate CS01 for credit trades.
    pub cs01: Option<f64>,
    /// Optional jump-to-default P&L for credit trades.
    pub jump_to_default: Option<f64>,
    /// Calculation diagnostics and convention warnings.
    pub diagnostics: Diagnostics,
}

impl TradeRisk {
    /// Formats a deterministic 80-column text and HTML/SVG risk report.
    pub fn report(&self) -> Report {
        let ccy = self.pv.currency().code();
        let rows: Vec<Vec<String>> = self
            .delta
            .values
            .iter()
            .map(|(k, v)| vec![format_shorthand_key(k), fmt_signed_money(*v, &ccy)])
            .collect();
        let mut sorted: Vec<(String, f64)> = self
            .delta
            .values
            .iter()
            .filter(|(_, v)| v.abs() > 1e-6)
            .map(|(k, v)| (format_shorthand_key(k), *v))
            .collect();
        sorted.sort_by(|a, b| {
            b.1.abs()
                .partial_cmp(&a.1.abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if sorted.is_empty() {
            sorted = self
                .delta
                .values
                .iter()
                .map(|(k, v)| (format_shorthand_key(k), *v))
                .collect();
        }
        let mut report = Report::new(
            format!("Trade Risk — {}", self.trade_id),
            format!("Currency {ccy} | Analytical quote sensitivities (+1 bp)"),
        )
        .with_kicker("SINGLE-TRADE RISK REPORT")
        .with_overview_lead("Present value and analytical quote-bucketed sensitivities")
        .with_metric_detail(
            format!("Present value ({ccy})"),
            fmt_money(*self.pv.amount(), &ccy),
            format!("Trade {}", self.trade_id),
        )
        .with_metric_detail(
            "Active quote buckets",
            sorted.len().to_string(),
            "Chained AD sensitivities",
        );
        if let Some(c) = self.cs01 {
            report = report.with_metric_detail(
                "Credit CS01",
                fmt_signed_money(c, &ccy),
                "Per +1 bp hazard shift",
            );
        }
        if let Some(jtd) = self.jump_to_default {
            report = report.with_metric_detail(
                "Jump-to-default",
                fmt_signed_money(jtd, &ccy),
                "Instantaneous default P&L",
            );
        }
        report
            .with_chart(
                ReportChart::new(
                    "Quote Sensitivity Ladder (PV / +1 bp)",
                    &ccy,
                    ChartKind::HorizontalBar,
                    sorted,
                )
                .with_subtitle("Analytical derivative propagated through every calibration stage"),
            )
            .with_table(ReportTable::new(
                "Quote Delta (PV / +1 bp)",
                vec!["Quote".into(), format!("Delta ({ccy})")],
                rows,
            ))
            .with_diagnostics(self.diagnostics.clone())
    }

    /// Dispatches the self-contained HTML report to any installed [`crate::ShowHandler`].
    pub fn show(&self) -> bool {
        self.report().show()
    }
}

impl std::fmt::Display for TradeRisk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.report())
    }
}

#[derive(Clone)]
pub(crate) enum TradeKind {
    Ois {
        convention: String,
        tenor: String,
        notional: f64,
        fixed_rate: Option<f64>,
        pay_fixed: bool,
        trade_date: Option<Date>,
        clearing_profile: Option<String>,
    },
    Deposit {
        convention: String,
        tenor: String,
        notional: f64,
        rate: Option<f64>,
        trade_date: Option<Date>,
    },
    Fra {
        convention: String,
        start_tenor: String,
        length_tenor: String,
        notional: f64,
        fixed_rate: Option<f64>,
        trade_date: Option<Date>,
    },
    FixedBond {
        currency: String,
        issue_date: Date,
        maturity_date: Date,
        coupon_rate: f64,
        notional: f64,
        frequency: Frequency,
        day_count: DayCount,
    },
    FxForward {
        pair: String,
        settlement_or_tenor: String,
        base_notional: f64,
        fixed_forward: Option<f64>,
        trade_date: Option<Date>,
    },
    FxSwap {
        pair: String,
        near_tenor: String,
        far_tenor: String,
        base_notional: f64,
        near_rate: Option<f64>,
        far_rate: Option<f64>,
        trade_date: Option<Date>,
    },
    CrossCurrencySwap {
        base_ois_convention: String,
        quote_ois_convention: String,
        tenor: String,
        base_notional: f64,
        base_spread: Option<f64>,
        initial_fx_rate: Option<f64>,
        pay_base: bool,
        clearing_profile: String,
        trade_date: Option<Date>,
    },
    StandardCds {
        credit_id: String,
        maturity_or_tenor: String,
        notional: f64,
        coupon: f64,
        recovery_rate: f64,
        protection_buyer: bool,
        trade_date: Option<Date>,
    },
    RiskyBond {
        credit_id: String,
        issue_date: Date,
        maturity_date: Date,
        coupon_rate: f64,
        notional: f64,
        recovery_rate: f64,
    },
    Swaption {
        convention: String,
        expiry_tenor: String,
        swap_tenor: String,
        notional: f64,
        strike: Option<f64>,
        payer: bool,
        long: bool,
        settlement: SwaptionSettlement,
        trade_date: Option<Date>,
    },
    CapFloor {
        convention: String,
        tenor: String,
        notional: f64,
        kind: CapFloorKind,
        long: bool,
        trade_date: Option<Date>,
    },
    CmsSwap {
        convention: String,
        swap_tenor: String,
        cms_swap_tenor: String,
        notional: f64,
        fixed_rate: Option<f64>,
        pay_cms: bool,
        replication: CmsReplicationConfig,
        trade_date: Option<Date>,
    },
    Bill {
        currency: String,
        settlement_date: Date,
        maturity_date: Date,
        notional: f64,
        day_count: DayCount,
    },
    Frn {
        convention: String,
        issue_date: Date,
        maturity_date: Date,
        quoted_margin: f64,
        notional: f64,
        frequency: Frequency,
    },
    FxOption {
        pair: String,
        expiry_or_tenor: String,
        strike: f64,
        base_notional: f64,
        call: bool,
        settlement_currency: Option<String>,
        volatility: Option<f64>,
        trade_date: Option<Date>,
    },
    FxDigital {
        pair: String,
        expiry_or_tenor: String,
        strike: f64,
        payout: f64,
        call: bool,
        payoff: FxDigitalPayoff,
        replication: DigitalReplication,
        settlement_currency: Option<String>,
        volatility: Option<f64>,
        trade_date: Option<Date>,
    },
    IndexForward {
        index: String,
        expiry_or_tenor: String,
        strike: f64,
        multiplier: f64,
        long: bool,
        settlement_date: Option<Date>,
        trade_date: Option<Date>,
    },
    IndexFuture {
        contract_id: String,
        expiry_or_month: String,
        quoted_price: f64,
        contracts: f64,
        long: bool,
        trade_date: Option<Date>,
    },
    IndexOption {
        contract_id: String,
        expiry_or_month: String,
        strike: f64,
        call: bool,
        contracts: f64,
        long: bool,
        volatility: Option<f64>,
        trade_date: Option<Date>,
    },
    Custom {
        instrument: Instrument,
        currency: Currency,
        structured: Option<Box<(crate::StructuredTemplate, Vec<crate::ModelTemplate>)>>,
    },
    EnvelopePayload(Box<crate::TradePayloadSpec>),
}

/// Resolved Tier 2 [`tenorquant_analytics::Trade`] and auxiliary metrics produced by [`Trade::resolve_for_market`].
pub struct ResolvedTrade {
    /// Materialized Tier 2 analytics position ready for `Portfolio`, `ExposureCube`, or `StrategyHorizonSpec`.
    pub analytics: AnalyticsTrade,
    /// Solved par rate, forward, or fair credit spread where defined for the instrument.
    pub par_rate_or_spread: Option<f64>,
    /// Accrued interest or coupon at the market valuation date where applicable.
    pub accrued: Option<f64>,
    /// Explicit Funding Valuation Adjustment (`pv_clean - pv_funded`) when `funding_mode == ExplicitFva`.
    pub fva: Option<f64>,
    /// Resolved discount curve identifier used to value this trade.
    pub resolved_discount_curve: Option<String>,
    /// Resolved primary forecast curve identifier used to value this trade.
    pub resolved_forecast_curve: Option<String>,
    /// Optional `(cs01, jump_to_default)` metrics for credit-sensitive instruments.
    pub credit_metrics: Option<(f64, f64)>,
    /// Convention and resolution diagnostics collected while materializing the trade.
    pub diagnostics: Diagnostics,
}

/// Immutable convention-aware derivative trade ready for single-trade or [`Book`](crate::Book) analytics.
#[derive(Clone)]
pub struct Trade {
    id: String,
    quantity: f64,
    conversion: Option<CurrencyPair>,
    cashflows: Vec<ScheduledCashflow>,
    metadata: TradeMetadata,
    valuation_policy: Option<crate::policy::ValuationPolicySpec>,
    convention_overrides: Option<crate::policy::ConventionOverridesSpec>,
    kind: TradeKind,
}

impl Trade {
    /// Starts building a convention-driven overnight indexed swap (`"USD.SOFR.OIS"`, `"EUR.ESTR.OIS"`, etc.).
    pub fn ois(
        id: impl Into<String>,
        convention: impl Into<String>,
        tenor: impl Into<String>,
    ) -> OisTradeBuilder {
        OisTradeBuilder {
            id: id.into(),
            convention: convention.into(),
            tenor: tenor.into(),
            notional: 1_000_000.0,
            fixed_rate: None,
            pay_fixed: true,
            trade_date: None,
            clearing_profile: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building a money-market deposit trade.
    pub fn deposit(
        id: impl Into<String>,
        convention: impl Into<String>,
        tenor: impl Into<String>,
    ) -> DepositTradeBuilder {
        DepositTradeBuilder {
            id: id.into(),
            convention: convention.into(),
            tenor: tenor.into(),
            notional: 1_000_000.0,
            rate: None,
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building a forward rate agreement (`start_tenor` into `length_tenor`, e.g. `"3M"`, `"3M"`).
    pub fn fra(
        id: impl Into<String>,
        convention: impl Into<String>,
        start_tenor: impl Into<String>,
        length_tenor: impl Into<String>,
    ) -> FraTradeBuilder {
        FraTradeBuilder {
            id: id.into(),
            convention: convention.into(),
            start_tenor: start_tenor.into(),
            length_tenor: length_tenor.into(),
            notional: 1_000_000.0,
            fixed_rate: None,
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building a fixed-coupon bullet bond.
    pub fn fixed_bond(
        id: impl Into<String>,
        currency: impl Into<String>,
        issue_date: Date,
        maturity_date: Date,
        coupon_rate: f64,
    ) -> FixedBondTradeBuilder {
        FixedBondTradeBuilder {
            id: id.into(),
            currency: currency.into(),
            issue_date,
            maturity_date,
            coupon_rate,
            notional: 1_000_000.0,
            frequency: Frequency::SemiAnnual,
            day_count: DayCount::ActActIcma,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building a deliverable FX forward (`"EURUSD"`, `"3M"` or ISO settlement date).
    pub fn fx_forward(
        id: impl Into<String>,
        pair: impl Into<String>,
        settlement_or_tenor: impl Into<String>,
    ) -> FxForwardTradeBuilder {
        FxForwardTradeBuilder {
            id: id.into(),
            pair: pair.into(),
            settlement_or_tenor: settlement_or_tenor.into(),
            base_notional: 1_000_000.0,
            fixed_forward: None,
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building a deliverable FX swap (`near_tenor` purchase and `far_tenor` sale).
    pub fn fx_swap(
        id: impl Into<String>,
        pair: impl Into<String>,
        near_tenor: impl Into<String>,
        far_tenor: impl Into<String>,
    ) -> FxSwapTradeBuilder {
        FxSwapTradeBuilder {
            id: id.into(),
            pair: pair.into(),
            near_tenor: near_tenor.into(),
            far_tenor: far_tenor.into(),
            base_notional: 1_000_000.0,
            near_rate: None,
            far_rate: None,
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building an interdealer RFR/RFR cross-currency swap (`"GBP.SONIA.OIS"`, `"USD.SOFR.OIS"`, `"2Y"`).
    pub fn cross_currency_swap(
        id: impl Into<String>,
        base_ois_convention: impl Into<String>,
        quote_ois_convention: impl Into<String>,
        tenor: impl Into<String>,
    ) -> XcsTradeBuilder {
        XcsTradeBuilder {
            id: id.into(),
            base_ois_convention: base_ois_convention.into(),
            quote_ois_convention: quote_ois_convention.into(),
            tenor: tenor.into(),
            base_notional: 1_000_000.0,
            base_spread: None,
            initial_fx_rate: None,
            pay_base: false,
            clearing_profile: "INTERDEALER.RFR.XCS.2D".to_owned(),
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building an ISDA standard CDS (`"ACME.SNRFOR.USD.XR14"`, `"5Y"` or IMM ISO date).
    pub fn standard_cds(
        id: impl Into<String>,
        credit_id: impl Into<String>,
        maturity_or_tenor: impl Into<String>,
    ) -> StandardCdsTradeBuilder {
        StandardCdsTradeBuilder {
            id: id.into(),
            credit_id: credit_id.into(),
            maturity_or_tenor: maturity_or_tenor.into(),
            notional: 10_000_000.0,
            coupon: 0.01,
            recovery_rate: 0.40,
            protection_buyer: true,
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building a survival-weighted defaultable fixed-rate bond.
    pub fn risky_bond(
        id: impl Into<String>,
        credit_id: impl Into<String>,
        issue_date: Date,
        maturity_date: Date,
        coupon_rate: f64,
    ) -> RiskyBondTradeBuilder {
        RiskyBondTradeBuilder {
            id: id.into(),
            credit_id: credit_id.into(),
            issue_date,
            maturity_date,
            coupon_rate,
            notional: 1_000_000.0,
            recovery_rate: 0.40,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building a European payer or receiver swaption (`"USD.SOFR.OIS"`, `"1Y"`, `"5Y"`).
    pub fn swaption(
        id: impl Into<String>,
        convention: impl Into<String>,
        expiry_tenor: impl Into<String>,
        swap_tenor: impl Into<String>,
    ) -> SwaptionTradeBuilder {
        SwaptionTradeBuilder {
            id: id.into(),
            convention: convention.into(),
            expiry_tenor: expiry_tenor.into(),
            swap_tenor: swap_tenor.into(),
            notional: 1_000_000.0,
            strike: None,
            payer: true,
            long: true,
            settlement: SwaptionSettlement::Physical,
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building an interest-rate cap (`"USD.SOFR.OIS"`, `"3Y"`, `0.04`).
    pub fn cap(
        id: impl Into<String>,
        convention: impl Into<String>,
        tenor: impl Into<String>,
        strike: f64,
    ) -> CapFloorTradeBuilder {
        CapFloorTradeBuilder {
            id: id.into(),
            convention: convention.into(),
            tenor: tenor.into(),
            notional: 1_000_000.0,
            kind: CapFloorKind::Cap { strike },
            long: true,
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building an interest-rate floor (`"USD.SOFR.OIS"`, `"3Y"`, `0.03`).
    pub fn floor(
        id: impl Into<String>,
        convention: impl Into<String>,
        tenor: impl Into<String>,
        strike: f64,
    ) -> CapFloorTradeBuilder {
        CapFloorTradeBuilder {
            id: id.into(),
            convention: convention.into(),
            tenor: tenor.into(),
            notional: 1_000_000.0,
            kind: CapFloorKind::Floor { strike },
            long: true,
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building a constant-maturity swap (`"USD.SOFR.OIS"`, `"5Y"` leg observing `"10Y"` CMS rate vs fixed leg).
    pub fn cms_swap(
        id: impl Into<String>,
        convention: impl Into<String>,
        swap_tenor: impl Into<String>,
        cms_swap_tenor: impl Into<String>,
    ) -> CmsSwapTradeBuilder {
        CmsSwapTradeBuilder {
            id: id.into(),
            convention: convention.into(),
            swap_tenor: swap_tenor.into(),
            cms_swap_tenor: cms_swap_tenor.into(),
            notional: 1_000_000.0,
            fixed_rate: None,
            pay_cms: false,
            replication: CmsReplicationConfig::default_normal(),
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building a zero-coupon sovereign/Treasury money-market bill (`RT04`).
    pub fn bill(
        id: impl Into<String>,
        currency: impl Into<String>,
        settlement_date: Date,
        maturity_date: Date,
    ) -> BillTradeBuilder {
        BillTradeBuilder {
            id: id.into(),
            currency: currency.into(),
            settlement_date,
            maturity_date,
            notional: 1_000_000.0,
            day_count: DayCount::Act360,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building a floating-rate note (`"USD.SOFR.OIS"` or IBOR convention, `issue_date`, `maturity_date`, `quoted_margin`).
    pub fn frn(
        id: impl Into<String>,
        convention: impl Into<String>,
        issue_date: Date,
        maturity_date: Date,
        quoted_margin: f64,
    ) -> FrnTradeBuilder {
        FrnTradeBuilder {
            id: id.into(),
            convention: convention.into(),
            issue_date,
            maturity_date,
            quoted_margin,
            notional: 1_000_000.0,
            frequency: Frequency::Quarterly,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building a convention-aware European vanilla FX option (`"EURUSD"`, `"3M"`, `1.08`).
    pub fn fx_option(
        id: impl Into<String>,
        pair: impl Into<String>,
        expiry_or_tenor: impl Into<String>,
        strike: f64,
    ) -> FxOptionTradeBuilder {
        FxOptionTradeBuilder {
            id: id.into(),
            pair: pair.into(),
            expiry_or_tenor: expiry_or_tenor.into(),
            strike,
            base_notional: 1_000_000.0,
            call: true,
            settlement_currency: None,
            volatility: None,
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building a convention-aware European FX digital option (`"EURUSD"`, `"3M"`, `1.10`, `100_000.0`).
    pub fn fx_digital(
        id: impl Into<String>,
        pair: impl Into<String>,
        expiry_or_tenor: impl Into<String>,
        strike: f64,
        payout: f64,
    ) -> FxDigitalTradeBuilder {
        FxDigitalTradeBuilder {
            id: id.into(),
            pair: pair.into(),
            expiry_or_tenor: expiry_or_tenor.into(),
            strike,
            payout,
            call: true,
            payoff: FxDigitalPayoff::DomesticCashOrNothing,
            replication: DigitalReplication::Analytic,
            settlement_currency: None,
            volatility: None,
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building an OTC cash-settled equity-index forward (`"SPX"`, `"6M"`, `5950.0`, `EQ03/AP05`).
    pub fn index_forward(
        id: impl Into<String>,
        index: impl Into<String>,
        expiry_or_tenor: impl Into<String>,
        strike: f64,
    ) -> IndexForwardTradeBuilder {
        IndexForwardTradeBuilder {
            id: id.into(),
            index: index.into(),
            expiry_or_tenor: expiry_or_tenor.into(),
            strike,
            multiplier: 1.0,
            long: true,
            settlement_date: None,
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building an exchange-listed equity-index future (`"CME.ES.FUT"`, `"H27"` or ISO date,
    /// `5925.0`, `EQ03/AP05`).
    pub fn index_future(
        id: impl Into<String>,
        contract_id: impl Into<String>,
        expiry_or_month: impl Into<String>,
        quoted_price: f64,
    ) -> IndexFutureTradeBuilder {
        IndexFutureTradeBuilder {
            id: id.into(),
            contract_id: contract_id.into(),
            expiry_or_month: expiry_or_month.into(),
            quoted_price,
            contracts: 1.0,
            long: true,
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Starts building an exchange-listed European equity-index option (`"CBOE.SPX.OPT"`, `"H27"`
    /// or `"6M"`, `5950.0`, `EQ04/AP05`).
    pub fn index_option(
        id: impl Into<String>,
        contract_id: impl Into<String>,
        expiry_or_month: impl Into<String>,
        strike: f64,
    ) -> IndexOptionTradeBuilder {
        IndexOptionTradeBuilder {
            id: id.into(),
            contract_id: contract_id.into(),
            expiry_or_month: expiry_or_month.into(),
            strike,
            call: true,
            contracts: 1.0,
            long: true,
            volatility: None,
            trade_date: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Wraps any Tier 2 [`Priceable`] product (such as NDFs or inflation swaps) into a front-door [`Trade`].
    pub fn from_instrument<P: Priceable>(
        id: impl Into<String>,
        product: P,
        currency: Currency,
    ) -> CustomTradeBuilder {
        CustomTradeBuilder {
            id: id.into(),
            instrument: Instrument::new(product),
            currency,
            structured: None,
            common: CommonTradeFields::default(),
        }
    }

    /// Parses and validates a [`Trade`] from canonical [`crate::TradeEnvelope`] JSON (`ADR-0021`).
    ///
    /// # Errors
    ///
    /// Propagates [`crate::import_trade_json`] validation errors.
    pub fn from_json(json: &str) -> Result<Self> {
        crate::import_trade_json(json)
    }

    /// Serializes this [`Trade`] into canonical [`crate::TradeEnvelope`] JSON (`ADR-0021`).
    ///
    /// # Errors
    ///
    /// Propagates [`crate::export_trade_json`] errors.
    pub fn to_json(&self) -> Result<String> {
        crate::export_trade_json(self)
    }

    /// Stable trade identifier.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Signed position quantity multiplier.
    pub fn quantity(&self) -> f64 {
        self.quantity
    }

    /// Optional explicit reporting-currency conversion pair.
    pub fn conversion(&self) -> Option<CurrencyPair> {
        self.conversion
    }

    /// Scheduled contractual cashflows attached for EOD lifecycle and P&L explain.
    pub fn scheduled_cashflows(&self) -> &[ScheduledCashflow] {
        &self.cashflows
    }

    /// Desk, strategy, counterparty, and CSA metadata.
    pub fn metadata(&self) -> &TradeMetadata {
        &self.metadata
    }

    /// Optional deal-level curve routing and treasury funding policy.
    pub fn valuation_policy(&self) -> Option<&crate::policy::ValuationPolicySpec> {
        self.valuation_policy.as_ref()
    }

    /// Optional deal-level convention, schedule, amortization, fixing, and equity overrides.
    pub fn convention_overrides(&self) -> Option<&crate::policy::ConventionOverridesSpec> {
        self.convention_overrides.as_ref()
    }

    /// Returns a copy of this trade with `policy` attached.
    pub fn with_valuation_policy(mut self, policy: crate::policy::ValuationPolicySpec) -> Self {
        self.valuation_policy = Some(policy);
        self
    }

    /// Returns a copy of this trade with `overrides` attached.
    pub fn with_convention_overrides(
        mut self,
        overrides: crate::policy::ConventionOverridesSpec,
    ) -> Self {
        self.convention_overrides = Some(overrides);
        self
    }

    pub(crate) fn with_optional_policy_and_overrides(
        mut self,
        policy: Option<crate::policy::ValuationPolicySpec>,
        overrides: Option<crate::policy::ConventionOverridesSpec>,
    ) -> Self {
        self.valuation_policy = policy;
        self.convention_overrides = overrides;
        self
    }

    /// Concise human-readable summary of this trade's product and key terms.
    pub fn product_summary(&self) -> String {
        match &self.kind {
            TradeKind::Ois {
                convention,
                tenor,
                pay_fixed,
                ..
            } => {
                let ccy = convention.split('.').next().unwrap_or(convention);
                let dir = if *pay_fixed { "Pay" } else { "Rec" };
                format!("{ccy} {tenor} OIS ({dir})")
            }
            TradeKind::Deposit {
                convention, tenor, ..
            } => {
                let ccy = convention.split('.').next().unwrap_or(convention);
                format!("{ccy} {tenor} Deposit")
            }
            TradeKind::Fra {
                convention,
                start_tenor,
                length_tenor,
                ..
            } => {
                let ccy = convention.split('.').next().unwrap_or(convention);
                format!("{ccy} {start_tenor}x{length_tenor} FRA")
            }
            TradeKind::FixedBond {
                currency,
                coupon_rate,
                ..
            } => format!("{currency} {:.2}% Bond", coupon_rate * 100.0),
            TradeKind::FxForward {
                pair,
                settlement_or_tenor,
                ..
            } => format!("{pair} {settlement_or_tenor} Fwd"),
            TradeKind::FxSwap {
                pair,
                near_tenor,
                far_tenor,
                ..
            } => format!("{pair} {near_tenor}/{far_tenor} Swap"),
            TradeKind::CrossCurrencySwap {
                base_ois_convention,
                quote_ois_convention,
                tenor,
                ..
            } => {
                let b = base_ois_convention
                    .split('.')
                    .next()
                    .unwrap_or(base_ois_convention);
                let q = quote_ois_convention
                    .split('.')
                    .next()
                    .unwrap_or(quote_ois_convention);
                format!("{b}/{q} {tenor} XCS")
            }
            TradeKind::StandardCds {
                credit_id,
                maturity_or_tenor,
                protection_buyer,
                ..
            } => {
                let ent = credit_id.split('.').next().unwrap_or(credit_id);
                let side = if *protection_buyer { "Buy" } else { "Sell" };
                format!("{ent} {maturity_or_tenor} CDS ({side})")
            }
            TradeKind::RiskyBond {
                credit_id,
                coupon_rate,
                ..
            } => {
                let ent = credit_id.split('.').next().unwrap_or(credit_id);
                format!("{ent} {:.2}% Bond", coupon_rate * 100.0)
            }
            TradeKind::Swaption {
                convention,
                expiry_tenor,
                swap_tenor,
                payer,
                ..
            } => {
                let ccy = convention.split('.').next().unwrap_or(convention);
                let kind = if *payer { "Payer" } else { "Rec" };
                format!("{ccy} {expiry_tenor}x{swap_tenor} {kind}")
            }
            TradeKind::CapFloor {
                convention,
                tenor,
                kind,
                ..
            } => {
                let ccy = convention.split('.').next().unwrap_or(convention);
                match kind {
                    CapFloorKind::Cap { strike } => {
                        format!("{ccy} {tenor} {:.2}% Cap", strike * 100.0)
                    }
                    CapFloorKind::Floor { strike } => {
                        format!("{ccy} {tenor} {:.2}% Floor", strike * 100.0)
                    }
                    CapFloorKind::Collar {
                        cap_strike,
                        floor_strike,
                    } => {
                        format!(
                            "{ccy} {tenor} {:.1}/{:.1}% Collar",
                            floor_strike * 100.0,
                            cap_strike * 100.0
                        )
                    }
                }
            }
            TradeKind::CmsSwap {
                convention,
                swap_tenor,
                cms_swap_tenor,
                ..
            } => {
                let ccy = convention.split('.').next().unwrap_or(convention);
                format!("{ccy} {swap_tenor} CMS({cms_swap_tenor})")
            }
            TradeKind::Bill { currency, .. } => format!("{currency} T-Bill"),
            TradeKind::Frn { convention, .. } => {
                let ccy = convention.split('.').next().unwrap_or(convention);
                format!("{ccy} FRN")
            }
            TradeKind::FxOption {
                pair,
                expiry_or_tenor,
                strike,
                call,
                ..
            } => {
                let opt = if *call { "Call" } else { "Put" };
                format!("{pair} {expiry_or_tenor} {strike:.3} {opt}")
            }
            TradeKind::FxDigital {
                pair,
                expiry_or_tenor,
                ..
            } => format!("{pair} {expiry_or_tenor} Digital"),
            TradeKind::IndexForward {
                index,
                expiry_or_tenor,
                ..
            } => format!("{index} {expiry_or_tenor} Fwd"),
            TradeKind::IndexFuture {
                contract_id,
                expiry_or_month,
                ..
            } => {
                let root = contract_id.split('.').nth(1).unwrap_or(contract_id);
                format!("{root} {expiry_or_month} Fut")
            }
            TradeKind::IndexOption {
                contract_id,
                expiry_or_month,
                strike,
                call,
                ..
            } => {
                let root = contract_id.split('.').nth(1).unwrap_or(contract_id);
                let opt = if *call { "Call" } else { "Put" };
                format!("{root} {expiry_or_month} {strike:.0} {opt}")
            }
            TradeKind::Custom { structured, .. } => {
                if let Some(boxed) = structured {
                    format!("Structured ({})", boxed.0.product_category)
                } else {
                    "Custom Instrument".to_owned()
                }
            }
            TradeKind::EnvelopePayload(spec) => crate::specialized::payload_summary(spec),
        }
    }

    pub(crate) fn kind(&self) -> &TradeKind {
        &self.kind
    }

    /// Returns `true` when this trade is a single-currency linear rate instrument (`OIS`, `FixedBond`, or `FRA`)
    /// eligible for single-factor Hull–White pathwise exposure simulation without multi-asset state bindings.
    pub fn is_single_curve_linear_rate(&self) -> bool {
        matches!(
            self.kind,
            TradeKind::Ois { .. } | TradeKind::FixedBond { .. } | TradeKind::Fra { .. }
        )
    }

    pub(crate) fn from_parts(
        id: String,
        quantity: f64,
        conversion: Option<CurrencyPair>,
        cashflows: Vec<ScheduledCashflow>,
        metadata: TradeMetadata,
        kind: TradeKind,
    ) -> Self {
        Self {
            id,
            quantity,
            conversion,
            cashflows,
            metadata,
            valuation_policy: None,
            convention_overrides: None,
            kind,
        }
    }

    /// Evaluates present value, fair rate/spread, accrued interest, and diagnostics on `market`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] for invalid trade/convention inputs or propagates pricing errors.
    pub fn valuation(&self, market: &Market) -> Result<TradeValuation> {
        let resolved = self.resolve_for_market(market, None)?;
        let raw_pv = *resolved
            .analytics
            .instrument
            .price(market.engine_market(), market.engine_context())?
            .pv();
        let pv = Money::new(
            raw_pv * resolved.analytics.quantity,
            resolved.analytics.currency,
        );
        Ok(TradeValuation {
            trade_id: self.id.clone(),
            pv,
            par_rate_or_spread: resolved.par_rate_or_spread,
            accrued: resolved.accrued,
            fva: resolved.fva,
            resolved_discount_curve: resolved.resolved_discount_curve,
            resolved_forecast_curve: resolved.resolved_forecast_curve,
            diagnostics: resolved.diagnostics,
        })
    }

    /// Computes analytical quote delta (`Dual`) and optional quote gamma (`Dual2` via lazy `OnceLock`).
    ///
    /// # Errors
    ///
    /// Propagates convention, pricing, or AD lifting errors.
    pub fn risk(&self, market: &Market, options: RiskOptions) -> Result<TradeRisk> {
        let resolved = self.resolve_for_market(market, None)?;
        let ccy = resolved.analytics.currency;
        let raw_pv = *resolved
            .analytics
            .instrument
            .price(market.engine_market(), market.engine_context())?
            .pv();
        let pv = Money::new(raw_pv * resolved.analytics.quantity, ccy);
        let single_portfolio = Portfolio::new(vec![resolved.analytics])?;
        let delta = portfolio_chain_delta(
            &single_portfolio,
            ccy,
            market.dual_chain(),
            market.engine_context(),
        )?;
        let gamma = if options.gamma {
            let dual2 = market.dual2_chain()?;
            Some(portfolio_chain_gamma(
                &single_portfolio,
                ccy,
                dual2,
                market.engine_context(),
            )?)
        } else {
            None
        };
        let (cs01_val, jtd_val) = match resolved.credit_metrics {
            Some((c, j)) => (Some(c), Some(j)),
            None => (None, None),
        };
        Ok(TradeRisk {
            trade_id: self.id.clone(),
            pv,
            delta,
            gamma,
            cs01: cs01_val,
            jump_to_default: jtd_val,
            diagnostics: resolved.diagnostics,
        })
    }

    /// Materializes this high-level [`Trade`] into a Tier 2 [`ResolvedTrade`] on `market`, optionally
    /// configuring currency conversion into `reporting_currency`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] or market errors if required conventions, curves, or conversion pairs are missing.
    pub fn resolve_for_market(
        &self,
        market: &Market,
        reporting_currency: Option<Currency>,
    ) -> Result<ResolvedTrade> {
        let mut validation = ValidationReport::new();
        let mut diagnostics = Diagnostics::new();
        let reference = market.conventions();
        let context = market.engine_context();
        let base_engine = market.engine_market();
        let allow_prov = market.allow_provisional();
        let overrides = self.convention_overrides.as_ref();
        let hints = self.routing_hints(reference, market.as_of_date());
        let routed_engine = crate::policy::apply_deal_policy_to_engine_market(
            base_engine,
            context,
            self.valuation_policy.as_ref(),
            overrides,
            &hints,
        )?;
        let engine = &routed_engine;

        let (raw_instrument, currency, par_val, accrued_val, credit_metrics) = match &self.kind {
            TradeKind::Ois {
                convention,
                tenor,
                notional,
                fixed_rate,
                pay_fixed,
                trade_date,
                clearing_profile,
            } => {
                let conv_id = convention.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("convention", e.to_string())
                })?;
                let raw_conv = reference
                    .get::<InstrumentConventionCatalogue>(&conv_id)
                    .map_err(|e| single_validation("convention", e.to_string()))?;
                enforce_convention_verification(
                    raw_conv.status,
                    "rates convention",
                    raw_conv.id.as_str(),
                    "trade.convention",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                let tenor_parsed: Tenor = tenor.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("tenor", e.to_string())
                })?;
                if !notional.is_finite() || *notional <= 0.0 {
                    validation.push("trade.notional", "OIS notional must be positive and finite");
                }
                let profile_opt = if let Some(prof_str) = clearing_profile {
                    let prof_id = prof_str.parse().map_err(|e: tenorquant_core::Error| {
                        single_validation("clearing_profile", e.to_string())
                    })?;
                    let prof = reference
                        .get::<ClearingProfileCatalogue>(&prof_id)
                        .map_err(|e| single_validation("clearing_profile", e.to_string()))?;
                    enforce_convention_verification(
                        prof.status,
                        "clearing profile",
                        prof.id.as_str(),
                        "trade.clearing_profile",
                        allow_prov,
                        &mut validation,
                        &mut diagnostics,
                    );
                    Some(prof)
                } else {
                    None
                };
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let conv =
                    crate::policy::apply_overrides_to_rate_convention(&raw_conv, overrides)?;
                let ccy = currency_from_index(&conv.index)?;
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let build_ois = |rate: f64| -> tenorquant_market::Result<Ois> {
                    let input = OisTrade {
                        date: t_date,
                        tenor: tenor_parsed,
                        fixed_rate: rate,
                        notional: *notional,
                        currency: ccy,
                        pay_fixed: *pay_fixed,
                    };
                    let mut swap = match &profile_opt {
                        Some(prof) => {
                            let mut s = Ois::from_convention_with_profile(
                                &conv, input, reference, prof,
                            )?;
                            if let Some(ov) = overrides
                                && let Some(pl) = ov.payment_lag
                            {
                                s.fixed.schedule.payment_lag = pl;
                                s.floating.schedule.payment_lag = pl;
                                s.floating.fixing.payment_delay_days = pl;
                            }
                            s
                        }
                        None => Ois::from_convention(&conv, input, reference)?,
                    };
                    let _ = crate::policy::apply_schedule_and_notional_overrides(
                        &mut swap.fixed.schedule,
                        *notional,
                        overrides,
                        reference,
                    )?;
                    let not_sched = crate::policy::apply_schedule_and_notional_overrides(
                        &mut swap.floating.schedule,
                        *notional,
                        overrides,
                        reference,
                    )?;
                    if let Some(steps) = not_sched {
                        swap = swap.with_notional_schedule(steps)?;
                    }
                    Ok(swap)
                };
                let probe = build_ois(fixed_rate.unwrap_or(0.0))?;
                let par = probe.par_rate(engine, context)?;
                let final_swap = match fixed_rate {
                    Some(_) => probe,
                    None => build_ois(par)?,
                };
                (Instrument::new(final_swap), ccy, Some(par), None, None)
            }
            TradeKind::Deposit {
                convention,
                tenor,
                notional,
                rate,
                trade_date,
            } => {
                let conv_id = convention.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("convention", e.to_string())
                })?;
                let raw_conv = reference
                    .get::<InstrumentConventionCatalogue>(&conv_id)
                    .map_err(|e| single_validation("convention", e.to_string()))?;
                enforce_convention_verification(
                    raw_conv.status,
                    "rates convention",
                    raw_conv.id.as_str(),
                    "trade.convention",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                let tenor_parsed: Tenor = tenor.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("tenor", e.to_string())
                })?;
                if !notional.is_finite() || *notional <= 0.0 {
                    validation.push(
                        "trade.notional",
                        "deposit notional must be positive and finite",
                    );
                }
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let conv =
                    crate::policy::apply_overrides_to_rate_convention(&raw_conv, overrides)?;
                let ccy = currency_from_index(&conv.index)?;
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let (mut start, mut end, _payment) =
                    spot_period_dates(&conv, t_date, &Term::Tenor(tenor_parsed), reference)?;
                if let Some(ov) = overrides {
                    if let Some(eff) = ov.effective_date {
                        start = eff;
                    }
                    if let Some(mat) = ov.maturity_date {
                        end = mat;
                    }
                }
                let disc = engine.discount(ccy, ccy)?;
                let yf = conv.floating_day_count.year_fraction(
                    start,
                    end,
                    DayCountContext::default(),
                )?;
                let par = (disc.value(start)? / disc.value(end)? - 1.0) / yf;
                let dep = Deposit {
                    start,
                    end,
                    payment: end,
                    notional: *notional,
                    rate: rate.unwrap_or(par),
                    day_count: conv.floating_day_count,
                    currency: ccy,
                    quote_key: dummy_template_key(
                        conv.id.as_str(),
                        tenor_parsed,
                        Measure::ParRate,
                    )?,
                };
                (Instrument::new(dep), ccy, Some(par), None, None)
            }
            TradeKind::Fra {
                convention,
                start_tenor,
                length_tenor,
                notional,
                fixed_rate,
                trade_date,
            } => {
                let conv_id = convention.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("convention", e.to_string())
                })?;
                let raw_conv = reference
                    .get::<InstrumentConventionCatalogue>(&conv_id)
                    .map_err(|e| single_validation("convention", e.to_string()))?;
                enforce_convention_verification(
                    raw_conv.status,
                    "rates convention",
                    raw_conv.id.as_str(),
                    "trade.convention",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                let s_t: Tenor = start_tenor.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("start_tenor", e.to_string())
                })?;
                let l_t: Tenor = length_tenor.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("length_tenor", e.to_string())
                })?;
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let conv =
                    crate::policy::apply_overrides_to_rate_convention(&raw_conv, overrides)?;
                let ccy = currency_from_index(&conv.index)?;
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let term =
                    Term::ExpiryTenor(Box::new(Term::Tenor(s_t)), Box::new(Term::Tenor(l_t)));
                let (mut start, mut end, _pay) = spot_period_dates(&conv, t_date, &term, reference)?;
                if let Some(ov) = overrides {
                    if let Some(eff) = ov.effective_date {
                        start = eff;
                    }
                    if let Some(mat) = ov.maturity_date {
                        end = mat;
                    }
                }
                let par = forward_rate(engine, &conv.index, start, end, conv.floating_day_count)?;
                let fra = Fra {
                    accrual_start: start,
                    accrual_end: end,
                    payment: start,
                    notional: *notional,
                    fixed_rate: fixed_rate.unwrap_or(par),
                    index: conv.index.clone(),
                    calendar: conv.accrual_calendar.clone(),
                    day_count: conv.floating_day_count,
                    currency: ccy,
                    quote_key: dummy_template_key(conv.id.as_str(), l_t, Measure::ParRate)?,
                };
                (Instrument::new(fra), ccy, Some(par), None, None)
            }
            TradeKind::FixedBond {
                currency,
                issue_date,
                maturity_date,
                coupon_rate,
                notional,
                frequency,
                day_count,
            } => {
                let ccy = Currency::new(currency)
                    .map_err(|e| single_validation("currency", e.to_string()))?;
                let cal = default_calendar_for_currency(ccy).parse()?;
                let mut sched = ScheduleSpec {
                    effective_date: *issue_date,
                    termination_date: *maturity_date,
                    frequency: overrides
                        .and_then(|o| o.fixed_frequency)
                        .unwrap_or(*frequency),
                    roll: RollConvention::EffectiveDay,
                    business_day_convention: BusinessDayConvention::Following,
                    accrual_calendar: cal,
                    payment_calendar: default_calendar_for_currency(ccy).parse()?,
                    payment_lag: 0,
                    fixing_offset: 0,
                    generation: GenerationDirection::Backward,
                    stub: StubConvention::Short,
                };
                let _ = crate::policy::apply_schedule_and_notional_overrides(
                    &mut sched,
                    *notional,
                    overrides,
                    reference,
                )?;
                let bond = FixedRateBond {
                    schedule: sched,
                    notional: *notional,
                    coupon_rate: *coupon_rate,
                    day_count: overrides
                        .and_then(|o| o.fixed_day_count)
                        .unwrap_or(*day_count),
                    currency: ccy,
                    settlement: market.as_of_date(),
                    redemption: 1.0,
                    quote_key: QuoteKey {
                        instrument: InstrumentKey::Security(
                            self.id.parse().or_else(|_| "BOND.INTERNAL".parse())?,
                        ),
                        measure: Measure::Price,
                        side: Side::Mid,
                    },
                };
                let acc = bond.accrued_interest(market.as_of_date(), context)?;
                (
                    Instrument::new(bond),
                    ccy,
                    Some(*coupon_rate),
                    Some(acc * self.quantity),
                    None,
                )
            }
            TradeKind::FxForward {
                pair,
                settlement_or_tenor,
                base_notional,
                fixed_forward,
                trade_date,
            } => {
                let parsed_pair =
                    parse_currency_pair(pair).map_err(|m| single_validation("pair", m))?;
                let pair_conv = reference
                    .currency_pair(&parsed_pair)
                    .map_err(|e| single_validation("pair", e.to_string()))?;
                enforce_convention_verification(
                    pair_conv.status,
                    "FX pair convention",
                    &parsed_pair.code(),
                    "trade.pair",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                if !base_notional.is_finite() || *base_notional <= 0.0 {
                    validation.push("trade.base_notional", "FX notional must be positive");
                }
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let settlement =
                    resolve_fx_date(reference, &parsed_pair, t_date, settlement_or_tenor)?;
                let fair = fx_forward_curve(engine, &parsed_pair)?.value(settlement)?;
                let q_key = parse_shorthand_key(&format!("FX.FWD:{}:1Y", parsed_pair.code()))
                    .map_err(|m| single_validation("pair", m))?;
                let fwd = FxForward {
                    pair: parsed_pair,
                    base_notional: *base_notional,
                    fixed_forward: fixed_forward.unwrap_or(fair),
                    settlement,
                    quote_key: q_key,
                };
                (
                    Instrument::new(fwd),
                    parsed_pair.quote,
                    Some(fair),
                    None,
                    None,
                )
            }
            TradeKind::FxSwap {
                pair,
                near_tenor,
                far_tenor,
                base_notional,
                near_rate,
                far_rate,
                trade_date,
            } => {
                let parsed_pair =
                    parse_currency_pair(pair).map_err(|m| single_validation("pair", m))?;
                let pair_conv = reference
                    .currency_pair(&parsed_pair)
                    .map_err(|e| single_validation("pair", e.to_string()))?;
                enforce_convention_verification(
                    pair_conv.status,
                    "FX pair convention",
                    &parsed_pair.code(),
                    "trade.pair",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let near_date = resolve_fx_date(reference, &parsed_pair, t_date, near_tenor)?;
                let far_date = resolve_fx_date(reference, &parsed_pair, t_date, far_tenor)?;
                let fwd_curve = fx_forward_curve(engine, &parsed_pair)?;
                let fair_near = fwd_curve.value(near_date)?;
                let fair_far = fwd_curve.value(far_date)?;
                let swap = FxSwap {
                    pair: parsed_pair,
                    base_notional: *base_notional,
                    near_rate: near_rate.unwrap_or(fair_near),
                    far_rate: far_rate.unwrap_or(fair_far),
                    near_date,
                    far_date,
                };
                (
                    Instrument::new(swap),
                    parsed_pair.quote,
                    Some(fair_far - fair_near),
                    None,
                    None,
                )
            }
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
            } => {
                let b_id = base_ois_convention
                    .parse()
                    .map_err(|e: tenorquant_core::Error| {
                        single_validation("base_ois_convention", e.to_string())
                    })?;
                let q_id = quote_ois_convention
                    .parse()
                    .map_err(|e: tenorquant_core::Error| {
                        single_validation("quote_ois_convention", e.to_string())
                    })?;
                let p_id = clearing_profile
                    .parse()
                    .map_err(|e: tenorquant_core::Error| {
                        single_validation("clearing_profile", e.to_string())
                    })?;
                let b_conv = reference
                    .get::<InstrumentConventionCatalogue>(&b_id)
                    .map_err(|e| single_validation("base_ois_convention", e.to_string()))?;
                let q_conv = reference
                    .get::<InstrumentConventionCatalogue>(&q_id)
                    .map_err(|e| single_validation("quote_ois_convention", e.to_string()))?;
                let prof = reference
                    .get::<ClearingProfileCatalogue>(&p_id)
                    .map_err(|e| single_validation("clearing_profile", e.to_string()))?;
                enforce_convention_verification(
                    b_conv.status,
                    "rates convention",
                    b_conv.id.as_str(),
                    "trade.base_ois_convention",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                enforce_convention_verification(
                    q_conv.status,
                    "rates convention",
                    q_conv.id.as_str(),
                    "trade.quote_ois_convention",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                enforce_convention_verification(
                    prof.status,
                    "clearing profile",
                    prof.id.as_str(),
                    "trade.clearing_profile",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                let tenor_parsed: Tenor = tenor.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("tenor", e.to_string())
                })?;
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let b_ccy = currency_from_index(&b_conv.index)?;
                let q_ccy = currency_from_index(&q_conv.index)?;
                let pair = CurrencyPair::new(b_ccy, q_ccy)?;
                let init_fx = match initial_fx_rate {
                    Some(fx) => *fx,
                    None => fx_spot(engine, &pair)?,
                };
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let build_xcs = |spread: f64| -> tenorquant_market::Result<CrossCurrencySwap> {
                    let (swap, _) = CrossCurrencySwap::from_rfr_conventions(
                        &b_conv,
                        &q_conv,
                        RfrXcsTrade {
                            date: t_date,
                            tenor: tenor_parsed,
                            frequency: Frequency::Quarterly,
                            pair,
                            base_notional: *base_notional,
                            initial_fx_rate: init_fx,
                            base_spread: spread,
                            spread_handling: SpreadHandling::FlatCompounding,
                            exchange_notionals: true,
                            pay_base: *pay_base,
                        },
                        &prof,
                        reference,
                    )?;
                    Ok(swap)
                };
                let probe = build_xcs(base_spread.unwrap_or(0.0))?;
                let par = probe.par_spread(engine, context)?;
                let final_swap = match base_spread {
                    Some(_) => probe,
                    None => build_xcs(par)?,
                };
                (Instrument::new(final_swap), q_ccy, Some(par), None, None)
            }
            TradeKind::StandardCds {
                credit_id,
                maturity_or_tenor,
                notional,
                coupon,
                recovery_rate,
                protection_buyer,
                trade_date,
            } => {
                let key = parse_credit_curve_key(credit_id)
                    .map_err(|m| single_validation("credit_id", m))?;
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let maturity = resolve_cds_maturity(t_date, maturity_or_tenor)
                    .map_err(|m| single_validation("maturity", m))?;
                let conv = if let Ok(fact) = entity_credit_fact(reference, &key.entity) {
                    enforce_convention_verification(
                        fact.status,
                        "entity credit fact",
                        fact.entity.as_str(),
                        "trade.credit_id",
                        allow_prov,
                        &mut validation,
                        &mut diagnostics,
                    );
                    let legal = cds_legal_convention(reference, &fact.legal_convention)
                        .map_err(|e| single_validation("credit_id", e.to_string()))?;
                    enforce_convention_verification(
                        legal.status,
                        "CDS legal convention",
                        legal.id.as_str(),
                        "trade.credit_id",
                        allow_prov,
                        &mut validation,
                        &mut diagnostics,
                    );
                    if !validation.is_empty() {
                        return Err(Error::Validation(validation));
                    }
                    legal.to_standard_cds_convention()
                } else {
                    let cal = default_calendar_for_currency(key.currency).parse()?;
                    StandardCdsConvention {
                        calendar: cal,
                        currency: key.currency,
                        premium_day_count: DayCount::Act360,
                        discount_day_count: DayCount::Act365F,
                        cash_settlement_days: 3,
                    }
                };
                let q_key =
                    parse_shorthand_key(&format!("{}:{maturity}", credit_convention_id(&key)))
                        .map_err(|m| single_validation("credit_id", m))?;
                let cds = StandardCds {
                    credit: key.clone(),
                    convention: conv,
                    trade_date: t_date,
                    maturity,
                    notional: *notional,
                    coupon: *coupon,
                    recovery_rate: *recovery_rate,
                    side: if *protection_buyer {
                        ProtectionSide::Buyer
                    } else {
                        ProtectionSide::Seller
                    },
                    quote_key: q_key,
                };
                let val = cds.valuation(engine, context)?;
                let c01 = cs01(&cds, engine, context)? * self.quantity;
                let jtd = jump_to_default_pnl(&cds, engine, context)? * self.quantity;
                (
                    Instrument::new(cds),
                    key.currency,
                    Some(val.fair_spread),
                    Some(val.accrued_premium * self.quantity),
                    Some((c01, jtd)),
                )
            }
            TradeKind::RiskyBond {
                credit_id,
                issue_date,
                maturity_date,
                coupon_rate,
                notional,
                recovery_rate,
            } => {
                let key = parse_credit_curve_key(credit_id)
                    .map_err(|m| single_validation("credit_id", m))?;
                let cal = default_calendar_for_currency(key.currency).parse()?;
                let bond = FixedRateBond {
                    schedule: ScheduleSpec {
                        effective_date: *issue_date,
                        termination_date: *maturity_date,
                        frequency: Frequency::SemiAnnual,
                        roll: RollConvention::EffectiveDay,
                        business_day_convention: BusinessDayConvention::Following,
                        accrual_calendar: cal,
                        payment_calendar: default_calendar_for_currency(key.currency).parse()?,
                        payment_lag: 0,
                        fixing_offset: 0,
                        generation: GenerationDirection::Backward,
                        stub: StubConvention::Short,
                    },
                    notional: *notional,
                    coupon_rate: *coupon_rate,
                    day_count: DayCount::ActActIcma,
                    currency: key.currency,
                    settlement: market.as_of_date(),
                    redemption: 1.0,
                    quote_key: QuoteKey {
                        instrument: InstrumentKey::Security("RISKY.BOND".parse()?),
                        measure: Measure::Price,
                        side: Side::Mid,
                    },
                };
                let acc = bond.accrued_interest(market.as_of_date(), context)?;
                let risky = RiskyBond {
                    bond,
                    credit: key.clone(),
                    recovery_rate: *recovery_rate,
                };
                let c01 = cs01(&risky, engine, context)? * self.quantity;
                let jtd = jump_to_default_pnl(&risky, engine, context)? * self.quantity;
                (
                    Instrument::new(risky),
                    key.currency,
                    Some(*coupon_rate),
                    Some(acc * self.quantity),
                    Some((c01, jtd)),
                )
            }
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
            } => {
                let conv_id = convention.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("convention", e.to_string())
                })?;
                let raw_conv = reference
                    .get::<InstrumentConventionCatalogue>(&conv_id)
                    .map_err(|e| single_validation("convention", e.to_string()))?;
                enforce_convention_verification(
                    raw_conv.status,
                    "rates convention",
                    raw_conv.id.as_str(),
                    "trade.convention",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                let e_t: Tenor = expiry_tenor.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("expiry_tenor", e.to_string())
                })?;
                let s_t: Tenor = swap_tenor.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("swap_tenor", e.to_string())
                })?;
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let conv =
                    crate::policy::apply_overrides_to_rate_convention(&raw_conv, overrides)?;
                let ccy = currency_from_index(&conv.index)?;
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let probe = Swaption::from_convention(
                    &conv,
                    SwaptionTrade {
                        trade_date: t_date,
                        expiry_tenor: e_t,
                        swap_tenor: s_t,
                        notional: *notional,
                        strike: SwaptionStrike::Absolute(strike.unwrap_or(0.0)),
                        payer: *payer,
                        long: *long,
                        settlement: *settlement,
                    },
                    ccy,
                    reference,
                )?;
                let par = probe.underlying.par_rate(engine, context)?;
                let final_swaption = match strike {
                    Some(_) => probe,
                    None => Swaption::from_convention(
                        &conv,
                        SwaptionTrade {
                            trade_date: t_date,
                            expiry_tenor: e_t,
                            swap_tenor: s_t,
                            notional: *notional,
                            strike: SwaptionStrike::Absolute(par),
                            payer: *payer,
                            long: *long,
                            settlement: *settlement,
                        },
                        ccy,
                        reference,
                    )?,
                };
                (Instrument::new(final_swaption), ccy, Some(par), None, None)
            }
            TradeKind::CapFloor {
                convention,
                tenor,
                notional,
                kind,
                long,
                trade_date,
            } => {
                let conv_id = convention.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("convention", e.to_string())
                })?;
                let raw_conv = reference
                    .get::<InstrumentConventionCatalogue>(&conv_id)
                    .map_err(|e| single_validation("convention", e.to_string()))?;
                enforce_convention_verification(
                    raw_conv.status,
                    "rates convention",
                    raw_conv.id.as_str(),
                    "trade.convention",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                let t_parsed: Tenor = tenor.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("tenor", e.to_string())
                })?;
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let conv =
                    crate::policy::apply_overrides_to_rate_convention(&raw_conv, overrides)?;
                let ccy = currency_from_index(&conv.index)?;
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let q_key = dummy_template_key(conv.id.as_str(), t_parsed, Measure::NormalVol)?;
                let (cap_floor, _) = build_convention_cap_floor(
                    &conv,
                    (t_date, t_parsed, *notional, ccy, *long),
                    *kind,
                    q_key,
                    reference,
                )?;
                (Instrument::new(cap_floor), ccy, None, None, None)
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
            } => {
                let conv_id = convention.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("convention", e.to_string())
                })?;
                let conv = reference
                    .get::<InstrumentConventionCatalogue>(&conv_id)
                    .map_err(|e| single_validation("convention", e.to_string()))?;
                enforce_convention_verification(
                    conv.status,
                    "rates convention",
                    conv.id.as_str(),
                    "trade.convention",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                let leg_t: Tenor = swap_tenor.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("swap_tenor", e.to_string())
                })?;
                let cms_t: Tenor =
                    cms_swap_tenor
                        .parse()
                        .map_err(|e: tenorquant_core::Error| {
                            single_validation("cms_swap_tenor", e.to_string())
                        })?;
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let ccy = currency_from_index(&conv.index)?;
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let cal = reference.calendar(&conv.accrual_calendar)?;
                let spot = cal.add_business_days(t_date, conv.spot_lag)?;
                let termination = leg_t.add_to(spot)?;
                let cms_sched = ScheduleSpec {
                    effective_date: spot,
                    termination_date: termination,
                    frequency: conv.fixed_frequency,
                    roll: conv.roll,
                    business_day_convention: conv.business_day_convention,
                    accrual_calendar: conv.accrual_calendar.clone(),
                    payment_calendar: conv.payment_calendar.clone(),
                    payment_lag: conv.payment_lag,
                    fixing_offset: -conv.spot_lag,
                    generation: GenerationDirection::Backward,
                    stub: StubConvention::Short,
                };
                let cms_leg = CmsLeg::from_schedule(
                    CmsLegSpec {
                        schedule: cms_sched.clone(),
                        cms_swap_tenor: cms_t,
                        notional: *notional,
                        day_count: conv.fixed_day_count,
                        currency: ccy,
                        gearing: 1.0,
                        spread: 0.0,
                        payoff: CmsPayoffKind::Swaplet,
                        replication: *replication,
                    },
                    &conv,
                    reference,
                )?;
                let probe_swap = CmsSwap {
                    cms_leg: cms_leg.clone(),
                    funding_leg: CmsFundingLeg::Fixed(FixedLeg {
                        schedule: cms_sched.clone(),
                        notional: *notional,
                        notional_schedule: None,
                        fixed_rate: fixed_rate.unwrap_or(0.0),
                        day_count: conv.fixed_day_count,
                        currency: ccy,
                    }),
                    pay_cms: *pay_cms,
                };
                let par = probe_swap.fair_funding_rate_or_spread(engine, context)?;
                let final_swap = match fixed_rate {
                    Some(_) => probe_swap,
                    None => CmsSwap {
                        cms_leg,
                        funding_leg: CmsFundingLeg::Fixed(FixedLeg {
                            schedule: cms_sched,
                            notional: *notional,
                            notional_schedule: None,
                            fixed_rate: par,
                            day_count: conv.fixed_day_count,
                            currency: ccy,
                        }),
                        pay_cms: *pay_cms,
                    },
                };
                (Instrument::new(final_swap), ccy, Some(par), None, None)
            }
            TradeKind::Bill {
                currency,
                settlement_date,
                maturity_date,
                notional,
                day_count,
            } => {
                let ccy = Currency::new(currency)
                    .map_err(|e| single_validation("currency", e.to_string()))?;
                let bill = ZeroCouponBill {
                    currency: ccy,
                    settlement: *settlement_date,
                    maturity: *maturity_date,
                    notional: *notional,
                    day_count: *day_count,
                    redemption: 1.0,
                    quote_key: QuoteKey {
                        instrument: InstrumentKey::Security("BILL.INTERNAL".parse()?),
                        measure: Measure::Price,
                        side: Side::Mid,
                    },
                };
                let clean = bill.clean_price(engine, context)?;
                let bey = bill.bond_equivalent_yield(clean)?;
                (Instrument::new(bill), ccy, Some(bey), Some(0.0), None)
            }
            TradeKind::Frn {
                convention,
                issue_date,
                maturity_date,
                quoted_margin,
                notional,
                frequency,
            } => {
                let conv_id = convention.parse().map_err(|e: tenorquant_core::Error| {
                    single_validation("convention", e.to_string())
                })?;
                let conv = reference
                    .get::<InstrumentConventionCatalogue>(&conv_id)
                    .map_err(|e| single_validation("convention", e.to_string()))?;
                enforce_convention_verification(
                    conv.status,
                    "rates convention",
                    conv.id.as_str(),
                    "trade.convention",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let ccy = currency_from_index(&conv.index)?;
                let frn_index = match &conv.rfr_fixing {
                    Some(fixing) => FrnIndex::CompoundedRfr {
                        index: conv.index.clone(),
                        fixing: fixing.clone(),
                    },
                    None => FrnIndex::Ibor {
                        index: conv.index.clone(),
                        tenor: Tenor::Months(3),
                    },
                };
                let frn = FloatingRateNote {
                    schedule: ScheduleSpec {
                        effective_date: *issue_date,
                        termination_date: *maturity_date,
                        frequency: *frequency,
                        roll: RollConvention::EffectiveDay,
                        business_day_convention: conv.business_day_convention,
                        accrual_calendar: conv.accrual_calendar.clone(),
                        payment_calendar: conv.payment_calendar.clone(),
                        payment_lag: conv.payment_lag,
                        fixing_offset: if conv.rfr_fixing.is_some() {
                            0
                        } else {
                            -conv.spot_lag
                        },
                        generation: GenerationDirection::Backward,
                        stub: StubConvention::Short,
                    },
                    notional: *notional,
                    quoted_margin: *quoted_margin,
                    day_count: conv.floating_day_count,
                    currency: ccy,
                    settlement: market.as_of_date(),
                    redemption: 1.0,
                    index: frn_index,
                    quote_key: QuoteKey {
                        instrument: InstrumentKey::Security("FRN.INTERNAL".parse()?),
                        measure: Measure::Price,
                        side: Side::Mid,
                    },
                };
                let acc = frn.accrued_interest(market.as_of_date(), engine, context)?;
                (
                    Instrument::new(frn),
                    ccy,
                    Some(*quoted_margin),
                    Some(acc * self.quantity),
                    None,
                )
            }
            TradeKind::FxOption {
                pair,
                expiry_or_tenor,
                strike,
                base_notional,
                call,
                settlement_currency,
                volatility,
                trade_date,
            } => {
                let parsed_pair =
                    parse_currency_pair(pair).map_err(|m| single_validation("pair", m))?;
                let pair_conv = reference
                    .currency_pair(&parsed_pair)
                    .map_err(|e| single_validation("pair", e.to_string()))?;
                enforce_convention_verification(
                    pair_conv.status,
                    "FX pair convention",
                    &parsed_pair.code(),
                    "trade.pair",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                let opt_conv_id: ConventionId = format!("FX.{}.OPT", parsed_pair.code()).parse()?;
                let opt_conv = reference
                    .get::<FxOptionConventionCatalogue>(&opt_conv_id)
                    .ok();
                if let Some(oc) = &opt_conv {
                    enforce_convention_verification(
                        oc.status,
                        "FX option convention",
                        oc.id.as_str(),
                        "trade.pair",
                        allow_prov,
                        &mut validation,
                        &mut diagnostics,
                    );
                }
                let settle_ccy = match settlement_currency {
                    Some(code) => Currency::new(code)
                        .map_err(|e| single_validation("settlement_currency", e.to_string()))?,
                    None => opt_conv
                        .as_ref()
                        .map_or(parsed_pair.quote, |oc| oc.premium_currency),
                };
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let (expiry, delivery, dc) = resolve_fx_option_dates(
                    reference,
                    &parsed_pair,
                    opt_conv.as_deref(),
                    t_date,
                    expiry_or_tenor,
                )?;
                let fair_fwd = fx_forward_curve(engine, &parsed_pair)?.value(delivery)?;
                let opt = FxVanillaOption {
                    pair: parsed_pair,
                    base_notional: *base_notional,
                    strike: *strike,
                    option_type: if *call {
                        OptionType::Call
                    } else {
                        OptionType::Put
                    },
                    expiry,
                    delivery,
                    settlement_currency: settle_ccy,
                    day_count: dc,
                    volatility_override: *volatility,
                };
                (Instrument::new(opt), settle_ccy, Some(fair_fwd), None, None)
            }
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
            } => {
                let parsed_pair =
                    parse_currency_pair(pair).map_err(|m| single_validation("pair", m))?;
                let pair_conv = reference
                    .currency_pair(&parsed_pair)
                    .map_err(|e| single_validation("pair", e.to_string()))?;
                enforce_convention_verification(
                    pair_conv.status,
                    "FX pair convention",
                    &parsed_pair.code(),
                    "trade.pair",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                let opt_conv_id: ConventionId = format!("FX.{}.OPT", parsed_pair.code()).parse()?;
                let opt_conv = reference
                    .get::<FxOptionConventionCatalogue>(&opt_conv_id)
                    .ok();
                if let Some(oc) = &opt_conv {
                    enforce_convention_verification(
                        oc.status,
                        "FX option convention",
                        oc.id.as_str(),
                        "trade.pair",
                        allow_prov,
                        &mut validation,
                        &mut diagnostics,
                    );
                }
                let settle_ccy = match settlement_currency {
                    Some(code) => Currency::new(code)
                        .map_err(|e| single_validation("settlement_currency", e.to_string()))?,
                    None => opt_conv
                        .as_ref()
                        .map_or(parsed_pair.quote, |oc| oc.premium_currency),
                };
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let (expiry, delivery, dc) = resolve_fx_option_dates(
                    reference,
                    &parsed_pair,
                    opt_conv.as_deref(),
                    t_date,
                    expiry_or_tenor,
                )?;
                let fair_fwd = fx_forward_curve(engine, &parsed_pair)?.value(delivery)?;
                let dig = FxDigitalOption {
                    pair: parsed_pair,
                    payout: *payout,
                    strike: *strike,
                    option_type: if *call {
                        OptionType::Call
                    } else {
                        OptionType::Put
                    },
                    payoff: *payoff,
                    replication: *replication,
                    expiry,
                    delivery,
                    settlement_currency: settle_ccy,
                    day_count: dc,
                    volatility_override: *volatility,
                };
                (Instrument::new(dig), settle_ccy, Some(fair_fwd), None, None)
            }
            TradeKind::IndexForward {
                index,
                expiry_or_tenor,
                strike,
                multiplier,
                long,
                settlement_date,
                trade_date,
            } => {
                let idx_id: IndexId =
                    index.trim().parse().map_err(|e: tenorquant_core::Error| {
                        single_validation("index", e.to_string())
                    })?;
                let (eq_ccy, eq_cal) = match equity_index(reference, &idx_id) {
                    Ok(idx_meta) => {
                        enforce_convention_verification(
                            idx_meta.status,
                            "equity index",
                            idx_meta.id.as_str(),
                            "trade.index",
                            allow_prov,
                            &mut validation,
                            &mut diagnostics,
                        );
                        (idx_meta.currency, idx_meta.calendar.clone())
                    }
                    Err(_) => {
                        let stk = single_stock(reference, &idx_id)
                            .map_err(|e| single_validation("index", e.to_string()))?;
                        enforce_convention_verification(
                            stk.status,
                            "single stock",
                            stk.id.as_str(),
                            "trade.index",
                            allow_prov,
                            &mut validation,
                            &mut diagnostics,
                        );
                        (stk.currency, stk.calendar.clone())
                    }
                };
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let expiry =
                    resolve_equity_index_date(reference, &eq_cal, t_date, expiry_or_tenor)?;
                let settlement = settlement_date.unwrap_or(expiry);
                let fwd = IndexForward {
                    index: idx_id.clone(),
                    currency: eq_ccy,
                    multiplier: *multiplier,
                    strike: *strike,
                    expiry,
                    settlement,
                    long: *long,
                    quote_key: dummy_template_key(
                        &format!("EQ.FWD.{idx_id}"),
                        Tenor::Months(3),
                        Measure::Price,
                    )?,
                };
                let fair_fwd = fwd.fair_forward(engine, context)?;
                (Instrument::new(fwd), eq_ccy, Some(fair_fwd), None, None)
            }
            TradeKind::IndexFuture {
                contract_id,
                expiry_or_month,
                quoted_price,
                contracts,
                long,
                trade_date,
            } => {
                let conv_id: ConventionId =
                    contract_id
                        .trim()
                        .parse()
                        .map_err(|e: tenorquant_core::Error| {
                            single_validation("contract_id", e.to_string())
                        })?;
                let fut_spec = listed_future_contract(reference, &conv_id)
                    .map_err(|e| single_validation("contract_id", e.to_string()))?;
                enforce_convention_verification(
                    fut_spec.status,
                    "listed future contract",
                    fut_spec.id.as_str(),
                    "trade.contract_id",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                let idx_meta = equity_index(reference, &fut_spec.underlying)
                    .map_err(|e| single_validation("contract_id", e.to_string()))?;
                enforce_convention_verification(
                    idx_meta.status,
                    "equity index",
                    idx_meta.id.as_str(),
                    "trade.contract_id",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let expiry =
                    resolve_future_contract_expiry(t_date, expiry_or_month, &fut_spec, reference)
                        .map_err(|m| single_validation("expiry_or_month", m))?;
                let fut = IndexFuture {
                    contract_id: conv_id.clone(),
                    expiry,
                    quoted_price: *quoted_price,
                    contracts: *contracts,
                    long: *long,
                    quote_key: dummy_template_key(
                        conv_id.as_str(),
                        Tenor::Months(3),
                        Measure::Price,
                    )?,
                };
                let fair_px = fut.fair_price(engine, context)?;
                (
                    Instrument::new(fut),
                    fut_spec.currency,
                    Some(fair_px),
                    None,
                    None,
                )
            }
            TradeKind::IndexOption {
                contract_id,
                expiry_or_month,
                strike,
                call,
                contracts,
                long,
                volatility,
                trade_date,
            } => {
                let conv_id: ConventionId =
                    contract_id
                        .trim()
                        .parse()
                        .map_err(|e: tenorquant_core::Error| {
                            single_validation("contract_id", e.to_string())
                        })?;
                let opt_spec = listed_option_contract(reference, &conv_id)
                    .map_err(|e| single_validation("contract_id", e.to_string()))?;
                enforce_convention_verification(
                    opt_spec.status,
                    "listed option contract",
                    opt_spec.id.as_str(),
                    "trade.contract_id",
                    allow_prov,
                    &mut validation,
                    &mut diagnostics,
                );
                if let Ok(idx_meta) = equity_index(reference, &opt_spec.underlying) {
                    enforce_convention_verification(
                        idx_meta.status,
                        "equity index",
                        idx_meta.id.as_str(),
                        "trade.contract_id",
                        allow_prov,
                        &mut validation,
                        &mut diagnostics,
                    );
                } else {
                    let stk = single_stock(reference, &opt_spec.underlying)
                        .map_err(|e| single_validation("contract_id", e.to_string()))?;
                    enforce_convention_verification(
                        stk.status,
                        "single stock",
                        stk.id.as_str(),
                        "trade.contract_id",
                        allow_prov,
                        &mut validation,
                        &mut diagnostics,
                    );
                }
                if !validation.is_empty() {
                    return Err(Error::Validation(validation));
                }
                let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
                let expiry =
                    resolve_equity_contract_expiry(t_date, expiry_or_month, &opt_spec, reference)
                        .map_err(|m| single_validation("expiry_or_month", m))?;
                let fair_fwd = equity_forward_price(engine, context, &opt_spec.underlying, expiry)?;
                let opt = ListedIndexOption {
                    contract_id: conv_id.clone(),
                    expiry,
                    strike: *strike,
                    option_type: if *call {
                        OptionType::Call
                    } else {
                        OptionType::Put
                    },
                    contracts: *contracts,
                    long: *long,
                    day_count: DayCount::Act365F,
                    volatility_override: *volatility,
                    quote_key: dummy_template_key(
                        conv_id.as_str(),
                        Tenor::Months(3),
                        Measure::LognormalVol,
                    )?,
                };
                (
                    Instrument::new(opt),
                    opt_spec.currency,
                    Some(fair_fwd),
                    None,
                    None,
                )
            }
            TradeKind::Custom {
                instrument,
                currency,
                ..
            } => (instrument.clone(), *currency, None, None, None),
            TradeKind::EnvelopePayload(spec) => crate::specialized::resolve_payload(
                &self.id,
                self.quantity,
                spec,
                market,
                engine,
                overrides,
                &mut diagnostics,
            )?,
        };

        let mut final_hints = hints;
        if final_hints.primary_currency.is_none() {
            final_hints.primary_currency = Some(currency);
        }

        let resolved_discount_curve = engine
            .discount_route_id(currency, currency)
            .map(ToString::to_string);
        let resolved_forecast_curve = final_hints.primary_index.as_ref().and_then(|idx| {
            let route_id =
                tenorquant_market::MarketObjectId::<tenorquant_rates::ForecastRoutingKind>::new(
                    tenorquant_rates::FORECAST_ROUTING_ID,
                )
                .ok()?;
            engine
                .get::<tenorquant_rates::ForecastRoutingKind>(&route_id)
                .ok()?
                .curve_for(idx)
                .ok()
                .map(|c| c.to_string())
        });

        let fva = if let Some(pol) = &self.valuation_policy
            && let Some(funded_pol) = pol.as_funded_for_fva()
        {
            let funded_engine = crate::policy::apply_deal_policy_to_engine_market(
                base_engine,
                context,
                Some(&funded_pol),
                overrides,
                &final_hints,
            )?;
            let clean_raw = *raw_instrument.price(engine, context)?.pv();
            let funded_raw = *raw_instrument.price(&funded_engine, context)?.pv();
            Some((clean_raw - funded_raw) * self.quantity)
        } else {
            None
        };

        let needs_policy_wrapper = self
            .valuation_policy
            .as_ref()
            .is_some_and(|p| !p.is_noop())
            || overrides.is_some_and(|o| o.has_market_level_overrides());
        let instrument = if needs_policy_wrapper {
            raw_instrument.with_market_transform(crate::policy::PolicyRoutedPriceable {
                policy: self.valuation_policy.clone(),
                overrides: self.convention_overrides.clone(),
                hints: final_hints,
            })
        } else {
            raw_instrument
        };

        let mut analytics = AnalyticsTrade::new(&self.id, instrument, self.quantity, currency)?
            .with_cashflows(self.cashflows.clone());
        if let Some(conv_pair) = self.conversion.or_else(|| {
            reporting_currency.and_then(|rep| infer_conversion_pair(currency, rep, market))
        }) {
            analytics = analytics.with_conversion(conv_pair);
        }

        Ok(ResolvedTrade {
            analytics,
            par_rate_or_spread: par_val,
            accrued: accrued_val,
            fva,
            resolved_discount_curve,
            resolved_forecast_curve,
            credit_metrics,
            diagnostics,
        })
    }

    fn routing_hints(
        &self,
        reference: &tenorquant_data::ReferenceData,
        as_of: Date,
    ) -> crate::policy::ValuationRoutingHints {
        let mut hints = match &self.kind {
            TradeKind::EnvelopePayload(spec) => {
                crate::specialized::payload_routing_hints(spec, reference)
            }
            TradeKind::Ois { convention, .. }
            | TradeKind::Deposit { convention, .. }
            | TradeKind::Fra { convention, .. }
            | TradeKind::Frn { convention, .. }
            | TradeKind::Swaption { convention, .. }
            | TradeKind::CapFloor { convention, .. }
            | TradeKind::CmsSwap { convention, .. } => {
                let mut h = crate::policy::ValuationRoutingHints::default();
                if let Ok(cid) = convention.parse::<ConventionId>()
                    && let Ok(conv) = reference.get::<InstrumentConventionCatalogue>(&cid)
                {
                    h.primary_currency = currency_from_index(&conv.index).ok();
                    h.primary_index = Some(conv.index.clone());
                }
                h
            }
            TradeKind::FixedBond { currency, .. } | TradeKind::Bill { currency, .. } => {
                crate::policy::ValuationRoutingHints {
                    primary_currency: Currency::new(currency).ok(),
                    ..Default::default()
                }
            }
            TradeKind::FxForward { pair, .. }
            | TradeKind::FxSwap { pair, .. }
            | TradeKind::FxOption { pair, .. }
            | TradeKind::FxDigital { pair, .. } => {
                let mut h = crate::policy::ValuationRoutingHints::default();
                if let Ok(p) = parse_currency_pair(pair) {
                    h.primary_currency = Some(p.quote);
                    h.secondary_currency = Some(p.base);
                }
                h
            }
            TradeKind::CrossCurrencySwap {
                base_ois_convention,
                quote_ois_convention,
                ..
            } => {
                let mut h = crate::policy::ValuationRoutingHints::default();
                if let Ok(q_id) = quote_ois_convention.parse::<ConventionId>()
                    && let Ok(q_conv) = reference.get::<InstrumentConventionCatalogue>(&q_id)
                {
                    h.primary_currency = currency_from_index(&q_conv.index).ok();
                    h.primary_index = Some(q_conv.index.clone());
                }
                if let Ok(b_id) = base_ois_convention.parse::<ConventionId>()
                    && let Ok(b_conv) = reference.get::<InstrumentConventionCatalogue>(&b_id)
                {
                    h.secondary_currency = currency_from_index(&b_conv.index).ok();
                    h.secondary_index = Some(b_conv.index.clone());
                }
                h
            }
            TradeKind::StandardCds { credit_id, .. } | TradeKind::RiskyBond { credit_id, .. } => {
                let mut h = crate::policy::ValuationRoutingHints::default();
                if let Ok(k) = parse_credit_curve_key(credit_id) {
                    h.primary_currency = Some(k.currency);
                }
                h
            }
            TradeKind::IndexForward { index, .. } => {
                let mut h = crate::policy::ValuationRoutingHints::default();
                if let Ok(idx) = index.trim().parse::<IndexId>() {
                    if let Ok(meta) = equity_index(reference, &idx) {
                        h.primary_currency = Some(meta.currency);
                    } else if let Ok(stk) = single_stock(reference, &idx) {
                        h.primary_currency = Some(stk.currency);
                    }
                    h.equity_underlying = Some(idx);
                }
                h
            }
            TradeKind::IndexFuture { contract_id, .. } => {
                let mut h = crate::policy::ValuationRoutingHints::default();
                if let Ok(cid) = contract_id.trim().parse::<ConventionId>()
                    && let Ok(spec) = listed_future_contract(reference, &cid)
                {
                    h.primary_currency = Some(spec.currency);
                    h.equity_underlying = Some(spec.underlying.clone());
                }
                h
            }
            TradeKind::IndexOption { contract_id, .. } => {
                let mut h = crate::policy::ValuationRoutingHints::default();
                if let Ok(cid) = contract_id.trim().parse::<ConventionId>()
                    && let Ok(spec) = listed_option_contract(reference, &cid)
                {
                    h.primary_currency = Some(spec.currency);
                    h.equity_underlying = Some(spec.underlying.clone());
                }
                h
            }
            TradeKind::Custom { currency, .. } => crate::policy::ValuationRoutingHints {
                primary_currency: Some(*currency),
                ..Default::default()
            },
        };
        if let Some(ov) = &self.convention_overrides
            && ov.current_period_fixing.is_some()
            && let Some(idx) = &hints.primary_index
        {
            if let Some(eff) = ov.effective_date {
                hints.current_fixing_dates.push((idx.clone(), eff));
            }
            hints.current_fixing_dates.push((idx.clone(), as_of));
        }
        hints
    }
}

fn infer_conversion_pair(from: Currency, to: Currency, market: &Market) -> Option<CurrencyPair> {
    if from == to {
        return None;
    }
    market
        .fx_pairs()
        .iter()
        .copied()
        .find(|p| (p.base == from && p.quote == to) || (p.quote == from && p.base == to))
}

fn resolve_fx_option_dates(
    reference: &tenorquant_data::ReferenceData,
    pair: &CurrencyPair,
    opt_conv: Option<&tenorquant_fx::FxOptionConvention>,
    trade_date: Date,
    tenor_or_date: &str,
) -> Result<(Date, Date, DayCount)> {
    let trimmed = tenor_or_date.trim();
    if trimmed.len() == 10 && trimmed.as_bytes().get(4) == Some(&b'-') {
        let expiry: Date = trimmed.parse()?;
        let delivery = fx_settlement_date(reference, pair, expiry)?;
        let dc = opt_conv.map_or(DayCount::Act365F, |oc| oc.volatility_day_count);
        return Ok((expiry, delivery, dc));
    }
    let tenor: Tenor = trimmed.parse()?;
    if let Some(oc) = opt_conv {
        let (expiry, delivery) = oc.dates_for_tenor(trade_date, tenor, reference)?;
        Ok((expiry, delivery, oc.volatility_day_count))
    } else {
        let joint = tenorquant_market::fx_settlement_calendar(reference, pair)?;
        let unadj = tenor.add_to(trade_date)?;
        let expiry = joint.adjust(unadj, BusinessDayConvention::ModifiedFollowing)?;
        let delivery = fx_settlement_date(reference, pair, expiry)?;
        Ok((expiry, delivery, DayCount::Act365F))
    }
}

fn resolve_fx_date(
    reference: &tenorquant_data::ReferenceData,
    pair: &CurrencyPair,
    trade_date: Date,
    tenor_or_date: &str,
) -> Result<Date> {
    let trimmed = tenor_or_date.trim();
    if trimmed.len() == 10 && trimmed.as_bytes().get(4) == Some(&b'-') {
        return Ok(trimmed.parse::<Date>()?);
    }
    let tenor: Tenor = trimmed.parse()?;
    let spot = fx_settlement_date(reference, pair, trade_date)?;
    let joint = tenorquant_market::fx_settlement_calendar(reference, pair)?;
    let unadj = tenor.add_to(spot)?;
    Ok(joint.adjust(unadj, BusinessDayConvention::ModifiedFollowing)?)
}

fn resolve_equity_index_date(
    reference: &tenorquant_data::ReferenceData,
    calendar_id: &tenorquant_core::CalendarId,
    trade_date: Date,
    tenor_or_date: &str,
) -> Result<Date> {
    let trimmed = tenor_or_date.trim();
    if trimmed.len() == 10 && trimmed.as_bytes().get(4) == Some(&b'-') {
        return Ok(trimmed.parse::<Date>()?);
    }
    let tenor: Tenor = trimmed.parse()?;
    let cal = reference.calendar(calendar_id)?;
    let unadj = tenor.add_to(trade_date)?;
    Ok(cal.adjust(unadj, BusinessDayConvention::ModifiedFollowing)?)
}

fn resolve_future_contract_expiry(
    trade_date: Date,
    token: &str,
    contract: &tenorquant_equity::ListedFutureContract,
    reference: &tenorquant_data::ReferenceData,
) -> std::result::Result<Date, String> {
    let trimmed = token.trim();
    if trimmed.len() == 10 && trimmed.as_bytes().get(4) == Some(&b'-') {
        return trimmed.parse::<Date>().map_err(|e| e.to_string());
    }
    if let Ok((year, month)) = parse_contract_month_code(trimmed) {
        return contract
            .expiry_date_with_reference_data(year, month, reference)
            .map_err(|e| e.to_string());
    }
    let tenor: Tenor = trimmed
        .parse()
        .map_err(|e: tenorquant_core::Error| e.to_string())?;
    let cal = reference
        .calendar(&contract.calendar)
        .map_err(|e| e.to_string())?;
    let unadj = tenor.add_to(trade_date).map_err(|e| e.to_string())?;
    cal.adjust(unadj, BusinessDayConvention::ModifiedFollowing)
        .map_err(|e| e.to_string())
}

fn dummy_template_key(
    convention: &str,
    tenor: Tenor,
    measure: Measure,
) -> tenorquant_market::Result<QuoteKey> {
    Ok(QuoteKey {
        instrument: InstrumentKey::Template(Template {
            convention: convention.parse()?,
            term: Term::Tenor(tenor),
            strike: None,
        }),
        measure,
        side: Side::Mid,
    })
}

fn single_validation(path: &str, message: impl Into<String>) -> Error {
    let mut report = ValidationReport::new();
    report.push(path, message);
    Error::Validation(report)
}

#[derive(Default)]
struct CommonTradeFields {
    quantity: Option<f64>,
    conversion: Option<CurrencyPair>,
    cashflows: Vec<ScheduledCashflow>,
    metadata: TradeMetadata,
    valuation_policy: Option<crate::policy::ValuationPolicySpec>,
    convention_overrides: Option<crate::policy::ConventionOverridesSpec>,
}

impl CommonTradeFields {
    fn validate_and_wrap(self, id: String, kind: TradeKind) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if id.trim().is_empty() {
            report.push("id", "trade identifier cannot be empty");
        }
        let quantity = self.quantity.unwrap_or(1.0);
        if !quantity.is_finite() {
            report.push("quantity", "trade quantity must be finite");
        }
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }
        Ok(Trade {
            id,
            quantity,
            conversion: self.conversion,
            cashflows: self.cashflows,
            metadata: self.metadata,
            valuation_policy: self.valuation_policy,
            convention_overrides: self.convention_overrides,
            kind,
        })
    }
}

macro_rules! impl_common_builder_methods {
    ($builder:ident) => {
        impl $builder {
            /// Sets the position quantity multiplier (defaults to `1.0`).
            pub fn quantity(mut self, quantity: f64) -> Self {
                self.common.quantity = Some(quantity);
                self
            }

            /// Sets an explicit FX conversion pair for reporting-currency valuation.
            pub fn conversion(mut self, pair: CurrencyPair) -> Self {
                self.common.conversion = Some(pair);
                self
            }

            /// Attaches scheduled contractual cashflows for EOD lifecycle and P&L explain.
            pub fn cashflows(mut self, cashflows: Vec<ScheduledCashflow>) -> Self {
                self.common.cashflows = cashflows;
                self
            }

            /// Assigns a desk label used for `Book` subtotals.
            pub fn desk(mut self, desk: impl Into<String>) -> Self {
                self.common.metadata.desk = Some(desk.into());
                self
            }

            /// Assigns a strategy label used for `Book` subtotals.
            pub fn strategy(mut self, strategy: impl Into<String>) -> Self {
                self.common.metadata.strategy = Some(strategy.into());
                self
            }

            /// Assigns a counterparty code.
            pub fn counterparty(mut self, counterparty: impl Into<String>) -> Self {
                self.common.metadata.counterparty = Some(counterparty.into());
                self
            }

            /// Assigns a CSA / collateral agreement identifier.
            pub fn csa(mut self, csa: impl Into<String>) -> Self {
                self.common.metadata.csa = Some(csa.into());
                self
            }

            /// Attaches a deal-level curve routing and treasury funding policy.
            pub fn valuation_policy(mut self, policy: crate::policy::ValuationPolicySpec) -> Self {
                self.common.valuation_policy = Some(policy);
                self
            }

            /// Attaches deal-level convention, schedule, amortization, fixing, or equity overrides.
            pub fn convention_overrides(
                mut self,
                overrides: crate::policy::ConventionOverridesSpec,
            ) -> Self {
                self.common.convention_overrides = Some(overrides);
                self
            }
        }
    };
}

/// Builder for convention-driven overnight indexed swaps ([`Trade::ois`]).
pub struct OisTradeBuilder {
    id: String,
    convention: String,
    tenor: String,
    notional: f64,
    fixed_rate: Option<f64>,
    pay_fixed: bool,
    trade_date: Option<Date>,
    clearing_profile: Option<String>,
    common: CommonTradeFields,
}

impl OisTradeBuilder {
    /// Sets positive swap notional in currency units (defaults to `1_000_000.0`).
    pub fn notional(mut self, notional: f64) -> Self {
        self.notional = notional;
        self
    }

    /// Sets the fixed coupon rate as a decimal; omit to strike at par on valuation.
    pub fn fixed_rate(mut self, fixed_rate: f64) -> Self {
        self.fixed_rate = Some(fixed_rate);
        self
    }

    /// Sets whether the fixed leg is paid (`true`, default) or received (`false`).
    pub fn pay_fixed(mut self, pay_fixed: bool) -> Self {
        self.pay_fixed = pay_fixed;
        self
    }

    /// Sets an explicit trade date; omit to use the market's `as_of` date.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Applies an explicit CCP clearing settlement profile (such as `"EUREX.CHF.SARON.OIS.0D"`).
    pub fn clearing_profile(mut self, profile: impl Into<String>) -> Self {
        self.clearing_profile = Some(profile.into());
        self
    }

    /// Validates trade identity and constructs an immutable [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] for an empty ID or non-finite quantity/notional.
    pub fn build(self) -> Result<Trade> {
        if !self.notional.is_finite() || self.notional <= 0.0 {
            return Err(single_validation(
                "notional",
                "OIS notional must be positive and finite",
            ));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::Ois {
                convention: self.convention,
                tenor: self.tenor,
                notional: self.notional,
                fixed_rate: self.fixed_rate,
                pay_fixed: self.pay_fixed,
                trade_date: self.trade_date,
                clearing_profile: self.clearing_profile,
            },
        )
    }
}
impl_common_builder_methods!(OisTradeBuilder);

/// Builder for convention-driven money-market deposits ([`Trade::deposit`]).
pub struct DepositTradeBuilder {
    id: String,
    convention: String,
    tenor: String,
    notional: f64,
    rate: Option<f64>,
    trade_date: Option<Date>,
    common: CommonTradeFields,
}

impl DepositTradeBuilder {
    /// Sets deposit notional (defaults to `1_000_000.0`).
    pub fn notional(mut self, notional: f64) -> Self {
        self.notional = notional;
        self
    }

    /// Sets fixed deposit rate; omit for par rate.
    pub fn rate(mut self, rate: f64) -> Self {
        self.rate = Some(rate);
        self
    }

    /// Sets trade date; omit to use market `as_of`.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Validates and builds the deposit [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on invalid ID or notional.
    pub fn build(self) -> Result<Trade> {
        if !self.notional.is_finite() || self.notional <= 0.0 {
            return Err(single_validation("notional", "notional must be positive"));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::Deposit {
                convention: self.convention,
                tenor: self.tenor,
                notional: self.notional,
                rate: self.rate,
                trade_date: self.trade_date,
            },
        )
    }
}
impl_common_builder_methods!(DepositTradeBuilder);

/// Builder for forward rate agreements ([`Trade::fra`]).
pub struct FraTradeBuilder {
    id: String,
    convention: String,
    start_tenor: String,
    length_tenor: String,
    notional: f64,
    fixed_rate: Option<f64>,
    trade_date: Option<Date>,
    common: CommonTradeFields,
}

impl FraTradeBuilder {
    /// Sets FRA notional (defaults to `1_000_000.0`).
    pub fn notional(mut self, notional: f64) -> Self {
        self.notional = notional;
        self
    }

    /// Sets contracted FRA rate; omit for fair forward rate.
    pub fn fixed_rate(mut self, rate: f64) -> Self {
        self.fixed_rate = Some(rate);
        self
    }

    /// Sets trade date; omit to use market `as_of`.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Validates and builds the FRA [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on invalid ID or notional.
    pub fn build(self) -> Result<Trade> {
        if !self.notional.is_finite() || self.notional <= 0.0 {
            return Err(single_validation("notional", "notional must be positive"));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::Fra {
                convention: self.convention,
                start_tenor: self.start_tenor,
                length_tenor: self.length_tenor,
                notional: self.notional,
                fixed_rate: self.fixed_rate,
                trade_date: self.trade_date,
            },
        )
    }
}
impl_common_builder_methods!(FraTradeBuilder);

/// Builder for fixed-coupon bullet bonds ([`Trade::fixed_bond`]).
pub struct FixedBondTradeBuilder {
    id: String,
    currency: String,
    issue_date: Date,
    maturity_date: Date,
    coupon_rate: f64,
    notional: f64,
    frequency: Frequency,
    day_count: DayCount,
    common: CommonTradeFields,
}

impl FixedBondTradeBuilder {
    /// Sets bond face notional (defaults to `1_000_000.0`).
    pub fn notional(mut self, notional: f64) -> Self {
        self.notional = notional;
        self
    }

    /// Sets coupon frequency (defaults to `SemiAnnual`).
    pub fn frequency(mut self, frequency: Frequency) -> Self {
        self.frequency = frequency;
        self
    }

    /// Sets coupon accrual day count (defaults to `ActActIcma`).
    pub fn day_count(mut self, day_count: DayCount) -> Self {
        self.day_count = day_count;
        self
    }

    /// Validates and builds the fixed-rate bond [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on invalid dates, coupon, or notional.
    pub fn build(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if self.issue_date >= self.maturity_date {
            report.push("maturity_date", "maturity must follow issue date");
        }
        if !self.notional.is_finite() || self.notional <= 0.0 {
            report.push("notional", "bond face notional must be positive");
        }
        if !self.coupon_rate.is_finite() || self.coupon_rate < 0.0 {
            report.push("coupon_rate", "coupon rate must be non-negative");
        }
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::FixedBond {
                currency: self.currency,
                issue_date: self.issue_date,
                maturity_date: self.maturity_date,
                coupon_rate: self.coupon_rate,
                notional: self.notional,
                frequency: self.frequency,
                day_count: self.day_count,
            },
        )
    }
}
impl_common_builder_methods!(FixedBondTradeBuilder);

/// Builder for deliverable FX forwards ([`Trade::fx_forward`]).
pub struct FxForwardTradeBuilder {
    id: String,
    pair: String,
    settlement_or_tenor: String,
    base_notional: f64,
    fixed_forward: Option<f64>,
    trade_date: Option<Date>,
    common: CommonTradeFields,
}

impl FxForwardTradeBuilder {
    /// Sets base-currency notional (defaults to `1_000_000.0`).
    pub fn base_notional(mut self, notional: f64) -> Self {
        self.base_notional = notional;
        self
    }

    /// Sets contracted outright forward rate; omit for fair CIP forward.
    pub fn fixed_forward(mut self, rate: f64) -> Self {
        self.fixed_forward = Some(rate);
        self
    }

    /// Sets trade date; omit to use market `as_of`.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Validates and builds the FX forward [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on invalid notional or ID.
    pub fn build(self) -> Result<Trade> {
        if !self.base_notional.is_finite() || self.base_notional <= 0.0 {
            return Err(single_validation(
                "base_notional",
                "notional must be positive",
            ));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::FxForward {
                pair: self.pair,
                settlement_or_tenor: self.settlement_or_tenor,
                base_notional: self.base_notional,
                fixed_forward: self.fixed_forward,
                trade_date: self.trade_date,
            },
        )
    }
}
impl_common_builder_methods!(FxForwardTradeBuilder);

/// Builder for deliverable FX swaps ([`Trade::fx_swap`]).
pub struct FxSwapTradeBuilder {
    id: String,
    pair: String,
    near_tenor: String,
    far_tenor: String,
    base_notional: f64,
    near_rate: Option<f64>,
    far_rate: Option<f64>,
    trade_date: Option<Date>,
    common: CommonTradeFields,
}

impl FxSwapTradeBuilder {
    /// Sets base-currency notional (defaults to `1_000_000.0`).
    pub fn base_notional(mut self, notional: f64) -> Self {
        self.base_notional = notional;
        self
    }

    /// Sets near-leg exchange rate; omit for fair near forward.
    pub fn near_rate(mut self, rate: f64) -> Self {
        self.near_rate = Some(rate);
        self
    }

    /// Sets far-leg exchange rate; omit for fair far forward.
    pub fn far_rate(mut self, rate: f64) -> Self {
        self.far_rate = Some(rate);
        self
    }

    /// Sets trade date; omit to use market `as_of`.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Validates and builds the FX swap [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on invalid notional or ID.
    pub fn build(self) -> Result<Trade> {
        if !self.base_notional.is_finite() || self.base_notional <= 0.0 {
            return Err(single_validation(
                "base_notional",
                "notional must be positive",
            ));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::FxSwap {
                pair: self.pair,
                near_tenor: self.near_tenor,
                far_tenor: self.far_tenor,
                base_notional: self.base_notional,
                near_rate: self.near_rate,
                far_rate: self.far_rate,
                trade_date: self.trade_date,
            },
        )
    }
}
impl_common_builder_methods!(FxSwapTradeBuilder);

/// Builder for interdealer RFR/RFR cross-currency basis swaps ([`Trade::cross_currency_swap`]).
pub struct XcsTradeBuilder {
    id: String,
    base_ois_convention: String,
    quote_ois_convention: String,
    tenor: String,
    base_notional: f64,
    base_spread: Option<f64>,
    initial_fx_rate: Option<f64>,
    pay_base: bool,
    clearing_profile: String,
    trade_date: Option<Date>,
    common: CommonTradeFields,
}

impl XcsTradeBuilder {
    /// Sets base-currency notional (defaults to `1_000_000.0`).
    pub fn base_notional(mut self, notional: f64) -> Self {
        self.base_notional = notional;
        self
    }

    /// Sets base-leg spread in decimal units; omit to strike at par spread.
    pub fn base_spread(mut self, spread: f64) -> Self {
        self.base_spread = Some(spread);
        self
    }

    /// Sets initial principal FX rate; omit to use spot FX on valuation.
    pub fn initial_fx_rate(mut self, fx: f64) -> Self {
        self.initial_fx_rate = Some(fx);
        self
    }

    /// Sets whether the base leg is paid (`true`) or received (`false`, default).
    pub fn pay_base(mut self, pay_base: bool) -> Self {
        self.pay_base = pay_base;
        self
    }

    /// Overrides the clearing/interdealer settlement profile (defaults to `"INTERDEALER.RFR.XCS.2D"`).
    pub fn clearing_profile(mut self, profile: impl Into<String>) -> Self {
        self.clearing_profile = profile.into();
        self
    }

    /// Sets trade date; omit to use market `as_of`.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Validates and builds the cross-currency swap [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on invalid notional or ID.
    pub fn build(self) -> Result<Trade> {
        if !self.base_notional.is_finite() || self.base_notional <= 0.0 {
            return Err(single_validation(
                "base_notional",
                "notional must be positive",
            ));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::CrossCurrencySwap {
                base_ois_convention: self.base_ois_convention,
                quote_ois_convention: self.quote_ois_convention,
                tenor: self.tenor,
                base_notional: self.base_notional,
                base_spread: self.base_spread,
                initial_fx_rate: self.initial_fx_rate,
                pay_base: self.pay_base,
                clearing_profile: self.clearing_profile,
                trade_date: self.trade_date,
            },
        )
    }
}
impl_common_builder_methods!(XcsTradeBuilder);

/// Builder for ISDA standard credit default swaps ([`Trade::standard_cds`]).
pub struct StandardCdsTradeBuilder {
    id: String,
    credit_id: String,
    maturity_or_tenor: String,
    notional: f64,
    coupon: f64,
    recovery_rate: f64,
    protection_buyer: bool,
    trade_date: Option<Date>,
    common: CommonTradeFields,
}

impl StandardCdsTradeBuilder {
    /// Sets protected notional (defaults to `10_000_000.0`).
    pub fn notional(mut self, notional: f64) -> Self {
        self.notional = notional;
        self
    }

    /// Sets running coupon as a decimal (defaults to `0.01` = 100bp).
    pub fn coupon(mut self, coupon: f64) -> Self {
        self.coupon = coupon;
        self
    }

    /// Sets recovery rate in `[0, 1)` (defaults to `0.40`).
    pub fn recovery_rate(mut self, recovery: f64) -> Self {
        self.recovery_rate = recovery;
        self
    }

    /// Sets protection direction (`true` = protection buyer, default; `false` = seller).
    pub fn protection_buyer(mut self, buyer: bool) -> Self {
        self.protection_buyer = buyer;
        self
    }

    /// Sets trade date; omit to use market `as_of`.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Validates and builds the standard CDS [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on invalid notional, coupon, or recovery rate.
    pub fn build(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if !self.notional.is_finite() || self.notional <= 0.0 {
            report.push("notional", "CDS notional must be positive");
        }
        if !self.coupon.is_finite() || self.coupon < 0.0 {
            report.push("coupon", "CDS running coupon must be non-negative");
        }
        if !self.recovery_rate.is_finite() || !(0.0..1.0).contains(&self.recovery_rate) {
            report.push("recovery_rate", "recovery rate must lie in [0, 1)");
        }
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::StandardCds {
                credit_id: self.credit_id,
                maturity_or_tenor: self.maturity_or_tenor,
                notional: self.notional,
                coupon: self.coupon,
                recovery_rate: self.recovery_rate,
                protection_buyer: self.protection_buyer,
                trade_date: self.trade_date,
            },
        )
    }
}
impl_common_builder_methods!(StandardCdsTradeBuilder);

/// Builder for defaultable fixed-rate bonds ([`Trade::risky_bond`]).
pub struct RiskyBondTradeBuilder {
    id: String,
    credit_id: String,
    issue_date: Date,
    maturity_date: Date,
    coupon_rate: f64,
    notional: f64,
    recovery_rate: f64,
    common: CommonTradeFields,
}

impl RiskyBondTradeBuilder {
    /// Sets face notional (defaults to `1_000_000.0`).
    pub fn notional(mut self, notional: f64) -> Self {
        self.notional = notional;
        self
    }

    /// Sets recovery rate in `[0, 1)` (defaults to `0.40`).
    pub fn recovery_rate(mut self, recovery: f64) -> Self {
        self.recovery_rate = recovery;
        self
    }

    /// Validates and builds the risky bond [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on invalid dates, notional, or recovery rate.
    pub fn build(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if self.issue_date >= self.maturity_date {
            report.push("maturity_date", "maturity must follow issue date");
        }
        if !self.notional.is_finite() || self.notional <= 0.0 {
            report.push("notional", "notional must be positive");
        }
        if !self.recovery_rate.is_finite() || !(0.0..1.0).contains(&self.recovery_rate) {
            report.push("recovery_rate", "recovery rate must lie in [0, 1)");
        }
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::RiskyBond {
                credit_id: self.credit_id,
                issue_date: self.issue_date,
                maturity_date: self.maturity_date,
                coupon_rate: self.coupon_rate,
                notional: self.notional,
                recovery_rate: self.recovery_rate,
            },
        )
    }
}
impl_common_builder_methods!(RiskyBondTradeBuilder);

/// Builder wrapping a custom Tier 2 [`Priceable`] instrument ([`Trade::from_instrument`]).
pub struct CustomTradeBuilder {
    id: String,
    instrument: Instrument,
    currency: Currency,
    structured: Option<Box<(crate::StructuredTemplate, Vec<crate::ModelTemplate>)>>,
    common: CommonTradeFields,
}

impl CustomTradeBuilder {
    pub(crate) fn with_structured_source(
        mut self,
        template: crate::StructuredTemplate,
        models: Vec<crate::ModelTemplate>,
    ) -> Self {
        self.structured = Some(Box::new((template, models)));
        self
    }

    /// Validates and builds the custom [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on blank ID or non-finite quantity.
    pub fn build(self) -> Result<Trade> {
        self.common.validate_and_wrap(
            self.id,
            TradeKind::Custom {
                instrument: self.instrument,
                currency: self.currency,
                structured: self.structured,
            },
        )
    }
}
impl_common_builder_methods!(CustomTradeBuilder);

/// Builder for European swaptions ([`Trade::swaption`]).
pub struct SwaptionTradeBuilder {
    id: String,
    convention: String,
    expiry_tenor: String,
    swap_tenor: String,
    notional: f64,
    strike: Option<f64>,
    payer: bool,
    long: bool,
    settlement: SwaptionSettlement,
    trade_date: Option<Date>,
    common: CommonTradeFields,
}

impl SwaptionTradeBuilder {
    /// Sets underlying swap notional (defaults to `1_000_000.0`).
    pub fn notional(mut self, notional: f64) -> Self {
        self.notional = notional;
        self
    }

    /// Sets fixed strike rate in decimal units; omit to strike at the ATM forward swap rate.
    pub fn strike(mut self, strike: f64) -> Self {
        self.strike = Some(strike);
        self
    }

    /// Sets payer (`true`, default) vs receiver (`false`).
    pub fn payer(mut self, payer: bool) -> Self {
        self.payer = payer;
        self
    }

    /// Sets long (`true`, default) vs short (`false`) option position.
    pub fn long(mut self, long: bool) -> Self {
        self.long = long;
        self
    }

    /// Overrides the settlement convention (defaults to [`SwaptionSettlement::Physical`]).
    pub fn settlement(mut self, settlement: SwaptionSettlement) -> Self {
        self.settlement = settlement;
        self
    }

    /// Overrides trade date; omit to use market `as_of`.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Validates and builds the swaption [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on non-positive notional or non-finite strike.
    pub fn build(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if !self.notional.is_finite() || self.notional <= 0.0 {
            report.push("notional", "swaption notional must be positive and finite");
        }
        if let Some(k) = self.strike
            && !k.is_finite()
        {
            report.push("strike", "swaption strike must be finite");
        }
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::Swaption {
                convention: self.convention,
                expiry_tenor: self.expiry_tenor,
                swap_tenor: self.swap_tenor,
                notional: self.notional,
                strike: self.strike,
                payer: self.payer,
                long: self.long,
                settlement: self.settlement,
                trade_date: self.trade_date,
            },
        )
    }
}
impl_common_builder_methods!(SwaptionTradeBuilder);

/// Builder for interest-rate caps and floors ([`Trade::cap`], [`Trade::floor`]).
pub struct CapFloorTradeBuilder {
    id: String,
    convention: String,
    tenor: String,
    notional: f64,
    kind: CapFloorKind,
    long: bool,
    trade_date: Option<Date>,
    common: CommonTradeFields,
}

impl CapFloorTradeBuilder {
    /// Sets cap/floor notional (defaults to `1_000_000.0`).
    pub fn notional(mut self, notional: f64) -> Self {
        self.notional = notional;
        self
    }

    /// Sets long (`true`, default) vs short (`false`) option position.
    pub fn long(mut self, long: bool) -> Self {
        self.long = long;
        self
    }

    /// Overrides trade date; omit to use market `as_of`.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Validates and builds the cap/floor [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on non-positive notional or non-finite strike.
    pub fn build(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if !self.notional.is_finite() || self.notional <= 0.0 {
            report.push("notional", "cap/floor notional must be positive and finite");
        }
        if let CapFloorKind::Cap { strike } | CapFloorKind::Floor { strike } = self.kind
            && !strike.is_finite()
        {
            report.push("strike", "cap/floor strike must be finite");
        }
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::CapFloor {
                convention: self.convention,
                tenor: self.tenor,
                notional: self.notional,
                kind: self.kind,
                long: self.long,
                trade_date: self.trade_date,
            },
        )
    }
}
impl_common_builder_methods!(CapFloorTradeBuilder);

/// Builder for constant-maturity swaps ([`Trade::cms_swap`]).
pub struct CmsSwapTradeBuilder {
    id: String,
    convention: String,
    swap_tenor: String,
    cms_swap_tenor: String,
    notional: f64,
    fixed_rate: Option<f64>,
    pay_cms: bool,
    replication: CmsReplicationConfig,
    trade_date: Option<Date>,
    common: CommonTradeFields,
}

impl CmsSwapTradeBuilder {
    /// Sets CMS swap notional (defaults to `1_000_000.0`).
    pub fn notional(mut self, notional: f64) -> Self {
        self.notional = notional;
        self
    }

    /// Sets fixed funding rate in decimal units; omit to strike at par fixed funding rate.
    pub fn fixed_rate(mut self, rate: f64) -> Self {
        self.fixed_rate = Some(rate);
        self
    }

    /// Sets whether the CMS leg is paid (`true`) or received (`false`, default).
    pub fn pay_cms(mut self, pay_cms: bool) -> Self {
        self.pay_cms = pay_cms;
        self
    }

    /// Overrides the static-replication bounds and quadrature intervals.
    pub fn replication(mut self, replication: CmsReplicationConfig) -> Self {
        self.replication = replication;
        self
    }

    /// Overrides trade date; omit to use market `as_of`.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Validates and builds the CMS swap [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on non-positive notional or non-finite fixed rate.
    pub fn build(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if !self.notional.is_finite() || self.notional <= 0.0 {
            report.push("notional", "CMS swap notional must be positive and finite");
        }
        if let Some(r) = self.fixed_rate
            && !r.is_finite()
        {
            report.push("fixed_rate", "CMS fixed rate must be finite");
        }
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::CmsSwap {
                convention: self.convention,
                swap_tenor: self.swap_tenor,
                cms_swap_tenor: self.cms_swap_tenor,
                notional: self.notional,
                fixed_rate: self.fixed_rate,
                pay_cms: self.pay_cms,
                replication: self.replication,
                trade_date: self.trade_date,
            },
        )
    }
}
impl_common_builder_methods!(CmsSwapTradeBuilder);

/// Builder for zero-coupon money-market bills ([`Trade::bill`]).
pub struct BillTradeBuilder {
    id: String,
    currency: String,
    settlement_date: Date,
    maturity_date: Date,
    notional: f64,
    day_count: DayCount,
    common: CommonTradeFields,
}

impl BillTradeBuilder {
    /// Sets face notional (defaults to `1_000_000.0`).
    pub fn notional(mut self, notional: f64) -> Self {
        self.notional = notional;
        self
    }

    /// Overrides the money-market day count (defaults to `Act360`).
    pub fn day_count(mut self, day_count: DayCount) -> Self {
        self.day_count = day_count;
        self
    }

    /// Validates and builds the zero-coupon bill [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on invalid dates or non-positive notional.
    pub fn build(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if self.settlement_date >= self.maturity_date {
            report.push("maturity_date", "bill maturity must follow settlement date");
        }
        if !self.notional.is_finite() || self.notional <= 0.0 {
            report.push("notional", "bill notional must be positive and finite");
        }
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::Bill {
                currency: self.currency,
                settlement_date: self.settlement_date,
                maturity_date: self.maturity_date,
                notional: self.notional,
                day_count: self.day_count,
            },
        )
    }
}
impl_common_builder_methods!(BillTradeBuilder);

/// Builder for sovereign/corporate floating-rate notes ([`Trade::frn`]).
pub struct FrnTradeBuilder {
    id: String,
    convention: String,
    issue_date: Date,
    maturity_date: Date,
    quoted_margin: f64,
    notional: f64,
    frequency: Frequency,
    common: CommonTradeFields,
}

impl FrnTradeBuilder {
    /// Sets face notional (defaults to `1_000_000.0`).
    pub fn notional(mut self, notional: f64) -> Self {
        self.notional = notional;
        self
    }

    /// Overrides coupon frequency (defaults to `Quarterly`).
    pub fn frequency(mut self, frequency: Frequency) -> Self {
        self.frequency = frequency;
        self
    }

    /// Validates and builds the floating-rate note [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on invalid dates, notional, or non-finite margin.
    pub fn build(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if self.issue_date >= self.maturity_date {
            report.push("maturity_date", "FRN maturity must follow issue date");
        }
        if !self.notional.is_finite() || self.notional <= 0.0 {
            report.push("notional", "FRN notional must be positive and finite");
        }
        if !self.quoted_margin.is_finite() {
            report.push("quoted_margin", "FRN quoted margin must be finite");
        }
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::Frn {
                convention: self.convention,
                issue_date: self.issue_date,
                maturity_date: self.maturity_date,
                quoted_margin: self.quoted_margin,
                notional: self.notional,
                frequency: self.frequency,
            },
        )
    }
}
impl_common_builder_methods!(FrnTradeBuilder);

/// Builder for convention-aware European vanilla FX options ([`Trade::fx_option`]).
pub struct FxOptionTradeBuilder {
    id: String,
    pair: String,
    expiry_or_tenor: String,
    strike: f64,
    base_notional: f64,
    call: bool,
    settlement_currency: Option<String>,
    volatility: Option<f64>,
    trade_date: Option<Date>,
    common: CommonTradeFields,
}

impl FxOptionTradeBuilder {
    /// Sets foreign/base-currency notional (defaults to `1_000_000.0`).
    pub fn base_notional(mut self, notional: f64) -> Self {
        self.base_notional = notional;
        self
    }

    /// Sets Call (`true`, default) vs Put (`false`) on the base currency.
    pub fn call(mut self, call: bool) -> Self {
        self.call = call;
        self
    }

    /// Overrides the premium/settlement currency (`pair.quote` or `pair.base`; defaults to the
    /// pair's `FxOptionConvention::premium_currency`).
    pub fn settlement_currency(mut self, currency: impl Into<String>) -> Self {
        self.settlement_currency = Some(currency.into());
        self
    }

    /// Supplies an explicit flat volatility override (`None` queries the calibrated FX vol surface).
    pub fn volatility(mut self, vol: f64) -> Self {
        self.volatility = Some(vol);
        self
    }

    /// Overrides trade date; omit to use market `as_of`.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Validates and builds the FX vanilla option [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on non-positive notional, strike, or volatility.
    pub fn build(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if !self.base_notional.is_finite() || self.base_notional <= 0.0 {
            report.push(
                "base_notional",
                "FX option base_notional must be positive and finite",
            );
        }
        if !self.strike.is_finite() || self.strike <= 0.0 {
            report.push("strike", "FX option strike must be positive and finite");
        }
        if let Some(v) = self.volatility
            && (!v.is_finite() || v <= 0.0)
        {
            report.push(
                "volatility",
                "FX option volatility must be positive and finite",
            );
        }
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::FxOption {
                pair: self.pair,
                expiry_or_tenor: self.expiry_or_tenor,
                strike: self.strike,
                base_notional: self.base_notional,
                call: self.call,
                settlement_currency: self.settlement_currency,
                volatility: self.volatility,
                trade_date: self.trade_date,
            },
        )
    }
}
impl_common_builder_methods!(FxOptionTradeBuilder);

/// Builder for convention-aware European FX digital options ([`Trade::fx_digital`]).
pub struct FxDigitalTradeBuilder {
    id: String,
    pair: String,
    expiry_or_tenor: String,
    strike: f64,
    payout: f64,
    call: bool,
    payoff: FxDigitalPayoff,
    replication: DigitalReplication,
    settlement_currency: Option<String>,
    volatility: Option<f64>,
    trade_date: Option<Date>,
    common: CommonTradeFields,
}

impl FxDigitalTradeBuilder {
    /// Sets Call (`true`, default) vs Put (`false`) trigger direction.
    pub fn call(mut self, call: bool) -> Self {
        self.call = call;
        self
    }

    /// Sets domestic cash-or-nothing vs foreign cash-or-nothing payoff.
    pub fn payoff(mut self, payoff: FxDigitalPayoff) -> Self {
        self.payoff = payoff;
        self
    }

    /// Sets analytic vs tight call-spread replication.
    pub fn replication(mut self, replication: DigitalReplication) -> Self {
        self.replication = replication;
        self
    }

    /// Overrides the reporting/settlement currency (`pair.quote` or `pair.base`).
    pub fn settlement_currency(mut self, currency: impl Into<String>) -> Self {
        self.settlement_currency = Some(currency.into());
        self
    }

    /// Supplies an explicit flat volatility override (`None` queries the calibrated FX vol surface).
    pub fn volatility(mut self, vol: f64) -> Self {
        self.volatility = Some(vol);
        self
    }

    /// Overrides trade date; omit to use market `as_of`.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Validates and builds the FX digital option [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on non-positive payout, strike, or volatility.
    pub fn build(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if !self.payout.is_finite() || self.payout <= 0.0 {
            report.push("payout", "FX digital payout must be positive and finite");
        }
        if !self.strike.is_finite() || self.strike <= 0.0 {
            report.push("strike", "FX digital strike must be positive and finite");
        }
        if let Some(v) = self.volatility
            && (!v.is_finite() || v <= 0.0)
        {
            report.push(
                "volatility",
                "FX digital volatility must be positive and finite",
            );
        }
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::FxDigital {
                pair: self.pair,
                expiry_or_tenor: self.expiry_or_tenor,
                strike: self.strike,
                payout: self.payout,
                call: self.call,
                payoff: self.payoff,
                replication: self.replication,
                settlement_currency: self.settlement_currency,
                volatility: self.volatility,
                trade_date: self.trade_date,
            },
        )
    }
}
impl_common_builder_methods!(FxDigitalTradeBuilder);

/// Builder for OTC cash-settled equity-index forwards ([`Trade::index_forward`], `EQ03/AP05`).
pub struct IndexForwardTradeBuilder {
    id: String,
    index: String,
    expiry_or_tenor: String,
    strike: f64,
    multiplier: f64,
    long: bool,
    settlement_date: Option<Date>,
    trade_date: Option<Date>,
    common: CommonTradeFields,
}

impl IndexForwardTradeBuilder {
    /// Sets currency multiplier per index point (defaults to `1.0`).
    pub fn multiplier(mut self, multiplier: f64) -> Self {
        self.multiplier = multiplier;
        self
    }

    /// Sets long (`true`, default) vs short (`false`) forward direction.
    pub fn long(mut self, long: bool) -> Self {
        self.long = long;
        self
    }

    /// Overrides cash settlement date (`>= expiry`; defaults to `expiry`).
    pub fn settlement_date(mut self, date: Date) -> Self {
        self.settlement_date = Some(date);
        self
    }

    /// Overrides trade date; omit to use market `as_of`.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Validates and builds the OTC index forward [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on invalid strike or multiplier.
    pub fn build(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if !self.multiplier.is_finite() || self.multiplier <= 0.0 {
            report.push(
                "multiplier",
                "index forward multiplier must be positive and finite",
            );
        }
        if !self.strike.is_finite() || self.strike < 0.0 {
            report.push(
                "strike",
                "index forward strike must be non-negative and finite",
            );
        }
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::IndexForward {
                index: self.index,
                expiry_or_tenor: self.expiry_or_tenor,
                strike: self.strike,
                multiplier: self.multiplier,
                long: self.long,
                settlement_date: self.settlement_date,
                trade_date: self.trade_date,
            },
        )
    }
}
impl_common_builder_methods!(IndexForwardTradeBuilder);

/// Builder for exchange-listed equity-index futures ([`Trade::index_future`], `EQ03/AP05`).
pub struct IndexFutureTradeBuilder {
    id: String,
    contract_id: String,
    expiry_or_month: String,
    quoted_price: f64,
    contracts: f64,
    long: bool,
    trade_date: Option<Date>,
    common: CommonTradeFields,
}

impl IndexFutureTradeBuilder {
    /// Sets positive number of futures contracts (defaults to `1.0`).
    pub fn contracts(mut self, contracts: f64) -> Self {
        self.contracts = contracts;
        self
    }

    /// Sets long (`true`, default) vs short (`false`) futures position.
    pub fn long(mut self, long: bool) -> Self {
        self.long = long;
        self
    }

    /// Overrides trade date; omit to use market `as_of`.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Validates and builds the listed index future [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on non-positive contracts or quoted_price.
    pub fn build(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if !self.contracts.is_finite() || self.contracts <= 0.0 {
            report.push("contracts", "futures contracts must be positive and finite");
        }
        if !self.quoted_price.is_finite() || self.quoted_price <= 0.0 {
            report.push(
                "quoted_price",
                "futures quoted_price must be positive and finite",
            );
        }
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::IndexFuture {
                contract_id: self.contract_id,
                expiry_or_month: self.expiry_or_month,
                quoted_price: self.quoted_price,
                contracts: self.contracts,
                long: self.long,
                trade_date: self.trade_date,
            },
        )
    }
}
impl_common_builder_methods!(IndexFutureTradeBuilder);

/// Builder for exchange-listed European equity-index options ([`Trade::index_option`], `EQ04/AP05`).
pub struct IndexOptionTradeBuilder {
    id: String,
    contract_id: String,
    expiry_or_month: String,
    strike: f64,
    call: bool,
    contracts: f64,
    long: bool,
    volatility: Option<f64>,
    trade_date: Option<Date>,
    common: CommonTradeFields,
}

impl IndexOptionTradeBuilder {
    /// Sets Call (`true`, default) vs Put (`false`) right.
    pub fn call(mut self, call: bool) -> Self {
        self.call = call;
        self
    }

    /// Sets positive number of option contracts (defaults to `1.0`).
    pub fn contracts(mut self, contracts: f64) -> Self {
        self.contracts = contracts;
        self
    }

    /// Sets long (`true`, default) vs short (`false`) option position.
    pub fn long(mut self, long: bool) -> Self {
        self.long = long;
        self
    }

    /// Supplies an explicit flat Black-76 volatility override (`None` queries the SSVI surface).
    pub fn volatility(mut self, vol: f64) -> Self {
        self.volatility = Some(vol);
        self
    }

    /// Overrides trade date; omit to use market `as_of`.
    pub fn trade_date(mut self, date: Date) -> Self {
        self.trade_date = Some(date);
        self
    }

    /// Validates and builds the listed index option [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on non-positive strike, contracts, or volatility.
    pub fn build(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if !self.contracts.is_finite() || self.contracts <= 0.0 {
            report.push("contracts", "option contracts must be positive and finite");
        }
        if !self.strike.is_finite() || self.strike <= 0.0 {
            report.push("strike", "option strike must be positive and finite");
        }
        if let Some(v) = self.volatility
            && (!v.is_finite() || v <= 0.0)
        {
            report.push(
                "volatility",
                "option volatility override must be positive and finite",
            );
        }
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }
        self.common.validate_and_wrap(
            self.id,
            TradeKind::IndexOption {
                contract_id: self.contract_id,
                expiry_or_month: self.expiry_or_month,
                strike: self.strike,
                call: self.call,
                contracts: self.contracts,
                long: self.long,
                volatility: self.volatility,
                trade_date: self.trade_date,
            },
        )
    }
}
impl_common_builder_methods!(IndexOptionTradeBuilder);
