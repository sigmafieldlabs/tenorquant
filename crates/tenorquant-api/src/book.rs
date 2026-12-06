//! Ordered multi-currency derivatives `Book`: valuation, risk, scenarios, VaR, and P&L explain.

use std::collections::{BTreeMap, BTreeSet};

use tenorquant_analytics::{
    AppliedFixing, Portfolio, PositionValue, RiskMatrix, RiskUnit, RiskVector, Scenario,
    ScenarioBatch, ScenarioFailure, ScenarioOutcome, ScenarioResult, SecondOrderPnlExplain,
    VarResult, apply_scenario, end_of_day, explain_chain, explain_chain_second_order,
    historical_var, parametric_var,
};
use tenorquant_core::{Currency, Date, Diagnostics, Dual, Dual2, Money};
use tenorquant_market::{ChainSolveResult, MarketContext, solve_chain};

use crate::market::Market;
use crate::quotes::format_shorthand_key;
use crate::reports::{ChartKind, Report, ReportChart, ReportTable};
use crate::trade::{RiskOptions, Trade};
use crate::{Error, Result, ValidationReport};

/// Ordered valuation output for a [`Book`], including desk, strategy, and currency subtotals.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct BookValuation {
    /// Common reporting currency.
    pub reporting_currency: Currency,
    /// Total present value in `reporting_currency`.
    pub total: Money<f64>,
    /// Per-trade native and reporting-currency PVs in book order.
    pub positions: Vec<PositionValue<f64>>,
    /// Reporting-currency PV subtotals grouped by `desk` metadata.
    pub by_desk: BTreeMap<String, f64>,
    /// Reporting-currency PV subtotals grouped by `strategy` metadata.
    pub by_strategy: BTreeMap<String, f64>,
    /// Reporting-currency PV subtotals grouped by each trade's native currency.
    pub by_currency: BTreeMap<Currency, f64>,
    /// Combined calculation diagnostics and convention warnings.
    pub diagnostics: Diagnostics,
}

impl BookValuation {
    /// Renders a deterministic 80-column text and HTML/SVG book valuation report.
    pub fn report(&self) -> Report {
        let pos_rows: Vec<Vec<String>> = self
            .positions
            .iter()
            .map(|p| {
                vec![
                    p.trade_id.clone(),
                    format!("{:.2}", p.raw_pv),
                    format!("{:.2}", p.pv),
                ]
            })
            .collect();
        let desk_rows: Vec<Vec<String>> = self
            .by_desk
            .iter()
            .map(|(desk, pv)| vec![desk.clone(), format!("{pv:.2}")])
            .collect();
        let series: Vec<(String, f64)> = self
            .positions
            .iter()
            .map(|p| (p.trade_id.clone(), p.pv))
            .collect();

        let mut report = Report::new(
            "Book Valuation Report",
            format!(
                "Reporting Currency {} | Trades {}",
                self.reporting_currency,
                self.positions.len()
            ),
        )
        .with_metric(
            "Total PV",
            format!("{:.2} {}", self.total.amount(), self.reporting_currency),
        )
        .with_metric("Positions", self.positions.len().to_string())
        .with_table(ReportTable::new(
            "Position Present Values",
            vec![
                "Trade".into(),
                "Native PV".into(),
                format!("PV ({})", self.reporting_currency),
            ],
            pos_rows,
        ))
        .with_chart(ReportChart::new(
            "Position PV Breakdown",
            self.reporting_currency.code(),
            ChartKind::Bar,
            series,
        ));
        if !desk_rows.is_empty() {
            report = report.with_table(ReportTable::new(
                "Subtotals by Desk",
                vec!["Desk".into(), format!("PV ({})", self.reporting_currency)],
                desk_rows,
            ));
        }
        report.with_diagnostics(self.diagnostics.clone())
    }

    /// Dispatches the self-contained HTML report to any installed [`crate::ShowHandler`].
    pub fn show(&self) -> bool {
        self.report().show()
    }
}

impl std::fmt::Display for BookValuation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.report())
    }
}

/// Analytical quote-bucketed risk output for a [`Book`] in reporting currency.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct BookRisk {
    /// Common reporting currency.
    pub reporting_currency: Currency,
    /// Total book PV in `reporting_currency`.
    pub total_pv: Money<f64>,
    /// Full-chain analytical quote delta (`PV / +1bp`), including FX conversion sensitivities.
    pub delta: RiskVector,
    /// Optional full-chain analytical quote gamma (`PV / +1bp²`), including cross-stage terms.
    pub gamma: Option<RiskMatrix>,
    /// Aggregate 1bp credit CS01 across credit positions converted to `reporting_currency`.
    pub total_cs01: f64,
    /// Aggregate jump-to-default P&L across credit positions converted to `reporting_currency`.
    pub total_jump_to_default: f64,
    /// Combined calculation diagnostics and convention warnings.
    pub diagnostics: Diagnostics,
}

