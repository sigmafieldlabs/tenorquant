//! Thin JavaScript and TypeScript bindings for TenorQuant (`AP01`–`AP07`, `ADR-0021`).
//!
//! Exposes the Tier 1 practitioner front door (`Quotes`, `Market`, `Trade`, `Book`, `Report`,
//! `set_show_handler`, and `datasets_*`) alongside zero-logic JSON/typed-array pass-throughs.
//! Dense numerical risk vectors and Hessian matrices cross the WASM boundary as `Float64Array`,
//! and multi-issue `ValidationReport` failures attach `.issues` (`Array<{ path, message }>`) onto
//! thrown JavaScript `Error` instances.

use std::cell::RefCell;

use js_sys::{Array, Error as JsSysError, Float64Array, Function, Object, Reflect};
use tenorquant::{
    Book as CoreBook, Currency, Date, DayCount, Error as TqError, Market as CoreMarket,
    ModelTemplate, Quotes as CoreQuotes, Report as CoreReport, RiskOptions,
    STRUCTURED_TEMPLATE_SCHEMA_VERSION, StructuredTemplate, Trade as CoreTrade, ValidationReport,
    format_shorthand_key,
};
use wasm_bindgen::prelude::*;

thread_local! {
    static JS_SHOW_HANDLER: RefCell<Option<Function>> = const { RefCell::new(None) };
}

fn set_prop(target: &Object, key: &str, val: &JsValue) {
    let _ = Reflect::set(target, &JsValue::from_str(key), val);
}

fn validation_js_error(report: &ValidationReport) -> JsValue {
    let err = JsSysError::new(&report.to_string());
    err.set_name("ValidationError");
    let issues = Array::new();
    for issue in report.issues() {
        let item = Object::new();
        set_prop(&item, "path", &JsValue::from_str(&issue.path));
        set_prop(&item, "message", &JsValue::from_str(&issue.message));
        issues.push(&item);
    }
    set_prop(&err, "issues", &issues);
    err.into()
}

fn wasm_err(error: TqError) -> JsValue {
    match error {
        TqError::Validation(report) => validation_js_error(&report),
        other => JsSysError::new(&other.to_string()).into(),
    }
}

fn single_validation_err(path: &str, message: impl Into<String>) -> JsValue {
    let mut r = ValidationReport::new();
    r.push(path, message.into());
    validation_js_error(&r)
}

/// Returns the package version.
#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").into()
}

/// Installs or clears the JavaScript HTML report display callback invoked by `Report.show()`.
#[wasm_bindgen]
pub fn set_show_handler(callback: Option<Function>) {
    JS_SHOW_HANDLER.with(|slot| {
        *slot.borrow_mut() = callback;
    });
}

/// Self-contained 80-column plain-text and light/dark HTML5 + SVG report (`ADR-0021`).
#[wasm_bindgen(js_name = Report)]
pub struct WasmReport {
    inner: CoreReport,
}

#[wasm_bindgen(js_class = Report)]
impl WasmReport {
    /// Primary report heading.
    #[wasm_bindgen(getter)]
    pub fn title(&self) -> String {
        self.inner.title.clone()
    }

    /// Context subtitle.
    #[wasm_bindgen(getter)]
    pub fn subtitle(&self) -> String {
        self.inner.subtitle.clone()
    }

    /// Deterministic 80-column desk blotter text.
    #[wasm_bindgen(js_name = toText)]
    pub fn to_text(&self) -> String {
        self.inner.to_text()
    }

    /// Alias of `toText()` for `String(report)`.
    #[wasm_bindgen(js_name = toString)]
    pub fn to_string_js(&self) -> String {
        self.inner.to_text()
    }

    /// Self-contained HTML5 + inline SVG document supporting light and dark themes.
    #[wasm_bindgen(js_name = toHtml)]
    pub fn to_html(&self) -> String {
        self.inner.to_html()
    }

    /// Dispatches `toHtml()` to the registered `set_show_handler` callback when installed.
    pub fn show(&self) -> bool {
        let html = self.inner.to_html();
        let handled_js = JS_SHOW_HANDLER.with(|slot| {
            if let Some(cb) = slot.borrow().as_ref() {
                let _ = cb.call1(&JsValue::NULL, &JsValue::from_str(&html));
                true
            } else {
                false
            }
        });
        if handled_js { true } else { self.inner.show() }
    }
}

/// Practitioner market-data and fixing container (`ADR-0021`).
#[wasm_bindgen(js_name = Quotes)]
pub struct WasmQuotes {
    inner: CoreQuotes,
}

#[wasm_bindgen(js_class = Quotes)]
impl WasmQuotes {
    /// Constructs `Quotes` from an ISO 8601 `asOf` date and a JSON object or `[key, value][]` array.
    #[wasm_bindgen(js_name = fromPairsJson)]
    pub fn from_pairs_json(as_of: &str, pairs_json: &str) -> Result<Self, JsValue> {
        let date: Date = as_of
            .parse()
            .map_err(|e: tenorquant::core::Error| single_validation_err("as_of", e.to_string()))?;
        let val: serde_json::Value = serde_json::from_str(pairs_json)
            .map_err(|e| single_validation_err("pairs_json", e.to_string()))?;
        let mut pairs: Vec<(String, f64)> = Vec::new();
        if let Some(obj) = val.as_object() {
            for (k, v) in obj {
                let num = v.as_f64().unwrap_or(f64::NAN);
                pairs.push((k.clone(), num));
            }
        } else if let Some(arr) = val.as_array() {
            for (idx, row) in arr.iter().enumerate() {
                let Some(items) = row.as_array() else {
                    return Err(single_validation_err(
                        &format!("quotes[{idx}]"),
                        "expected [shorthand, value] pair",
                    ));
                };
                let k = items
                    .first()
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                let num = items
                    .get(1)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(f64::NAN);
                pairs.push((k.to_owned(), num));
            }
        } else {
            return Err(single_validation_err(
                "pairs_json",
                "expected JSON object or array of [shorthand, value] pairs",
            ));
        }
        CoreQuotes::from_pairs(date, pairs)
            .map(|inner| Self { inner })
            .map_err(wasm_err)
    }

