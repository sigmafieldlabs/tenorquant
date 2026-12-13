//! Python (`PyO3`) bindings for TenorQuant (`AP01`–`AP07`, `ADR-0021`).
//!
//! Releases the Python GIL (`py.detach`) across calibration, portfolio valuation, AD sensitivity
//! sweeps, P&L attribution, SIMM, and Wrong-Way-Risk CVA runs.

use std::fmt::Display;
use std::sync::Arc;

use ::tenorquant::core::{Dual, Extrapolation};
use ::tenorquant::market::{
    CalibrationInstrument, InterpolationMethod, Market, MarketBuilder, MarketContext,
    MarketObjectBuilder, SolverProgram, solve,
};
use ::tenorquant::rates::{Ois, OisTrade, RateCurveBuilder, RateCurveSpec};
use ::tenorquant::{
    Book as CoreBook, Currency, Date, DayCount, Error as TqError, Market as CoreMarket,
    ModelTemplate, Quotes as CoreQuotes, Report as CoreReport, RiskOptions,
    STRUCTURED_TEMPLATE_SCHEMA_VERSION, StructuredTemplate, Tenor, Trade as CoreTrade,
    format_shorthand_key,
};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use tenorquant_data::{
    AsOf, MarketSnapshot, Quote, QuoteStatus, SnapshotBuilder, SourceId, Timestamp,
};
use tenorquant_market::{CurveId, CurveSpec, CurveValueKind};
use tenorquant_rates::InstrumentConventionCatalogue;

const VALIDATION_PREFIX: &str = "TQ_VALIDATION_JSON:";

fn python_error(error: impl Display) -> PyErr {
    PyValueError::new_err(error.to_string())
}

fn tq_error(error: TqError) -> PyErr {
    match error {
        TqError::Validation(report) => {
            let items: Vec<serde_json::Value> = report
                .issues()
                .iter()
                .map(|issue| serde_json::json!({ "path": issue.path, "message": issue.message }))
                .collect();
            let encoded = serde_json::to_string(&items).unwrap_or_else(|_| "[]".into());
            PyValueError::new_err(format!("{VALIDATION_PREFIX}{encoded}\n{report}"))
        }
        other => PyValueError::new_err(other.to_string()),
    }
}

fn single_issue_err(path: &str, message: impl Into<String>) -> PyErr {
    let mut r = ::tenorquant::ValidationReport::new();
    r.push(path, message.into());
    tq_error(TqError::Validation(r))
}

/// Self-contained 80-column text and HTML5 + SVG report.
#[pyclass(name = "_Report")]
#[derive(Clone)]
struct PyReport {
    inner: CoreReport,
}

#[pymethods]
impl PyReport {
    #[getter]
    fn title(&self) -> String {
        self.inner.title.clone()
    }

    #[getter]
    fn subtitle(&self) -> String {
        self.inner.subtitle.clone()
    }

    fn to_text(&self) -> String {
        self.inner.to_text()
    }

    fn __str__(&self) -> String {
        self.inner.to_text()
    }

    fn to_html(&self) -> String {
        self.inner.to_html()
    }

    fn _repr_html_(&self) -> String {
        self.inner.to_html()
    }
}

/// Practitioner `Quotes` container.
#[pyclass(name = "_Quotes")]
#[derive(Clone)]
struct PyQuotes {
    inner: CoreQuotes,
}

#[pymethods]
impl PyQuotes {
    #[staticmethod]
    fn from_pairs(as_of: &str, pairs: Vec<(String, f64)>) -> PyResult<Self> {
        let d: Date = as_of
            .parse()
            .map_err(|e: ::tenorquant::core::Error| single_issue_err("as_of", e.to_string()))?;
        CoreQuotes::from_pairs(d, pairs)
            .map(|inner| Self { inner })
            .map_err(tq_error)
    }

    #[staticmethod]
    fn from_csv(as_of: &str, csv_text: &str) -> PyResult<Self> {
        let d: Date = as_of
            .parse()
            .map_err(|e: ::tenorquant::core::Error| single_issue_err("as_of", e.to_string()))?;
        CoreQuotes::from_csv_shorthand(d, csv_text)
            .map(|inner| Self { inner })
            .map_err(tq_error)
    }

    #[staticmethod]
    fn from_snapshot_json(snapshot_json: &str) -> PyResult<Self> {
        CoreQuotes::from_snapshot_json(snapshot_json)
            .map(|inner| Self { inner })
            .map_err(tq_error)
    }

    fn to_snapshot_json(&self) -> PyResult<String> {
        self.inner.to_snapshot_json().map_err(tq_error)
    }

    fn as_of_date(&self) -> String {
        self.inner.as_of_date().to_string()
    }

    fn hash(&self) -> String {
        self.inner.hash().to_owned()
    }