impl BookRisk {
    /// Renders a deterministic 80-column text and HTML/SVG book risk report.
    pub fn report(&self) -> Report {
        let rows: Vec<Vec<String>> = self
            .delta
            .values
            .iter()
            .map(|(k, v)| vec![format_shorthand_key(k), format!("{v:.4}")])
            .collect();
        let series: Vec<(String, f64)> = self
            .delta
            .values
            .iter()
            .map(|(k, v)| (format_shorthand_key(k), *v))
            .collect();
        Report::new(
            "Book Risk Report",
            format!("Reporting Currency {} | Unit +1bp", self.reporting_currency),
        )
        .with_metric(
            "Total PV",
            format!("{:.2} {}", self.total_pv.amount(), self.reporting_currency),
        )
        .with_metric("Quote Buckets", self.delta.values.len().to_string())
        .with_metric("Credit CS01", format!("{:.2}", self.total_cs01))
        .with_metric(
            "Jump-to-Default",
            format!("{:.2}", self.total_jump_to_default),
        )
        .with_table(ReportTable::new(
            "Quote Delta Ladder",
            vec![
                "Quote".into(),
                format!("Delta ({})", self.reporting_currency),
            ],
            rows,
        ))
        .with_chart(ReportChart::new(
            "Book Quote Delta",
            self.reporting_currency.code(),
            ChartKind::Bar,
            series,
        ))
        .with_diagnostics(self.diagnostics.clone())
    }

    /// Dispatches the self-contained HTML report to any installed [`crate::ShowHandler`].
    pub fn show(&self) -> bool {
        self.report().show()
    }
}

impl std::fmt::Display for BookRisk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.report())
    }
}

/// End-of-day lifecycle and first- or second-order P&L attribution for a [`Book`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct BookExplain {
    /// Common reporting currency.
    pub reporting_currency: Currency,
    /// First-order quote attribution, carry/theta, realised cashflows, and total P&L.
    pub first_order: tenorquant_analytics::PnlExplain,
    /// Optional second-order Taylor attribution (including cross-stage quote Hessians).
    pub second_order: Option<SecondOrderPnlExplain>,
    /// Fixings added or revised between the previous and current market closes.
    pub applied_fixings: Vec<AppliedFixing>,
    /// Combined calculation diagnostics and convention warnings.
    pub diagnostics: Diagnostics,
}

impl BookExplain {
    /// Effective risk-explained P&L (second-order when requested, otherwise first-order).
    pub fn risk_explained(&self) -> f64 {
        self.second_order
            .as_ref()
            .map_or(self.first_order.risk_explained, |so| so.risk_explained)
    }

    /// Effective unexplained P&L residual (second-order when requested, otherwise first-order).
    pub fn unexplained(&self) -> f64 {
        self.second_order
            .as_ref()
            .map_or(self.first_order.unexplained, |so| so.unexplained)
    }

    /// Renders a deterministic 80-column text and HTML/SVG P&L explain report.
    pub fn report(&self) -> Report {
        let mut waterfall = vec![
            ("Carry".to_owned(), self.first_order.carry),
            ("1st-Order Risk".to_owned(), self.first_order.risk_explained),
        ];
        if let Some(so) = &self.second_order {
            waterfall.push(("2nd-Order Gamma".to_owned(), so.second_order_risk));
        }
        waterfall.push(("Cashflows".to_owned(), self.first_order.cashflows));
        waterfall.push(("Unexplained".to_owned(), self.unexplained()));

        let contrib_rows: Vec<Vec<String>> = self
            .first_order
            .contributions
            .iter()
            .map(|(k, v)| vec![format_shorthand_key(k), format!("{v:.2}")])
            .collect();

        Report::new(
            "Book P&L Explain Report",
            format!("Reporting Currency {}", self.reporting_currency),
        )
        .with_metric("Total P&L", format!("{:.2}", self.first_order.total_pnl))
        .with_metric("Carry / Roll", format!("{:.2}", self.first_order.carry))
        .with_metric("Risk Explained", format!("{:.2}", self.risk_explained()))
        .with_metric("Unexplained", format!("{:.2}", self.unexplained()))
        .with_table(ReportTable::new(
            "First-Order Quote Attribution",
            vec!["Quote".into(), format!("P&L ({})", self.reporting_currency)],
            contrib_rows,
        ))
        .with_chart(ReportChart::new(
            "P&L Attribution Waterfall",
            self.reporting_currency.code(),
            ChartKind::Bar,
            waterfall,
        ))
        .with_diagnostics(self.diagnostics.clone())
    }