    /// Parses compact shorthand CSV rows (`instrument,value[,unit,side]`) on `asOf`.
    #[wasm_bindgen(js_name = fromCsv)]
    pub fn from_csv(as_of: &str, csv_text: &str) -> Result<Self, JsValue> {
        let date: Date = as_of
            .parse()
            .map_err(|e: tenorquant::core::Error| single_validation_err("as_of", e.to_string()))?;
        CoreQuotes::from_csv_shorthand(date, csv_text)
            .map(|inner| Self { inner })
            .map_err(wasm_err)
    }

    /// Deserializes and SHA-256 hash-verifies a versioned `MarketSnapshot` JSON document.
    #[wasm_bindgen(js_name = fromSnapshotJson)]
    pub fn from_snapshot_json(snapshot_json: &str) -> Result<Self, JsValue> {
        CoreQuotes::from_snapshot_json(snapshot_json)
            .map(|inner| Self { inner })
            .map_err(wasm_err)
    }

    /// Serializes the underlying `MarketSnapshot` to deterministic content-hashed JSON.
    #[wasm_bindgen(js_name = toSnapshotJson)]
    pub fn to_snapshot_json(&self) -> Result<String, JsValue> {
        self.inner.to_snapshot_json().map_err(wasm_err)
    }

    /// Valuation/close ISO 8601 date.
    #[wasm_bindgen(js_name = asOfDate)]
    pub fn as_of_date(&self) -> String {
        self.inner.as_of_date().to_string()
    }

    /// SHA-256 content hash of the underlying snapshot.
    pub fn hash(&self) -> String {
        self.inner.hash().to_owned()
    }

    /// Number of stored canonical quotes.
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    /// Whether zero quotes are stored.
    #[wasm_bindgen(js_name = isEmpty)]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }
}

/// Convention-calibrated multi-stage `Market` handle with lazy AD lifting (`ADR-0021`).
#[wasm_bindgen(js_name = Market)]
pub struct WasmMarket {
    inner: CoreMarket,
}

#[wasm_bindgen(js_class = Market)]
impl WasmMarket {
    /// Calibrates a `Market` from `Quotes` and a versioned `"type"`-tagged `MarketSpec` JSON string.
    pub fn calibrate(quotes: &WasmQuotes, spec_json: &str) -> Result<Self, JsValue> {
        CoreMarket::calibrate_from_json(&quotes.inner, spec_json)
            .map(|inner| Self { inner })
            .map_err(wasm_err)
    }

    /// Valuation/close ISO 8601 date.
    #[wasm_bindgen(js_name = asOfDate)]
    pub fn as_of_date(&self) -> String {
        self.inner.as_of_date().to_string()
    }

    /// Single-currency discount factor $P(0, d)$ on `date`.
    #[wasm_bindgen(js_name = discountFactor)]
    pub fn discount_factor(&self, currency: &str, date: &str) -> Result<f64, JsValue> {
        let ccy = Currency::new(currency)
            .map_err(|e| single_validation_err("currency", e.to_string()))?;
        let d: Date = date
            .parse()
            .map_err(|e: tenorquant::core::Error| single_validation_err("date", e.to_string()))?;
        self.inner.discount_factor(ccy, d).map_err(wasm_err)
    }

    /// Vectorised discount factors returned as a `Float64Array` for comma-separated ISO dates.
    #[wasm_bindgen(js_name = discountFactorsBatch)]
    pub fn discount_factors_batch(
        &self,
        currency: &str,
        dates_csv: &str,
    ) -> Result<Float64Array, JsValue> {
        let ccy = Currency::new(currency)
            .map_err(|e| single_validation_err("currency", e.to_string()))?;
        let mut out = Vec::new();
        for (idx, token) in dates_csv.split(',').enumerate() {
            let trimmed = token.trim();
            if trimmed.is_empty() {
                continue;
            }
            let d: Date = trimmed.parse().map_err(|e: tenorquant::core::Error| {
                single_validation_err(&format!("dates[{idx}]"), e.to_string())
            })?;
            out.push(self.inner.discount_factor(ccy, d).map_err(wasm_err)?);
        }
        Ok(Float64Array::from(out.as_slice()))
    }

    /// Continuously compounded Act/365F zero rate on `date`.
    #[wasm_bindgen(js_name = zeroRate)]
    pub fn zero_rate(&self, currency: &str, date: &str) -> Result<f64, JsValue> {
        let ccy = Currency::new(currency)
            .map_err(|e| single_validation_err("currency", e.to_string()))?;
        let d: Date = date
            .parse()
            .map_err(|e: tenorquant::core::Error| single_validation_err("date", e.to_string()))?;
        self.inner
            .zero_rate(ccy, d, DayCount::Act365F)
            .map_err(wasm_err)
    }