    fn __len__(&self) -> usize {
        self.inner.len()
    }
}

/// Convention-calibrated `Market` handle.
#[pyclass(name = "_Market")]
#[derive(Clone)]
struct PyMarket {
    inner: CoreMarket,
}

#[pymethods]
impl PyMarket {
    #[staticmethod]
    fn calibrate_json(py: Python<'_>, quotes: &PyQuotes, spec_json: &str) -> PyResult<Self> {
        let q = quotes.inner.clone();
        let spec_owned = spec_json.to_owned();
        let calibrated = py
            .detach(move || CoreMarket::calibrate_from_json(&q, &spec_owned))
            .map_err(tq_error)?;
        Ok(Self { inner: calibrated })
    }

    fn as_of_date(&self) -> String {
        self.inner.as_of_date().to_string()
    }

    fn discount_factor(&self, currency: &str, date: &str) -> PyResult<f64> {
        let ccy =
            Currency::new(currency).map_err(|e| single_issue_err("currency", e.to_string()))?;
        let d: Date = date
            .parse()
            .map_err(|e: ::tenorquant::core::Error| single_issue_err("date", e.to_string()))?;
        self.inner.discount_factor(ccy, d).map_err(tq_error)
    }

    fn discount_factors(&self, currency: &str, dates: Vec<String>) -> PyResult<Vec<f64>> {
        let ccy =
            Currency::new(currency).map_err(|e| single_issue_err("currency", e.to_string()))?;
        let mut out = Vec::with_capacity(dates.len());
        for (idx, raw) in dates.iter().enumerate() {
            let d: Date = raw.parse().map_err(|e: ::tenorquant::core::Error| {
                single_issue_err(&format!("dates[{idx}]"), e.to_string())
            })?;
            out.push(self.inner.discount_factor(ccy, d).map_err(tq_error)?);
        }
        Ok(out)
    }

    fn zero_rate(&self, currency: &str, date: &str) -> PyResult<f64> {
        let ccy =
            Currency::new(currency).map_err(|e| single_issue_err("currency", e.to_string()))?;
        let d: Date = date
            .parse()
            .map_err(|e: ::tenorquant::core::Error| single_issue_err("date", e.to_string()))?;
        self.inner
            .zero_rate(ccy, d, DayCount::Act365F)
            .map_err(tq_error)
    }

    fn forward_rate(&self, index: &str, start: &str, end: &str) -> PyResult<f64> {
        let s: Date = start
            .parse()
            .map_err(|e: ::tenorquant::core::Error| single_issue_err("start", e.to_string()))?;
        let e_dt: Date = end
            .parse()
            .map_err(|e: ::tenorquant::core::Error| single_issue_err("end", e.to_string()))?;
        self.inner
            .forward_rate(index, s, e_dt, DayCount::Act360)
            .map_err(tq_error)
    }

    fn fx_spot(&self, pair: &str) -> PyResult<f64> {
        self.inner.fx_spot(pair).map_err(tq_error)
    }

    fn fx_forward(&self, pair: &str, settlement: &str) -> PyResult<f64> {
        let d: Date = settlement.parse().map_err(|e: ::tenorquant::core::Error| {
            single_issue_err("settlement", e.to_string())
        })?;
        self.inner.fx_forward(pair, d).map_err(tq_error)
    }

    fn survival_probability(&self, credit_id: &str, date: &str) -> PyResult<f64> {
        let d: Date = date
            .parse()
            .map_err(|e: ::tenorquant::core::Error| single_issue_err("date", e.to_string()))?;
        self.inner
            .survival_probability(credit_id, d)
            .map_err(tq_error)
    }

    fn swaption_vol(
        &self,
        convention: &str,
        expiry_years: f64,
        swap_tenor_years: f64,
        forward: f64,
        strike: f64,
    ) -> PyResult<f64> {
        self.inner
            .swaption_vol(convention, expiry_years, swap_tenor_years, forward, strike)
            .map_err(tq_error)
    }

    fn caplet_vol(&self, index: &str, expiry_years: f64, strike: f64) -> PyResult<f64> {
        self.inner
            .caplet_vol(index, expiry_years, strike)
            .map_err(tq_error)
    }

    fn fx_vol(&self, pair: &str, expiry: &str, strike: f64) -> PyResult<f64> {
        let d: Date = expiry
            .parse()
            .map_err(|e: ::tenorquant::core::Error| single_issue_err("expiry", e.to_string()))?;
        self.inner.fx_vol(pair, d, strike).map_err(tq_error)
    }

    fn equity_spot(&self, index: &str) -> PyResult<f64> {
        self.inner.equity_spot(index).map_err(tq_error)
    }

    fn equity_forward(&self, index: &str, delivery: &str) -> PyResult<f64> {
        let d: Date = delivery
            .parse()
            .map_err(|e: ::tenorquant::core::Error| single_issue_err("delivery", e.to_string()))?;
        self.inner.equity_forward(index, d).map_err(tq_error)
    }

