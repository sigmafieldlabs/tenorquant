//! Practitioner `Report`-backed front-door workflows across schedules, volatility smiles,
//! credit lifecycle & base correlation, shared numerical engines, scenario/VaR/PCA/backtesting,
//! XVA, regulatory capital (`SA-CCR`, `ISDA SIMM`, `FRTB SBM`), and `QIS` / hedge replication.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Deserialize;
use tenorquant_analytics::{
    DynamicHedgeConfig, FrtbCorrelationSpec, FrtbRiskClass, FrtbWeightedSensitivity,
    HullWhiteWwrSpec, QuoteShock, RollingFuturesObservation, SaCcrNettingSetSpec, Scenario,
    ScenarioOutcome, ShockType, SimmParameterSet, StrategyIndexSpec, XvaCreditSpec,
    XvaFundingAndCapitalSpec, christoffersen_backtest, component_covariance_var, compute_frtb_sbm,
    compute_hull_white_wwr_cva, compute_saccr_ead, compute_simm, compute_volatility_target_index,
    compute_xva, ewma_covariance, historical_var, kupiec_pof_backtest, pca_history,
    replicate_static_carr_madan, risk_vector_to_crif, sample_covariance, simulate_dynamic_hedge,
};
use tenorquant_commodity::{
    GabillonModel, GabillonParams, SchwartzSmithModel, SchwartzSmithParams,
};
use tenorquant_core::{
    BusinessDayConvention, CalendarId, Currency, Date, DayCount, DayCountContext, Frequency, Pcg64,
    RollConvention, ScheduleSpec, StubConvention, Weekday, inverse_normal_cdf, make_schedule,
};
use tenorquant_credit::{
    BaseCorrelationCalibrationSpec, CopulaConstituent, CreditCurveKey, CreditEvent,
    CreditEventBook, CreditEventKind, OneFactorGaussianCopula, ProtectionSide, StandardCds,
    StandardCdsConvention, TrancheCalibrationTarget, calibrate_base_correlation,
    check_base_correlation_monotonicity,
};
use tenorquant_data::EntityId;
use tenorquant_equity::{
    EquityHestonModel, EquityHestonParams, MertonJumpDiffusionModel, MertonJumpParams,
};
use tenorquant_market::{
    ArbitrageFreeSabrConfig, ConstantCurve, Curve, CurveId, OptionType, SabrParameters,
    VolatilityModel, bachelier_price, black_price, calibrate_arbitrage_free_sabr,
    sabr_normal_volatility, shifted_black_price, shifted_sabr_volatility,
};
use tenorquant_pricing::{
    BlackScholesModel, EngineSpec, ExposureMarketBinding, ExposurePosition,
    ExposureSimulationConfig, ForwardCurveModel, Model, ModelId, SaCcrAssetClass,
    SaCcrCreditQuality, SaCcrTradeAttributes, VanillaOptionSpec, price_vanilla_with_engine,
    simulate_exposure_cube,
};
use tenorquant_rates::HullWhite1F;

use crate::conventions::{parse_credit_curve_key, standard_reference_data};
use crate::quotes::{format_shorthand_key, parse_shorthand_key};
use crate::reports::{
    ChartKind, ChartSeries, Report, ReportChart, ReportTable, fmt_bps, fmt_money, fmt_money_cell,
    fmt_num, fmt_pct, fmt_signed_money, fmt_signed_num,
};
use crate::trade::RiskOptions;
use crate::{Book, Error, Market, Result, ValidationReport};

fn val_err(path: &str, msg: impl Into<String>) -> Error {
    let mut r = ValidationReport::new();
    r.push(path, msg);
    Error::Validation(r)
}

#[derive(Deserialize)]
struct ScheduleInspectInput {
    effective_date: Date,
    termination_date: Date,
    #[serde(default = "default_semi_annual")]
    frequency: Frequency,
    #[serde(default = "default_us_settlement")]
    calendar: String,
    #[serde(default = "default_mod_following")]
    business_day_convention: BusinessDayConvention,
    #[serde(default = "default_short_stub")]
    stub: StubConvention,
    #[serde(default)]
    end_of_month: bool,
    #[serde(default)]
    payment_lag: i32,
    #[serde(default = "default_notional_10m")]
    notional: f64,
    #[serde(default = "default_coupon_4pct")]
    coupon_rate: f64,
}

fn default_semi_annual() -> Frequency {
    Frequency::SemiAnnual
}
fn default_us_settlement() -> String {
    "US.SETTLEMENT".to_owned()
}
fn default_mod_following() -> BusinessDayConvention {
    BusinessDayConvention::ModifiedFollowing
}
fn default_short_stub() -> StubConvention {
    StubConvention::Short
}
fn default_notional_10m() -> f64 {
    10_000_000.0
}
fn default_coupon_4pct() -> f64 {
    0.04
}

/// Generates an accrual and payment schedule and compares day-count conventions (`ACT/360`,
/// `ACT/365F`, `30E/360`, and `ACT/ACT ISDA`) across every period.
///
/// # Errors
///
/// Returns [`Error::Validation`] if `spec_json` is malformed, the calendar ID is unknown, or
/// schedule generation fails.
pub fn inspect_schedule_report(spec_json: &str) -> Result<Report> {
    let input: ScheduleInspectInput =
        serde_json::from_str(spec_json).map_err(|e| val_err("spec_json", e.to_string()))?;
    let ref_data = standard_reference_data()?;
    let cal_id =
        CalendarId::new(&input.calendar).map_err(|e| val_err("calendar", e.to_string()))?;
    let calendar = ref_data
        .calendar(&cal_id)
        .map_err(|e| val_err("calendar", e.to_string()))?;
    let roll = if input.end_of_month {
        RollConvention::EndOfMonth
    } else {
        RollConvention::Day(input.termination_date.day())
    };
    let spec = ScheduleSpec {
        effective_date: input.effective_date,
        termination_date: input.termination_date,
        frequency: input.frequency,
        roll,
        business_day_convention: input.business_day_convention,
        accrual_calendar: cal_id.clone(),
        payment_calendar: cal_id,
        payment_lag: input.payment_lag.max(0),
        fixing_offset: 0,
        stub: input.stub,
        generation: tenorquant_core::GenerationDirection::Backward,
    };
    let schedule = make_schedule(&spec, calendar, calendar)?;
    let ctx = DayCountContext::default();
    let periods = schedule.periods();

    let mut rows = Vec::with_capacity(periods.len());
    let mut tot_360 = 0.0;
    let mut tot_365 = 0.0;
    let mut tot_30360 = 0.0;
    let mut tot_actact = 0.0;
    let mut bar_series = Vec::with_capacity(periods.len());

    for (idx, p) in periods.iter().enumerate() {
        let yf_360 = DayCount::Act360.year_fraction(p.accrual_start, p.accrual_end, ctx)?;
        let yf_365 = DayCount::Act365F.year_fraction(p.accrual_start, p.accrual_end, ctx)?;
        let yf_30360 = DayCount::ThirtyE360.year_fraction(p.accrual_start, p.accrual_end, ctx)?;
        let yf_actact = DayCount::ActActIsda.year_fraction(p.accrual_start, p.accrual_end, ctx)?;
        tot_360 += yf_360;
        tot_365 += yf_365;
        tot_30360 += yf_30360;
        tot_actact += yf_actact;
        let cpn_360 = input.notional * input.coupon_rate * yf_360;
        bar_series.push((format!("P{}", idx + 1), cpn_360));
        rows.push(vec![
            format!("{}", idx + 1),
            p.accrual_start.to_string(),
            p.accrual_end.to_string(),
            p.payment.to_string(),
            fmt_num(yf_360, 6),
            fmt_num(yf_365, 6),
            fmt_num(yf_30360, 6),
        ]);
    }

    let cpn_diff = input.notional * input.coupon_rate * (tot_360 - tot_365);
    Ok(Report::new(
        "Schedule & Day-Count Convention Report",
        format!(
            "{} -> {} | {} | {} Periods",
            input.effective_date,
            input.termination_date,
            input.calendar,
            periods.len()
        ),
    )
    .with_kicker("CALENDARS, ROLLS & ACCRUAL FRACTIONS")
    .with_overview_lead(
        "Business-day adjusted coupon periods and undiscounted accrual comparison across day counts",
    )
    .with_metric_detail(
        "Coupon periods",
        periods.len().to_string(),
        format!("{:?} · {:?}", input.frequency, input.business_day_convention),
    )
    .with_metric_detail(
        "Total ACT/360 fraction",
        fmt_num(tot_360, 6),
        format!("ACT/365F {}", fmt_num(tot_365, 6)),
    )
    .with_metric_detail(
        "Total 30E/360 fraction",
        fmt_num(tot_30360, 6),
        format!("ACT/ACT {}", fmt_num(tot_actact, 6)),
    )
    .with_metric_detail(
        "ACT/360 vs ACT/365F cash",
        fmt_signed_money(cpn_diff, "USD"),
        format!(
            "On {} at {}",
            fmt_money(input.notional, "USD"),
            fmt_pct(input.coupon_rate, 2)
        ),
    )
    .with_chart(
        ReportChart::new(
            "Period Coupon Cashflows (ACT/360)",
            "USD",
            ChartKind::Bar,
            bar_series,
        )
        .with_subtitle("Undiscounted coupon amount per adjusted accrual period"),
    )
    .with_table(ReportTable::new(
        "Adjusted Accrual Schedule",
        vec![
            "#".into(),
            "Start".into(),
            "End".into(),
            "Pay Date".into(),
            "ACT/360".into(),
            "ACT/365F".into(),
            "30E/360".into(),
        ],
        rows,
    )))
}

#[derive(Deserialize)]
struct SabrSmileInput {
    forward: f64,
    expiry: f64,
    alpha: f64,
    #[serde(default = "default_sabr_beta")]
    beta: f64,
    #[serde(default)]
    rho: f64,
    #[serde(default = "default_sabr_nu")]
    nu: f64,
    #[serde(default)]
    shift: f64,
    #[serde(default = "default_df_one")]
    discount_factor: f64,
    #[serde(default = "default_notional_10m")]
    notional: f64,
    strikes: Vec<f64>,
}

fn default_sabr_beta() -> f64 {
    0.5
}
fn default_sabr_nu() -> f64 {
    0.40
}
fn default_df_one() -> f64 {
    0.96
}