    /// Simple Act/360 forward rate for `index` over `[start, end)`.
    #[wasm_bindgen(js_name = forwardRate)]
    pub fn forward_rate(&self, index: &str, start: &str, end: &str) -> Result<f64, JsValue> {
        let s: Date = start
            .parse()
            .map_err(|e: tenorquant::core::Error| single_validation_err("start", e.to_string()))?;
        let e_dt: Date = end
            .parse()
            .map_err(|e: tenorquant::core::Error| single_validation_err("end", e.to_string()))?;
        self.inner
            .forward_rate(index, s, e_dt, DayCount::Act360)
            .map_err(wasm_err)
    }

    /// Calibrated FX spot rate for `pair` (`"EURUSD"` or `"EUR/USD"`).
    #[wasm_bindgen(js_name = fxSpot)]
    pub fn fx_spot(&self, pair: &str) -> Result<f64, JsValue> {
        self.inner.fx_spot(pair).map_err(wasm_err)
    }

    /// Covered-interest-parity FX forward rate for `pair` on `settlement`.
    #[wasm_bindgen(js_name = fxForward)]
    pub fn fx_forward(&self, pair: &str, settlement: &str) -> Result<f64, JsValue> {
        let d: Date = settlement.parse().map_err(|e: tenorquant::core::Error| {
            single_validation_err("settlement", e.to_string())
        })?;
        self.inner.fx_forward(pair, d).map_err(wasm_err)
    }

    /// Calibrated survival probability $Q(0, d)$ for `creditId` on `date`.
    #[wasm_bindgen(js_name = survivalProbability)]
    pub fn survival_probability(&self, credit_id: &str, date: &str) -> Result<f64, JsValue> {
        let d: Date = date
            .parse()
            .map_err(|e: tenorquant::core::Error| single_validation_err("date", e.to_string()))?;
        self.inner
            .survival_probability(credit_id, d)
            .map_err(wasm_err)
    }

    /// Calibrated swaption volatility at `(expiryYears, swapTenorYears, forward, strike)`.
    #[wasm_bindgen(js_name = swaptionVol)]
    pub fn swaption_vol(
        &self,
        convention: &str,
        expiry_years: f64,
        swap_tenor_years: f64,
        forward: f64,
        strike: f64,
    ) -> Result<f64, JsValue> {
        self.inner
            .swaption_vol(convention, expiry_years, swap_tenor_years, forward, strike)
            .map_err(wasm_err)
    }

    /// Calibrated caplet volatility at `(expiryYears, strike)`.
    #[wasm_bindgen(js_name = capletVol)]
    pub fn caplet_vol(&self, index: &str, expiry_years: f64, strike: f64) -> Result<f64, JsValue> {
        self.inner
            .caplet_vol(index, expiry_years, strike)
            .map_err(wasm_err)
    }

    /// Calibrated Garman–Kohlhagen FX volatility for `pair` at `(expiry, strike)`.
    #[wasm_bindgen(js_name = fxVol)]
    pub fn fx_vol(&self, pair: &str, expiry: &str, strike: f64) -> Result<f64, JsValue> {
        let d: Date = expiry
            .parse()
            .map_err(|e: tenorquant::core::Error| single_validation_err("expiry", e.to_string()))?;
        self.inner.fx_vol(pair, d, strike).map_err(wasm_err)
    }

    /// Calibrated equity or single-stock spot level.
    #[wasm_bindgen(js_name = equitySpot)]
    pub fn equity_spot(&self, index: &str) -> Result<f64, JsValue> {
        self.inner.equity_spot(index).map_err(wasm_err)
    }

    /// Arbitrage-free equity forward price on `delivery`.
    #[wasm_bindgen(js_name = equityForward)]
    pub fn equity_forward(&self, index: &str, delivery: &str) -> Result<f64, JsValue> {
        let d: Date = delivery.parse().map_err(|e: tenorquant::core::Error| {
            single_validation_err("delivery", e.to_string())
        })?;
        self.inner.equity_forward(index, d).map_err(wasm_err)
    }

    /// Calibrated SSVI implied volatility for `contractId` at `(expiry, strike)`.
    #[wasm_bindgen(js_name = equityVol)]
    pub fn equity_vol(&self, contract_id: &str, expiry: &str, strike: f64) -> Result<f64, JsValue> {
        let d: Date = expiry
            .parse()
            .map_err(|e: tenorquant::core::Error| single_validation_err("expiry", e.to_string()))?;
        self.inner
            .equity_vol(contract_id, d, strike)
            .map_err(wasm_err)
    }

    /// Calibrated commodity forward/futures price for `(index, contractMonth)`.
    #[wasm_bindgen(js_name = commodityForward)]
    pub fn commodity_forward(&self, index: &str, contract_month: &str) -> Result<f64, JsValue> {
        self.inner
            .commodity_forward(index, contract_month)
            .map_err(wasm_err)
    }

    /// Calibrated CPI index level on `date`.
    #[wasm_bindgen(js_name = cpiValue)]
    pub fn cpi_value(&self, cpi_curve_id: &str, date: &str) -> Result<f64, JsValue> {
        let d: Date = date
            .parse()
            .map_err(|e: tenorquant::core::Error| single_validation_err("date", e.to_string()))?;
        self.inner.cpi_value(cpi_curve_id, d).map_err(wasm_err)
    }

    /// Discount factor or value of a named `curveId` on `date`.
    #[wasm_bindgen(js_name = curveDiscountFactor)]
    pub fn curve_discount_factor(&self, curve_id: &str, date: &str) -> Result<f64, JsValue> {
        let d: Date = date
            .parse()
            .map_err(|e: tenorquant::core::Error| single_validation_err("date", e.to_string()))?;
        self.inner
            .curve_discount_factor_by_id(curve_id, d)
            .map_err(wasm_err)
    }

