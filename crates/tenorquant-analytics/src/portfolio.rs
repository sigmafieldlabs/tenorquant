//! Ordered portfolio pricing, lifecycle cashflows, end-of-day reports, and theta.

use std::collections::BTreeSet;

use tenorquant_core::{Currency, Date, Real, parallel};
use tenorquant_data::{CurrencyPair, IndexId, MarketSnapshot};
use tenorquant_market::{Error, Market, MarketContext, Result, fx_spot};
use tenorquant_pricing::{Instrument, InstrumentScalar};

/// A scheduled contractual cashflow attached to a trade.
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduledCashflow {
    /// Payment date.
    pub payment: Date,
    /// Cashflow currency.
    pub currency: Currency,
    /// Signed cash amount per unit of trade quantity.
    pub amount: f64,
}

/// A quantity of one type-erased product with explicit PV currency and lifecycle data.
#[derive(Clone)]
pub struct Trade {
    /// Stable trade identifier used in reports.
    pub id: String,
    /// Shareable immutable product.
    pub instrument: Instrument,
    /// Signed quantity; negative quantities reverse product PV and cashflows.
    pub quantity: f64,
    /// Currency of the product's raw PV.
    pub currency: Currency,
    /// Explicit conversion pair required when raw PV and reporting currencies differ.
    pub conversion: Option<CurrencyPair>,
    /// Contractual cashflows used by lifecycle and P&L reports.
    pub cashflows: Vec<ScheduledCashflow>,
}

impl Trade {
    /// Creates a trade without currency conversion or scheduled cashflows.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty ID or non-finite quantity.
    pub fn new(
        id: impl Into<String>,
        instrument: Instrument,
        quantity: f64,
        currency: Currency,
    ) -> Result<Self> {
        let id = id.into();
        if id.trim().is_empty() || !quantity.is_finite() {
            return Err(Error::InvalidSpecification(
                "trade ID must be non-empty and quantity finite".into(),
            ));
        }
        Ok(Self {
            id,
            instrument,
            quantity,
            currency,
            conversion: None,
            cashflows: Vec::new(),
        })
    }

    /// Sets the explicit pair used to convert raw PV into a reporting currency.
    pub fn with_conversion(mut self, pair: CurrencyPair) -> Self {
        self.conversion = Some(pair);
        self
    }

    /// Sets scheduled contractual cashflows.
    pub fn with_cashflows(mut self, cashflows: Vec<ScheduledCashflow>) -> Self {
        self.cashflows = cashflows;
        self
    }
}

/// An ordered collection of trades.
#[derive(Clone, Default)]
pub struct Portfolio {
    /// Trades in reporting and deterministic execution order.
    pub trades: Vec<Trade>,
}

impl Portfolio {
    /// Creates a portfolio after validating IDs, quantities, and cashflows.
    ///
    /// # Errors
    ///
    /// Returns an error for duplicate IDs or invalid trade data.
    pub fn new(trades: Vec<Trade>) -> Result<Self> {
        let portfolio = Self { trades };
        portfolio.validate()?;
        Ok(portfolio)
    }

    fn validate(&self) -> Result<()> {
        let mut ids = BTreeSet::new();
        for trade in &self.trades {
            if trade.id.trim().is_empty()
                || !trade.quantity.is_finite()
                || !ids.insert(&trade.id)
                || trade.cashflows.iter().any(|flow| !flow.amount.is_finite())
                || trade.cashflows.windows(2).any(|flows| {
                    flows.first().is_some_and(|first| {
                        flows
                            .last()
                            .is_some_and(|last| first.payment > last.payment)
                    })
                })
            {
                return Err(Error::InvalidSpecification(
                    "portfolio trade IDs, quantities, or cashflows are invalid".into(),
                ));
            }
        }
        Ok(())
    }