/// Evaluates Black-76 / Shifted Black-76, Normal Bachelier, Hagan SABR, and finite-volume
/// [`tenorquant_market::ArbitrageFreeSabr`] implied volatilities and call prices across `strikes`.
///
/// # Errors
///
/// Returns [`Error::Validation`] or propagates volatility-domain errors if inputs are invalid.
pub fn analyze_sabr_smile_report(spec_json: &str) -> Result<Report> {
    let input: SabrSmileInput =
        serde_json::from_str(spec_json).map_err(|e| val_err("spec_json", e.to_string()))?;
    if input.strikes.len() < 3 {
        return Err(val_err("strikes", "expected at least 3 strikes"));
    }
    let params = SabrParameters {
        alpha: input.alpha,
        beta: input.beta,
        rho: input.rho,
        nu: input.nu,
    };
    let mut hagan_ln_vols = Vec::with_capacity(input.strikes.len());
    let mut hagan_n_vols = Vec::with_capacity(input.strikes.len());
    for &k in &input.strikes {
        hagan_ln_vols.push(shifted_sabr_volatility(
            params.clone(),
            input.forward,
            k,
            input.shift,
            input.expiry,
        )?);
        let n_params = SabrParameters {
            alpha: sabr_normal_atm_approx(&params, input.forward, input.shift),
            beta: 0.0,
            rho: input.rho,
            nu: input.nu,
        };
        hagan_n_vols.push(sabr_normal_volatility(
            n_params,
            input.forward,
            k,
            0.0,
            input.expiry,
        )?);
    }

    let af_cfg = ArbitrageFreeSabrConfig {
        space_steps: 120,
        time_steps: 24,
        std_devs: 5.0,
        shift: input.shift,
    };
    let af_cal = calibrate_arbitrage_free_sabr(
        input.forward,
        &input.strikes,
        input.expiry,
        &hagan_n_vols,
        VolatilityModel::Normal,
        SabrParameters {
            alpha: hagan_n_vols[hagan_n_vols.len() / 2],
            beta: 0.0,
            rho: input.rho,
            nu: input.nu,
        },
        af_cfg,
    )?;

    let atm_ln = shifted_sabr_volatility(
        params,
        input.forward,
        input.forward,
        input.shift,
        input.expiry,
    )?;
    let atm_n = hagan_n_vols[hagan_n_vols.len() / 2];

    let mut rows = Vec::with_capacity(input.strikes.len());
    let mut s_hagan = Vec::with_capacity(input.strikes.len());
    let mut s_flat = Vec::with_capacity(input.strikes.len());
    for (idx, &k) in input.strikes.iter().enumerate() {
        let ln_v = hagan_ln_vols[idx];
        let n_v = hagan_n_vols[idx];
        let call_sabr = shifted_black_price(
            input.forward,
            k,
            input.shift,
            input.discount_factor,
            ln_v,
            input.expiry,
            OptionType::Call,
        )? * input.notional;
        let call_bach = bachelier_price(
            input.forward,
            k,
            input.discount_factor,
            n_v,
            input.expiry,
            OptionType::Call,
        )? * input.notional;
        let lbl = fmt_pct(k, 2);
        s_hagan.push((lbl.clone(), n_v * 10_000.0));
        s_flat.push((lbl.clone(), atm_n * 10_000.0));
        rows.push(vec![
            lbl,
            fmt_pct(ln_v, 2),
            fmt_bps(n_v, 1),
            fmt_money_cell(call_sabr, "USD"),
            fmt_money_cell(call_bach, "USD"),
        ]);
    }

    let skew_bps = (hagan_n_vols.last().copied().unwrap_or(atm_n)
        - hagan_n_vols.first().copied().unwrap_or(atm_n))
        * 10_000.0;
    let rmse_bps = (af_cal.objective / (input.strikes.len() as f64)).sqrt() * 10_000.0;

    Ok(Report::new(
        "SABR, Shifted-Black & Bachelier Smile Report",
        format!(
            "Fwd {} | Expiry {:.2}Y | beta {:.2}, rho {:.2}, nu {:.2}",
            fmt_pct(input.forward, 2),
            input.expiry,
            input.beta,
            input.rho,
            input.nu
        ),
    )
    .with_kicker("VOLATILITY MODELS & SMILE ARBITRAGE")
    .with_overview_lead(
        "Shifted-lognormal SABR, Bachelier normal SABR, and finite-volume arbitrage-free density fit",
    )
    .with_metric_detail(
        "ATM shifted-Black vol",
        fmt_pct(atm_ln, 2),
        format!("Displacement +{}", fmt_pct(input.shift, 2)),
    )
    .with_metric_detail(
        "ATM normal vol",
        fmt_bps(atm_n, 1),
        "Bachelier basis-point vol",
    )
    .with_metric_detail(
        "Wing-to-wing skew",
        format!("{skew_bps:+.1} bp"),
        format!("rho {:+.2} · nu {:.2}", input.rho, input.nu),
    )
    .with_metric_detail(
        "Arbitrage-free PDE fit",
        fmt_bps(af_cal.parameters.alpha, 1),
        format!("RMSE {rmse_bps:.2} bp"),
    )
    .with_chart(
        ReportChart::multi_line(
            "Normal Implied Volatility Smile (bp/yr)",
            "bp",
            vec![
                ChartSeries::new("SABR Normal Vol", fmt_bps(atm_n, 1), s_hagan),
                ChartSeries::new("Flat ATM Baseline", fmt_bps(atm_n, 1), s_flat),
            ],
        )
        .with_subtitle("Normal Bachelier implied volatility across strikes vs flat ATM"),
    )
    .with_table(ReportTable::new(
        "Strike Smile & Option Valuation Ladder",
        vec![
            "Strike".into(),
            "Shifted Vol".into(),
            "Normal Vol".into(),
            "SABR Call (USD)".into(),
            "Bachelier Call (USD)".into(),
        ],
        rows,
    )))
}

fn sabr_normal_atm_approx(p: &SabrParameters<f64>, f: f64, shift: f64) -> f64 {
    let fs = (f + shift).max(1e-6);
    p.alpha * fs.powf(p.beta)
}

fn next_uniform01(rng: &mut Pcg64) -> f64 {
    let bits = rng.next_u64() >> 11;
    ((bits as f64) + 0.5) / ((1_u64 << 53) as f64)
}

#[derive(Deserialize)]
struct ScenarioJsonEntry {
    name: String,
    #[serde(default = "default_additive_mode")]
    mode: String,
    shocks: BTreeMap<String, f64>,
}

fn default_additive_mode() -> String {
    "additive".to_owned()
}

/// Evaluates full-recalibration, full-revaluation quote stress scenarios on `book` and renders a
/// deterministic 80-column text and HTML/SVG scenario P&L report.
///
/// Shock keys support exact shorthand quotes (`"USD.SOFR.OIS:5Y"`) as well as prefix wildcards
/// (`"USD.SOFR.OIS:*"` or `"FX.SPOT:*"`).
///
/// # Errors
///
/// Returns [`Error::Validation`] if `scenarios_json` is malformed or no quote keys match.
pub fn run_book_scenarios_report(
    book: &Book,
    market: &Market,
    scenarios_json: &str,
    reporting_currency: Currency,
) -> Result<Report> {
    let entries: Vec<ScenarioJsonEntry> = serde_json::from_str(scenarios_json)
        .map_err(|e| val_err("scenarios_json", e.to_string()))?;
    if entries.is_empty() {
        return Err(val_err("scenarios_json", "expected at least one scenario"));
    }
    let snap = market.quotes().snapshot();
    let all_keys: Vec<_> = snap.quotes().map(|(k, _)| k.clone()).collect();
    let mut built = Vec::with_capacity(entries.len());

    for (idx, entry) in entries.iter().enumerate() {
        let shock_kind = match entry.mode.as_str() {
            "additive" | "abs" | "absolute" => ShockType::Absolute,
            "relative" | "rel" => ShockType::Relative,
            other => {
                return Err(val_err(
                    &format!("scenarios[{idx}].mode"),
                    format!("expected 'additive' or 'relative', found {other:?}"),
                ));
            }
        };
        let mut quote_shocks = Vec::new();
        for (pattern, &amt) in &entry.shocks {
            if let Some(prefix) = pattern.strip_suffix('*') {
                for qk in &all_keys {
                    if format_shorthand_key(qk).starts_with(prefix) {
                        quote_shocks.push(QuoteShock {
                            key: qk.clone(),
                            shock_type: shock_kind,
                            amount: amt,
                        });
                    }
                }
            } else {
                let qk = parse_shorthand_key(pattern)
                    .map_err(|msg| val_err(&format!("scenarios[{idx}].shocks.{pattern}"), msg))?;
                quote_shocks.push(QuoteShock {
                    key: qk,
                    shock_type: shock_kind,
                    amount: amt,
                });
            }
        }
        built.push(Scenario {
            name: entry.name.clone(),
            shocks: quote_shocks,
        });
    }

    let batch = book.scenarios(market, reporting_currency, &built)?;
    let base_val = book.valuation(market, reporting_currency)?;
    let base_pv = *base_val.total.amount();
    let ccy = reporting_currency.code();

    let mut rows = Vec::with_capacity(batch.outcomes.len());
    let mut bars = Vec::with_capacity(batch.outcomes.len());
    let mut worst_pnl = 0.0_f64;
    let mut best_pnl = 0.0_f64;

    for outcome in &batch.outcomes {
        match outcome {
            ScenarioOutcome::Success(res) => {
                worst_pnl = worst_pnl.min(res.pnl);
                best_pnl = best_pnl.max(res.pnl);
                bars.push((res.scenario.name.clone(), res.pnl));
                rows.push(vec![
                    res.scenario.name.clone(),
                    fmt_money_cell(res.shocked_pv, &ccy),
                    fmt_signed_money(res.pnl, &ccy),
                    "Converged".into(),
                ]);
            }
            ScenarioOutcome::Rejected(fail) => {
                rows.push(vec![
                    fail.scenario.name.clone(),
                    "—".into(),
                    "—".into(),
                    format!("Rejected: {}", fail.error),
                ]);
            }
        }
    }

    Ok(Report::new(
        "Full-Revaluation Stress Scenario Report",
        format!(
            "Reporting Currency {ccy} | {} Scenarios | {} Positions",
            entries.len(),
            book.len()
        ),
    )
    .with_kicker("MULTI-STAGE RECALIBRATION STRESS TESTING")
    .with_overview_lead(
        "Exact book P&L under parallel, curve-twist, FX, volatility, and credit macro shocks",
    )
    .with_metric_detail(
        format!("Base book PV ({ccy})"),
        fmt_money(base_pv, &ccy),
        format!("As of {}", market.as_of_date()),
    )
    .with_metric_detail(
        "Worst scenario P&L",
        fmt_signed_money(worst_pnl, &ccy),
        "Across converged shocks",
    )
    .with_metric_detail(
        "Best scenario P&L",
        fmt_signed_money(best_pnl, &ccy),
        "Across converged shocks",
    )
    .with_chart(
        ReportChart::new(
            format!("Scenario P&L ({ccy})"),
            &ccy,
            ChartKind::HorizontalBar,
            bars,
        )
        .with_subtitle("Full multi-stage solver recalibration and trade revaluation P&L"),
    )
    .with_table(ReportTable::new(
        "Scenario Valuation & P&L",
        vec![
            "Scenario".into(),
            format!("Shocked PV ({ccy})"),
            format!("Scenario P&L ({ccy})"),
            "Status".into(),
        ],
        rows,
    )))
}