    /// Continuously compounded Act/365F zero rate of a named `curveId` on `date`.
    #[wasm_bindgen(js_name = curveZeroRate)]
    pub fn curve_zero_rate(&self, curve_id: &str, date: &str) -> Result<f64, JsValue> {
        let d: Date = date
            .parse()
            .map_err(|e: tenorquant::core::Error| single_validation_err("date", e.to_string()))?;
        self.inner
            .curve_zero_rate_by_id(curve_id, d, DayCount::Act365F)
            .map_err(wasm_err)
    }

    /// All calibrated curve identifiers in deterministic order.
    #[wasm_bindgen(js_name = curveIds)]
    pub fn curve_ids(&self) -> Vec<String> {
        self.inner.curve_ids()
    }

    /// Renders a calibration summary `Report`.
    pub fn report(&self) -> WasmReport {
        WasmReport {
            inner: self.inner.report(),
        }
    }
}

/// Single convention-aware or structured derivative `Trade` (`ADR-0021`).
#[wasm_bindgen(js_name = Trade)]
pub struct WasmTrade {
    inner: CoreTrade,
}

#[wasm_bindgen(js_class = Trade)]
impl WasmTrade {
    /// Parses a `Trade` from canonical `"type"`-tagged `TradeEnvelope` JSON.
    #[wasm_bindgen(js_name = fromJson)]
    pub fn from_json(trade_json: &str) -> Result<Self, JsValue> {
        CoreTrade::from_json(trade_json)
            .map(|inner| Self { inner })
            .map_err(wasm_err)
    }