    /// Prices all trades in input order and converts each into `reporting_currency`.
    ///
    /// Native parallelism is ordered and optional; sequential and parallel results are identical.
    ///
    /// # Errors
    ///
    /// Propagates pricing, FX, and validation errors.
    pub fn pv<T: InstrumentScalar>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
        reporting_currency: Currency,
    ) -> Result<PortfolioValue<T>> {
        self.validate()?;
        let positions = parallel::try_map(&self.trades, |trade| {
            let raw =
                trade.instrument.price(market, context)?.pv().clone() * T::from_f64(trade.quantity);
            let pv = convert_amount(
                market,
                trade.currency,
                reporting_currency,
                trade.conversion,
                raw.clone(),
            )?;
            Ok::<PositionValue<T>, Error>(PositionValue {
                trade_id: trade.id.clone(),
                raw_pv: raw,
                pv,
            })
        })?;
        let mut total = T::from_f64(0.0);
        for position in &positions {
            total = total + position.pv.clone();
        }
        Ok(PortfolioValue {
            reporting_currency,
            positions,
            total,
        })
    }

    /// Returns PV change from rolling the market and valuation to `valuation`, holding market
    /// forwards and trade terms fixed.
    ///
    /// # Errors
    ///
    /// Propagates roll and pricing errors, including missing fixings for past accruals.
    pub fn theta<T: InstrumentScalar>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
        valuation: Date,
        reporting_currency: Currency,
    ) -> Result<T> {
        if valuation < context.valuation {
            return Err(Error::InvalidSpecification(
                "theta valuation cannot precede current valuation".into(),
            ));
        }
        let current = self.pv(market, context, reporting_currency)?.total;
        let rolled_market = market.rolled(valuation)?;
        let mut rolled_context = context.clone();
        rolled_context.valuation = valuation;
        let rolled = self
            .pv(&rolled_market, &rolled_context, reporting_currency)?
            .total;
        Ok(rolled - current)
    }

    /// Returns quantity-adjusted cashflows paid after `start` and on or before `end`.
    ///
    /// # Errors
    ///
    /// Returns an error for reversed dates or invalid portfolio data.
    pub fn cashflows_between(&self, start: Date, end: Date) -> Result<Vec<PortfolioCashflow>> {
        self.validate()?;
        if start >= end {
            return Err(Error::InvalidSpecification(
                "lifecycle start must precede end".into(),
            ));
        }
        let mut result = Vec::new();
        for trade in &self.trades {
            for flow in &trade.cashflows {
                if flow.payment > start && flow.payment <= end {
                    result.push(PortfolioCashflow {
                        trade_id: trade.id.clone(),
                        payment: flow.payment,
                        currency: flow.currency,
                        amount: flow.amount * trade.quantity,
                        conversion: trade.conversion,
                    });
                }
            }
        }
        result.sort_by(|left, right| {
            left.payment
                .cmp(&right.payment)
                .then_with(|| left.trade_id.cmp(&right.trade_id))
        });
        Ok(result)
    }
}

/// One trade's raw and reporting-currency PV.
#[derive(Debug, Clone, PartialEq)]
pub struct PositionValue<T: Real> {
    /// Stable trade identifier.
    pub trade_id: String,
    /// Quantity-adjusted PV in the trade's original currency.
    pub raw_pv: T,
    /// Quantity-adjusted PV in reporting currency.
    pub pv: T,
}

/// An ordered portfolio valuation.
#[derive(Debug, Clone, PartialEq)]
pub struct PortfolioValue<T: Real> {
    /// Common reporting currency.
    pub reporting_currency: Currency,
    /// Position values in trade input order.
    pub positions: Vec<PositionValue<T>>,
    /// Sum of position PVs in reporting currency.
    pub total: T,
}

/// A lifecycle cashflow with its trade identity and conversion convention.
#[derive(Debug, Clone, PartialEq)]
pub struct PortfolioCashflow {
    /// Stable trade identifier.
    pub trade_id: String,
    /// Payment date.
    pub payment: Date,
    /// Original cash currency.
    pub currency: Currency,
    /// Signed quantity-adjusted amount.
    pub amount: f64,
    /// Explicit conversion pair for reporting.
    pub conversion: Option<CurrencyPair>,
}