    /// Dispatches the self-contained HTML report to any installed [`crate::ShowHandler`].
    pub fn show(&self) -> bool {
        self.report().show()
    }
}

impl std::fmt::Display for BookExplain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.report())
    }
}

pub(crate) fn portfolio_chain_delta(
    portfolio: &Portfolio,
    reporting_currency: Currency,
    solved: &ChainSolveResult<Dual>,
    context: &MarketContext,
) -> tenorquant_market::Result<RiskVector> {
    let total = portfolio
        .pv(&solved.market, context, reporting_currency)?
        .total;
    let mut values = BTreeMap::new();
    for (col_idx, key) in solved.quote_keys.iter().enumerate() {
        let mut sens = 0.0;
        for (row_idx, var) in solved.variables.iter().enumerate() {
            sens += total.derivative(var) * solved.parameter_sensitivity.get(row_idx, col_idx)?;
        }
        values.insert(key.clone(), sens * 1e-4);
    }
    Ok(RiskVector {
        unit: RiskUnit::PvPerBasisPoint,
        values,
    })
}

pub(crate) fn portfolio_chain_gamma(
    portfolio: &Portfolio,
    reporting_currency: Currency,
    solved: &ChainSolveResult<Dual2>,
    context: &MarketContext,
) -> tenorquant_market::Result<RiskMatrix> {
    let parameter_hessians = solved.parameter_hessians.as_ref().ok_or_else(|| {
        tenorquant_market::Error::InvalidSpecification(
            "Dual2 chain solve did not return parameter Hessians".into(),
        )
    })?;
    let total = portfolio
        .pv(&solved.market, context, reporting_currency)?
        .total;
    let mut values = BTreeMap::new();
    for (first_idx, first_key) in solved.quote_keys.iter().enumerate() {
        for (second_idx, second_key) in solved.quote_keys.iter().enumerate() {
            let mut acc = 0.0;
            for (row, var) in solved.variables.iter().enumerate() {
                let s_row_first = solved.parameter_sensitivity.get(row, first_idx)?;
                for (col, other) in solved.variables.iter().enumerate() {
                    acc += s_row_first
                        * total.second_derivative(var, other)
                        * solved.parameter_sensitivity.get(col, second_idx)?;
                }
                let param_hess = parameter_hessians.get(row).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "parameter Hessian index out of bounds".into(),
                    )
                })?;
                acc += total.derivative(var) * param_hess.get(first_idx, second_idx)?;
            }
            values.insert((first_key.clone(), second_key.clone()), acc * 1e-8);
        }
    }
    Ok(RiskMatrix {
        unit: RiskUnit::PvPerBasisPointSquared,
        values,
    })
}

/// Ordered, immutable multi-currency derivatives trading book.
///
/// Named `Book` (`ADR-0021`) so derivatives trading books remain distinct from asset-allocation
/// `Portfolio` containers in SigmaField environments.
#[derive(Clone, Default)]
pub struct Book {
    trades: Vec<Trade>,
}

impl Book {
    /// Validates trade uniqueness and constructs an immutable [`Book`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] listing every blank ID, duplicate ID, or invalid cashflow
    /// ordering with its `trades[i]` index.
    pub fn new(trades: Vec<Trade>) -> Result<Self> {
        let mut report = ValidationReport::new();
        let mut seen = BTreeSet::new();
        for (idx, trade) in trades.iter().enumerate() {
            if trade.id().trim().is_empty() {
                report.push(format!("trades[{idx}].id"), "trade ID cannot be empty");
            } else if !seen.insert(trade.id().to_owned()) {
                report.push(
                    format!("trades[{idx}].id"),
                    format!("duplicate trade ID {:?}", trade.id()),
                );
            }
            if !trade.quantity().is_finite() {
                report.push(
                    format!("trades[{idx}].quantity"),
                    "trade quantity must be finite",
                );
            }
            let flows = trade.scheduled_cashflows();
            if flows.iter().any(|f| !f.amount.is_finite()) {
                report.push(
                    format!("trades[{idx}].cashflows"),
                    "cashflow amounts must be finite",
                );
            }
            if flows.windows(2).any(|w| w[0].payment > w[1].payment) {
                report.push(
                    format!("trades[{idx}].cashflows"),
                    "scheduled cashflows must be sorted by payment date",
                );
            }
        }
        report.into_result(Self { trades })
    }