    fn equity_vol(&self, contract_id: &str, expiry: &str, strike: f64) -> PyResult<f64> {
        let d: Date = expiry
            .parse()
            .map_err(|e: ::tenorquant::core::Error| single_issue_err("expiry", e.to_string()))?;
        self.inner
            .equity_vol(contract_id, d, strike)
            .map_err(tq_error)
    }

    fn commodity_forward(&self, index: &str, contract_month: &str) -> PyResult<f64> {
        self.inner
            .commodity_forward(index, contract_month)
            .map_err(tq_error)
    }

    fn cpi_value(&self, cpi_curve_id: &str, date: &str) -> PyResult<f64> {
        let d: Date = date
            .parse()
            .map_err(|e: ::tenorquant::core::Error| single_issue_err("date", e.to_string()))?;
        self.inner.cpi_value(cpi_curve_id, d).map_err(tq_error)
    }

    fn curve_discount_factor(&self, curve_id: &str, date: &str) -> PyResult<f64> {
        let d: Date = date
            .parse()
            .map_err(|e: ::tenorquant::core::Error| single_issue_err("date", e.to_string()))?;
        self.inner
            .curve_discount_factor_by_id(curve_id, d)
            .map_err(tq_error)
    }

    fn curve_zero_rate(&self, curve_id: &str, date: &str) -> PyResult<f64> {
        let d: Date = date
            .parse()
            .map_err(|e: ::tenorquant::core::Error| single_issue_err("date", e.to_string()))?;
        self.inner
            .curve_zero_rate_by_id(curve_id, d, DayCount::Act365F)
            .map_err(tq_error)
    }

    fn curve_ids(&self) -> Vec<String> {
        self.inner.curve_ids()
    }

    fn report(&self) -> PyReport {
        PyReport {
            inner: self.inner.report(),
        }
    }
}

type TradeRiskTuple = (
    f64,
    String,
    Vec<String>,
    Vec<f64>,
    Option<Vec<Vec<f64>>>,
    PyReport,
);

/// Single derivative `Trade`.
#[pyclass(name = "_Trade")]
#[derive(Clone)]
struct PyTrade {
    inner: CoreTrade,
}

#[pymethods]
impl PyTrade {
    #[staticmethod]
    fn from_json(trade_json: &str) -> PyResult<Self> {
        CoreTrade::from_json(trade_json)
            .map(|inner| Self { inner })
            .map_err(tq_error)
    }

    #[staticmethod]
    fn structured_json(template_json: &str, models_json: &str) -> PyResult<Self> {
        let template = StructuredTemplate::from_json(template_json).map_err(tq_error)?;
        let models: Vec<ModelTemplate> = serde_json::from_str(models_json)
            .map_err(|e| single_issue_err("models_json", e.to_string()))?;
        for m in &models {
            if m.schema_version != STRUCTURED_TEMPLATE_SCHEMA_VERSION {
                return Err(single_issue_err(
                    "models_json.schema_version",
                    format!(
                        "unsupported ModelTemplate schema_version {}",
                        m.schema_version
                    ),
                ));
            }
        }
        CoreTrade::structured(template, models)
            .and_then(|b| b.build())
            .map(|inner| Self { inner })
            .map_err(tq_error)
    }

    fn to_json(&self) -> PyResult<String> {
        self.inner.to_json().map_err(tq_error)
    }

    fn id(&self) -> String {
        self.inner.id().to_owned()
    }

    fn summary(&self) -> String {
        self.inner.product_summary()
    }

    fn valuation(
        &self,
        py: Python<'_>,
        market: &PyMarket,
    ) -> PyResult<(f64, String, Option<f64>, PyReport)> {
        let trd = self.inner.clone();
        let mkt = market.inner.clone();
        let val = py.detach(move || trd.valuation(&mkt)).map_err(tq_error)?;
        let rep = PyReport {
            inner: val.report(),
        };
        Ok((
            *val.pv.amount(),
            val.pv.currency().code(),
            val.par_rate_or_spread,
            rep,
        ))
    }

    fn risk(&self, py: Python<'_>, market: &PyMarket, gamma: bool) -> PyResult<TradeRiskTuple> {
        let trd = self.inner.clone();
        let mkt = market.inner.clone();
        let r = py
            .detach(move || trd.risk(&mkt, RiskOptions::new().with_gamma(gamma)))
            .map_err(tq_error)?;
        let rep = PyReport { inner: r.report() };
        let keys: Vec<String> = r.delta.values.keys().map(format_shorthand_key).collect();
        let deltas: Vec<f64> = r.delta.values.values().copied().collect();
        let gamma_mat = r.gamma.as_ref().map(|gm| {
            r.delta
                .values
                .keys()
                .map(|ki| {
                    r.delta
                        .values
                        .keys()
                        .map(|kj| {
                            gm.values
                                .get(&(ki.clone(), kj.clone()))
                                .copied()
                                .unwrap_or(0.0)
                        })
                        .collect()
                })
                .collect()
        });
        Ok((
            *r.pv.amount(),
            r.pv.currency().code(),
            keys,
            deltas,
            gamma_mat,
            rep,
        ))
    }
}