/// A fixing that was added or revised between two snapshots.
#[derive(Debug, Clone, PartialEq)]
pub struct AppliedFixing {
    /// Published index.
    pub index: IndexId,
    /// Fixing observation date.
    pub date: Date,
    /// Current fixing value.
    pub value: f64,
    /// Whether the current publication is marked as a revision.
    pub revised: bool,
    /// Optional caller-assigned sequence for same-time publications.
    pub sequence: Option<u64>,
}

/// An end-of-day portfolio valuation and lifecycle report.
#[derive(Debug, Clone, PartialEq)]
pub struct EodReport<T: Real> {
    /// Current portfolio value.
    pub value: PortfolioValue<T>,
    /// Quantity-adjusted cashflows settled since the previous close.
    pub cashflows: Vec<PortfolioCashflow>,
    /// Cash total in reporting currency using current FX.
    pub cash_total: T,
    /// Fixings added or revised since the previous snapshot.
    pub applied_fixings: Vec<AppliedFixing>,
}

/// Produces an end-of-day report without mutating either snapshot or market.
///
/// The current market must contain exactly the current snapshot's fixing store. This check makes
/// fixing application explicit rather than silently using a different history.
///
/// # Errors
///
/// Returns an error for inconsistent dates/fixings or pricing and FX failures.
pub fn end_of_day<T: InstrumentScalar>(
    portfolio: &Portfolio,
    previous: &MarketSnapshot,
    current: &MarketSnapshot,
    market: &Market<T>,
    context: &MarketContext,
    reporting_currency: Currency,
) -> Result<EodReport<T>> {
    let start = previous.as_of().date;
    let end = current.as_of().date;
    if start >= end || context.valuation != end {
        return Err(Error::InvalidSpecification(
            "EOD snapshots and valuation are not strictly ordered".into(),
        ));
    }
    if market.fixings() != current.fixings() {
        return Err(Error::InvalidSpecification(
            "current market fixings differ from the current snapshot".into(),
        ));
    }
    let value = portfolio.pv(market, context, reporting_currency)?;
    let cashflows = portfolio.cashflows_between(start, end)?;
    let mut cash_total = T::from_f64(0.0);
    for flow in &cashflows {
        cash_total = cash_total
            + convert_amount(
                market,
                flow.currency,
                reporting_currency,
                flow.conversion,
                T::from_f64(flow.amount),
            )?;
    }
    let mut applied_fixings = Vec::new();
    for (index, entries) in current.fixings().entries() {
        for (date, fixing) in entries {
            if previous.fixings().get(index, *date) != Some(fixing) {
                applied_fixings.push(AppliedFixing {
                    index: index.clone(),
                    date: *date,
                    value: fixing.value,
                    revised: fixing.revised,
                    sequence: fixing.sequence,
                });
            }
        }
    }
    Ok(EodReport {
        value,
        cashflows,
        cash_total,
        applied_fixings,
    })
}

pub(crate) fn convert_amount<T: Real>(
    market: &Market<T>,
    from: Currency,
    to: Currency,
    pair: Option<CurrencyPair>,
    amount: T,
) -> Result<T> {
    if from == to {
        return Ok(amount);
    }
    let pair = pair
        .ok_or_else(|| Error::MissingData(format!("currency conversion pair for {from}/{to}")))?;
    let spot = fx_spot(market, &pair)?;
    if pair.base == from && pair.quote == to {
        Ok(amount * spot)
    } else if pair.quote == from && pair.base == to {
        Ok(amount / spot)
    } else {
        Err(Error::InvalidSpecification(format!(
            "conversion pair {} does not connect {from} and {to}",
            pair.code()
        )))
    }
}