    /// Starts a fluent [`BookBuilder`].
    pub fn builder() -> BookBuilder {
        BookBuilder::default()
    }

    /// Constructs a validated [`Book`] from an ordered iterable of [`Trade`]s (`ADR-0021`).
    ///
    /// # Errors
    ///
    /// Propagates [`Book::new`] validation errors.
    pub fn from_trades(trades: impl IntoIterator<Item = Trade>) -> Result<Self> {
        Self::new(trades.into_iter().collect())
    }

    /// Parses and validates a [`Book`] from canonical [`crate::BookEnvelope`] JSON (`ADR-0021`).
    ///
    /// # Errors
    ///
    /// Propagates [`crate::import_book_json`] validation errors.
    pub fn from_json(json: &str) -> Result<Self> {
        crate::import_book_json(json)
    }

    /// Serializes this [`Book`] into canonical [`crate::BookEnvelope`] JSON (`ADR-0021`).
    ///
    /// # Errors
    ///
    /// Propagates [`crate::export_book_json`] errors.
    pub fn to_json(&self) -> Result<String> {
        crate::export_book_json(self)
    }

    /// Number of trades in the book.
    pub fn len(&self) -> usize {
        self.trades.len()
    }

    /// Whether the book contains zero trades.
    pub fn is_empty(&self) -> bool {
        self.trades.is_empty()
    }

    /// Slice of trades in deterministic reporting order.
    pub fn trades(&self) -> &[Trade] {
        &self.trades
    }

    /// Values all positions in `reporting_currency` and computes desk, strategy, and currency subtotals.
    ///
    /// # Errors
    ///
    /// Propagates convention, FX conversion, or pricing errors.
    pub fn valuation(
        &self,
        market: &Market,
        reporting_currency: Currency,
    ) -> Result<BookValuation> {
        let mat = self.materialize(market, reporting_currency)?;
        let value = mat.portfolio.pv(
            market.engine_market(),
            market.engine_context(),
            reporting_currency,
        )?;
        let mut by_desk = BTreeMap::new();
        let mut by_strategy = BTreeMap::new();
        let mut by_currency = BTreeMap::new();

        for ((trade, pos), native_ccy) in self
            .trades
            .iter()
            .zip(&value.positions)
            .zip(mat.native_currencies)
        {
            if let Some(desk) = &trade.metadata().desk {
                *by_desk.entry(desk.clone()).or_insert(0.0) += pos.pv;
            }
            if let Some(strategy) = &trade.metadata().strategy {
                *by_strategy.entry(strategy.clone()).or_insert(0.0) += pos.pv;
            }
            *by_currency.entry(native_ccy).or_insert(0.0) += pos.pv;
        }

        Ok(BookValuation {
            reporting_currency,
            total: Money::new(value.total, reporting_currency),
            positions: value.positions,
            by_desk,
            by_strategy,
            by_currency,
            diagnostics: mat.diagnostics,
        })
    }

    /// Computes roll/carry theta from rolling `market` forward to `target_date` in `reporting_currency`.
    ///
    /// # Errors
    ///
    /// Propagates roll, missing-fixing, or pricing errors.
    pub fn theta(
        &self,
        market: &Market,
        target_date: Date,
        reporting_currency: Currency,
    ) -> Result<Money<f64>> {
        let mat = self.materialize(market, reporting_currency)?;
        let raw = mat.portfolio.theta(
            market.engine_market(),
            market.engine_context(),
            target_date,
            reporting_currency,
        )?;
        Ok(Money::new(raw, reporting_currency))
    }