type BookRiskTuple = (
    f64,
    String,
    Vec<String>,
    Vec<f64>,
    Option<Vec<Vec<f64>>>,
    f64,
    f64,
    PyReport,
);

/// Multi-trade derivatives `Book`.
#[pyclass(name = "_Book")]
#[derive(Clone)]
struct PyBook {
    inner: CoreBook,
}

type BookValuationTuple = (f64, String, Vec<(String, f64, f64)>, PyReport);

#[pymethods]
impl PyBook {
    #[staticmethod]
    fn from_json(book_json: &str) -> PyResult<Self> {
        CoreBook::from_json(book_json)
            .map(|inner| Self { inner })
            .map_err(tq_error)
    }

    #[staticmethod]
    fn from_csv(csv_text: &str) -> PyResult<Self> {
        CoreBook::from_csv(csv_text)
            .map(|inner| Self { inner })
            .map_err(tq_error)
    }

    #[staticmethod]
    fn from_trades(trades: Vec<PyRef<'_, PyTrade>>) -> PyResult<Self> {
        let vec_trades: Vec<CoreTrade> = trades.iter().map(|t| t.inner.clone()).collect();
        CoreBook::new(vec_trades)
            .map(|inner| Self { inner })
            .map_err(tq_error)
    }

    fn to_json(&self) -> PyResult<String> {
        self.inner.to_json().map_err(tq_error)
    }

    fn __len__(&self) -> usize {
        self.inner.len()
    }

    fn valuation(
        &self,
        py: Python<'_>,
        market: &PyMarket,
        reporting_currency: &str,
    ) -> PyResult<BookValuationTuple> {
        let ccy = Currency::new(reporting_currency)
            .map_err(|e| single_issue_err("reporting_currency", e.to_string()))?;
        let bk = self.inner.clone();
        let mkt = market.inner.clone();
        let val = py
            .detach(move || bk.valuation(&mkt, ccy))
            .map_err(tq_error)?;
        let rep = PyReport {
            inner: val.report(),
        };
        let pos: Vec<(String, f64, f64)> = val
            .positions
            .iter()
            .map(|p| (p.trade_id.clone(), p.raw_pv, p.pv))
            .collect();
        Ok((*val.total.amount(), ccy.code(), pos, rep))
    }

    fn risk(
        &self,
        py: Python<'_>,
        market: &PyMarket,
        reporting_currency: &str,
        gamma: bool,
    ) -> PyResult<BookRiskTuple> {
        let ccy = Currency::new(reporting_currency)
            .map_err(|e| single_issue_err("reporting_currency", e.to_string()))?;
        let bk = self.inner.clone();
        let mkt = market.inner.clone();
        let r = py
            .detach(move || bk.risk(&mkt, ccy, RiskOptions::new().with_gamma(gamma)))
            .map_err(tq_error)?;
        let rep = PyReport { inner: r.report() };
        let keys: Vec<String> = r.delta.values.keys().map(format_shorthand_key).collect();
        let deltas: Vec<f64> = r.delta.values.values().copied().collect();
        let gamma_mat = r.gamma.as_ref().map(|gm| {
            r.delta
                .values
                .keys()
                .map(|ki| {
                    r.delta
                        .values
                        .keys()
                        .map(|kj| {
                            gm.values
                                .get(&(ki.clone(), kj.clone()))
                                .copied()
                                .unwrap_or(0.0)
                        })
                        .collect()
                })
                .collect()
        });
        Ok((
            *r.total_pv.amount(),
            ccy.code(),
            keys,
            deltas,
            gamma_mat,
            r.total_cs01,
            r.total_jump_to_default,
            rep,
        ))
    }

    fn historical_var(&self, pnl: Vec<f64>, confidence: f64) -> PyResult<(f64, f64, f64)> {
        let v = self
            .inner
            .historical_var(&pnl, confidence)
            .map_err(tq_error)?;
        Ok((v.confidence, v.value_at_risk, v.expected_shortfall))
    }

    fn parametric_var(
        &self,
        mean_pnl: f64,
        variance_pnl: f64,
        confidence: f64,
    ) -> PyResult<(f64, f64, f64)> {
        let v = self
            .inner
            .parametric_var(mean_pnl, variance_pnl, confidence)
            .map_err(tq_error)?;
        Ok((v.confidence, v.value_at_risk, v.expected_shortfall))
    }