#[derive(Deserialize)]
struct BookVarInput {
    #[serde(default = "default_conf_99")]
    confidence: f64,
    #[serde(default = "default_horizon_252")]
    days: usize,
    #[serde(default = "default_ewma_lambda")]
    ewma_lambda: f64,
    #[serde(default = "default_daily_bp_vol")]
    daily_vol_bps: f64,
    #[serde(default = "default_seed_42")]
    seed: u64,
}

fn default_conf_99() -> f64 {
    0.99
}
fn default_horizon_252() -> usize {
    252
}
fn default_ewma_lambda() -> f64 {
    0.94
}
fn default_daily_bp_vol() -> f64 {
    5.5
}
fn default_seed_42() -> u64 {
    42
}

/// Computes Historical VaR/ES, Sample & EWMA Parametric Covariance VaR, Euler Component VaR,
/// Curve PCA variance decomposition, and Kupiec/Christoffersen VaR backtests for `book`.
///
/// # Errors
///
/// Returns [`Error::Validation`] or propagates market-risk domain errors.
pub fn analyze_book_var_report(
    book: &Book,
    market: &Market,
    spec_json: &str,
    reporting_currency: Currency,
) -> Result<Report> {
    let input: BookVarInput = if spec_json.trim().is_empty() {
        serde_json::from_str("{}").map_err(|e| val_err("spec_json", e.to_string()))?
    } else {
        serde_json::from_str(spec_json).map_err(|e| val_err("spec_json", e.to_string()))?
    };
    let ccy = reporting_currency.code();
    let risk = book.risk(market, reporting_currency, RiskOptions::new())?;

    let mut active: Vec<(String, f64)> = risk
        .delta
        .values
        .iter()
        .filter(|(_, v)| v.abs() > 1e-4)
        .map(|(k, v)| (format_shorthand_key(k), *v))
        .collect();
    active.sort_by(|a, b| {
        b.1.abs()
            .partial_cmp(&a.1.abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    active.truncate(8);
    if active.is_empty() {
        return Err(val_err("book", "book has zero quote sensitivities"));
    }

    let k_dim = active.len();
    let n_days = input.days.max(30);
    let mut rng = Pcg64::new(input.seed, 1);
    let mut obs = Vec::with_capacity(n_days);
    let mut daily_pnl = Vec::with_capacity(n_days);
    let weights: Vec<f64> = active.iter().map(|(_, d)| *d).collect();

    for _ in 0..n_days {
        let u_common = next_uniform01(&mut rng);
        let z_common = inverse_normal_cdf(u_common)?;
        let mut day_moves = Vec::with_capacity(k_dim);
        let mut pnl = 0.0;
        for (j, &w) in weights.iter().enumerate() {
            let u_idio = next_uniform01(&mut rng);
            let z_idio = inverse_normal_cdf(u_idio)?;
            let loading = 0.80 - 0.04 * (j as f64);
            let idio_scale = (1.0 - loading * loading).max(0.05).sqrt();
            let move_bp = input.daily_vol_bps * (loading * z_common + idio_scale * z_idio);
            day_moves.push(move_bp);
            pnl += w * move_bp;
        }
        obs.push(day_moves);
        daily_pnl.push(pnl);
    }

    let hist = historical_var(&daily_pnl, input.confidence)?;
    let (means, sample_cov) = sample_covariance(&obs)?;
    let (ewma_means, ewma_cov) = ewma_covariance(&obs, input.ewma_lambda)?;
    let comp_sample = component_covariance_var(&means, &sample_cov, &weights, input.confidence)?;
    let comp_ewma = component_covariance_var(&ewma_means, &ewma_cov, &weights, input.confidence)?;
    let pca = pca_history(&obs)?;

    let forecasts = vec![comp_sample.total.value_at_risk; n_days];
    let kupiec = kupiec_pof_backtest(&daily_pnl, &forecasts, input.confidence)?;
    let christ = christoffersen_backtest(&daily_pnl, &forecasts, input.confidence)?;

    let mut comp_rows = Vec::with_capacity(k_dim);
    let mut comp_bars = Vec::with_capacity(k_dim);
    for (idx, (label, delta_bp)) in active.iter().enumerate() {
        let c_var = comp_sample.component_var.get(idx).copied().unwrap_or(0.0);
        let pct_share = if comp_sample.total.value_at_risk.abs() > 1e-9 {
            c_var / comp_sample.total.value_at_risk
        } else {
            0.0
        };
        comp_bars.push((label.clone(), c_var));
        comp_rows.push(vec![
            label.clone(),
            fmt_signed_money(*delta_bp, &ccy),
            fmt_money_cell(c_var, &ccy),
            fmt_pct(pct_share, 1),
        ]);
    }

    let total_eig: f64 = pca.eigenvalues.iter().sum::<f64>().max(1e-12);
    let mut pca_rows = Vec::new();
    for (i, &ev) in pca.eigenvalues.iter().take(3).enumerate() {
        pca_rows.push(vec![
            format!("PC{}", i + 1),
            fmt_num(ev, 2),
            fmt_pct(ev / total_eig, 1),
        ]);
    }

    Ok(Report::new(
        "Value-at-Risk, Component VaR, PCA & Backtest Report",
        format!(
            "Confidence {} | {n_days} Days | Reporting Currency {ccy}",
            fmt_pct(input.confidence, 1)
        ),
    )
    .with_kicker("MARKET RISK, EULER DECOMPOSITION & BACKTESTING")
    .with_overview_lead(
        "Empirical Historical VaR/ES, Sample & EWMA Parametric VaR, Euler attribution, and Kupiec POF",
    )
    .with_metric_detail(
        format!("Historical VaR ({})", fmt_pct(input.confidence, 0)),
        fmt_money(hist.value_at_risk, &ccy),
        format!("ES {}", fmt_money(hist.expected_shortfall, &ccy)),
    )
    .with_metric_detail(
        "Parametric VaR (Sample)",
        fmt_money(comp_sample.total.value_at_risk, &ccy),
        format!("ES {}", fmt_money(comp_sample.total.expected_shortfall, &ccy)),
    )
    .with_metric_detail(
        "Parametric VaR (EWMA)",
        fmt_money(comp_ewma.total.value_at_risk, &ccy),
        format!("lambda {:.2}", input.ewma_lambda),
    )
    .with_metric_detail(
        "Kupiec VaR exceptions",
        format!("{} / {n_days}", kupiec.exceptions),
        format!("LR_POF {:.2} · LR_cc {:.2}", kupiec.lr_pof, christ.lr_cc),
    )
    .with_chart(
        ReportChart::new(
            format!("Euler Component VaR by Risk Factor ({ccy})"),
            &ccy,
            ChartKind::HorizontalBar,
            comp_bars,
        )
        .with_subtitle("Exact additive Euler risk contributions summing to Parametric VaR"),
    )
    .with_table(ReportTable::new(
        "Euler Component VaR Breakdown",
        vec![
            "Quote Factor".into(),
            format!("Delta ({ccy}/bp)"),
            format!("Component VaR ({ccy})"),
            "Share".into(),
        ],
        comp_rows,
    ))
    .with_table(ReportTable::new(
        "Principal Component Variance Explained",
        vec![
            "Component".into(),
            "Eigenvalue (bp²)".into(),
            "Variance Share".into(),
        ],
        pca_rows,
    )))
}

#[derive(Deserialize)]
struct CreditEventInput {
    #[serde(default = "default_acme_credit")]
    credit_id: String,
    #[serde(default = "default_event_id")]
    event_id: String,
    determination_date: Date,
    settlement_date: Date,
    effective_date: Date,
    maturity_date: Date,
    #[serde(default = "default_notional_10m")]
    notional: f64,
    #[serde(default = "default_cds_coupon")]
    coupon: f64,
    auction_recovery: f64,
    #[serde(default = "default_true_bool")]
    protection_buyer: bool,
}

fn default_acme_credit() -> String {
    "ACME.SNRFOR.USD.XR14".to_owned()
}
fn default_event_id() -> String {
    "ISDA-DC-2027-001".to_owned()
}
fn default_cds_coupon() -> f64 {
    0.01
}
fn default_true_bool() -> bool {
    true
}

/// Evaluates an ISDA credit-event & auction settlement on a standard CDS position and verifies
/// idempotent duplicate-event handling in [`tenorquant_credit::CreditEventBook`].
///
/// # Errors
///
/// Returns [`Error::Validation`] or propagates credit-event settlement errors.
pub fn analyze_credit_event_report(spec_json: &str) -> Result<Report> {
    let input: CreditEventInput =
        serde_json::from_str(spec_json).map_err(|e| val_err("spec_json", e.to_string()))?;
    let key: CreditCurveKey =
        parse_credit_curve_key(&input.credit_id).map_err(|m| val_err("credit_id", m))?;
    let entity: EntityId = key.entity.clone();
    let ref_data = Arc::new(standard_reference_data()?);
    let usd = Currency::new("USD")?;

    let side = if input.protection_buyer {
        ProtectionSide::Buyer
    } else {
        ProtectionSide::Seller
    };
    let conv = StandardCdsConvention::usd()?;
    let quote_key = parse_shorthand_key(&format!("CDS.{}:5Y", input.credit_id))
        .map_err(|m| val_err("credit_id", m))?;
    let cds = StandardCds {
        credit: key,
        convention: conv,
        trade_date: input.effective_date,
        maturity: input.maturity_date,
        notional: input.notional,
        coupon: input.coupon,
        recovery_rate: input.auction_recovery,
        side,
        quote_key,
    };

    let event = CreditEvent {
        id: input.event_id.clone(),
        entity,
        determination_date: input.determination_date,
        settlement_date: input.settlement_date,
        kind: CreditEventKind::AuctionSettlement,
        recovery_rate: Some(input.auction_recovery),
        sequence: Some(1),
    };

    let flat_market = tenorquant_market::MarketBuilder::<f64>::new()
        .with_curve(
            CurveId::new("USD.DISC")?,
            Arc::new(ConstantCurve::new(
                input.determination_date,
                0.0,
                DayCount::Act365F,
            )),
        )?
        .with_discount_route(usd, usd, CurveId::new("USD.DISC")?)
        .build()?;
    let ctx = tenorquant_market::MarketContext::new(input.determination_date, ref_data);

    let mut event_book = CreditEventBook::new();
    let first_app = event_book.apply(event.clone())?;
    let second_app = event_book.apply(event.clone())?;
    let pos = event_book.apply_to_product(cds, event, &ctx)?;
    let settlement = pos.settlement(&flat_market, &ctx)?;

    let rows = vec![
        vec![
            "Protection Payout (1 - R) * N".into(),
            fmt_signed_money(settlement.recovery_payment, "USD"),
        ],
        vec![
            "Accrued Premium Rebate".into(),
            fmt_signed_money(settlement.accrued_premium, "USD"),
        ],
        vec![
            "Net Auction Cash Settlement".into(),
            fmt_signed_money(settlement.total, "USD"),
        ],
    ];

    Ok(Report::new(
        "ISDA Credit-Event & Auction Settlement Report",
        format!(
            "{} | Event {} | Auction Recovery {}",
            input.credit_id,
            input.event_id,
            fmt_pct(input.auction_recovery, 1)
        ),
    )
    .with_kicker("CREDIT LIFECYCLE & AUCTION SETTLEMENT")
    .with_overview_lead(
        "Protection recovery payout, accrued-on-default coupon settlement, and idempotent ledger check",
    )
    .with_metric_detail(
        "Protection payout",
        fmt_signed_money(settlement.recovery_payment, "USD"),
        format!("LGD {}", fmt_pct(1.0 - input.auction_recovery, 1)),
    )
    .with_metric_detail(
        "Accrued-on-default",
        fmt_signed_money(settlement.accrued_premium, "USD"),
        format!("Running coupon {}", fmt_bps(input.coupon, 0)),
    )
    .with_metric_detail(
        "Net cash settlement",
        fmt_signed_money(settlement.total, "USD"),
        format!("Settles {}", input.settlement_date),
    )
    .with_metric_detail(
        "Idempotency status",
        format!("{:?} -> {:?}", first_app.status, second_app.status),
        "Duplicate replay prevented",
    )
    .with_table(ReportTable::new(
        "Auction Settlement Cashflow Breakdown",
        vec!["Component".into(), "Cashflow (USD)".into()],
        rows,
    )))
}

#[derive(Deserialize)]
struct TrancheQuoteRow {
    attach: f64,
    detach: f64,
    running_coupon: f64,
    upfront: f64,
}

#[derive(Deserialize)]
struct BaseCorrInput {
    #[serde(default = "default_pool_size")]
    pool_size: usize,
    #[serde(default = "default_hazard_rate")]
    hazard_rate: f64,
    #[serde(default = "default_recovery_40")]
    recovery_rate: f64,
    #[serde(default = "default_flat_r")]
    discount_rate: f64,
    #[serde(default = "default_maturity_5y")]
    maturity_years: usize,
    tranches: Vec<TrancheQuoteRow>,
}

fn default_pool_size() -> usize {
    125
}
fn default_hazard_rate() -> f64 {
    0.0165
}
fn default_recovery_40() -> f64 {
    0.40
}
fn default_flat_r() -> f64 {
    0.038
}
fn default_maturity_5y() -> usize {
    5
}

#[derive(Clone)]
struct ExpCurve {
    val_date: Date,
    rate: f64,
    kind: tenorquant_market::CurveValueKind,
}

impl ExpCurve {
    const fn discount(val_date: Date, rate: f64) -> Self {
        Self {
            val_date,
            rate,
            kind: tenorquant_market::CurveValueKind::DiscountFactor,
        }
    }

    const fn survival(val_date: Date, rate: f64) -> Self {
        Self {
            val_date,
            rate,
            kind: tenorquant_market::CurveValueKind::SurvivalProbability,
        }
    }
}

impl Curve<f64> for ExpCurve {
    fn valuation_date(&self) -> Date {
        self.val_date
    }
    fn value_kind(&self) -> tenorquant_market::CurveValueKind {
        self.kind
    }
    fn value(&self, date: Date) -> tenorquant_market::Result<f64> {
        if date <= self.val_date {
            return Ok(1.0);
        }
        let t = DayCount::Act365F.year_fraction(self.val_date, date, DayCountContext::default())?;
        Ok((-self.rate * t).exp())
    }
}

/// Calibrates a synthetic CDO / CDS index tranche base-correlation curve using the one-factor
/// Gaussian copula ([`tenorquant_credit::calibrate_base_correlation`]).
///
/// # Errors
///
/// Returns [`Error::Validation`] or propagates copula/calibration errors.
pub fn analyze_base_correlation_report(spec_json: &str) -> Result<Report> {
    let input: BaseCorrInput =
        serde_json::from_str(spec_json).map_err(|e| val_err("spec_json", e.to_string()))?;
    if input.tranches.is_empty() {
        return Err(val_err(
            "tranches",
            "expected contiguous tranche targets starting at 0.0",
        ));
    }
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let usd = Currency::new("USD")?;
    let n_names = input.pool_size.max(10);
    let weight = 1.0 / (n_names as f64);

    let disc_id = CurveId::new("USD.DISC")?;
    let surv_id = CurveId::new("POOL.SURV")?;
    let mut mb = tenorquant_market::MarketBuilder::<f64>::new()
        .with_curve(
            disc_id.clone(),
            Arc::new(ExpCurve::discount(as_of, input.discount_rate)),
        )?
        .with_discount_route(usd, usd, disc_id)
        .with_curve(
            surv_id.clone(),
            Arc::new(ExpCurve::survival(as_of, input.hazard_rate)),
        )?;

    let mut constituents = Vec::with_capacity(n_names);
    let mut routing = tenorquant_credit::SurvivalCurveRouting::new();
    for idx in 0..n_names {
        let key = parse_credit_curve_key(&format!("NAME{:03}.SNRFOR.USD.XR14", idx + 1))
            .map_err(|m| val_err("pool", m))?;
        routing.insert(key.clone(), surv_id.clone());
        constituents.push(CopulaConstituent {
            credit: key,
            weight,
            recovery_rate: input.recovery_rate,
        });
    }
    mb.update_object::<tenorquant_credit::SurvivalRoutingKind>(
        tenorquant_market::MarketObjectId::new(tenorquant_credit::SURVIVAL_ROUTING_ID)?,
        tenorquant_credit::SurvivalCurveRouting::new,
        |r| *r = routing,
    );
    let engine_mkt = mb.build()?;
    let ctx = tenorquant_market::MarketContext::new(as_of, Arc::new(standard_reference_data()?));

    let mut sched = Vec::with_capacity(input.maturity_years * 2 + 1);
    sched.push(as_of);
    for step in 1..=(input.maturity_years * 2) {
        let months = (step * 6) as i32;
        let yr = 2026 + (11 + months - 1) / 12;
        let mo = ((11 + months - 1) % 12 + 1) as u32;
        sched.push(Date::from_ymd(yr, mo, 20)?);
    }

    let copula = OneFactorGaussianCopula::new(weight * (1.0 - input.recovery_rate), 64)?;
    let cal_spec = BaseCorrelationCalibrationSpec {
        copula: &copula,
        constituents: &constituents,
        market: &engine_mkt,
        context: &ctx,
        currency: usd,
        schedule_dates: &sched,
        day_count: DayCount::Act360,
    };
    let targets: Vec<TrancheCalibrationTarget> = input
        .tranches
        .iter()
        .map(|t| TrancheCalibrationTarget {
            attach: t.attach,
            detach: t.detach,
            running_coupon: t.running_coupon,
            target_upfront_fraction: t.upfront,
        })
        .collect();

    let curve = calibrate_base_correlation(&cal_spec, &targets)?;
    let last_det = targets.last().map_or(0.30, |t| t.detach);
    let arb = check_base_correlation_monotonicity(
        &curve,
        &copula,
        &constituents,
        &engine_mkt,
        &sched[1..],
        0.0,
        last_det,
    )?;

    let mut rows = Vec::with_capacity(targets.len());
    let mut series = Vec::with_capacity(targets.len());
    for t in &targets {
        let rho_k2 = curve.correlation_at(t.detach);
        series.push((fmt_pct(t.detach, 0), rho_k2 * 100.0));
        rows.push(vec![
            format!("{}-{}", fmt_pct(t.attach, 0), fmt_pct(t.detach, 0)),
            fmt_bps(t.running_coupon, 0),
            fmt_pct(t.target_upfront_fraction, 2),
            fmt_num(rho_k2, 4),
        ]);
    }
    let eq_rho = curve.correlation_at(targets[0].detach);
    let snr_rho = curve.correlation_at(last_det);

    Ok(Report::new(
        "Gaussian Copula & Base-Correlation Calibration Report",
        format!(
            "{n_names} Constituents | Hazard {} | Recovery {}",
            fmt_bps(input.hazard_rate, 0),
            fmt_pct(input.recovery_rate, 0)
        ),
    )
    .with_kicker("STRUCTURED CREDIT & TRANCHE CORRELATION SKEW")
    .with_overview_lead(
        "Sequential detachment base-correlation bootstrap under the 1-factor Gaussian copula",
    )
    .with_metric_detail(
        "Equity base correlation",
        fmt_num(eq_rho, 4),
        format!("0-{}", fmt_pct(targets[0].detach, 0)),
    )
    .with_metric_detail(
        "Senior base correlation",
        fmt_num(snr_rho, 4),
        "Top detachment pillar",
    )
    .with_metric_detail(
        "Correlation skew",
        fmt_signed_num(snr_rho - eq_rho, 4),
        if arb.is_monotone {
            "Monotone expected loss"
        } else {
            "Non-monotone warning"
        },
    )
    .with_chart(
        ReportChart::new(
            "Calibrated Base Correlation Skew (%)",
            "%",
            ChartKind::Line,
            series,
        )
        .with_subtitle("Implied base correlation by detachment point K2"),
    )
    .with_table(ReportTable::new(
        "Calibrated Tranche Base Correlations",
        vec![
            "Tranche".into(),
            "Running Cpn".into(),
            "Upfront".into(),
            "Base Corr (rho)".into(),
        ],
        rows,
    )))
}

#[derive(Deserialize)]
struct EngineCompareInput {
    #[serde(default = "default_bs_model_kind")]
    model: String,
    #[serde(default = "default_spot_100")]
    spot: f64,
    #[serde(default = "default_spot_100")]
    strike: f64,
    #[serde(default = "default_one_f64")]
    maturity: f64,
    #[serde(default = "default_flat_r")]
    rate: f64,
    #[serde(default = "default_div_015")]
    dividend_yield: f64,
    #[serde(default = "default_vol_20")]
    volatility: f64,
    #[serde(default = "default_true_bool")]
    call: bool,
    #[serde(default = "default_heston_kappa")]
    kappa: f64,
    #[serde(default = "default_heston_theta")]
    theta: f64,
    #[serde(default = "default_heston_xi")]
    xi: f64,
    #[serde(default = "default_heston_rho")]
    rho: f64,
    #[serde(default = "default_jump_lambda")]
    jump_intensity: f64,
    #[serde(default = "default_jump_mean")]
    jump_mean: f64,
    #[serde(default = "default_jump_std")]
    jump_std: f64,
}

fn default_bs_model_kind() -> String {
    "black_scholes".to_owned()
}
fn default_spot_100() -> f64 {
    100.0
}
fn default_one_f64() -> f64 {
    1.0
}
fn default_div_015() -> f64 {
    0.015
}
fn default_vol_20() -> f64 {
    0.20
}
fn default_heston_kappa() -> f64 {
    2.0
}
fn default_heston_theta() -> f64 {
    0.04
}
fn default_heston_xi() -> f64 {
    0.35
}
fn default_heston_rho() -> f64 {
    -0.65
}
fn default_jump_lambda() -> f64 {
    0.75
}
fn default_jump_mean() -> f64 {
    -0.06
}
fn default_jump_std() -> f64 {
    0.12
}

/// Compares TenorQuant's shared numerical pricing engines (`CosEngine`, `CarrMadanEngine`,
/// `TrinomialTreeEngine`, `Pde1DEngine`, `MonteCarloEngine` with `Pcg64` and scrambled `Sobol`),
/// or compares `SchwartzSmithModel` vs `GabillonModel` commodity forward-curve dynamics when
/// `"model": "commodity_forward"`.
///
/// # Errors
///
/// Returns [`Error::Validation`] or propagates model/engine evaluation errors.
pub fn compare_pricing_engines_report(spec_json: &str) -> Result<Report> {
    let input: EngineCompareInput = if spec_json.trim().is_empty() {
        serde_json::from_str("{}").map_err(|e| val_err("spec_json", e.to_string()))?
    } else {
        serde_json::from_str(spec_json).map_err(|e| val_err("spec_json", e.to_string()))?
    };
    let opt_type = if input.call {
        OptionType::Call
    } else {
        OptionType::Put
    };

    if input.model == "commodity_forward" {
        let ss = SchwartzSmithModel::new(
            ModelId::new("CMD.SS2F")?,
            SchwartzSmithParams {
                chi0: 0.06,
                xi0: input.spot.ln() - 0.06,
                kappa: input.kappa,
                sigma_chi: 0.32,
                sigma_xi: 0.16,
                rho: 0.25,
                lambda_chi: 0.02,
                mu_xi_rn: 0.01,
            },
        )?;
        let gab = GabillonModel::new(
            ModelId::new("CMD.GAB")?,
            GabillonParams {
                spot0: input.spot,
                delta0: 0.08,
                risk_free_rate: input.rate,
                delta_bar: 0.03,
                kappa_delta: input.kappa,
                sigma_spot: 0.30,
                sigma_delta: 0.18,
                rho: 0.35,
            },
        )?;
        let horizons = [0.25, 0.50, 1.0, 2.0, 3.0];
        let mut rows = Vec::with_capacity(horizons.len());
        let mut s_ss = Vec::with_capacity(horizons.len());
        let mut s_gab = Vec::with_capacity(horizons.len());
        for &t in &horizons {
            let df = (-input.rate * t).exp();
            let f_ss = ss.forward_price(0.0, t, &ss.initial_state())?;
            let f_gab = gab.forward_price(0.0, t, &gab.initial_state())?;
            let opt_ss = ss.price_futures_option(opt_type, t, t, input.strike, df)?;
            let gab_vol = (gab.integrated_log_variance(0.0, t, t)? / t).sqrt();
            let opt_gab = black_price(f_gab, input.strike, df, gab_vol, t, opt_type)?;
            let lbl = format!("{t:.2}Y");
            s_ss.push((lbl.clone(), f_ss));
            s_gab.push((lbl.clone(), f_gab));
            rows.push(vec![
                lbl,
                fmt_num(f_ss, 2),
                fmt_num(opt_ss, 3),
                fmt_num(f_gab, 2),
                fmt_num(opt_gab, 3),
            ]);
        }
        return Ok(Report::new(
            "Commodity Forward-Curve Models Report",
            format!(
                "Spot {:.2} | Strike {:.2} | Mean-Reversion kappa {:.2}",
                input.spot, input.strike, input.kappa
            ),
        )
        .with_kicker("SCHWARTZ-SMITH 2F & GABILLON CONVENIENCE-YIELD MODELS")
        .with_overview_lead(
            "Samuelson volatility damping and mean-reverting futures curves across maturities",
        )
        .with_metric_detail(
            "Spot reference",
            fmt_num(input.spot, 2),
            format!("Strike {:.2}", input.strike),
        )
        .with_metric_detail(
            "1Y Schwartz-Smith fwd",
            rows.get(2)
                .and_then(|r| r.get(1))
                .cloned()
                .unwrap_or_default(),
            format!(
                "1Y Opt {}",
                rows.get(2)
                    .and_then(|r| r.get(2))
                    .cloned()
                    .unwrap_or_default()
            ),
        )
        .with_metric_detail(
            "1Y Gabillon fwd",
            rows.get(2)
                .and_then(|r| r.get(3))
                .cloned()
                .unwrap_or_default(),
            format!(
                "1Y Opt {}",
                rows.get(2)
                    .and_then(|r| r.get(4))
                    .cloned()
                    .unwrap_or_default()
            ),
        )
        .with_chart(
            ReportChart::multi_line(
                "Model-Implied Futures Curve",
                "USD",
                vec![
                    ChartSeries::new("Schwartz-Smith 2F", "", s_ss),
                    ChartSeries::new("Gabillon 2F", "", s_gab),
                ],
            )
            .with_subtitle("Equilibrium convergence of backwardated front-month futures"),
        )
        .with_table(ReportTable::new(
            "Futures & Option Term Structure",
            vec![
                "Horizon".into(),
                "SS2F Fwd".into(),
                "SS2F Opt".into(),
                "Gabillon Fwd".into(),
                "Gabillon Opt".into(),
            ],
            rows,
        )));
    }

    let as_of = Date::from_ymd(2026, 11, 20)?;
    let disc: Arc<dyn Curve<f64>> = Arc::new(ExpCurve::discount(as_of, input.rate));
    let div_c: Arc<dyn Curve<f64>> = Arc::new(ExpCurve::discount(as_of, input.dividend_yield));
    let opt_spec = VanillaOptionSpec::european(opt_type, input.strike, input.maturity);

    let model_box: Box<dyn Model<f64>> = match input.model.as_str() {
        "black_scholes" => Box::new(BlackScholesModel::new(
            ModelId::new("BS")?,
            input.spot,
            input.rate,
            input.dividend_yield,
            input.volatility,
        )?),
        "heston" => Box::new(EquityHestonModel::new(
            ModelId::new("HESTON")?,
            input.spot,
            disc,
            div_c,
            EquityHestonParams {
                v0: input.volatility * input.volatility,
                kappa: input.kappa,
                theta: input.theta,
                xi: input.xi,
                rho: input.rho,
            },
            Vec::new(),
        )?),
        "merton_jump" => Box::new(MertonJumpDiffusionModel::new(
            ModelId::new("MERTON")?,
            input.spot,
            disc,
            div_c,
            MertonJumpParams {
                sigma: input.volatility,
                jump_intensity: input.jump_intensity,
                jump_mean: input.jump_mean,
                jump_std: input.jump_std,
            },
            Vec::new(),
        )?),
        other => {
            return Err(val_err(
                "model",
                format!(
                    "expected 'black_scholes', 'heston', 'merton_jump', or 'commodity_forward', found {other:?}"
                ),
            ));
        }
    };

    let mut engines: Vec<(&str, EngineSpec)> = vec![
        (
            "COS Fourier (N=128)",
            EngineSpec::Cos {
                expansion_terms: 128,
                truncation_std_devs: 10.0,
            },
        ),
        (
            "Carr-Madan FFT (N=512)",
            EngineSpec::CarrMadan {
                grid_points: 512,
                damping_alpha: 1.25,
                frequency_step: 0.10,
            },
        ),
    ];
    if input.model == "black_scholes" {
        engines.push((
            "Trinomial Tree (200 steps)",
            EngineSpec::TrinomialTree { steps: 200 },
        ));
        engines.push((
            "1D Rannacher PDE (200x100)",
            EngineSpec::Pde1D {
                space_steps: 200,
                time_steps: 100,
                std_devs: 5.5,
                rannacher_steps: 2,
            },
        ));
    }
    engines.push((
        "MC Pcg64 (8,192 paths)",
        EngineSpec::MonteCarlo {
            paths: 8192,
            seed: 42,
            quasi_random: false,
            antithetic: true,
            brownian_bridge: false,
            lsmc_basis: None,
            smoothing_half_width: None,
        },
    ));
    if input.model != "merton_jump" {
        engines.push((
            "MC Sobol + Bridge (4,096)",
            EngineSpec::MonteCarlo {
                paths: 4096,
                seed: 42,
                quasi_random: true,
                antithetic: true,
                brownian_bridge: true,
                lsmc_basis: None,
                smoothing_half_width: None,
            },
        ));
    }

    let ref_price = if input.model == "black_scholes" {
        let df = (-input.rate * input.maturity).exp();
        let fwd = input.spot * ((input.rate - input.dividend_yield) * input.maturity).exp();
        black_price(
            fwd,
            input.strike,
            df,
            input.volatility,
            input.maturity,
            opt_type,
        )?
    } else {
        price_vanilla_with_engine(model_box.as_ref(), &opt_spec, &engines[0].1)?
    };

    let mut rows = Vec::with_capacity(engines.len());
    let mut bars = Vec::with_capacity(engines.len());
    for (label, eng) in &engines {
        let px = price_vanilla_with_engine(model_box.as_ref(), &opt_spec, eng)?;
        let err = px - ref_price;
        bars.push(((*label).to_owned(), px));
        rows.push(vec![
            (*label).to_owned(),
            fmt_num(px, 4),
            fmt_signed_num(err, 4),
        ]);
    }

    Ok(Report::new(
        "Shared Numerical Engines Convergence Report",
        format!(
            "Model {} | Spot {:.1} | Strike {:.1} | Maturity {:.2}Y",
            input.model, input.spot, input.strike, input.maturity
        ),
    )
    .with_kicker("FOURIER, TREE, RANNACHER PDE & QUASI-MONTE CARLO")
    .with_overview_lead(
        "Cross-engine valuation consistency against analytical or high-order COS benchmark",
    )
    .with_metric_detail(
        "Reference benchmark",
        fmt_num(ref_price, 4),
        if input.model == "black_scholes" {
            "Exact Black-Scholes"
        } else {
            "COS Fourier N=128"
        },
    )
    .with_metric_detail(
        "Active model",
        input.model.clone(),
        if input.call {
            "European Call"
        } else {
            "European Put"
        },
    )
    .with_metric_detail(
        "Engines evaluated",
        engines.len().to_string(),
        "Deterministic seeds",
    )
    .with_chart(
        ReportChart::new(
            "Option Price by Numerical Engine",
            "USD",
            ChartKind::HorizontalBar,
            bars,
        )
        .with_subtitle("Comparison of Fourier, lattice, PDE, and Monte Carlo estimators"),
    )
    .with_table(ReportTable::new(
        "Engine Convergence & Pricing Error",
        vec![
            "Engine".into(),
            "Option Price".into(),
            "Diff vs Benchmark".into(),
        ],
        rows,
    )))
}

#[derive(Deserialize)]
struct XvaWorkflowInput {
    #[serde(default = "default_cpty_hazard")]
    cpty_hazard_rate: f64,
    #[serde(default = "default_recovery_40")]
    cpty_recovery: f64,
    #[serde(default = "default_own_hazard")]
    own_hazard_rate: f64,
    #[serde(default = "default_recovery_40")]
    own_recovery: f64,
    #[serde(default = "default_borrow_spread")]
    borrowing_spread: f64,
    #[serde(default = "default_lend_spread")]
    lending_spread: f64,
    #[serde(default = "default_wwr_b")]
    wwr_sensitivity_b: f64,
    #[serde(default = "default_xva_paths")]
    paths: usize,
}

fn default_cpty_hazard() -> f64 {
    0.0180
}
fn default_own_hazard() -> f64 {
    0.0085
}
fn default_borrow_spread() -> f64 {
    0.0065
}
fn default_lend_spread() -> f64 {
    0.0030
}
fn default_wwr_b() -> f64 {
    0.000_008
}
fn default_xva_paths() -> usize {
    256
}

/// Simulates a forward-measure exposure profile (`EE`, `DiscEPE`, `DiscENE`) and computes
/// bilateral `CVA`, `DVA`, `FCA`, `FBA`, and Hull–White (2012) Wrong-Way-Risk `CVA` for `book`.
///
/// # Errors
///
/// Returns [`Error::Validation`] or propagates exposure/XVA errors.
pub fn analyze_xva_report(
    book: &Book,
    market: &Market,
    spec_json: &str,
    reporting_currency: Currency,
) -> Result<Report> {
    let input: XvaWorkflowInput = if spec_json.trim().is_empty() {
        serde_json::from_str("{}").map_err(|e| val_err("spec_json", e.to_string()))?
    } else {
        serde_json::from_str(spec_json).map_err(|e| val_err("spec_json", e.to_string()))?
    };
    let as_of = market.as_of_date();
    let ccy = reporting_currency.code();

    let mut positions = Vec::new();
    for trade in book.trades() {
        let resolved = trade.resolve_for_market(market, Some(reporting_currency))?;
        if resolved.analytics.currency == reporting_currency {
            positions.push(ExposurePosition {
                trade_id: trade.id().to_owned(),
                instrument: resolved.analytics.instrument,
                currency: reporting_currency,
                quantity: resolved.analytics.quantity,
            });
        }
    }
    if positions.is_empty() {
        return Err(val_err(
            "book",
            format!("book has no positions in {ccy} for exposure simulation"),
        ));
    }

    let mut obs_dates = Vec::new();
    for step in 1..=8 {
        let months = step * 6;
        let base_mo = as_of.month() as i32;
        let yr = as_of.year() + (base_mo + months - 1) / 12;
        let mo = ((base_mo + months - 1) % 12 + 1) as u32;
        obs_dates.push(Date::from_ymd(yr, mo, as_of.day().min(28))?);
    }

    let base_disc = market
        .engine_market()
        .discount(reporting_currency, reporting_currency)?;
    let disc_arc: Arc<dyn Curve<f64>> = Arc::new(ExpCurve::discount(
        as_of,
        (-base_disc.value(obs_dates[1])?.ln() / 1.0).max(0.005),
    ));
    let hw = Arc::new(HullWhite1F::new(
        ModelId::new("HW1F.XVA")?,
        Arc::clone(&disc_arc),
        0.05,
        0.0085,
        5.0,
    )?);

    let disc_id = CurveId::new(format!("{ccy}.XVA.DISC"))?;
    let cpty_id = CurveId::new("XVA.CPTY.SURV")?;
    let own_id = CurveId::new("XVA.OWN.SURV")?;

    let mut xva_mkt_builder = market.engine_market().to_builder();
    xva_mkt_builder = xva_mkt_builder
        .replace_curve(disc_id.clone(), Arc::clone(&disc_arc))
        .replace_curve(
            cpty_id.clone(),
            Arc::new(ExpCurve::survival(as_of, input.cpty_hazard_rate)),
        )
        .replace_curve(
            own_id.clone(),
            Arc::new(ExpCurve::survival(as_of, input.own_hazard_rate)),
        );
    let xva_mkt = xva_mkt_builder.build()?;

    let mut bindings = vec![ExposureMarketBinding::DiscountCurve {
        state_offset: 0,
        component: hw.clone(),
        curve_id: disc_id.clone(),
        cashflow_currency: reporting_currency,
        collateral_currency: reporting_currency,
    }];
    for cid_str in market.curve_ids() {
        if cid_str.starts_with(&ccy) {
            bindings.push(ExposureMarketBinding::DiscountCurve {
                state_offset: 0,
                component: hw.clone(),
                curve_id: CurveId::new(&cid_str)?,
                cashflow_currency: reporting_currency,
                collateral_currency: reporting_currency,
            });
        }
    }

    let sim_cfg = ExposureSimulationConfig {
        dates: obs_dates.clone(),
        reporting_currency,
        paths: input.paths.max(32),
        seed: 42,
        quasi_random: true,
        antithetic: true,
        brownian_bridge: true,
        csa: None,
        reset_schedules: Vec::new(),
    };

    let cube = simulate_exposure_cube(
        hw.as_ref(),
        &xva_mkt,
        market.engine_context(),
        &bindings,
        &positions,
        &sim_cfg,
    )?;

    let credit_spec = XvaCreditSpec {
        cpty_survival_curve: cpty_id,
        cpty_recovery_rate: input.cpty_recovery,
        own_survival_curve: Some(own_id),
        own_recovery_rate: input.own_recovery,
    };
    let fund_spec = XvaFundingAndCapitalSpec {
        borrowing_spread: input.borrowing_spread,
        lending_spread: input.lending_spread,
        collateral_spread: 0.0,
        im_funding_spread: 0.0,
        projected_im_profile: Vec::new(),
        projected_capital_profile: Vec::new(),
        capital_hurdle_rate: 0.10,
    };
    let xva = compute_xva(&cube, &xva_mkt, &disc_id, &credit_spec, &fund_spec)?;

    let mut dfs = Vec::with_capacity(obs_dates.len());
    let mut survs = Vec::with_capacity(obs_dates.len());
    for &d in &obs_dates {
        dfs.push(disc_arc.value(d)?);
        let t = DayCount::Act365F.year_fraction(as_of, d, DayCountContext::default())?;
        survs.push((-input.cpty_hazard_rate * t).exp());
    }
    let exp_paths: Vec<Vec<f64>> = cube
        .mtm_cube
        .iter()
        .map(|row| row.iter().map(|v| v.max(0.0)).collect())
        .collect();
    let wwr = compute_hull_white_wwr_cva(&HullWhiteWwrSpec {
        times: cube.times.clone(),
        exposures: exp_paths,
        discount_factors: dfs,
        market_survival_probabilities: survs,
        lgd: 1.0 - input.cpty_recovery,
        wwr_slope_b: input.wwr_sensitivity_b,
    })?;

    let mut prof_rows = Vec::with_capacity(cube.dates.len());
    let mut ee_series = Vec::with_capacity(cube.dates.len());
    for i in 0..cube.dates.len() {
        let lbl = format!("{:.1}Y", cube.times[i]);
        let df_i = disc_arc.value(cube.dates[i])?;
        let ee_i = cube.discounted_epe[i] / df_i.max(1e-12);
        ee_series.push((lbl, ee_i));
        prof_rows.push(vec![
            cube.dates[i].to_string(),
            fmt_money_cell(ee_i, &ccy),
            fmt_money_cell(cube.discounted_epe[i], &ccy),
            fmt_money_cell(cube.discounted_ene[i], &ccy),
        ]);
    }

    let xva_rows = vec![
        vec![
            "Unilateral CVA".into(),
            fmt_money_cell(xva.unilateral_cva, &ccy),
        ],
        vec![
            "Bilateral CVA".into(),
            fmt_money_cell(xva.bilateral_cva, &ccy),
        ],
        vec![
            "Bilateral DVA (benefit)".into(),
            fmt_money_cell(xva.bilateral_dva, &ccy),
        ],
        vec!["Funding Cost (FCA)".into(), fmt_money_cell(xva.fca, &ccy)],
        vec![
            "Funding Benefit (FBA)".into(),
            fmt_money_cell(xva.fba, &ccy),
        ],
        vec![
            "Net Bilateral XVA".into(),
            fmt_signed_money(xva.total_xva, &ccy),
        ],
        vec!["Hull-White WWR CVA".into(), fmt_money_cell(wwr.cva, &ccy)],
    ];

    Ok(Report::new(
        "XVA Exposure & Wrong-Way-Risk CVA Report",
        format!(
            "Netting Set ({} {ccy} Trades) | {} Sobol Paths | Cpty Hazard {}",
            positions.len(),
            sim_cfg.paths,
            fmt_bps(input.cpty_hazard_rate, 0)
        ),
    )
    .with_kicker("COUNTERPARTY EXPOSURE, BILATERAL XVA & WWR")
    .with_overview_lead(
        "Forward-measure Hull-White exposure profile, bilateral CVA/DVA/FVA, and hazard-linked WWR CVA",
    )
    .with_metric_detail(
        "Bilateral CVA",
        fmt_money(xva.bilateral_cva, &ccy),
        format!("DVA {}", fmt_money(xva.bilateral_dva, &ccy)),
    )
    .with_metric_detail(
        "Asymmetric FVA",
        fmt_signed_money(xva.fva_asymmetric, &ccy),
        format!(
            "FCA - FBA ({} / {})",
            fmt_bps(input.borrowing_spread, 0),
            fmt_bps(input.lending_spread, 0)
        ),
    )
    .with_metric_detail(
        "Net total XVA",
        fmt_signed_money(xva.total_xva, &ccy),
        "CVA - DVA + FVA",
    )
    .with_metric_detail(
        "Hull-White WWR CVA",
        fmt_money(wwr.cva, &ccy),
        format!("b = {:.1e}", input.wwr_sensitivity_b),
    )
    .with_chart(
        ReportChart::new(
            format!("Expected Positive Exposure Profile ({ccy})"),
            &ccy,
            ChartKind::Line,
            ee_series,
        )
        .with_subtitle("Undiscounted Expected Positive Exposure EE(t) across netting-set horizon"),
    )
    .with_table(ReportTable::new(
        "XVA Component Valuation Summary",
        vec!["Adjustment".into(), format!("Amount ({ccy})")],
        xva_rows,
    ))
    .with_table(ReportTable::new(
        "Simulated Exposure Horizon Profile",
        vec![
            "Horizon Date".into(),
            format!("EE ({ccy})"),
            format!("Disc EPE ({ccy})"),
            format!("Disc ENE ({ccy})"),
        ],
        prof_rows,
    )))
}

#[derive(Deserialize)]
struct RegCapInput {
    #[serde(default)]
    collateral_held: f64,
    #[serde(default = "default_netting_id")]
    netting_set_id: String,
}

fn default_netting_id() -> String {
    "NS-INSTITUTIONAL-01".to_owned()
}

/// Computes Basel `SA-CCR` Exposure-at-Default, `ISDA SIMM` initial margin, and Basel `FRTB`
/// Sensitivities-Based Method (`SBM`) market-risk capital on `book`.
///
/// # Errors
///
/// Returns [`Error::Validation`] or propagates regulatory-calculation errors.
pub fn analyze_regulatory_capital_report(
    book: &Book,
    market: &Market,
    spec_json: &str,
    reporting_currency: Currency,
) -> Result<Report> {
    let input: RegCapInput = if spec_json.trim().is_empty() {
        serde_json::from_str("{}").map_err(|e| val_err("spec_json", e.to_string()))?
    } else {
        serde_json::from_str(spec_json).map_err(|e| val_err("spec_json", e.to_string()))?
    };
    let ccy = reporting_currency.code();
    let val = book.valuation(market, reporting_currency)?;
    let risk = book.risk(market, reporting_currency, RiskOptions::new())?;

    let crif = risk_vector_to_crif(&input.netting_set_id, &ccy, &risk.delta);
    let simm = compute_simm(&crif, &SimmParameterSet::public_illustrative())?;

    let mut saccr_trades = Vec::with_capacity(book.len());
    for (trade, pos) in book.trades().iter().zip(&val.positions) {
        let summary = trade.product_summary().to_ascii_lowercase();
        let (ac, hs, cq) = if summary.contains("cds") || summary.contains("credit") {
            (
                SaCcrAssetClass::CreditSingleName,
                "ACME".to_owned(),
                Some(SaCcrCreditQuality::Bbb),
            )
        } else if summary.contains("fx") || summary.contains("xcs") || summary.contains("eurusd") {
            (SaCcrAssetClass::ForeignExchange, "EURUSD".to_owned(), None)
        } else if summary.contains("spx") || (summary.contains("opt") && summary.contains("index"))
        {
            (SaCcrAssetClass::EquityIndex, "SPX".to_owned(), None)
        } else if summary.contains("wti") || summary.contains("cmd") {
            (SaCcrAssetClass::Commodity, "ENERGY".to_owned(), None)
        } else {
            (SaCcrAssetClass::InterestRate, ccy.clone(), None)
        };
        saccr_trades.push(SaCcrTradeAttributes {
            trade_id: trade.id().to_owned(),
            asset_class: ac,
            hedging_set: hs,
            entity_or_subtype: trade.id().to_owned(),
            credit_quality: cq,
            notional: (pos.pv.abs() * 25.0).max(5_000_000.0),
            supervisory_delta: if pos.pv >= 0.0 { 1.0 } else { -1.0 },
            start_years: 0.0,
            end_years: 5.0,
            maturity_years: 5.0,
            current_mtm: pos.pv,
        });
    }
    let saccr = compute_saccr_ead(&SaCcrNettingSetSpec {
        netting_set_id: input.netting_set_id.clone(),
        trades: saccr_trades,
        csa: None,
        current_collateral_held: input.collateral_held,
    })?;

    let mut frtb_sens = Vec::new();
    for (qk, &dv) in &risk.delta.values {
        if dv.abs() <= 1e-6 {
            continue;
        }
        let sh = format_shorthand_key(qk);
        let (rc, bucket, rw_bps) = if sh.starts_with("FX.SPOT:") || sh.starts_with("FXOPT:") {
            (FrtbRiskClass::Fx, "EURUSD".to_owned(), 150.0)
        } else if sh.starts_with("CDS.") {
            (FrtbRiskClass::CsrNonSec, "IG".to_owned(), 100.0)
        } else if sh.starts_with("EQ.") || sh.starts_with("EQOPT:") {
            (FrtbRiskClass::Equity, "LARGE_CAP".to_owned(), 250.0)
        } else if sh.starts_with("CMD.") {
            (FrtbRiskClass::Commodity, "ENERGY".to_owned(), 300.0)
        } else {
            let b = sh.split('.').next().unwrap_or("USD").to_owned();
            (FrtbRiskClass::Girr, b, 106.0)
        };
        frtb_sens.push(FrtbWeightedSensitivity {
            risk_class: rc,
            bucket,
            factor: sh,
            weighted_sensitivity: dv * rw_bps,
        });
    }
    let frtb = compute_frtb_sbm(&frtb_sens, &[], &FrtbCorrelationSpec::default())?;

    let rows = vec![
        vec![
            "SA-CCR Replacement Cost (RC)".into(),
            fmt_money_cell(saccr.replacement_cost, &ccy),
        ],
        vec!["SA-CCR PFE Add-On".into(), fmt_money_cell(saccr.pfe, &ccy)],
        vec![
            "SA-CCR Exposure at Default (1.4x)".into(),
            fmt_money_cell(saccr.ead, &ccy),
        ],
        vec![
            "ISDA SIMM Initial Margin".into(),
            fmt_money_cell(simm.total_initial_margin, &ccy),
        ],
        vec![
            "FRTB SBM Low Correlation (0.75x)".into(),
            fmt_money_cell(frtb.charge_low, &ccy),
        ],
        vec![
            "FRTB SBM Medium Correlation (1.00x)".into(),
            fmt_money_cell(frtb.charge_medium, &ccy),
        ],
        vec![
            "FRTB SBM High Correlation (1.25x)".into(),
            fmt_money_cell(frtb.charge_high, &ccy),
        ],
        vec![
            format!("FRTB SBM Binding ({:?})", frtb.binding_scenario),
            fmt_money_cell(frtb.binding_capital_charge, &ccy),
        ],
    ];

    let bars = vec![
        ("SA-CCR EAD".into(), saccr.ead),
        ("ISDA SIMM IM".into(), simm.total_initial_margin),
        ("FRTB Binding".into(), frtb.binding_capital_charge),
    ];

    Ok(Report::new(
        "SA-CCR, ISDA SIMM & FRTB Regulatory Capital Report",
        format!(
            "Netting Set {} | {} Positions | Currency {ccy}",
            input.netting_set_id,
            book.len()
        ),
    )
    .with_kicker("COUNTERPARTY EAD, INITIAL MARGIN & MARKET-RISK CAPITAL")
    .with_overview_lead(
        "Unified BCBS 279 SA-CCR exposure, CRIF-based ISDA SIMM margin, and BCBS d457 FRTB SBM",
    )
    .with_metric_detail(
        "SA-CCR EAD",
        fmt_money(saccr.ead, &ccy),
        format!(
            "RC {} + PFE {}",
            fmt_money(saccr.replacement_cost, &ccy),
            fmt_money(saccr.pfe, &ccy)
        ),
    )
    .with_metric_detail(
        "ISDA SIMM margin",
        fmt_money(simm.total_initial_margin, &ccy),
        format!("{} CRIF sensitivities", crif.records.len()),
    )
    .with_metric_detail(
        "FRTB SBM binding",
        fmt_money(frtb.binding_capital_charge, &ccy),
        format!("Scenario {:?}", frtb.binding_scenario),
    )
    .with_chart(
        ReportChart::new(
            format!("Regulatory Exposure, Margin & Capital ({ccy})"),
            &ccy,
            ChartKind::Bar,
            bars,
        )
        .with_subtitle("Comparison of SA-CCR EAD, ISDA SIMM Initial Margin, and FRTB SBM Capital"),
    )
    .with_table(ReportTable::new(
        "Regulatory Capital & Margin Breakdown",
        vec!["Metric".into(), format!("Amount ({ccy})")],
        rows,
    )))
}

#[derive(Deserialize)]
struct QisHedgingInput {
    #[serde(default = "default_qis_mode")]
    mode: String,
    #[serde(default = "default_target_vol_15")]
    target_volatility: f64,
    #[serde(default = "default_max_lev_15")]
    max_leverage: f64,
    #[serde(default = "default_spot_100")]
    spot: f64,
    #[serde(default = "default_vol_20")]
    world_vol: f64,
    #[serde(default = "default_vol_20")]
    hedger_vol: f64,
    #[serde(default = "default_hedge_steps_52")]
    rebalance_steps: usize,
    #[serde(default)]
    half_spread_bps: f64,
}

fn default_qis_mode() -> String {
    "vol_target".to_owned()
}
fn default_target_vol_15() -> f64 {
    0.15
}
fn default_max_lev_15() -> f64 {
    1.50
}
fn default_hedge_steps_52() -> usize {
    52
}

/// Evaluates causal Volatility-Target QIS index construction (`"mode": "vol_target"`),
/// Carr–Madan static OTM option-strip replication (`"mode": "static_replication"`), or two-model
/// discrete dynamic delta hedging (`"mode": "dynamic_hedge"`).
///
/// # Errors
///
/// Returns [`Error::Validation`] or propagates strategy/replication errors.
pub fn analyze_qis_and_hedging_report(spec_json: &str) -> Result<Report> {
    let input: QisHedgingInput = if spec_json.trim().is_empty() {
        serde_json::from_str("{}").map_err(|e| val_err("spec_json", e.to_string()))?
    } else {
        serde_json::from_str(spec_json).map_err(|e| val_err("spec_json", e.to_string()))?
    };

    match input.mode.as_str() {
        "vol_target" => {
            let mut rng = Pcg64::new(2026, 1);
            let mut obs = Vec::with_capacity(126);
            let mut d = Date::from_ymd(2026, 5, 1)?;
            let mut px = 100.0;
            for step in 0..126 {
                if step > 0 {
                    let step_days = if matches!(d.weekday()?, Weekday::Friday) {
                        3
                    } else {
                        1
                    };
                    d = d.add_days(step_days)?;
                    let u = next_uniform01(&mut rng);
                    let z = inverse_normal_cdf(u)?;
                    let reg_vol = if in_stress_window(step) { 0.30 } else { 0.14 };
                    px *= (0.07 / 252.0 + reg_vol / 252.0_f64.sqrt() * z).exp();
                }
                obs.push(RollingFuturesObservation {
                    date: d,
                    front_price: px,
                    next_price: px,
                    next_weight_after_close: 0.0,
                });
            }
            let spec = StrategyIndexSpec {
                schema_version: 1,
                index_id: "SIGMA.EQ.VT".into(),
                name: "Causal Volatility-Target Excess-Return Index".into(),
                currency: Currency::new("USD")?,
                base_level: 100.0,
                target_volatility: input.target_volatility,
                vol_window_days: 20,
                annualisation_factor: 252.0,
                execution_lag_days: 1,
                max_leverage: input.max_leverage,
                initial_exposure: 1.0,
                no_trade_band: 0.02,
                annual_fee_rate: 0.0050,
            };
            let series = compute_volatility_target_index(&spec, &obs)?;
            let final_vt = series.index_levels.last().copied().unwrap_or(100.0);
            let final_er = series.er_levels.last().copied().unwrap_or(100.0);
            let avg_exp = series.exposures.iter().sum::<f64>() / (series.exposures.len() as f64);
            let min_exp = series
                .exposures
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min);
            let max_exp = series.exposures.iter().copied().fold(0.0_f64, f64::max);

            let mut chart_vt = Vec::new();
            let mut chart_er = Vec::new();
            let mut rows = Vec::new();
            for idx in (0..series.dates.len()).step_by(25) {
                let lbl = series.dates[idx].to_string();
                chart_vt.push((lbl.clone(), series.index_levels[idx]));
                chart_er.push((lbl.clone(), series.er_levels[idx]));
                rows.push(vec![
                    lbl,
                    fmt_num(series.er_levels[idx], 2),
                    fmt_num(series.index_levels[idx], 2),
                    fmt_pct(series.realised_vols[idx], 1),
                    fmt_pct(series.exposures[idx], 1),
                ]);
            }

            Ok(Report::new(
                "Causal Volatility-Target QIS Index Report",
                format!(
                    "Target Vol {} | Max Leverage {:.2}x | 1-Day Causal Lag",
                    fmt_pct(input.target_volatility, 1),
                    input.max_leverage
                ),
            )
            .with_kicker("QUANTITATIVE INVESTMENT STRATEGIES (QIS)")
            .with_overview_lead(
                "Dynamic exposure scaling through low-vol and stress regimes with management fee drag",
            )
            .with_metric_detail(
                "Terminal Vol-Target level",
                fmt_num(final_vt, 2),
                format!("Underlying ER {}", fmt_num(final_er, 2)),
            )
            .with_metric_detail(
                "Average exposure",
                fmt_pct(avg_exp, 1),
                format!("Range {} to {}", fmt_pct(min_exp, 0), fmt_pct(max_exp, 0)),
            )
            .with_metric_detail(
                "Target volatility",
                fmt_pct(input.target_volatility, 1),
                "20d rolling window",
            )
            .with_chart(
                ReportChart::multi_line(
                    "Vol-Target vs Unscaled Excess-Return Index",
                    "lvl",
                    vec![
                        ChartSeries::new("Vol-Target Index", fmt_num(final_vt, 2), chart_vt),
                        ChartSeries::new("Underlying ER", fmt_num(final_er, 2), chart_er),
                    ],
                )
                .with_subtitle("De-risking automatically during volatility spikes"),
            )
            .with_table(ReportTable::new(
                "Sampled Index Trajectory & Lagged Exposure",
                vec![
                    "Date".into(),
                    "ER Level".into(),
                    "VT Level".into(),
                    "Realised Vol".into(),
                    "Exposure".into(),
                ],
                rows,
            )))
        }
        "static_replication" => {
            let fwd = input.spot;
            let strikes = [70.0, 80.0, 90.0, 95.0, 100.0, 105.0, 110.0, 120.0, 130.0];
            let payoff = |s: f64| -2.0 * ((s / fwd).ln() - (s - fwd) / fwd);
            let rep = replicate_static_carr_madan(fwd, &strikes, payoff)?;
            let test_spots = [75.0, 88.0, 100.0, 112.0, 125.0];
            let mut rows = Vec::new();
            let mut max_err = 0.0_f64;
            for &s in &test_spots {
                let exact = payoff(s);
                let approx = rep.evaluate_terminal_payoff(s);
                let err = (approx - exact).abs();
                max_err = max_err.max(err);
                rows.push(vec![
                    fmt_num(s, 1),
                    fmt_num(exact, 5),
                    fmt_num(approx, 5),
                    fmt_signed_num(approx - exact, 5),
                ]);
            }
            let leg_bars: Vec<(String, f64)> = rep
                .option_strip
                .iter()
                .map(|l| (fmt_num(l.strike, 0), l.weight))
                .collect();

            Ok(Report::new(
                "Carr-Madan Static Option-Strip Replication Report",
                format!(
                    "Forward {:.1} | {} OTM Put/Call Strikes | Log-Contract",
                    fwd,
                    strikes.len()
                ),
            )
            .with_kicker("STATIC PAYOFF REPLICATION (1/K^2 WEIGHTS)")
            .with_overview_lead(
                "Model-free OTM put/call strip replicating the variance-swap log contract",
            )
            .with_metric_detail(
                "OTM option legs",
                rep.option_strip.len().to_string(),
                "Puts < F, Calls >= F",
            )
            .with_metric_detail(
                "Bond notional offset",
                fmt_num(rep.bond_position, 5),
                format!("Forward slope {:.5}", rep.forward_units),
            )
            .with_metric_detail(
                "Max interior error",
                fmt_num(max_err, 5),
                "Piecewise-linear strip",
            )
            .with_chart(
                ReportChart::new(
                    "OTM Option Weights across Strikes",
                    "wt",
                    ChartKind::Bar,
                    leg_bars,
                )
                .with_subtitle("Higher 1/K^2 weight on downside OTM puts drives variance skew"),
            )
            .with_table(ReportTable::new(
                "Terminal Payoff vs Static Option Strip",
                vec![
                    "Terminal Spot".into(),
                    "Exact Log Payoff".into(),
                    "Option Strip".into(),
                    "Residual".into(),
                ],
                rows,
            )))
        }
        "dynamic_hedge" => {
            let mat = 1.0_f64;
            let s0 = input.spot;
            let k = input.spot;
            let r = 0.04_f64;
            let q = 0.0_f64;
            let world =
                BlackScholesModel::new(ModelId::new("WORLD.BS")?, s0, r, q, input.world_vol)?;
            let n_steps = input.rebalance_steps.max(4);
            let step_times: Vec<f64> = (1..=n_steps)
                .map(|i| (i as f64) * mat / (n_steps as f64))
                .collect();
            let cfg = DynamicHedgeConfig {
                step_times,
                cash_rate: r,
                spot_carry_yield: q,
                proportional_half_spread: input.half_spread_bps * 1e-4,
                paths: 512,
                seed: 42,
                quasi_random: false,
                antithetic: true,
            };
            let bs_call_and_delta = |t: f64, spot: f64, vol: f64| -> (f64, f64) {
                let tau = (mat - t).max(0.0);
                if tau <= 1e-10 {
                    return ((spot - k).max(0.0), if spot > k { 1.0 } else { 0.0 });
                }
                let fwd = spot * ((r - q) * tau).exp();
                let df = (-r * tau).exp();
                let px = black_price(fwd, k, df, vol, tau, OptionType::Call).unwrap_or(0.0);
                let h = spot * 1e-4;
                let fwd_up = (spot + h) * ((r - q) * tau).exp();
                let fwd_dn = (spot - h) * ((r - q) * tau).exp();
                let up = black_price(fwd_up, k, df, vol, tau, OptionType::Call).unwrap_or(px);
                let dn = black_price(fwd_dn, k, df, vol, tau, OptionType::Call).unwrap_or(px);
                (px, (up - dn) / (2.0 * h))
            };
            let init_p_d = bs_call_and_delta(0.0, s0, input.hedger_vol);
            let rep = simulate_dynamic_hedge(
                &world,
                &cfg,
                init_p_d,
                |_idx, t, spot_t, _state| bs_call_and_delta(t, spot_t, input.hedger_vol).1,
                |spots| {
                    let s_end = spots.last().copied().unwrap_or(s0);
                    (s_end - k).max(0.0)
                },
            )?;
            let rows = vec![
                vec![
                    "Initial Option Premium Charged".into(),
                    fmt_num(rep.initial_claim_price, 4),
                ],
                vec![
                    "Mean Terminal Hedging P&L".into(),
                    fmt_signed_num(rep.mean_hedging_pnl, 4),
                ],
                vec![
                    "Hedging Tracking Error (Std Dev)".into(),
                    fmt_num(rep.hedging_pnl_std_dev, 4),
                ],
                vec![
                    "5th Percentile Worst-Case P&L".into(),
                    fmt_signed_num(rep.p05_hedging_pnl, 4),
                ],
                vec![
                    "95th Percentile Best-Case P&L".into(),
                    fmt_signed_num(rep.p95_hedging_pnl, 4),
                ],
                vec![
                    "Mean Transaction Costs Paid".into(),
                    fmt_num(rep.mean_transaction_costs, 4),
                ],
                vec![
                    "Mean Cumulative Spot Turnover".into(),
                    fmt_num(rep.mean_traded_notional, 2),
                ],
            ];
            Ok(Report::new(
                "Discrete Dynamic Delta-Hedging Simulation Report",
                format!(
                    "{n_steps} Rebalances | World Vol {} vs Hedger Vol {} | Spread {:.1} bp",
                    fmt_pct(input.world_vol, 1),
                    fmt_pct(input.hedger_vol, 1),
                    input.half_spread_bps
                ),
            )
            .with_kicker("TWO-MODEL DYNAMIC HEDGING & SLIPPAGE")
            .with_overview_lead(
                "Self-financing discrete delta replication separating rebalancing error, cost drag, and vol misspecification",
            )
            .with_metric_detail(
                "Initial option price",
                fmt_num(rep.initial_claim_price, 4),
                "Charged at t=0",
            )
            .with_metric_detail(
                "Mean hedge P&L",
                fmt_signed_num(rep.mean_hedging_pnl, 4),
                format!("Std dev {:.4}", rep.hedging_pnl_std_dev),
            )
            .with_metric_detail(
                "Transaction cost drag",
                fmt_num(rep.mean_transaction_costs, 4),
                format!("Turnover {:.1}", rep.mean_traded_notional),
            )
            .with_table(ReportTable::new(
                "Dynamic Hedge P&L Distribution (512 Paths)",
                vec!["Metric".into(), "Value".into()],
                rows,
            )))
        }
        other => Err(val_err(
            "mode",
            format!(
                "expected 'vol_target', 'static_replication', or 'dynamic_hedge', found {other:?}"
            ),
        )),
    }
}

const fn in_stress_window(step: usize) -> bool {
    step >= 45 && step <= 75
}
