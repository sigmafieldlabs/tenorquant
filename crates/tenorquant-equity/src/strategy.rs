//! Equity desk strategy analytics (`EQ07`): futures roll/implied-repo carry, volatility relative
//! value (variance risk premium, skew, term slope), index dispersion & implied correlation, and
//! listed futures + options hedge-set construction.

use tenorquant_core::{ContractMonth, Date, DayCount, DayCountContext, Real};
use tenorquant_data::{ConventionId, IndexId};
use tenorquant_market::{
    Error, Market, MarketContext, OptionType, Result, VolatilityModel, black_price,
    forward_option_vega,
};

use crate::{
    equity_forward_price, equity_spot, equity_vol_surface, listed_future_contract,
    listed_option_contract,
};

/// Futures roll rule governing systematic equity-index futures rolling (`EQ07` / `AN06`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EquityFutureRollRule {
    /// Business days prior to front-contract expiry on which position rolls into next contract (e.g. `5` for CME ES roll week).
    pub roll_business_days_before_expiry: u32,
}

/// Futures roll & implied-repo carry breakdown (`EQ07`).
#[derive(Debug, Clone, PartialEq)]
pub struct EquityRollCarryReport {
    /// Front contract expiry.
    pub front_expiry: Date,
    /// Deferred contract expiry.
    pub back_expiry: Date,
    /// Spot index level $S_0$.
    pub spot: f64,
    /// Fair front futures price $F_1$.
    pub front_fair_price: f64,
    /// Fair deferred futures price $F_2$.
    pub back_fair_price: f64,
    /// Calendar roll spread $F_2 - F_1$ in index points.
    pub calendar_spread_points: f64,
    /// Annualised roll yield $(F_1 - F_2) / (F_1 \cdot \Delta T)$ (`> 0` when $F_2 < F_1$).
    pub annualised_roll_yield: f64,
    /// Implied annualised net financing minus dividend yield $\ln(F_1 / S_0) / T_1$.
    pub implied_net_carry_rate: f64,
}