    /// Builds a structured `Trade` from `StructuredTemplate` JSON and `ModelTemplate[]` JSON.
    pub fn structured(template_json: &str, models_json: &str) -> Result<Self, JsValue> {
        let template = StructuredTemplate::from_json(template_json).map_err(wasm_err)?;
        let models: Vec<ModelTemplate> = serde_json::from_str(models_json)
            .map_err(|e| single_validation_err("models_json", e.to_string()))?;
        for m in &models {
            if m.schema_version != STRUCTURED_TEMPLATE_SCHEMA_VERSION {
                return Err(single_validation_err(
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
            .map_err(wasm_err)
    }

    /// Exports canonical `TradeEnvelope` JSON.
    #[wasm_bindgen(js_name = toJson)]
    pub fn to_json(&self) -> Result<String, JsValue> {
        self.inner.to_json().map_err(wasm_err)
    }

    /// Stable trade identifier.
    pub fn id(&self) -> String {
        self.inner.id().to_owned()
    }

    /// Concise human-readable summary of the instrument terms.
    pub fn summary(&self) -> String {
        self.inner.product_summary()
    }

    /// Evaluates present value, par rate/spread, and `Report`.
    pub fn valuation(&self, market: &WasmMarket) -> Result<JsValue, JsValue> {
        let val = self.inner.valuation(&market.inner).map_err(wasm_err)?;
        let rep = val.report();
        let obj = Object::new();
        set_prop(&obj, "tradeId", &JsValue::from_str(&val.trade_id));
        set_prop(&obj, "pv", &JsValue::from_f64(*val.pv.amount()));
        set_prop(
            &obj,
            "currency",
            &JsValue::from_str(&val.pv.currency().code()),
        );
        match val.par_rate_or_spread {
            Some(par) => set_prop(&obj, "parRateOrSpread", &JsValue::from_f64(par)),
            None => set_prop(&obj, "parRateOrSpread", &JsValue::NULL),
        }
        set_prop(&obj, "reportText", &JsValue::from_str(&rep.to_text()));
        set_prop(&obj, "reportHtml", &JsValue::from_str(&rep.to_html()));
        Ok(obj.into())
    }

    /// Evaluates analytical quote sensitivities (`Float64Array` delta and optional `Float64Array` gamma).
    pub fn risk(&self, market: &WasmMarket, gamma: bool) -> Result<JsValue, JsValue> {
        let r = self
            .inner
            .risk(&market.inner, RiskOptions::new().with_gamma(gamma))
            .map_err(wasm_err)?;
        let rep = r.report();
        let keys = Array::new();
        let mut deltas = Vec::with_capacity(r.delta.values.len());
        for (k, v) in &r.delta.values {
            keys.push(&JsValue::from_str(&format_shorthand_key(k)));
            deltas.push(*v);
        }
        let obj = Object::new();
        set_prop(&obj, "tradeId", &JsValue::from_str(&r.trade_id));
        set_prop(&obj, "pv", &JsValue::from_f64(*r.pv.amount()));
        set_prop(
            &obj,
            "currency",
            &JsValue::from_str(&r.pv.currency().code()),
        );
        set_prop(&obj, "quoteKeys", &keys);
        set_prop(&obj, "delta", &Float64Array::from(deltas.as_slice()));
        if let Some(gm) = &r.gamma {
            let mut flat = Vec::with_capacity(r.delta.values.len() * r.delta.values.len());
            for ki in r.delta.values.keys() {
                for kj in r.delta.values.keys() {
                    flat.push(
                        gm.values
                            .get(&(ki.clone(), kj.clone()))
                            .copied()
                            .unwrap_or(0.0),
                    );
                }
            }
            set_prop(&obj, "gamma", &Float64Array::from(flat.as_slice()));
        }
        set_prop(&obj, "reportText", &JsValue::from_str(&rep.to_text()));
        set_prop(&obj, "reportHtml", &JsValue::from_str(&rep.to_html()));
        Ok(obj.into())
    }
}

/// Ordered multi-currency derivatives `Book` (`ADR-0021`).
#[wasm_bindgen(js_name = Book)]
pub struct WasmBook {
    inner: CoreBook,
}

#[wasm_bindgen(js_class = Book)]
impl WasmBook {
    /// Parses and validates a `Book` from canonical `BookEnvelope` JSON.
    #[wasm_bindgen(js_name = fromJson)]
    pub fn from_json(book_json: &str) -> Result<Self, JsValue> {
        CoreBook::from_json(book_json)
            .map(|inner| Self { inner })
            .map_err(wasm_err)
    }

    /// Parses and validates a multi-desk `Book` from a blotter CSV string.
    #[wasm_bindgen(js_name = fromCsv)]
    pub fn from_csv(csv_text: &str) -> Result<Self, JsValue> {
        CoreBook::from_csv(csv_text)
            .map(|inner| Self { inner })
            .map_err(wasm_err)
    }

    /// Exports canonical `BookEnvelope` JSON.
    #[wasm_bindgen(js_name = toJson)]
    pub fn to_json(&self) -> Result<String, JsValue> {
        self.inner.to_json().map_err(wasm_err)
    }

    /// Number of trades in the book.
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    /// Whether the book is empty.
    #[wasm_bindgen(js_name = isEmpty)]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// Values all positions in `reportingCurrency` and returns `{ totalPv, currency, positions, report }`.
    pub fn valuation(
        &self,
        market: &WasmMarket,
        reporting_currency: &str,
    ) -> Result<JsValue, JsValue> {
        let ccy = Currency::new(reporting_currency)
            .map_err(|e| single_validation_err("reporting_currency", e.to_string()))?;
        let val = self.inner.valuation(&market.inner, ccy).map_err(wasm_err)?;
        let rep = val.report();
        let positions = Array::new();
        for p in &val.positions {
            let item = Object::new();
            set_prop(&item, "tradeId", &JsValue::from_str(&p.trade_id));
            set_prop(&item, "nativePv", &JsValue::from_f64(p.raw_pv));
            set_prop(&item, "pv", &JsValue::from_f64(p.pv));
            positions.push(&item);
        }
        let obj = Object::new();
        set_prop(&obj, "totalPv", &JsValue::from_f64(*val.total.amount()));
        set_prop(&obj, "currency", &JsValue::from_str(&ccy.code()));
        set_prop(&obj, "positions", &positions);
        set_prop(&obj, "reportText", &JsValue::from_str(&rep.to_text()));
        set_prop(&obj, "reportHtml", &JsValue::from_str(&rep.to_html()));
        Ok(obj.into())
    }

    /// Evaluates full-chain analytical quote delta (`Float64Array`) and optional `Dual2` gamma (`Float64Array`).
    pub fn risk(
        &self,
        market: &WasmMarket,
        reporting_currency: &str,
        gamma: bool,
    ) -> Result<JsValue, JsValue> {
        let ccy = Currency::new(reporting_currency)
            .map_err(|e| single_validation_err("reporting_currency", e.to_string()))?;
        let r = self
            .inner
            .risk(&market.inner, ccy, RiskOptions::new().with_gamma(gamma))
            .map_err(wasm_err)?;
        let rep = r.report();
        let keys = Array::new();
        let mut deltas = Vec::with_capacity(r.delta.values.len());
        for (k, v) in &r.delta.values {
            keys.push(&JsValue::from_str(&format_shorthand_key(k)));
            deltas.push(*v);
        }
        let obj = Object::new();
        set_prop(&obj, "pv", &JsValue::from_f64(*r.total_pv.amount()));
        set_prop(&obj, "currency", &JsValue::from_str(&ccy.code()));
        set_prop(&obj, "quoteKeys", &keys);
        set_prop(&obj, "delta", &Float64Array::from(deltas.as_slice()));
        set_prop(&obj, "totalCs01", &JsValue::from_f64(r.total_cs01));
        set_prop(
            &obj,
            "totalJumpToDefault",
            &JsValue::from_f64(r.total_jump_to_default),
        );
        if let Some(gm) = &r.gamma {
            let mut flat = Vec::with_capacity(r.delta.values.len() * r.delta.values.len());
            for ki in r.delta.values.keys() {
                for kj in r.delta.values.keys() {
                    flat.push(
                        gm.values
                            .get(&(ki.clone(), kj.clone()))
                            .copied()
                            .unwrap_or(0.0),
                    );
                }
            }
            set_prop(&obj, "gamma", &Float64Array::from(flat.as_slice()));
        }
        set_prop(&obj, "reportText", &JsValue::from_str(&rep.to_text()));
        set_prop(&obj, "reportHtml", &JsValue::from_str(&rep.to_html()));
        Ok(obj.into())
    }

    /// Evaluates empirical historical VaR & Expected Shortfall from a `Float64Array` of P&L samples.
    #[wasm_bindgen(js_name = historicalVar)]
    pub fn historical_var(&self, pnl: &[f64], confidence: f64) -> Result<JsValue, JsValue> {
        let v = self
            .inner
            .historical_var(pnl, confidence)
            .map_err(wasm_err)?;
        let obj = Object::new();
        set_prop(&obj, "confidence", &JsValue::from_f64(v.confidence));
        set_prop(&obj, "var", &JsValue::from_f64(v.value_at_risk));
        set_prop(
            &obj,
            "expectedShortfall",
            &JsValue::from_f64(v.expected_shortfall),
        );
        Ok(obj.into())
    }

    /// Evaluates analytic normal parametric VaR & Expected Shortfall from `(meanPnl, variancePnl, confidence)`.
    #[wasm_bindgen(js_name = parametricVar)]
    pub fn parametric_var(
        &self,
        mean_pnl: f64,
        variance_pnl: f64,
        confidence: f64,
    ) -> Result<JsValue, JsValue> {
        let v = self
            .inner
            .parametric_var(mean_pnl, variance_pnl, confidence)
            .map_err(wasm_err)?;
        let obj = Object::new();
        set_prop(&obj, "confidence", &JsValue::from_f64(v.confidence));
        set_prop(&obj, "var", &JsValue::from_f64(v.value_at_risk));
        set_prop(
            &obj,
            "expectedShortfall",
            &JsValue::from_f64(v.expected_shortfall),
        );
        Ok(obj.into())
    }

    /// Evaluates roll/carry theta from rolling `market` forward to `targetDate` in `reportingCurrency`.
    pub fn theta(
        &self,
        market: &WasmMarket,
        target_date: &str,
        reporting_currency: &str,
    ) -> Result<f64, JsValue> {
        let ccy = Currency::new(reporting_currency)
            .map_err(|e| single_validation_err("reporting_currency", e.to_string()))?;
        let d: Date = target_date.parse().map_err(|e: tenorquant::core::Error| {
            single_validation_err("target_date", e.to_string())
        })?;
        self.inner
            .theta(&market.inner, d, ccy)
            .map(|m| *m.amount())
            .map_err(wasm_err)
    }

    /// Evaluates EOD P&L explain between `prevMarket` and `currMarket`.
    pub fn explain(
        &self,
        prev_market: &WasmMarket,
        curr_market: &WasmMarket,
        reporting_currency: &str,
        second_order: bool,
    ) -> Result<JsValue, JsValue> {
        let ccy = Currency::new(reporting_currency)
            .map_err(|e| single_validation_err("reporting_currency", e.to_string()))?;
        let ex = self
            .inner
            .explain(&prev_market.inner, &curr_market.inner, ccy, second_order)
            .map_err(wasm_err)?;
        let rep = ex.report();
        let obj = Object::new();
        set_prop(
            &obj,
            "totalPnl",
            &JsValue::from_f64(ex.first_order.total_pnl),
        );
        set_prop(&obj, "carry", &JsValue::from_f64(ex.first_order.carry));
        let unexplained = ex
            .second_order
            .as_ref()
            .map_or(ex.first_order.unexplained, |s| s.unexplained);
        set_prop(&obj, "unexplained", &JsValue::from_f64(unexplained));
        set_prop(&obj, "reportText", &JsValue::from_str(&rep.to_text()));
        set_prop(&obj, "reportHtml", &JsValue::from_str(&rep.to_html()));
        Ok(obj.into())
    }

    /// Builds a unified `Report` for two borrowed markets (`market` and `nextMarket`).
    #[wasm_bindgen(js_name = reportEod)]
    pub fn report_eod(
        &self,
        market: &WasmMarket,
        next_market: &WasmMarket,
        reporting_currency: &str,
    ) -> Result<WasmReport, JsValue> {
        let ccy = Currency::new(reporting_currency)
            .map_err(|e| single_validation_err("reporting_currency", e.to_string()))?;
        self.inner
            .report(&market.inner, Some(&next_market.inner), ccy)
            .map(|inner| WasmReport { inner })
            .map_err(wasm_err)
    }

    /// Builds a unified `Report` on a single market close.
    #[wasm_bindgen(js_name = reportSingle)]
    pub fn report_single(
        &self,
        market: &WasmMarket,
        reporting_currency: &str,
    ) -> Result<WasmReport, JsValue> {
        let ccy = Currency::new(reporting_currency)
            .map_err(|e| single_validation_err("reporting_currency", e.to_string()))?;
        self.inner
            .report(&market.inner, None, ccy)
            .map(|inner| WasmReport { inner })
            .map_err(wasm_err)
    }
}

/// Bundled CSV dataset text (`"quotes.csv"`, `"next_quotes.csv"`, `"trades.csv"`).
#[wasm_bindgen]
pub fn dataset_file(name: &str) -> Result<String, JsValue> {
    tenorquant::datasets::file(name)
        .map(str::to_owned)
        .map_err(wasm_err)
}

/// Bundled dataset: Multi-asset desk `Quotes` (`2026-11-20`).
#[wasm_bindgen]
pub fn dataset_desk_quotes() -> Result<WasmQuotes, JsValue> {
    tenorquant::datasets::desk_quotes()
        .map(|inner| WasmQuotes { inner })
        .map_err(wasm_err)
}

/// Bundled dataset: Next-business-day multi-asset desk `Quotes` (`2026-11-23`).
#[wasm_bindgen]
pub fn dataset_desk_next_quotes() -> Result<WasmQuotes, JsValue> {
    tenorquant::datasets::desk_next_quotes()
        .map(|inner| WasmQuotes { inner })
        .map_err(wasm_err)
}

/// Bundled dataset: Calibrates the full multi-asset desk `Market` (RFRs, SABR, SSVI, XCS, CDS).
#[wasm_bindgen]
pub fn dataset_calibrate_desk_market(quotes: &WasmQuotes) -> Result<WasmMarket, JsValue> {
    tenorquant::datasets::calibrate_desk_market(&quotes.inner)
        .map(|inner| WasmMarket { inner })
        .map_err(wasm_err)
}

/// Bundled dataset: 20-trade multi-desk `Book` loaded from `trades.csv`.
#[wasm_bindgen]
pub fn dataset_desk_book() -> Result<WasmBook, JsValue> {
    tenorquant::datasets::desk_book()
        .map(|inner| WasmBook { inner })
        .map_err(wasm_err)
}

/// Bundled dataset: USD SOFR OIS benchmark `Quotes`.
#[wasm_bindgen]
pub fn dataset_usd_rates_quotes() -> Result<WasmQuotes, JsValue> {
    tenorquant::datasets::usd_rates_quotes()
        .map(|inner| WasmQuotes { inner })
        .map_err(wasm_err)
}

/// Bundled dataset: Multi-currency G10 + credit `Quotes` (`2026-11-20`).
#[wasm_bindgen]
pub fn dataset_g10_cross_currency_quotes() -> Result<WasmQuotes, JsValue> {
    tenorquant::datasets::g10_cross_currency_quotes()
        .map(|inner| WasmQuotes { inner })
        .map_err(wasm_err)
}

/// Bundled dataset: Next-business-day G10 + credit `Quotes` (`2026-11-23`).
#[wasm_bindgen]
pub fn dataset_g10_cross_currency_next_quotes() -> Result<WasmQuotes, JsValue> {
    tenorquant::datasets::g10_cross_currency_next_quotes()
        .map(|inner| WasmQuotes { inner })
        .map_err(wasm_err)
}

/// Bundled dataset: Calibrates the standard G10 + XCS + CDS `Market`.
#[wasm_bindgen]
pub fn dataset_calibrate_g10_market(quotes: &WasmQuotes) -> Result<WasmMarket, JsValue> {
    tenorquant::datasets::calibrate_g10_market(&quotes.inner)
        .map(|inner| WasmMarket { inner })
        .map_err(wasm_err)
}

/// Bundled dataset: Multi-asset sample `Book`.
#[wasm_bindgen]
pub fn dataset_sample_book() -> Result<WasmBook, JsValue> {
    tenorquant::datasets::sample_book()
        .map(|inner| WasmBook { inner })
        .map_err(wasm_err)
}

/// Bundled dataset: Equity & single-stock `Quotes`.
#[wasm_bindgen]
pub fn dataset_equity_and_single_stock_quotes() -> Result<WasmQuotes, JsValue> {
    tenorquant::datasets::equity_and_single_stock_quotes()
        .map(|inner| WasmQuotes { inner })
        .map_err(wasm_err)
}

/// Bundled dataset: Cross-asset hybrid `Quotes`.
#[wasm_bindgen]
pub fn dataset_hybrid_cross_asset_quotes() -> Result<WasmQuotes, JsValue> {
    tenorquant::datasets::hybrid_cross_asset_quotes()
        .map(|inner| WasmQuotes { inner })
        .map_err(wasm_err)
}

/// Adds calendar days to an ISO 8601 date.
#[wasm_bindgen]
pub fn date_add_days(value: &str, days: i32) -> Result<String, JsError> {
    let date: Date = value
        .parse()
        .map_err(|error: tenorquant::core::Error| JsError::new(&error.to_string()))?;
    date.add_days(days)
        .map(|date| date.to_string())
        .map_err(|error| JsError::new(&error.to_string()))
}

/// Returns `exp(-rate × year_fraction)` for a continuously compounded decimal rate.
#[wasm_bindgen]
pub fn discount_factor(rate: f64, year_fraction: f64) -> f64 {
    (-rate * year_fraction).exp()
}

/// Returns `spot × base_df / quote_df` using covered-interest parity.
#[wasm_bindgen]
pub fn covered_interest_forward(spot: f64, base_df: f64, quote_df: f64) -> Result<f64, JsError> {
    tenorquant::market::covered_interest_forward(spot, base_df, quote_df)
        .map_err(|error| JsError::new(&error.to_string()))
}

/// Verifies a versioned snapshot and returns its deterministic content hash.
#[wasm_bindgen]
pub fn snapshot_hash(snapshot_json: &str) -> Result<String, JsError> {
    tenorquant::data::MarketSnapshot::from_json(snapshot_json)
        .map(|snapshot| snapshot.hash().to_owned())
        .map_err(|error| JsError::new(&error.to_string()))
}

/// Parses, statically analyzes, and serializes a `PR02` payoff DSL script to versioned `Payoff` JSON.
#[wasm_bindgen]
pub fn validate_payoff_dsl(script: &str) -> Result<String, JsError> {
    tenorquant::validate_payoff_dsl_to_json(script)
        .map_err(|error| JsError::new(&error.to_string()))
}

/// Validates a versioned `StructuredTemplate` JSON document and returns its expanded `Payoff` JSON when payoff-backed.
#[wasm_bindgen]
pub fn expand_structured_payoff_json(template_json: &str) -> Result<Option<String>, JsError> {
    tenorquant::expand_structured_payoff_json(template_json)
        .map_err(|error| JsError::new(&error.to_string()))
}

/// Prices a `StructuredTemplate` JSON + `ModelTemplate[]` JSON against `market`.
#[wasm_bindgen]
pub fn price_structured_template_json(
    template_json: &str,
    models_json: &str,
    market: &WasmMarket,
) -> Result<f64, JsValue> {
    tenorquant::price_structured_template_json(template_json, models_json, &market.inner)
        .map_err(wasm_err)
}

/// Validates a versioned `CrifDocument` JSON document and returns total initial margin under the public illustrative SIMM parameter set.
#[wasm_bindgen]
pub fn compute_simm_public_json(crif_json: &str) -> Result<f64, JsError> {
    tenorquant::compute_simm_public_json(crif_json)
        .map_err(|error| JsError::new(&error.to_string()))
}

/// Imports a single trade from `'envelope'`, `'cdm'`, or `'fpml'` text and exports canonical `TradeEnvelope` JSON.
#[wasm_bindgen]
pub fn validate_trade_import_json(format: &str, payload: &str) -> Result<String, JsError> {
    tenorquant::validate_trade_import_json(format, payload)
        .map_err(|error| JsError::new(&error.to_string()))
}

/// Evaluates Hull–White (2012) hazard-exposure Wrong-Way-Risk CVA from `HullWhiteWwrSpec` JSON (`AP07`).
#[wasm_bindgen]
pub fn compute_hull_white_wwr_cva_json(spec_json: &str) -> Result<String, JsError> {
    tenorquant::compute_hull_white_wwr_cva_json(spec_json)
        .map_err(|error| JsError::new(&error.to_string()))
}

/// Generates an accrual schedule and compares day-count conventions across periods.
#[wasm_bindgen]
pub fn inspect_schedule_report_wasm(spec_json: &str) -> Result<WasmReport, JsValue> {
    tenorquant::inspect_schedule_report(spec_json)
        .map(|inner| WasmReport { inner })
        .map_err(wasm_err)
}

/// Evaluates SABR, Shifted-Black, Bachelier, and finite-volume Arbitrage-Free SABR smiles.
#[wasm_bindgen]
pub fn analyze_sabr_smile_report_wasm(spec_json: &str) -> Result<WasmReport, JsValue> {
    tenorquant::analyze_sabr_smile_report(spec_json)
        .map(|inner| WasmReport { inner })
        .map_err(wasm_err)
}

/// Evaluates full-recalibration stress scenarios on `book`.
#[wasm_bindgen]
pub fn run_book_scenarios_report_wasm(
    book: &WasmBook,
    market: &WasmMarket,
    scenarios_json: &str,
    reporting_currency: &str,
) -> Result<WasmReport, JsValue> {
    let ccy = Currency::new(reporting_currency)
        .map_err(|e| single_validation_err("reporting_currency", e.to_string()))?;
    tenorquant::run_book_scenarios_report(&book.inner, &market.inner, scenarios_json, ccy)
        .map(|inner| WasmReport { inner })
        .map_err(wasm_err)
}

/// Evaluates Historical VaR, Parametric VaR, Euler Component VaR, PCA, and Kupiec/Christoffersen backtests.
#[wasm_bindgen]
pub fn analyze_book_var_report_wasm(
    book: &WasmBook,
    market: &WasmMarket,
    spec_json: &str,
    reporting_currency: &str,
) -> Result<WasmReport, JsValue> {
    let ccy = Currency::new(reporting_currency)
        .map_err(|e| single_validation_err("reporting_currency", e.to_string()))?;
    tenorquant::analyze_book_var_report(&book.inner, &market.inner, spec_json, ccy)
        .map(|inner| WasmReport { inner })
        .map_err(wasm_err)
}

/// Evaluates ISDA credit-event auction settlement and idempotent event ledger handling.
#[wasm_bindgen]
pub fn analyze_credit_event_report_wasm(spec_json: &str) -> Result<WasmReport, JsValue> {
    tenorquant::analyze_credit_event_report(spec_json)
        .map(|inner| WasmReport { inner })
        .map_err(wasm_err)
}

/// Calibrates a 1-factor Gaussian copula synthetic tranche base-correlation curve.
#[wasm_bindgen]
pub fn analyze_base_correlation_report_wasm(spec_json: &str) -> Result<WasmReport, JsValue> {
    tenorquant::analyze_base_correlation_report(spec_json)
        .map(|inner| WasmReport { inner })
        .map_err(wasm_err)
}

/// Compares shared numerical pricing engines (COS, Carr-Madan, Tree, PDE, Pcg64/Sobol MC, or Commodity 2F).
#[wasm_bindgen]
pub fn compare_pricing_engines_report_wasm(spec_json: &str) -> Result<WasmReport, JsValue> {
    tenorquant::compare_pricing_engines_report(spec_json)
        .map(|inner| WasmReport { inner })
        .map_err(wasm_err)
}

/// Simulates forward-measure exposure profiles and computes bilateral CVA/DVA/FVA and WWR CVA.
#[wasm_bindgen]
pub fn analyze_xva_report_wasm(
    book: &WasmBook,
    market: &WasmMarket,
    spec_json: &str,
    reporting_currency: &str,
) -> Result<WasmReport, JsValue> {
    let ccy = Currency::new(reporting_currency)
        .map_err(|e| single_validation_err("reporting_currency", e.to_string()))?;
    tenorquant::analyze_xva_report(&book.inner, &market.inner, spec_json, ccy)
        .map(|inner| WasmReport { inner })
        .map_err(wasm_err)
}

/// Computes Basel SA-CCR EAD, ISDA SIMM margin, and Basel FRTB SBM capital on `book`.
#[wasm_bindgen]
pub fn analyze_regulatory_capital_report_wasm(
    book: &WasmBook,
    market: &WasmMarket,
    spec_json: &str,
    reporting_currency: &str,
) -> Result<WasmReport, JsValue> {
    let ccy = Currency::new(reporting_currency)
        .map_err(|e| single_validation_err("reporting_currency", e.to_string()))?;
    tenorquant::analyze_regulatory_capital_report(&book.inner, &market.inner, spec_json, ccy)
        .map(|inner| WasmReport { inner })
        .map_err(wasm_err)
}

/// Evaluates causal Volatility-Target QIS indices, Carr-Madan static replication, or dynamic delta hedging.
#[wasm_bindgen]
pub fn analyze_qis_and_hedging_report_wasm(spec_json: &str) -> Result<WasmReport, JsValue> {
    tenorquant::analyze_qis_and_hedging_report(spec_json)
        .map(|inner| WasmReport { inner })
        .map_err(wasm_err)
}