    fn theta(
        &self,
        py: Python<'_>,
        market: &PyMarket,
        target_date: &str,
        reporting_currency: &str,
    ) -> PyResult<f64> {
        let ccy = Currency::new(reporting_currency)
            .map_err(|e| single_issue_err("reporting_currency", e.to_string()))?;
        let d: Date = target_date
            .parse()
            .map_err(|e: ::tenorquant::core::Error| {
                single_issue_err("target_date", e.to_string())
            })?;
        let bk = self.inner.clone();
        let mkt = market.inner.clone();
        let m = py
            .detach(move || bk.theta(&mkt, d, ccy))
            .map_err(tq_error)?;
        Ok(*m.amount())
    }

    fn explain(
        &self,
        py: Python<'_>,
        prev_market: &PyMarket,
        curr_market: &PyMarket,
        reporting_currency: &str,
        second_order: bool,
    ) -> PyResult<(f64, f64, f64, PyReport)> {
        let ccy = Currency::new(reporting_currency)
            .map_err(|e| single_issue_err("reporting_currency", e.to_string()))?;
        let bk = self.inner.clone();
        let pm = prev_market.inner.clone();
        let cm = curr_market.inner.clone();
        let ex = py
            .detach(move || bk.explain(&pm, &cm, ccy, second_order))
            .map_err(tq_error)?;
        let rep = PyReport { inner: ex.report() };
        let unexp = ex
            .second_order
            .as_ref()
            .map_or(ex.first_order.unexplained, |s| s.unexplained);
        Ok((ex.first_order.total_pnl, ex.first_order.carry, unexp, rep))
    }

    fn report(
        &self,
        py: Python<'_>,
        market: &PyMarket,
        next_market: Option<&PyMarket>,
        reporting_currency: &str,
    ) -> PyResult<PyReport> {
        let ccy = Currency::new(reporting_currency)
            .map_err(|e| single_issue_err("reporting_currency", e.to_string()))?;
        let bk = self.inner.clone();
        let mkt = market.inner.clone();
        let nxt = next_market.map(|m| m.inner.clone());
        let rep = py
            .detach(move || bk.report(&mkt, nxt.as_ref(), ccy))
            .map_err(tq_error)?;
        Ok(PyReport { inner: rep })
    }
}

#[pyfunction]
fn dataset_file(name: &str) -> PyResult<String> {
    ::tenorquant::datasets::file(name)
        .map(str::to_owned)
        .map_err(tq_error)
}

