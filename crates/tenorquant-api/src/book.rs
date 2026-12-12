//! Ordered multi-currency derivatives `Book`: valuation, risk, scenarios, VaR, P&L explain, and CSV/tearsheet workflows.

use std::collections::{BTreeMap, BTreeSet};

use tenorquant_analytics::{
    AppliedFixing, Portfolio, PositionValue, PreSolvedPrevious, RiskMatrix, RiskUnit, RiskVector,
    Scenario, ScenarioBatch, ScenarioFailure, ScenarioOutcome, ScenarioResult,
    SecondOrderPnlExplain, VarResult, apply_scenario, end_of_day, explain_chain,
    explain_solved_second_order, historical_var, parametric_var,
};
use tenorquant_core::{Currency, Date, Diagnostics, Dual, Dual2, Matrix, Money};
use tenorquant_market::{ChainSolveResult, MarketContext, solve_chain};

use crate::market::Market;
use crate::quotes::format_shorthand_key;
use crate::reports::{
    ChartKind, Report, ReportChart, ReportTable, fmt_money, fmt_money_cell, fmt_pct,
    fmt_signed_money, fmt_signed_num,
};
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
    /// Renders a deterministic 80-column text and HTML/SVG book valuation tearsheet.
    pub fn report(&self) -> Report {
        let ccy = self.reporting_currency.code();
        let gross_pv: f64 = self.positions.iter().map(|p| p.pv.abs()).sum();
        let pos_rows: Vec<Vec<String>> = self
            .positions
            .iter()
            .map(|p| {
                vec![
                    p.trade_id.clone(),
                    fmt_signed_num(p.raw_pv, 2),
                    fmt_money_cell(p.pv, &ccy),
                ]
            })
            .collect();
        let mut desk_vec: Vec<(String, f64)> = self
            .by_desk
            .iter()
            .map(|(d, pv)| (d.clone(), *pv))
            .collect();
        desk_vec.sort_by(|a, b| {
            b.1.abs()
                .partial_cmp(&a.1.abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let desk_rows: Vec<Vec<String>> = desk_vec
            .iter()
            .map(|(desk, pv)| vec![desk.clone(), fmt_money_cell(*pv, &ccy)])
            .collect();
        let series: Vec<(String, f64)> = self
            .positions
            .iter()
            .map(|p| (p.trade_id.clone(), p.pv))
            .collect();

        let mut report = Report::new(
            "Book Valuation Report",
            format!(
                "Reporting Currency {ccy} | {} Positions | {} Desks",
                self.positions.len(),
                self.by_desk.len().max(1)
            ),
        )
        .with_kicker("DERIVATIVES BOOK VALUATION")
        .with_overview_lead("Net present value, gross notional exposure, and desk breakdown")
        .with_metric_detail(
            format!("Net present value ({ccy})"),
            fmt_money(*self.total.amount(), &ccy),
            format!("{} active trades", self.positions.len()),
        )
        .with_metric_detail(
            format!("Gross book PV ({ccy})"),
            fmt_money(gross_pv, &ccy),
            format!("{} valuation currencies", self.by_currency.len().max(1)),
        )
        .with_metric_detail(
            "Active desks",
            self.by_desk.len().max(1).to_string(),
            format!("{} strategy tags", self.by_strategy.len().max(1)),
        );

        if desk_vec.len() >= 2 {
            let seg: Vec<(String, f64)> =
                desk_vec.iter().map(|(d, v)| (d.clone(), v.abs())).collect();
            report = report.with_chart(
                ReportChart::new("Gross PV Share by Desk", &ccy, ChartKind::SegmentedBar, seg)
                    .with_subtitle("Absolute present-value contribution across trading desks"),
            );
        }

        report = report.with_chart(
            ReportChart::new(
                "Position Present Values",
                &ccy,
                ChartKind::HorizontalBar,
                series,
            )
            .with_subtitle(format!("Mark-to-market PV converted to {ccy}")),
        );

        if !desk_rows.is_empty() {
            report = report.with_table(
                ReportTable::new(
                    "Subtotals by Desk",
                    vec!["Desk".into(), format!("Net PV ({ccy})")],
                    desk_rows,
                )
                .with_swatches(true),
            );
        }
        report
            .with_table(ReportTable::new(
                "Position Present Values",
                vec!["Trade".into(), "Native PV".into(), format!("PV ({ccy})")],
                pos_rows,
            ))
            .with_diagnostics(self.diagnostics.clone())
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
    /// Renders a deterministic 80-column text and HTML/SVG book risk tearsheet.
    pub fn report(&self) -> Report {
        let ccy = self.reporting_currency.code();
        let (rates_dv01, vol_vega) = summarize_quote_deltas(&self.delta);
        let rows: Vec<Vec<String>> = self
            .delta
            .values
            .iter()
            .map(|(k, v)| vec![format_shorthand_key(k), fmt_signed_money(*v, &ccy)])
            .collect();
        let mut ranked: Vec<(String, f64)> = self
            .delta
            .values
            .iter()
            .filter(|(_, v)| v.abs() > 1e-6)
            .map(|(k, v)| (format_shorthand_key(k), *v))
            .collect();
        ranked.sort_by(|a, b| {
            b.1.abs()
                .partial_cmp(&a.1.abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if ranked.is_empty() {
            ranked = self
                .delta
                .values
                .iter()
                .map(|(k, v)| (format_shorthand_key(k), *v))
                .collect();
        }
        Report::new(
            "Book Quote Risk Report",
            format!(
                "Reporting Currency {ccy} | {} Quote Buckets | Unit +1 bp",
                self.delta.values.len()
            ),
        )
        .with_kicker("CHAINED ANALYTICAL QUOTE GREEKS")
        .with_overview_lead(
            "Exact automatic-differentiation sensitivities propagated through every calibration stage",
        )
        .with_metric_detail(
            format!("Net present value ({ccy})"),
            fmt_money(*self.total_pv.amount(), &ccy),
            format!("{} calibrated quote buckets", self.delta.values.len()),
        )
        .with_metric_detail(
            "Rates DV01",
            fmt_signed_money(rates_dv01, &ccy),
            "Per +1 bp parallel RFR shift",
        )
        .with_metric_detail(
            "Volatility vega",
            fmt_signed_money(vol_vega, &ccy),
            "Per +1 vol pt surface shift",
        )
        .with_metric_detail(
            "Credit CS01",
            fmt_signed_money(self.total_cs01, &ccy),
            format!("JTD {}", fmt_signed_money(self.total_jump_to_default, &ccy)),
        )
        .with_chart(
            ReportChart::new(
                "Top Quote Sensitivities (PV / +1 bp)",
                &ccy,
                ChartKind::HorizontalBar,
                ranked,
            )
            .with_subtitle("Ranked by absolute dollar sensitivity across rates, FX, equity, vol, and credit"),
        )
        .with_table(ReportTable::new(
            "Quote Delta Ladder",
            vec!["Quote".into(), format!("Delta ({ccy} / +1 bp)")],
            rows,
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

    /// Renders a deterministic 80-column text and HTML/SVG P&L explain tearsheet.
    pub fn report(&self) -> Report {
        let ccy = self.reporting_currency.code();
        let waterfall = build_pnl_waterfall(self);
        let mut contrib: Vec<(String, f64)> = self
            .first_order
            .contributions
            .iter()
            .map(|(k, v)| (format_shorthand_key(k), *v))
            .collect();
        contrib.sort_by(|a, b| {
            b.1.abs()
                .partial_cmp(&a.1.abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let contrib_rows: Vec<Vec<String>> = contrib
            .into_iter()
            .filter(|(_, v)| v.abs() >= 0.01)
            .map(|(k, v)| vec![k, fmt_signed_money(v, &ccy)])
            .collect();

        let total_pnl = self.first_order.total_pnl;
        let explained_total =
            self.first_order.carry + self.first_order.cashflows + self.risk_explained();
        let ratio = if total_pnl.abs() > 1.0 {
            ((1.0 - (self.unexplained().abs() / total_pnl.abs())).clamp(0.0, 1.0)) * 100.0
        } else {
            100.0
        };

        Report::new(
            "End-of-Day P&L Explain Report",
            format!(
                "Reporting Currency {ccy} | {} Applied Fixings",
                self.applied_fixings.len()
            ),
        )
        .with_kicker("DAY-OVER-DAY P&L ATTRIBUTION")
        .with_overview_lead(
            "Carry, realised cashflows, chained first-order quote moves, and second-order cross-gamma",
        )
        .with_metric_detail(
            format!("Total P&L ({ccy})"),
            fmt_signed_money(total_pnl, &ccy),
            format!("{ratio:.1}% explained by model"),
        )
        .with_metric_detail(
            "Carry & roll",
            fmt_signed_money(self.first_order.carry + self.first_order.cashflows, &ccy),
            format!("{} fixings applied", self.applied_fixings.len()),
        )
        .with_metric_detail(
            "Risk explained",
            fmt_signed_money(self.risk_explained(), &ccy),
            if self.second_order.is_some() {
                "1st-order delta + 2nd-order Hessian"
            } else {
                "1st-order chained delta"
            },
        )
        .with_metric_detail(
            "Unexplained residual",
            fmt_signed_money(self.unexplained(), &ccy),
            format!("Explained sum {}", fmt_signed_money(explained_total, &ccy)),
        )
        .with_chart(
            ReportChart::new(
                "End-of-Day P&L Attribution Waterfall",
                &ccy,
                ChartKind::Waterfall,
                waterfall,
            )
            .with_subtitle("Cumulative bridge from prior close PV to current close PV"),
        )
        .with_table(ReportTable::new(
            "First-Order Quote P&L Contributions",
            vec!["Quote".into(), format!("P&L ({ccy})")],
            contrib_rows,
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

fn summarize_quote_deltas(delta: &RiskVector) -> (f64, f64) {
    let mut rates_dv01 = 0.0_f64;
    let mut vol_vega = 0.0_f64;
    for (key, val) in &delta.values {
        let sh = format_shorthand_key(key);
        if sh.starts_with("EQOPT:")
            || sh.starts_with("FXOPT:")
            || sh.starts_with("SWAPTION:")
            || sh.starts_with("CAP:")
            || sh.starts_with("FLOOR:")
            || sh.starts_with("FXSTRIKE:")
        {
            // Convert PV / +1 bp (0.01% vol) into PV / +1 vol pt (+1.00% vol).
            vol_vega += *val * 100.0;
        } else if !sh.starts_with("FX.SPOT:")
            && !sh.starts_with("EQ.SPOT:")
            && !sh.starts_with("EQ.FWD:")
            && !sh.starts_with("CDS")
            && !sh.starts_with("HAZARD:")
            && !sh.starts_with("SURV:")
            && !sh.starts_with("DF:")
        {
            rates_dv01 += *val;
        }
    }
    (rates_dv01, vol_vega)
}

fn estimate_daily_pnl_variance(delta: &RiskVector, market: &Market) -> f64 {
    // Diagonal daily quote-volatility model (in basis-point units matching `RiskUnit::PvPerBasisPoint`).
    let mut var = 0.0_f64;
    for (key, d_bp) in &delta.values {
        let sh = format_shorthand_key(key);
        let sigma_bp = if sh.starts_with("FX.SPOT:") {
            let pair = sh.trim_start_matches("FX.SPOT:");
            let spot = market.fx_spot(pair).unwrap_or(1.0);
            // ~60 bps daily relative FX spot volatility expressed in canonical 1e-4 units.
            spot * 60.0
        } else if sh.starts_with("EQ.SPOT:") || sh.starts_with("EQ.FWD:") {
            let parts: Vec<&str> = sh.split(':').collect();
            let idx = parts.get(1).copied().unwrap_or("SPX");
            let spot = market.equity_spot(idx).unwrap_or(5_000.0);
            // ~95 bps daily equity index volatility expressed in canonical 1e-4 index-point units.
            spot * 95.0
        } else if sh.starts_with("EQOPT:") || sh.starts_with("FXOPT:") {
            55.0
        } else if sh.starts_with("SWAPTION:") || sh.starts_with("CAP:") || sh.starts_with("FLOOR:")
        {
            6.5
        } else if sh.starts_with("CDS") {
            3.5
        } else {
            5.5
        };
        let term = d_bp * sigma_bp;
        var += term * term;
    }
    var.max(1.0)
}

fn build_pnl_waterfall(explain: &BookExplain) -> Vec<(String, f64)> {
    let mut rates = 0.0_f64;
    let mut fx_basis = 0.0_f64;
    let mut eq_vol = 0.0_f64;
    let mut credit = 0.0_f64;
    for (k, v) in &explain.first_order.contributions {
        let sh = format_shorthand_key(k);
        if sh.starts_with("FX.SPOT:") || sh.ends_with(".XCS:1Y") || sh.contains(".XCS:") {
            fx_basis += *v;
        } else if sh.starts_with("EQ.")
            || sh.starts_with("EQOPT:")
            || sh.starts_with("FXOPT:")
            || sh.starts_with("SWAPTION:")
            || sh.starts_with("CAP:")
            || sh.starts_with("FLOOR:")
        {
            eq_vol += *v;
        } else if sh.starts_with("CDS") {
            credit += *v;
        } else {
            rates += *v;
        }
    }
    let mut steps = Vec::new();
    steps.push((
        "Carry".to_owned(),
        explain.first_order.carry + explain.first_order.cashflows,
    ));
    if rates.abs() > 1e-6 {
        steps.push(("Rates".to_owned(), rates));
    }
    if fx_basis.abs() > 1e-6 {
        steps.push(("FX & Basis".to_owned(), fx_basis));
    }
    if eq_vol.abs() > 1e-6 {
        steps.push(("Eq & Vol".to_owned(), eq_vol));
    }
    if credit.abs() > 1e-6 {
        steps.push(("Credit".to_owned(), credit));
    }
    if let Some(so) = &explain.second_order {
        steps.push(("2nd-Order".to_owned(), so.second_order_risk));
    }
    steps.push(("Residual".to_owned(), explain.unexplained()));
    steps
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
    let grad: Vec<f64> = solved
        .variables
        .iter()
        .map(|var| total.derivative(var))
        .collect();
    let mut values = BTreeMap::new();
    for (col_idx, key) in solved.quote_keys.iter().enumerate() {
        let mut sens = 0.0;
        for (row_idx, &g_r) in grad.iter().enumerate() {
            if g_r != 0.0 {
                sens += g_r * solved.parameter_sensitivity.get(row_idx, col_idx)?;
            }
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
    let n_vars = solved.variables.len();
    let n_quotes = solved.quote_keys.len();
    let mut grad = Vec::with_capacity(n_vars);
    let mut h_vals = Vec::with_capacity(n_vars * n_vars);
    for var in &solved.variables {
        grad.push(total.derivative(var));
        for other in &solved.variables {
            h_vals.push(total.second_derivative(var, other));
        }
    }
    let h_mat = Matrix::new(n_vars, n_vars, h_vals)?;
    let mut total_h = solved
        .parameter_sensitivity
        .transpose()
        .try_mul(&h_mat)?
        .try_mul(&solved.parameter_sensitivity)?;
    for (row, &g_r) in grad.iter().enumerate() {
        if g_r == 0.0 {
            continue;
        }
        let param_hess = parameter_hessians.get(row).ok_or_else(|| {
            tenorquant_market::Error::InvalidSpecification(
                "parameter Hessian index out of bounds".into(),
            )
        })?;
        for qi in 0..n_quotes {
            for qj in 0..n_quotes {
                total_h.set(qi, qj, total_h.get(qi, qj)? + g_r * param_hess.get(qi, qj)?)?;
            }
        }
    }
    let mut values = BTreeMap::new();
    for (first_idx, first_key) in solved.quote_keys.iter().enumerate() {
        for (second_idx, second_key) in solved.quote_keys.iter().enumerate() {
            values.insert(
                (first_key.clone(), second_key.clone()),
                total_h.get(first_idx, second_idx)? * 1e-8,
            );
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

    /// Parses and validates a multi-asset [`Book`] from a compact blotter CSV table.
    ///
    /// Expected columns: `id,type,instrument,term,notional,strike_or_rate,side,desk,strategy,trade_date`
    /// (with an optional header row). Supported `type` values: `ois`, `swaption`, `fx_forward`,
    /// `xcs` / `cross_currency_swap`, `fx_option`, `index_forward`, `index_future`,
    /// `index_option`, and `cds` / `standard_cds`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] accumulating all row-level parsing and trade errors.
    pub fn from_csv(csv_text: &str) -> Result<Self> {
        let mut reader = csv::ReaderBuilder::new()
            .flexible(true)
            .trim(csv::Trim::All)
            .has_headers(false)
            .from_reader(csv_text.as_bytes());
        let mut validation = ValidationReport::new();
        let mut trades = Vec::new();
        let mut row_idx = 0_usize;

        for record_res in reader.records() {
            let record = match record_res {
                Ok(rec) => rec,
                Err(err) => {
                    validation.push(format!("rows[{row_idx}]"), err.to_string());
                    row_idx += 1;
                    continue;
                }
            };
            if record.is_empty() || record.iter().all(|f| f.is_empty()) {
                continue;
            }
            if row_idx == 0
                && record.get(0).is_some_and(|first| {
                    first.eq_ignore_ascii_case("id") || first.eq_ignore_ascii_case("trade_id")
                })
            {
                row_idx += 1;
                continue;
            }
            if let Some(trade) = parse_csv_trade_row(&record, row_idx, &mut validation) {
                trades.push(trade);
            }
            row_idx += 1;
        }
        if !validation.is_empty() {
            return Err(Error::Validation(validation));
        }
        Self::new(trades)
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
            let prev_chain = previous_market.dual2_chain()?;
            let prev_stages = previous_market.dual2_stages()?;
            let curr_stages = current_market.dual2_stages()?;
            let explained = explain_solved_second_order(
                &portfolio,
                PreSolvedPrevious {
                    chain: prev_chain,
                    scalar_market: Some(previous_market.engine_market()),
                    stages: &prev_stages,
                    context: previous_market.engine_context(),
                },
                &curr_stages,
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

    /// Builds a unified Finalytics-grade trading book tearsheet combining valuation, desk exposure,
    /// analytical quote Greeks, 99% VaR, and optional second-order day-over-day P&L attribution.
    ///
    /// # Errors
    ///
    /// Propagates valuation, risk, or P&L explain errors.
    pub fn report(
        &self,
        market: &Market,
        next_market: Option<&Market>,
        reporting_currency: Currency,
    ) -> Result<Report> {
        let ccy = reporting_currency.code();
        let mat = self.materialize(market, reporting_currency)?;
        let val = self.valuation(market, reporting_currency)?;
        let risk = self.risk(
            market,
            reporting_currency,
            RiskOptions::new().with_gamma(true),
        )?;
        let explain_opt = if let Some(curr) = next_market {
            Some(self.explain(market, curr, reporting_currency, true)?)
        } else {
            None
        };
        let next_pv_by_id: BTreeMap<String, f64> = if let Some(curr) = next_market {
            let curr_val = mat.portfolio.pv(
                curr.engine_market(),
                curr.engine_context(),
                reporting_currency,
            )?;
            curr_val
                .positions
                .into_iter()
                .map(|p| (p.trade_id, p.pv))
                .collect()
        } else {
            BTreeMap::new()
        };

        let (rates_dv01, vol_vega) = summarize_quote_deltas(&risk.delta);
        let daily_var = estimate_daily_pnl_variance(&risk.delta, market);
        let var_99 = self.parametric_var(0.0, daily_var, 0.99)?;

        let gross_pv: f64 = val.positions.iter().map(|p| p.pv.abs()).sum();
        let n_desks = val.by_desk.len().max(1);
        let n_ccys = val.by_currency.len().max(1);

        let mut prov = Vec::new();
        if let Some(curr) = next_market {
            prov.push(format!(
                "As of {} · EOD close {}",
                market.as_of_date(),
                curr.as_of_date()
            ));
        } else {
            let hash_short: String = market.quotes().hash().chars().take(12).collect();
            prov.push(format!(
                "As of {} · digest {hash_short}",
                market.as_of_date()
            ));
        }
        prov.push(format!(
            "{} trades · {n_desks} desks · {n_ccys} currencies · in {ccy}",
            self.trades.len()
        ));

        let mut nav = vec![("overview", "Overview"), ("exposure", "Desk exposure")];
        if explain_opt.is_some() {
            nav.push(("pnl", "P&L attribution"));
        }
        nav.push(("risk", "Quote risk"));
        nav.push(("positions", "Positions"));

        let mut report = Report::new(
            "Multi-Desk Derivatives Book",
            format!(
                "As of {} | {} Trades | Reporting Currency {ccy}",
                market.as_of_date(),
                self.trades.len()
            ),
        )
        .with_kicker("BOOK VALUATION, RISK & P&L REPORT")
        .with_provenance(prov)
        .with_overview_lead(
            "Mark-to-market valuation, chained analytical Greeks, Value-at-Risk, and day-over-day P&L explain",
        )
        .with_nav(nav)
        .with_metric_detail(
            format!("Net present value ({ccy})"),
            fmt_money(*val.total.amount(), &ccy),
            format!("{} positions across {n_desks} desks", self.trades.len()),
        );

        if let Some(ex) = &explain_opt {
            let tot = ex.first_order.total_pnl;
            let pct_exp = if tot.abs() > 1.0 {
                ((1.0 - (ex.unexplained().abs() / tot.abs())).clamp(0.0, 1.0)) * 100.0
            } else {
                100.0
            };
            report = report.with_metric_detail(
                "Day-over-day P&L",
                fmt_signed_money(tot, &ccy),
                format!("{pct_exp:.1}% Greek-explained"),
            );
        } else {
            report = report.with_metric_detail(
                format!("Gross book PV ({ccy})"),
                fmt_money(gross_pv, &ccy),
                format!("{n_ccys} valuation currencies"),
            );
        }

        report = report
            .with_metric_detail(
                "Rates DV01",
                fmt_signed_money(rates_dv01, &ccy),
                "Per +1 bp parallel RFR shift",
            )
            .with_metric_detail(
                "Volatility vega",
                fmt_signed_money(vol_vega, &ccy),
                "Per +1 vol pt surface shift",
            )
            .with_metric_detail(
                "Credit CS01",
                fmt_signed_money(risk.total_cs01, &ccy),
                format!("JTD {}", fmt_signed_money(risk.total_jump_to_default, &ccy)),
            )
            .with_metric_detail(
                "Value at risk, 99%, 1d",
                fmt_money(var_99.value_at_risk, &ccy),
                format!(
                    "Expected shortfall {}",
                    fmt_money(var_99.expected_shortfall, &ccy)
                ),
            );

        // Group desk statistics (count, gross PV, net PV) sorted by gross PV descending.
        let mut desk_stats: BTreeMap<String, (usize, f64, f64)> = BTreeMap::new();
        for (trade, pos) in self.trades.iter().zip(&val.positions) {
            let desk = trade
                .metadata()
                .desk
                .clone()
                .unwrap_or_else(|| "Unassigned".to_owned());
            let entry = desk_stats.entry(desk).or_insert((0, 0.0, 0.0));
            entry.0 += 1;
            entry.1 += pos.pv.abs();
            entry.2 += pos.pv;
        }
        let mut sorted_desks: Vec<(String, usize, f64, f64)> = desk_stats
            .into_iter()
            .map(|(d, (cnt, g, n))| (d, cnt, g, n))
            .collect();
        sorted_desks.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));

        let mut pair_start = 0_usize;
        if sorted_desks.len() >= 2 {
            let seg_series: Vec<(String, f64)> = sorted_desks
                .iter()
                .map(|(d, _, g, _)| (d.clone(), *g))
                .collect();
            report = report.with_chart(
                ReportChart::new(
                    "Gross exposure share by desk",
                    &ccy,
                    ChartKind::SegmentedBar,
                    seg_series,
                )
                .with_subtitle("Share of absolute mark-to-market present value by trading desk")
                .with_section_id("exposure"),
            );
            pair_start = 1;
        }

        // Left paired chart: EOD P&L waterfall (or Desk Net PV bars if single-close).
        if let Some(ex) = &explain_opt {
            report = report.with_chart(
                ReportChart::new(
                    "End-of-day P&L attribution",
                    &ccy,
                    ChartKind::Waterfall,
                    build_pnl_waterfall(ex),
                )
                .with_subtitle("Carry, 1st-order quote moves, 2nd-order cross-gamma, and residual")
                .with_section_id("pnl"),
            );
        } else {
            let net_bars: Vec<(String, f64)> = sorted_desks
                .iter()
                .map(|(d, _, _, n)| (d.clone(), *n))
                .collect();
            report = report.with_chart(
                ReportChart::new("Net PV by desk", &ccy, ChartKind::Bar, net_bars)
                    .with_subtitle(format!("Net mark-to-market PV in {ccy}")),
            );
        }

        // Right paired chart: Top analytical quote sensitivities tornado ladder.
        let mut ranked_deltas: Vec<(String, f64)> = risk
            .delta
            .values
            .iter()
            .filter(|(_, v)| v.abs() > 1e-6)
            .map(|(k, v)| (format_shorthand_key(k), *v))
            .collect();
        ranked_deltas.sort_by(|a, b| {
            b.1.abs()
                .partial_cmp(&a.1.abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        report = report
            .with_chart(
                ReportChart::new(
                    "Top quote sensitivities (PV / +1 bp)",
                    &ccy,
                    ChartKind::HorizontalBar,
                    ranked_deltas.clone(),
                )
                .with_subtitle("Largest analytical quote deltas across solver stages")
                .with_section_id("risk"),
            )
            .with_paired_charts_at(pair_start);

        // Table 1: Desk subtotals with matching colored swatches.
        let total_gross = gross_pv.max(1e-12);
        let desk_rows: Vec<Vec<String>> = sorted_desks
            .iter()
            .map(|(d, cnt, g, n)| {
                vec![
                    d.clone(),
                    cnt.to_string(),
                    fmt_money(*g, &ccy),
                    fmt_money_cell(*n, &ccy),
                    fmt_pct(*g / total_gross, 1),
                ]
            })
            .collect();
        report = report.with_table(
            ReportTable::new(
                "Exposure & Valuation by Desk",
                vec![
                    "Desk".into(),
                    "Trades".into(),
                    format!("Gross PV ({ccy})"),
                    format!("Net PV ({ccy})"),
                    "Share of Gross".into(),
                ],
                desk_rows,
            )
            .with_subtitle("Subtotals reconciled across currencies inside the pricing graph")
            .with_swatches(true),
        );

        // Table 2: Top quote sensitivities & diagonal convexity.
        let top_risk_rows: Vec<Vec<String>> = risk
            .delta
            .values
            .iter()
            .map(|(k, v)| {
                let sh = format_shorthand_key(k);
                let diag_g = risk.gamma.as_ref().map_or(0.0, |gm| gm.get(k, k));
                let pnl_1st = explain_opt
                    .as_ref()
                    .and_then(|ex| ex.first_order.contributions.get(k).copied());
                (sh, *v, diag_g, pnl_1st)
            })
            .filter(|(_, v, _, _)| v.abs() >= 0.5)
            .collect::<Vec<_>>()
            .into_iter()
            .take(12)
            .map(|(sh, d, g, p)| {
                let mut row = vec![sh, fmt_signed_money(d, &ccy), fmt_signed_money(g, &ccy)];
                if explain_opt.is_some() {
                    row.push(fmt_signed_money(p.unwrap_or(0.0), &ccy));
                }
                row
            })
            .collect();
        if !top_risk_rows.is_empty() {
            let mut headers = vec![
                "Quote".into(),
                format!("Delta ({ccy} / +1 bp)"),
                format!("Diag Gamma ({ccy} / +1 bp²)"),
            ];
            if explain_opt.is_some() {
                headers.push(format!("1st-Order P&L ({ccy})"));
            }
            report = report.with_table(
                ReportTable::new("Quote Sensitivities & Convexity", headers, top_risk_rows)
                    .with_subtitle(
                        "Analytical Dual Jacobians and Dual2 Hessians through calibration",
                    ),
            );
        }

        // Table 3: Full positions blotter.
        let mut pos_rows = Vec::with_capacity(self.trades.len());
        for ((trade, pos), native_ccy) in self
            .trades
            .iter()
            .zip(&val.positions)
            .zip(&mat.native_currencies)
        {
            let desk = trade.metadata().desk.as_deref().unwrap_or("—").to_owned();
            let n_ccy = native_ccy.code();
            let mut row = vec![
                trade.id().to_owned(),
                desk,
                trade.product_summary(),
                n_ccy.clone(),
                fmt_money_cell(pos.raw_pv, &n_ccy),
                fmt_money_cell(pos.pv, &ccy),
            ];
            if next_market.is_some() {
                let next_pv = next_pv_by_id.get(trade.id()).copied().unwrap_or(pos.pv);
                row.push(fmt_signed_money(next_pv - pos.pv, &ccy));
            }
            pos_rows.push(row);
        }
        let mut pos_headers = vec![
            "Trade".into(),
            "Desk".into(),
            "Instrument".into(),
            "Ccy".into(),
            "Native PV".into(),
            format!("PV ({ccy})"),
        ];
        if next_market.is_some() {
            pos_headers.push(format!("MTM Change ({ccy})"));
        }
        Ok(report
            .with_table(
                ReportTable::new("Positions Blotter", pos_headers, pos_rows)
                    .with_subtitle("Ordered trade-level mark-to-market present values")
                    .with_section_id("positions"),
            )
            .with_diagnostics(val.diagnostics))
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

fn parse_csv_trade_row(
    record: &csv::StringRecord,
    row_idx: usize,
    validation: &mut ValidationReport,
) -> Option<Trade> {
    let id = record.get(0).unwrap_or("").trim();
    let kind = record.get(1).unwrap_or("").trim().to_ascii_lowercase();
    let inst = record.get(2).unwrap_or("").trim();
    let term = record.get(3).unwrap_or("").trim();
    let notional_raw = record.get(4).unwrap_or("").trim();
    let strike_raw = record.get(5).unwrap_or("").trim();
    let side = record.get(6).unwrap_or("").trim().to_ascii_lowercase();
    let desk = record.get(7).unwrap_or("").trim();
    let strategy = record.get(8).unwrap_or("").trim();
    let td_raw = record.get(9).unwrap_or("").trim();

    let start_errs = validation.len();
    if id.is_empty() {
        validation.push(format!("rows[{row_idx}].id"), "trade id cannot be empty");
    }
    if inst.is_empty() {
        validation.push(
            format!("rows[{row_idx}].instrument"),
            "instrument cannot be empty",
        );
    }
    if term.is_empty() {
        validation.push(format!("rows[{row_idx}].term"), "term cannot be empty");
    }
    let notional = match notional_raw.parse::<f64>() {
        Ok(v) if v.is_finite() && v != 0.0 => v,
        _ => {
            validation.push(
                format!("rows[{row_idx}].notional"),
                format!("expected non-zero finite notional, found {notional_raw:?}"),
            );
            1.0
        }
    };
    let strike_opt = if strike_raw.is_empty() {
        None
    } else {
        match strike_raw.parse::<f64>() {
            Ok(v) if v.is_finite() => Some(v),
            _ => {
                validation.push(
                    format!("rows[{row_idx}].strike_or_rate"),
                    format!("expected finite strike or rate, found {strike_raw:?}"),
                );
                None
            }
        }
    };
    let trade_date_opt = if td_raw.is_empty() {
        None
    } else {
        match td_raw.parse::<Date>() {
            Ok(d) => Some(d),
            Err(err) => {
                validation.push(format!("rows[{row_idx}].trade_date"), err.to_string());
                None
            }
        }
    };

    if validation.len() > start_errs {
        return None;
    }

    let built: Result<Trade> = match kind.as_str() {
        "ois" => {
            let pay = !matches!(side.as_str(), "receive" | "receive_fixed" | "rec");
            let mut b = Trade::ois(id, inst, term)
                .notional(notional.abs())
                .pay_fixed(pay);
            if notional < 0.0 {
                b = b.quantity(-1.0);
            }
            if let Some(r) = strike_opt {
                b = b.fixed_rate(r);
            }
            if let Some(td) = trade_date_opt {
                b = b.trade_date(td);
            }
            if !desk.is_empty() {
                b = b.desk(desk);
            }
            if !strategy.is_empty() {
                b = b.strategy(strategy);
            }
            b.build()
        }
        "swaption" => {
            let Some((exp_t, swp_t)) = term.split_once('x').or_else(|| term.split_once('X')) else {
                validation.push(
                    format!("rows[{row_idx}].term"),
                    format!("expected <EXPIRY>x<TENOR> (e.g. 1Yx5Y), found {term:?}"),
                );
                return None;
            };
            let payer = !matches!(side.as_str(), "receiver" | "rec" | "short_receiver");
            let is_long = notional > 0.0 && !side.starts_with("short");
            let mut b = Trade::swaption(id, inst, exp_t, swp_t)
                .notional(notional.abs())
                .payer(payer)
                .long(is_long);
            if let Some(k) = strike_opt {
                b = b.strike(k);
            }
            if let Some(td) = trade_date_opt {
                b = b.trade_date(td);
            }
            if !desk.is_empty() {
                b = b.desk(desk);
            }
            if !strategy.is_empty() {
                b = b.strategy(strategy);
            }
            b.build()
        }
        "fx_forward" => {
            let short = notional < 0.0 || matches!(side.as_str(), "short" | "sell");
            let mut b = Trade::fx_forward(id, inst, term).base_notional(notional.abs());
            if short {
                b = b.quantity(-1.0);
            }
            if let Some(f) = strike_opt {
                b = b.fixed_forward(f);
            }
            if let Some(td) = trade_date_opt {
                b = b.trade_date(td);
            }
            if !desk.is_empty() {
                b = b.desk(desk);
            }
            if !strategy.is_empty() {
                b = b.strategy(strategy);
            }
            b.build()
        }
        "xcs" | "cross_currency_swap" => {
            let Some((base_conv, quote_conv)) = inst.split_once('/') else {
                validation.push(
                    format!("rows[{row_idx}].instrument"),
                    format!(
                        "expected <BASE_OIS>/<QUOTE_OIS> (e.g. GBP.SONIA.OIS/USD.SOFR.OIS), found {inst:?}"
                    ),
                );
                return None;
            };
            let pay_base = matches!(side.as_str(), "pay" | "pay_base");
            let mut b = Trade::cross_currency_swap(id, base_conv, quote_conv, term)
                .base_notional(notional.abs())
                .pay_base(pay_base);
            if let Some(sp) = strike_opt {
                b = b.base_spread(sp);
            }
            if let Some(td) = trade_date_opt {
                b = b.trade_date(td);
            }
            if !desk.is_empty() {
                b = b.desk(desk);
            }
            if !strategy.is_empty() {
                b = b.strategy(strategy);
            }
            b.build()
        }
        "fx_option" => {
            let Some(strike) = strike_opt else {
                validation.push(
                    format!("rows[{row_idx}].strike_or_rate"),
                    "fx_option requires an explicit strike",
                );
                return None;
            };
            let is_call = !side.contains("put");
            let is_short = notional < 0.0 || side.starts_with("short");
            let mut b = Trade::fx_option(id, inst, term, strike)
                .base_notional(notional.abs())
                .call(is_call);
            if is_short {
                b = b.quantity(-1.0);
            }
            if let Some(td) = trade_date_opt {
                b = b.trade_date(td);
            }
            if !desk.is_empty() {
                b = b.desk(desk);
            }
            if !strategy.is_empty() {
                b = b.strategy(strategy);
            }
            b.build()
        }
        "index_forward" => {
            let Some(strike) = strike_opt else {
                validation.push(
                    format!("rows[{row_idx}].strike_or_rate"),
                    "index_forward requires an explicit strike",
                );
                return None;
            };
            let is_long = notional > 0.0 && !matches!(side.as_str(), "short" | "sell");
            let mut b = Trade::index_forward(id, inst, term, strike)
                .multiplier(notional.abs())
                .long(is_long);
            if let Some(td) = trade_date_opt {
                b = b.trade_date(td);
            }
            if !desk.is_empty() {
                b = b.desk(desk);
            }
            if !strategy.is_empty() {
                b = b.strategy(strategy);
            }
            b.build()
        }
        "index_future" => {
            let Some(price) = strike_opt else {
                validation.push(
                    format!("rows[{row_idx}].strike_or_rate"),
                    "index_future requires a quoted price",
                );
                return None;
            };
            let is_long = notional > 0.0 && !matches!(side.as_str(), "short" | "sell");
            let mut b = Trade::index_future(id, inst, term, price)
                .contracts(notional.abs())
                .long(is_long);
            if let Some(td) = trade_date_opt {
                b = b.trade_date(td);
            }
            if !desk.is_empty() {
                b = b.desk(desk);
            }
            if !strategy.is_empty() {
                b = b.strategy(strategy);
            }
            b.build()
        }
        "index_option" => {
            let Some(strike) = strike_opt else {
                validation.push(
                    format!("rows[{row_idx}].strike_or_rate"),
                    "index_option requires an explicit strike",
                );
                return None;
            };
            let is_call = !side.contains("put");
            let is_long = notional > 0.0 && !side.starts_with("short");
            let mut b = Trade::index_option(id, inst, term, strike)
                .contracts(notional.abs())
                .call(is_call)
                .long(is_long);
            if let Some(td) = trade_date_opt {
                b = b.trade_date(td);
            }
            if !desk.is_empty() {
                b = b.desk(desk);
            }
            if !strategy.is_empty() {
                b = b.strategy(strategy);
            }
            b.build()
        }
        "cds" | "standard_cds" => {
            let buy_prot = !matches!(side.as_str(), "sell" | "sell_protection" | "short");
            let mut b = Trade::standard_cds(id, inst, term)
                .notional(notional.abs())
                .coupon(strike_opt.unwrap_or(0.01))
                .protection_buyer(buy_prot);
            if let Some(td) = trade_date_opt {
                b = b.trade_date(td);
            }
            if !desk.is_empty() {
                b = b.desk(desk);
            }
            if !strategy.is_empty() {
                b = b.strategy(strategy);
            }
            b.build()
        }
        other => {
            validation.push(
                format!("rows[{row_idx}].type"),
                format!("unsupported CSV trade type {other:?}"),
            );
            return None;
        }
    };

    match built {
        Ok(trade) => Some(trade),
        Err(Error::Validation(rep)) => {
            for issue in rep.issues() {
                validation.push(format!("rows[{row_idx}].{}", issue.path), &issue.message);
            }
            None
        }
        Err(other) => {
            validation.push(format!("rows[{row_idx}]"), other.to_string());
            None
        }
    }
}

struct MaterializedBook {
    portfolio: Portfolio,
    diagnostics: Diagnostics,
    native_currencies: Vec<Currency>,
    total_cs01: f64,
    total_jtd: f64,
}

/// Computes the spot FX conversion factor from `from` into `to` on `market` using `pair`.
///
/// # Errors
///
/// Returns [`Error::Market`] if `from != to` and `pair` is missing, disconnected, or absent from `market`.
pub fn conversion_factor(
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