/// Evaluates front-to-back futures calendar spread, annualised roll yield, and implied net carry (`EQ07`).
///
/// # Errors
///
/// Propagates contract resolution or forward-curve errors.
pub fn evaluate_equity_roll_carry(
    contract_id: &ConventionId,
    front_month: ContractMonth,
    back_month: ContractMonth,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<EquityRollCarryReport> {
    if back_month <= front_month {
        return Err(Error::InvalidSpecification(
            "back_month must strictly follow front_month".into(),
        ));
    }
    let spec = listed_future_contract(&context.reference_data, contract_id)?;
    let front_exp = spec.expiry_date_with_reference_data(
        front_month.year,
        u32::from(front_month.month),
        &context.reference_data,
    )?;
    let back_exp = spec.expiry_date_with_reference_data(
        back_month.year,
        u32::from(back_month.month),
        &context.reference_data,
    )?;
    if front_exp <= context.valuation {
        return Err(Error::InvalidSpecification(
            "front futures expiry must strictly follow valuation date".into(),
        ));
    }
    let spot = equity_spot(market, &spec.underlying)?;
    let f1 = equity_forward_price(market, context, &spec.underlying, front_exp)?;
    let f2 = equity_forward_price(market, context, &spec.underlying, back_exp)?;
    let t1 = DayCount::Act365F.year_fraction(
        context.valuation,
        front_exp,
        DayCountContext::default(),
    )?;
    let dt = DayCount::Act365F.year_fraction(front_exp, back_exp, DayCountContext::default())?;
    Ok(EquityRollCarryReport {
        front_expiry: front_exp,
        back_expiry: back_exp,
        spot,
        front_fair_price: f1,
        back_fair_price: f2,
        calendar_spread_points: f2 - f1,
        annualised_roll_yield: (f1 - f2) / (f1 * dt.max(1e-6)),
        implied_net_carry_rate: (f1 / spot).ln() / t1.max(1e-6),
    })
}

/// Equity volatility relative-value diagnostics (`EQ07`).
#[derive(Debug, Clone, PartialEq)]
pub struct EquityVolRelativeValueReport {
    /// Short-tenor ATM implied volatility $\sigma_{\mathrm{ATM}}(T_1)$.
    pub short_atm_vol: f64,
    /// Long-tenor ATM implied volatility $\sigma_{\mathrm{ATM}}(T_2)$.
    pub long_atm_vol: f64,
    /// Term-structure slope $\sigma_{\mathrm{ATM}}(T_2) - \sigma_{\mathrm{ATM}}(T_1)$.
    pub term_slope: f64,
    /// 90%–110% moneyness skew $\sigma(0.90 F_1) - \sigma(1.10 F_1)$ on `short_expiry`.
    pub put_call_skew_90_110: f64,
    /// Variance risk premium $\sigma_{\mathrm{ATM}}^2(T_1) - \sigma_{\mathrm{realised}}^2$.
    pub variance_risk_premium: f64,
}

/// Evaluates ATM term-structure slope, `90-110` moneyness skew, and variance risk premium (`EQ07`).
///
/// # Errors
///
/// Propagates surface or forward lookup errors.
pub fn evaluate_equity_vol_relative_value(
    underlying: &IndexId,
    surface_contract_id: &ConventionId,
    short_expiry: Date,
    long_expiry: Date,
    realised_volatility: f64,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<EquityVolRelativeValueReport> {
    if long_expiry <= short_expiry
        || short_expiry <= context.valuation
        || !realised_volatility.is_finite()
        || realised_volatility < 0.0
    {
        return Err(Error::InvalidSpecification(
            "invalid dates or realised_volatility in evaluate_equity_vol_relative_value".into(),
        ));
    }
    let surf = equity_vol_surface(market, surface_contract_id)?;
    let f1 = equity_forward_price(market, context, underlying, short_expiry)?;
    let f2 = equity_forward_price(market, context, underlying, long_expiry)?;
    let short_atm = surf.volatility(short_expiry, f1, f1)?;
    let long_atm = surf.volatility(long_expiry, f2, f2)?;
    let iv_90 = surf.volatility(short_expiry, f1, 0.90 * f1)?;
    let iv_110 = surf.volatility(short_expiry, f1, 1.10 * f1)?;
    Ok(EquityVolRelativeValueReport {
        short_atm_vol: short_atm,
        long_atm_vol: long_atm,
        term_slope: long_atm - short_atm,
        put_call_skew_90_110: iv_90 - iv_110,
        variance_risk_premium: short_atm * short_atm - realised_volatility * realised_volatility,
    })
}

/// Output of [`evaluate_dispersion_trade`] (`EQ07`).
#[derive(Debug, Clone, PartialEq)]
pub struct DispersionTradeReport {
    /// Implied pairwise uniform correlation $\rho_{\mathrm{imp}} = \frac{\sigma_{\mathrm{idx}}^2 - \sum_i w_i^2 \sigma_i^2}{\sum_{i \neq j} w_i w_j \sigma_i \sigma_j}$.
    pub implied_correlation: f64,
    /// Weighted average single-stock variance $\sum_i w_i \sigma_i^2$.
    pub weighted_constituent_variance: f64,
    /// Index variance $\sigma_{\mathrm{idx}}^2$.
    pub index_variance: f64,
    /// Variance dispersion spread $\sum_i w_i \sigma_i^2 - \sigma_{\mathrm{idx}}^2$.
    pub variance_dispersion_spread: f64,
    /// Constituent variance notionals $N_{\mathrm{var}, i} = w_i \cdot \frac{N_{\mathrm{vega, idx}}}{2 \sigma_i}$ for a vega-flat dispersion leg.
    pub vega_neutral_constituent_var_notionals: Vec<f64>,
    /// Index variance notional $N_{\mathrm{var, idx}} = \frac{N_{\mathrm{vega, idx}}}{2 \sigma_{\mathrm{idx}}}$.
    pub index_var_notional: f64,
}

/// Evaluates an index vs single-stock variance dispersion package (`EQ07`).
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] if weights (< 2 names) do not sum to `1.0` or volatilities `<= 0`.
pub fn evaluate_dispersion_trade(
    weights: &[f64],
    constituent_vol_strikes: &[f64],
    index_vol_strike: f64,
    index_vega_notional: f64,
) -> Result<DispersionTradeReport> {
    let n = weights.len();
    if n < 2
        || constituent_vol_strikes.len() != n
        || !index_vol_strike.is_finite()
        || index_vol_strike <= 0.0
        || !index_vega_notional.is_finite()
        || index_vega_notional <= 0.0
    {
        return Err(Error::InvalidSpecification(
            "evaluate_dispersion_trade requires >= 2 constituents and positive vol strikes/notional"
                .into(),
        ));
    }
    let mut w_sum = 0.0_f64;
    let mut diag_var = 0.0_f64;
    let mut weighted_var = 0.0_f64;
    let mut vega_var_nots = Vec::with_capacity(n);

    for (&w, &sig) in weights.iter().zip(constituent_vol_strikes) {
        if !w.is_finite() || w <= 0.0 || !sig.is_finite() || sig <= 0.0 {
            return Err(Error::InvalidSpecification(
                "constituent weights and vol strikes must be strictly positive".into(),
            ));
        }
        w_sum += w;
        diag_var += (w * sig) * (w * sig);
        weighted_var += w * sig * sig;
        vega_var_nots.push(w * index_vega_notional / (2.0 * sig));
    }
    if (w_sum - 1.0).abs() > 1e-5 {
        return Err(Error::InvalidSpecification(format!(
            "dispersion constituent weights sum to {w_sum}, expected 1.0"
        )));
    }
    let mut cross_sum = 0.0_f64;
    for i in 0..n {
        for j in 0..n {
            if i != j {
                cross_sum += weights[i]
                    * weights[j]
                    * constituent_vol_strikes[i]
                    * constituent_vol_strikes[j];
            }
        }
    }
    let idx_var = index_vol_strike * index_vol_strike;
    let implied_correlation = (idx_var - diag_var) / cross_sum.max(1e-12);
    Ok(DispersionTradeReport {
        implied_correlation,
        weighted_constituent_variance: weighted_var,
        index_variance: idx_var,
        variance_dispersion_spread: weighted_var - idx_var,
        vega_neutral_constituent_var_notionals: vega_var_nots,
        index_var_notional: index_vega_notional / (2.0 * index_vol_strike),
    })
}

/// Liquid listed hedge instrument in an equity hedge set (`EQ07` / `AN07`).
#[derive(Debug, Clone)]
pub struct ListedEquityHedgeLeg {
    /// Human-readable label (`"FUT"`, `"ATM_CALL"`, `"OTM_PUT_95"`).
    pub label: String,
    /// Unit contract PV.
    pub unit_pv: f64,
    /// Cash delta per contract (`dV / dS * S_0` per 1% or `dV / dS` per point; here `dV / dS` per index point).
    pub delta_per_point: f64,
    /// Black-76 vega per `1.0` decimal vol (`0.01 * vega` per vol point).
    pub vega_per_vol_point: f64,
}

/// Builds a liquid 3-instrument listed hedge set (front [`crate::IndexFuture`] + ATM Call + `95%` OTM Put
/// [`crate::ListedIndexOption`]s) with unit delta and vega sensitivities (`EQ07`).
///
/// # Errors
///
/// Propagates contract, forward, or surface lookup errors.
pub fn build_equity_listed_hedge_set(
    future_contract_id: &ConventionId,
    option_contract_id: &ConventionId,
    expiry: Date,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<Vec<ListedEquityHedgeLeg>> {
    let fut_spec = listed_future_contract(&context.reference_data, future_contract_id)?;
    let opt_spec = listed_option_contract(&context.reference_data, option_contract_id)?;
    let surf = equity_vol_surface(market, option_contract_id)?;
    let spot = equity_spot(market, &fut_spec.underlying)?;
    let fwd = equity_forward_price(market, context, &fut_spec.underlying, expiry)?;
    let df = market
        .discount(opt_spec.currency, opt_spec.currency)?
        .value(expiry)?;
    let t_mat =
        DayCount::Act365F.year_fraction(context.valuation, expiry, DayCountContext::default())?;

    let d_fwd_ds = fwd / spot;
    let fut_leg = ListedEquityHedgeLeg {
        label: format!("{future_contract_id}:{expiry}"),
        unit_pv: 0.0,
        delta_per_point: fut_spec.multiplier * d_fwd_ds,
        vega_per_vol_point: 0.0,
    };

    let mut legs = vec![fut_leg];
    for (lbl, k_mult, opt_type) in [
        ("ATM_CALL", 1.00, OptionType::Call),
        ("OTM_PUT_95", 0.95, OptionType::Put),
    ] {
        let k = fwd * k_mult;
        let iv = surf.volatility(expiry, fwd, k)?;
        let pv = black_price(fwd, k, df, iv, t_mat, opt_type)? * opt_spec.multiplier;
        let vega = forward_option_vega(VolatilityModel::Black76, fwd, k, df, iv, t_mat)?
            * opt_spec.multiplier
            * 0.01;
        let std = (iv * t_mat.sqrt()).max(1e-8);
        let d1 = ((fwd / k).ln() + 0.5 * std * std) / std;
        let bs_delta_fwd = match opt_type {
            OptionType::Call => df * d1.normal_cdf(),
            OptionType::Put => df * (d1.normal_cdf() - 1.0),
        };
        legs.push(ListedEquityHedgeLeg {
            label: lbl.into(),
            unit_pv: pv,
            delta_per_point: opt_spec.multiplier * bs_delta_fwd * d_fwd_ds,
            vega_per_vol_point: vega,
        });
    }
    Ok(legs)
}