#[pyfunction]
fn dataset_desk_quotes() -> PyResult<PyQuotes> {
    ::tenorquant::datasets::desk_quotes()
        .map(|inner| PyQuotes { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn dataset_desk_next_quotes() -> PyResult<PyQuotes> {
    ::tenorquant::datasets::desk_next_quotes()
        .map(|inner| PyQuotes { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn dataset_calibrate_desk_market(py: Python<'_>, quotes: &PyQuotes) -> PyResult<PyMarket> {
    let q = quotes.inner.clone();
    py.detach(move || ::tenorquant::datasets::calibrate_desk_market(&q))
        .map(|inner| PyMarket { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn dataset_desk_book() -> PyResult<PyBook> {
    ::tenorquant::datasets::desk_book()
        .map(|inner| PyBook { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn dataset_usd_rates_quotes() -> PyResult<PyQuotes> {
    ::tenorquant::datasets::usd_rates_quotes()
        .map(|inner| PyQuotes { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn dataset_g10_cross_currency_quotes() -> PyResult<PyQuotes> {
    ::tenorquant::datasets::g10_cross_currency_quotes()
        .map(|inner| PyQuotes { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn dataset_g10_cross_currency_next_quotes() -> PyResult<PyQuotes> {
    ::tenorquant::datasets::g10_cross_currency_next_quotes()
        .map(|inner| PyQuotes { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn dataset_calibrate_g10_market(py: Python<'_>, quotes: &PyQuotes) -> PyResult<PyMarket> {
    let q = quotes.inner.clone();
    py.detach(move || ::tenorquant::datasets::calibrate_g10_market(&q))
        .map(|inner| PyMarket { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn dataset_sample_book() -> PyResult<PyBook> {
    ::tenorquant::datasets::sample_book()
        .map(|inner| PyBook { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn dataset_equity_and_single_stock_quotes() -> PyResult<PyQuotes> {
    ::tenorquant::datasets::equity_and_single_stock_quotes()
        .map(|inner| PyQuotes { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn dataset_hybrid_cross_asset_quotes() -> PyResult<PyQuotes> {
    ::tenorquant::datasets::hybrid_cross_asset_quotes()
        .map(|inner| PyQuotes { inner })
        .map_err(tq_error)
}

/// Returns `exp(-rate × year_fraction)` for a continuously compounded decimal rate.
#[pyfunction]
fn discount_factor(rate: f64, year_fraction: f64) -> f64 {
    (-rate * year_fraction).exp()
}

/// Returns `spot × base_df / quote_df` using covered-interest parity.
#[pyfunction]
fn covered_interest_forward(spot: f64, base_df: f64, quote_df: f64) -> PyResult<f64> {
    ::tenorquant::market::covered_interest_forward(spot, base_df, quote_df).map_err(python_error)
}

/// Adds calendar days to an ISO 8601 date.
#[pyfunction]
fn date_add_days(value: &str, days: i32) -> PyResult<String> {
    let date: Date = value.parse().map_err(python_error)?;
    date.add_days(days)
        .map(|date| date.to_string())
        .map_err(python_error)
}

/// Verifies a versioned snapshot and returns its deterministic content hash.
#[pyfunction]
fn snapshot_hash(snapshot_json: &str) -> PyResult<String> {
    MarketSnapshot::from_json(snapshot_json)
        .map(|snapshot| snapshot.hash().to_owned())
        .map_err(python_error)
}

/// Parses, statically analyzes, and serializes a `PR02` payoff DSL script to versioned `Payoff` JSON.
#[pyfunction]
fn validate_payoff_dsl(script: &str) -> PyResult<String> {
    ::tenorquant::validate_payoff_dsl_to_json(script).map_err(tq_error)
}

/// Validates a versioned `StructuredTemplate` JSON document and returns its expanded `Payoff` JSON when payoff-backed.
#[pyfunction]
fn expand_structured_payoff_json(template_json: &str) -> PyResult<Option<String>> {
    ::tenorquant::expand_structured_payoff_json(template_json).map_err(tq_error)
}

/// Prices a `StructuredTemplate` JSON + `ModelTemplate[]` JSON against `market`.
#[pyfunction]
fn price_structured_template_json(
    py: Python<'_>,
    template_json: &str,
    models_json: &str,
    market: &PyMarket,
) -> PyResult<f64> {
    let tpl = template_json.to_owned();
    let mdls = models_json.to_owned();
    let mkt = market.inner.clone();
    py.detach(move || ::tenorquant::price_structured_template_json(&tpl, &mdls, &mkt))
        .map_err(tq_error)
}

/// Validates a versioned `CrifDocument` JSON document and returns total initial margin under the public illustrative SIMM parameter set.
#[pyfunction]
fn compute_simm_public_json(py: Python<'_>, crif_json: &str) -> PyResult<f64> {
    let owned = crif_json.to_owned();
    py.detach(move || ::tenorquant::compute_simm_public_json(&owned))
        .map_err(tq_error)
}

/// Imports a single trade from `'envelope'`, `'cdm'`, or `'fpml'` text and exports canonical `TradeEnvelope` JSON.
#[pyfunction]
fn validate_trade_import_json(format: &str, payload: &str) -> PyResult<String> {
    ::tenorquant::validate_trade_import_json(format, payload).map_err(tq_error)
}

/// Evaluates Hull–White (2012) hazard-exposure Wrong-Way-Risk CVA from `HullWhiteWwrSpec` JSON (`AP07`).
#[pyfunction]
fn compute_hull_white_wwr_cva_json(py: Python<'_>, spec_json: &str) -> PyResult<String> {
    let owned = spec_json.to_owned();
    py.detach(move || ::tenorquant::compute_hull_white_wwr_cva_json(&owned))
        .map_err(tq_error)
}

#[pyfunction]
fn inspect_schedule_report_py(spec_json: &str) -> PyResult<PyReport> {
    ::tenorquant::inspect_schedule_report(spec_json)
        .map(|inner| PyReport { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn analyze_sabr_smile_report_py(py: Python<'_>, spec_json: &str) -> PyResult<PyReport> {
    let owned = spec_json.to_owned();
    py.detach(move || ::tenorquant::analyze_sabr_smile_report(&owned))
        .map(|inner| PyReport { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn run_book_scenarios_report_py(
    py: Python<'_>,
    book: &PyBook,
    market: &PyMarket,
    scenarios_json: &str,
    reporting_currency: &str,
) -> PyResult<PyReport> {
    let ccy = Currency::new(reporting_currency)
        .map_err(|e| single_issue_err("reporting_currency", e.to_string()))?;
    let bk = book.inner.clone();
    let mkt = market.inner.clone();
    let owned = scenarios_json.to_owned();
    py.detach(move || ::tenorquant::run_book_scenarios_report(&bk, &mkt, &owned, ccy))
        .map(|inner| PyReport { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn analyze_book_var_report_py(
    py: Python<'_>,
    book: &PyBook,
    market: &PyMarket,
    spec_json: &str,
    reporting_currency: &str,
) -> PyResult<PyReport> {
    let ccy = Currency::new(reporting_currency)
        .map_err(|e| single_issue_err("reporting_currency", e.to_string()))?;
    let bk = book.inner.clone();
    let mkt = market.inner.clone();
    let owned = spec_json.to_owned();
    py.detach(move || ::tenorquant::analyze_book_var_report(&bk, &mkt, &owned, ccy))
        .map(|inner| PyReport { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn analyze_credit_event_report_py(spec_json: &str) -> PyResult<PyReport> {
    ::tenorquant::analyze_credit_event_report(spec_json)
        .map(|inner| PyReport { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn analyze_base_correlation_report_py(py: Python<'_>, spec_json: &str) -> PyResult<PyReport> {
    let owned = spec_json.to_owned();
    py.detach(move || ::tenorquant::analyze_base_correlation_report(&owned))
        .map(|inner| PyReport { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn compare_pricing_engines_report_py(py: Python<'_>, spec_json: &str) -> PyResult<PyReport> {
    let owned = spec_json.to_owned();
    py.detach(move || ::tenorquant::compare_pricing_engines_report(&owned))
        .map(|inner| PyReport { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn analyze_xva_report_py(
    py: Python<'_>,
    book: &PyBook,
    market: &PyMarket,
    spec_json: &str,
    reporting_currency: &str,
) -> PyResult<PyReport> {
    let ccy = Currency::new(reporting_currency)
        .map_err(|e| single_issue_err("reporting_currency", e.to_string()))?;
    let bk = book.inner.clone();
    let mkt = market.inner.clone();
    let owned = spec_json.to_owned();
    py.detach(move || ::tenorquant::analyze_xva_report(&bk, &mkt, &owned, ccy))
        .map(|inner| PyReport { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn analyze_regulatory_capital_report_py(
    py: Python<'_>,
    book: &PyBook,
    market: &PyMarket,
    spec_json: &str,
    reporting_currency: &str,
) -> PyResult<PyReport> {
    let ccy = Currency::new(reporting_currency)
        .map_err(|e| single_issue_err("reporting_currency", e.to_string()))?;
    let bk = book.inner.clone();
    let mkt = market.inner.clone();
    let owned = spec_json.to_owned();
    py.detach(move || ::tenorquant::analyze_regulatory_capital_report(&bk, &mkt, &owned, ccy))
        .map(|inner| PyReport { inner })
        .map_err(tq_error)
}

#[pyfunction]
fn analyze_qis_and_hedging_report_py(py: Python<'_>, spec_json: &str) -> PyResult<PyReport> {
    let owned = spec_json.to_owned();
    py.detach(move || ::tenorquant::analyze_qis_and_hedging_report(&owned))
        .map(|inner| PyReport { inner })
        .map_err(tq_error)
}

fn spec() -> tenorquant_market::Result<CurveSpec> {
    Ok(CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.SOFR")?,
        currency: Some(Currency::new("USD")?),
        valuation_date: Date::EPOCH,
        nodes: vec![
            Date::EPOCH,
            Date::EPOCH.add_days(365)?,
            Date::EPOCH.add_days(730)?,
        ],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    })
}

fn context() -> tenorquant_market::Result<MarketContext> {
    let data = ::tenorquant::standard_reference_data()
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?;
    Ok(MarketContext::new(Date::EPOCH, Arc::new(data)))
}

fn ois(tenor: Tenor) -> tenorquant_market::Result<Ois> {
    let context = context()?;
    let convention = context
        .reference_data
        .get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
    Ois::from_convention(
        &convention,
        OisTrade {
            date: Date::EPOCH,
            tenor,
            fixed_rate: 0.04,
            notional: 1_000_000.0,
            currency: Currency::new("USD")?,
            pay_fixed: true,
        },
        &context.reference_data,
    )
}

fn truth_market() -> tenorquant_market::Result<Market<f64>> {
    let context = context()?;
    let mut builder = MarketBuilder::new();
    RateCurveBuilder::new(
        RateCurveSpec::new(spec()?, "USD.SOFR".parse()?),
        vec![1.0, 0.97, 0.94],
    )?
    .build(&[0.97, 0.94], &mut builder, &context)?;
    builder.build()
}

fn snapshot() -> tenorquant_market::Result<MarketSnapshot> {
    let context = context()?;
    let market = truth_market()?;
    let mut builder = SnapshotBuilder::new(AsOf {
        date: Date::EPOCH,
        close: "TEST".parse()?,
    });
    for tenor in [Tenor::Years(1), Tenor::Years(2)] {
        let product = ois(tenor)?;
        let value = product.par_rate(&market, &context)?;
        builder = builder.with_canonical_quote(
            product.quote_key.clone(),
            Quote {
                value,
                observed: Timestamp::new("1970-01-01T00:00:00Z")?,
                source: SourceId::new("SYNTHETIC")?,
                status: QuoteStatus::Synthetic,
            },
        )?;
    }
    Ok(builder.build("2026.11.28")?)
}

/// Calibrates a two-node SOFR curve from one- and two-year OIS par quotes.
#[pyfunction]
fn calibrate_sofr() -> PyResult<(f64, f64)> {
    let context = context().map_err(python_error)?;
    let builders: Vec<Arc<dyn MarketObjectBuilder<Dual>>> = vec![Arc::new(
        RateCurveBuilder::new(
            RateCurveSpec::new(
                spec().map_err(python_error)?,
                "USD.SOFR".parse().map_err(python_error)?,
            ),
            vec![0.8, 0.8],
        )
        .map_err(python_error)?,
    )];
    let instruments: Vec<Arc<dyn CalibrationInstrument<Dual>>> = vec![
        Arc::new(ois(Tenor::Years(1)).map_err(python_error)?),
        Arc::new(ois(Tenor::Years(2)).map_err(python_error)?),
    ];
    let program = SolverProgram::new(builders, instruments).map_err(python_error)?;
    let snapshot = snapshot().map_err(python_error)?;
    let result = solve(program, &snapshot, &context).map_err(python_error)?;
    let first = result
        .parameters
        .first()
        .copied()
        .ok_or_else(|| python_error("calibration returned no one-year parameter"))?;
    let second = result
        .parameters
        .get(1)
        .copied()
        .ok_or_else(|| python_error("calibration returned no two-year parameter"))?;
    Ok((first, second))
}

/// The TenorQuant Python module.
#[pymodule]
fn tenorquant(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<PyReport>()?;
    module.add_class::<PyQuotes>()?;
    module.add_class::<PyMarket>()?;
    module.add_class::<PyTrade>()?;
    module.add_class::<PyBook>()?;
    module.add_function(wrap_pyfunction!(dataset_file, module)?)?;
    module.add_function(wrap_pyfunction!(dataset_desk_quotes, module)?)?;
    module.add_function(wrap_pyfunction!(dataset_desk_next_quotes, module)?)?;
    module.add_function(wrap_pyfunction!(dataset_calibrate_desk_market, module)?)?;
    module.add_function(wrap_pyfunction!(dataset_desk_book, module)?)?;
    module.add_function(wrap_pyfunction!(dataset_usd_rates_quotes, module)?)?;
    module.add_function(wrap_pyfunction!(dataset_g10_cross_currency_quotes, module)?)?;
    module.add_function(wrap_pyfunction!(
        dataset_g10_cross_currency_next_quotes,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(dataset_calibrate_g10_market, module)?)?;
    module.add_function(wrap_pyfunction!(dataset_sample_book, module)?)?;
    module.add_function(wrap_pyfunction!(
        dataset_equity_and_single_stock_quotes,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(dataset_hybrid_cross_asset_quotes, module)?)?;
    module.add_function(wrap_pyfunction!(discount_factor, module)?)?;
    module.add_function(wrap_pyfunction!(covered_interest_forward, module)?)?;
    module.add_function(wrap_pyfunction!(date_add_days, module)?)?;
    module.add_function(wrap_pyfunction!(snapshot_hash, module)?)?;
    module.add_function(wrap_pyfunction!(validate_payoff_dsl, module)?)?;
    module.add_function(wrap_pyfunction!(expand_structured_payoff_json, module)?)?;
    module.add_function(wrap_pyfunction!(price_structured_template_json, module)?)?;
    module.add_function(wrap_pyfunction!(compute_simm_public_json, module)?)?;
    module.add_function(wrap_pyfunction!(validate_trade_import_json, module)?)?;
    module.add_function(wrap_pyfunction!(compute_hull_white_wwr_cva_json, module)?)?;
    module.add_function(wrap_pyfunction!(inspect_schedule_report_py, module)?)?;
    module.add_function(wrap_pyfunction!(analyze_sabr_smile_report_py, module)?)?;
    module.add_function(wrap_pyfunction!(run_book_scenarios_report_py, module)?)?;
    module.add_function(wrap_pyfunction!(analyze_book_var_report_py, module)?)?;
    module.add_function(wrap_pyfunction!(analyze_credit_event_report_py, module)?)?;
    module.add_function(wrap_pyfunction!(
        analyze_base_correlation_report_py,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(compare_pricing_engines_report_py, module)?)?;
    module.add_function(wrap_pyfunction!(analyze_xva_report_py, module)?)?;
    module.add_function(wrap_pyfunction!(
        analyze_regulatory_capital_report_py,
        module
    )?)?;
    module.add_function(wrap_pyfunction!(analyze_qis_and_hedging_report_py, module)?)?;
    module.add_function(wrap_pyfunction!(calibrate_sofr, module)?)?;
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