    /// Computes full-chain analytical quote delta and optional `Dual2` quote gamma in `reporting_currency`.
    ///
    /// Because FX conversion is evaluated inside the scalar-generic portfolio valuation, cross-currency
    /// FX spot delta and mixed rate × FX cross-gamma are captured automatically.
    ///
    /// # Errors
    ///
    /// Propagates convention, pricing, or AD lifting errors.
    pub fn risk(
        &self,
        market: &Market,
        reporting_currency: Currency,
        options: RiskOptions,
    ) -> Result<BookRisk> {
        let mat = self.materialize(market, reporting_currency)?;
        let pv_val = mat.portfolio.pv(
            market.engine_market(),
            market.engine_context(),
            reporting_currency,
        )?;
        let delta = portfolio_chain_delta(
            &mat.portfolio,
            reporting_currency,
            market.dual_chain(),
            market.engine_context(),
        )?;
        let gamma = if options.gamma {
            let dual2 = market.dual2_chain()?;
            Some(portfolio_chain_gamma(
                &mat.portfolio,
                reporting_currency,
                dual2,
                market.engine_context(),
            )?)
        } else {
            None
        };
        Ok(BookRisk {
            reporting_currency,
            total_pv: Money::new(pv_val.total, reporting_currency),
            delta,
            gamma,
            total_cs01: mat.total_cs01,
            total_jump_to_default: mat.total_jtd,
            diagnostics: mat.diagnostics,
        })
    }

    /// Runs full-revaluation quote scenarios across all calibration stages, retaining explicit rejections.
    ///
    /// # Errors
    ///
    /// Propagates base-market materialization or valuation errors; individual scenario failures are
    /// recorded as [`ScenarioOutcome::Rejected`] entries inside [`ScenarioBatch`].
    pub fn scenarios(
        &self,
        market: &Market,
        reporting_currency: Currency,
        scenarios: &[Scenario],
    ) -> Result<ScenarioBatch> {
        let mat = self.materialize(market, reporting_currency)?;
        let portfolio = mat.portfolio;
        let base_pv = portfolio
            .pv(
                market.engine_market(),
                market.engine_context(),
                reporting_currency,
            )?
            .total;
        let base_snap = market.quotes().snapshot();
        let context = market.engine_context();
        let recipe = market.recipe();

        let mut outcomes = Vec::with_capacity(scenarios.len());
        for scenario in scenarios {
            let outcome = (|| -> tenorquant_market::Result<ScenarioResult> {
                let shocked_snap = apply_scenario(base_snap, scenario)?;
                let stages = recipe.instantiate_stages::<Dual>(&shocked_snap, None)?;
                let solved = solve_chain(&stages, context)?;
                let stage_params: Vec<Vec<f64>> =
                    solved.stages.iter().map(|s| s.parameters.clone()).collect();
                let shocked_f64 = recipe.build_scalar_market(
                    &stage_params,
                    shocked_snap.fixings().clone(),
                    context,
                )?;
                let shocked_pv = portfolio
                    .pv(&shocked_f64, context, reporting_currency)?
                    .total;
                Ok(ScenarioResult {
                    scenario: scenario.clone(),
                    base_pv,
                    shocked_pv,
                    pnl: shocked_pv - base_pv,
                    shocked_snapshot: shocked_snap,
                })
            })();
            match outcome {
                Ok(res) => outcomes.push(ScenarioOutcome::Success(res)),
                Err(err) => outcomes.push(ScenarioOutcome::Rejected(ScenarioFailure {
                    scenario: scenario.clone(),
                    error: err.to_string(),
                })),
            }
        }
        Ok(ScenarioBatch { outcomes })
    }

    /// Computes empirical historical Value-at-Risk and Expected Shortfall over `pnl` observations.
    ///
    /// # Errors
    ///
    /// Propagates empty-sample or confidence-domain errors.
    pub fn historical_var(&self, pnl: &[f64], confidence: f64) -> Result<VarResult> {
        Ok(historical_var(pnl, confidence)?)
    }

    /// Computes analytic normal Value-at-Risk and Expected Shortfall from `mean_pnl` and `variance_pnl`.
    ///
    /// # Errors
    ///
    /// Propagates moment or confidence-domain errors.
    pub fn parametric_var(
        &self,
        mean_pnl: f64,
        variance_pnl: f64,
        confidence: f64,
    ) -> Result<VarResult> {
        Ok(parametric_var(mean_pnl, variance_pnl, confidence)?)
    }

    /// Computes end-of-day lifecycle cashflows, carry, and first- or second-order P&L attribution.
    ///
    /// Contractual terms (including any par-struck rates) are resolved on `previous_market` and held
    /// fixed onto `current_market`.
    ///
    /// # Errors
    ///
    /// Propagates date-ordering, missing-fixing, calibration-chain, or pricing errors.
    pub fn explain(
        &self,
        previous_market: &Market,
        current_market: &Market,
        reporting_currency: Currency,
        second_order: bool,
    ) -> Result<BookExplain> {
        let mat = self.materialize(previous_market, reporting_currency)?;
        let portfolio = mat.portfolio;
        let mut diagnostics = mat.diagnostics;
        diagnostics.append(current_market.diagnostics());

        let eod = end_of_day(
            &portfolio,
            previous_market.quotes().snapshot(),
            current_market.quotes().snapshot(),
            current_market.engine_market(),
            current_market.engine_context(),
            reporting_currency,
        )?;

        if second_order {
            let prev_stages = previous_market.dual2_stages()?;
            let curr_stages = current_market.dual2_stages()?;
            let explained = explain_chain_second_order(
                &portfolio,
                &prev_stages,
                &curr_stages,
                previous_market.engine_context(),
                current_market.engine_market(),
                current_market.engine_context(),
                reporting_currency,
            )?;
            let base = explained.base.clone();
            Ok(BookExplain {
                reporting_currency,
                first_order: base,
                second_order: Some(explained),
                applied_fixings: eod.applied_fixings,
                diagnostics,
            })
        } else {
            let prev_stages = previous_market.dual_stages()?;
            let curr_stages = current_market.dual_stages()?;
            let first = explain_chain(
                &portfolio,
                &prev_stages,
                &curr_stages,
                previous_market.engine_context(),
                current_market.engine_market(),
                current_market.engine_context(),
                reporting_currency,
            )?;
            Ok(BookExplain {
                reporting_currency,
                first_order: first,
                second_order: None,
                applied_fixings: eod.applied_fixings,
                diagnostics,
            })
        }
    }

    fn materialize(
        &self,
        market: &Market,
        reporting_currency: Currency,
    ) -> Result<MaterializedBook> {
        let mut diagnostics = market.diagnostics().clone();
        let mut analytics_trades = Vec::with_capacity(self.trades.len());
        let mut native_currencies = Vec::with_capacity(self.trades.len());
        let mut total_cs01 = 0.0;
        let mut total_jtd = 0.0;

        for trade in &self.trades {
            let resolved = trade.resolve_for_market(market, Some(reporting_currency))?;
            diagnostics.append(&resolved.diagnostics);
            let native_ccy = resolved.analytics.currency;
            if let Some((c01, jtd)) = resolved.credit_metrics {
                let scale = conversion_factor(
                    market.engine_market(),
                    native_ccy,
                    reporting_currency,
                    resolved.analytics.conversion,
                )?;
                total_cs01 += c01 * scale;
                total_jtd += jtd * scale;
            }
            native_currencies.push(native_ccy);
            analytics_trades.push(resolved.analytics);
        }
        let portfolio = Portfolio::new(analytics_trades)?;
        Ok(MaterializedBook {
            portfolio,
            diagnostics,
            native_currencies,
            total_cs01,
            total_jtd,
        })
    }
}

struct MaterializedBook {
    portfolio: Portfolio,
    diagnostics: Diagnostics,
    native_currencies: Vec<Currency>,
    total_cs01: f64,
    total_jtd: f64,
}

fn conversion_factor(
    market: &tenorquant_market::Market<f64>,
    from: Currency,
    to: Currency,
    pair: Option<tenorquant_data::CurrencyPair>,
) -> Result<f64> {
    if from == to {
        return Ok(1.0);
    }
    let pair = pair.ok_or_else(|| {
        Error::Market(tenorquant_market::Error::MissingData(format!(
            "currency conversion pair for {from}/{to}"
        )))
    })?;
    let spot = tenorquant_market::fx_spot(market, &pair)?;
    if pair.base == from && pair.quote == to {
        Ok(spot)
    } else if pair.quote == from && pair.base == to {
        Ok(1.0 / spot)
    } else {
        Err(Error::Market(
            tenorquant_market::Error::InvalidSpecification(format!(
                "conversion pair {} does not connect {from} and {to}",
                pair.code()
            )),
        ))
    }
}

/// Fluent builder for [`Book`].
#[derive(Default)]
pub struct BookBuilder {
    trades: Vec<Trade>,
}

impl BookBuilder {
    /// Appends one [`Trade`] in book order.
    pub fn trade(mut self, trade: Trade) -> Self {
        self.trades.push(trade);
        self
    }

    /// Appends an ordered iterable of [`Trade`]s.
    pub fn trades<I>(mut self, trades: I) -> Self
    where
        I: IntoIterator<Item = Trade>,
    {
        self.trades.extend(trades);
        self
    }

    /// Validates all trades and builds an immutable [`Book`].
    ///
    /// # Errors
    ///
    /// Propagates [`Book::new`] validation issues.
    pub fn build(self) -> Result<Book> {
        Book::new(self.trades)
    }
}
