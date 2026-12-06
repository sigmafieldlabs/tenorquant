//! E-trading incremental swap-book repricing, inventory-skewed electronic swap quoting
//! (Avellaneda & Stoikov 2008), and `BCBS 279 SA-CCR` regulatory attributes for rates products (`RT09`).

use tenorquant_core::{Currency, Date, DayCount, DayCountContext, Real};
use tenorquant_data::IndexId;
use tenorquant_market::{Error, Market, MarketContext, Result};
use tenorquant_pricing::{SaCcrAssetClass, SaCcrDecomposable, SaCcrTradeAttributes};

use crate::{CapFloor, CapFloorKind, Fra, Ois, Swaption, forecast_curve};

#[derive(Debug, Clone, Copy)]
struct CompiledFixedFlow {
    pay_idx: usize,
    signed_amount: f64,
}

#[derive(Debug, Clone, Copy)]
struct CompiledFloatPeriod {
    start_idx: usize,
    end_idx: usize,
    pay_idx: usize,
    signed_notional: f64,
    spread_amount: f64,
}

/// Pre-compiled, allocation-free incremental e-trading swap-book repricer (`RT09`).
///
/// Compiles a homogeneous single-currency `Ois` swap book once against [`MarketContext`] schedules,
/// deduplicating all accrual-start, accrual-end, and payment dates into a compact date table of
/// length $U \ll \sum_i N_i$. On each streaming curve tick, [`Self::reprice`] queries discount and
/// forecast curves only once per unique date (`O(U)`), matching full `Ois::price` valuation on
/// unseasoned forward-starting / spot-starting single-curve or dual-curve swaps with zero schedule
/// or calendar allocation overhead.
#[derive(Debug, Clone)]
pub struct CachedSwapBookRepricer {
    currency: Currency,
    index: IndexId,
    unique_dates: Vec<Date>,
    fixed_flows: Vec<CompiledFixedFlow>,
    float_periods: Vec<CompiledFloatPeriod>,
}

impl CachedSwapBookRepricer {
    /// Pre-compiles `(quantity, Ois)` positions (sharing a common currency and forecast index, with
    /// future accrual start dates `>= context.valuation`) into flat cashflow/date tables.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `positions` is empty, currencies/indices differ,
    /// or any period has seasoned (`accrual_start < context.valuation`).
    pub fn compile(positions: &[(f64, Ois)], context: &MarketContext) -> Result<Self> {
        let Some((_, first)) = positions.first() else {
            return Err(Error::InvalidSpecification(
                "CachedSwapBookRepricer requires at least one Ois position".into(),
            ));
        };
        let currency = first.fixed.currency;
        let index = first.floating.index.clone();
        let mut raw_dates = Vec::new();
        let mut raw_fixed = Vec::new();
        let mut raw_float = Vec::new();

        for (qty, ois) in positions {
            if ois.fixed.currency != currency || ois.floating.index != index {
                return Err(Error::InvalidSpecification(
                    "CachedSwapBookRepricer requires uniform currency and floating index".into(),
                ));
            }
            let fixed_sign = if ois.pay_fixed { -1.0 } else { 1.0 } * *qty;
            let float_sign = -fixed_sign;

            let f_sched = context.reference_data.make_schedule(&ois.fixed.schedule)?;
            let dc_f = DayCountContext {
                schedule: Some(&f_sched),
                calendar: None,
            };
            for p in f_sched.periods() {
                if p.payment <= context.valuation {
                    continue;
                }
                let yf = ois
                    .fixed
                    .day_count
                    .year_fraction(p.accrual_start, p.accrual_end, dc_f)?;
                let ntl = ois.fixed.notional_on(p.accrual_start);
                raw_dates.push(p.payment);
                raw_fixed.push((p.payment, fixed_sign * ntl * ois.fixed.fixed_rate * yf));
            }

            let fl_sched = context
                .reference_data
                .make_schedule(&ois.floating.schedule)?;
            let dc_fl = DayCountContext {
                schedule: Some(&fl_sched),
                calendar: None,
            };
            for p in fl_sched.periods() {
                if p.payment <= context.valuation {
                    continue;
                }
                if p.accrual_start < context.valuation {
                    return Err(Error::InvalidSpecification(
                        "CachedSwapBookRepricer requires unseasoned periods (accrual_start >= valuation)"
                            .into(),
                    ));
                }
                let yf =
                    ois.floating
                        .day_count
                        .year_fraction(p.accrual_start, p.accrual_end, dc_fl)?;
                let ntl = ois.floating.notional_on(p.accrual_start);
                raw_dates.push(p.accrual_start);
                raw_dates.push(p.accrual_end);
                raw_dates.push(p.payment);
                raw_float.push((
                    p.accrual_start,
                    p.accrual_end,
                    p.payment,
                    float_sign * ntl,
                    float_sign * ntl * ois.floating.spread * yf,
                ));
            }
        }

        raw_dates.sort();
        raw_dates.dedup();

        let idx_of = |d: Date| -> Result<usize> {
            raw_dates
                .binary_search(&d)
                .map_err(|_| Error::InvalidSpecification("missing compiled date".into()))
        };

        let mut fixed_flows = Vec::with_capacity(raw_fixed.len());
        for (pay_d, amt) in raw_fixed {
            fixed_flows.push(CompiledFixedFlow {
                pay_idx: idx_of(pay_d)?,
                signed_amount: amt,
            });
        }

        let mut float_periods = Vec::with_capacity(raw_float.len());
        for (s_d, e_d, p_d, s_ntl, sp_amt) in raw_float {
            float_periods.push(CompiledFloatPeriod {
                start_idx: idx_of(s_d)?,
                end_idx: idx_of(e_d)?,
                pay_idx: idx_of(p_d)?,
                signed_notional: s_ntl,
                spread_amount: sp_amt,
            });
        }

        Ok(Self {
            currency,
            index,
            unique_dates: raw_dates,
            fixed_flows,
            float_periods,
        })
    }

    /// Number of deduplicated curve-evaluation dates across the compiled book.
    pub fn unique_date_count(&self) -> usize {
        self.unique_dates.len()
    }

    /// Reprices the entire swap book in `T: Real` with `O(unique_dates)` curve lookups.
    ///
    /// # Errors
    ///
    /// Propagates discount or forecast curve lookup errors.
    pub fn reprice<T: Real>(&self, market: &Market<T>) -> Result<T> {
        let disc = market.discount(self.currency, self.currency)?;
        let fcast = forecast_curve(market, &self.index)?;

        let mut disc_dfs = Vec::with_capacity(self.unique_dates.len());
        let mut fcast_dfs = Vec::with_capacity(self.unique_dates.len());
        for &d in &self.unique_dates {
            disc_dfs.push(disc.value(d)?);
            fcast_dfs.push(fcast.value(d)?);
        }

        let mut pv = T::from_f64(0.0);
        for f in &self.fixed_flows {
            pv = pv + disc_dfs[f.pay_idx].clone() * T::from_f64(f.signed_amount);
        }
        for fl in &self.float_periods {
            let growth =
                fcast_dfs[fl.start_idx].clone() / fcast_dfs[fl.end_idx].clone() - T::from_f64(1.0);
            let coupon = growth * T::from_f64(fl.signed_notional) + T::from_f64(fl.spread_amount);
            pv = pv + coupon * disc_dfs[fl.pay_idx].clone();
        }
        Ok(pv)
    }
}

/// Inventory-skewed two-way electronic swap quote (Avellaneda & Stoikov 2008) (`RT09` / `AN07`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElectronicSwapQuote {
    /// Mid-market par swap rate (decimal).
    pub mid_par_rate: f64,
    /// Inventory-adjusted reservation par rate (decimal).
    pub reservation_par_rate: f64,
    /// Client pay-fixed / dealer receive-fixed rate (`offer`, decimal).
    pub offer_par_rate: f64,
    /// Client receive-fixed / dealer pay-fixed rate (`bid`, decimal).
    pub bid_par_rate: f64,
    /// Reservation skew `(reservation - mid) * 1e4` in basis points.
    pub skew_bp: f64,
    /// Full bid-offer width `(offer - bid) * 1e4` in basis points.
    pub bid_offer_width_bp: f64,
}

/// Parameters governing Avellaneda–Stoikov electronic swap quoting (`RT09`).
#[derive(Debug, Clone, Copy)]
pub struct ElectronicSwapQuoteSpec {
    /// Current desk parallel DV01 inventory in currency per `+1bp` (`> 0` means desk loses when rates rise, i.e. net receive-fixed!).
    pub current_inventory_dv01: f64,
    /// Hard absolute DV01 risk limit (`> 0`).
    pub max_inventory_dv01: f64,
    /// Risk-aversion parameter $\gamma > 0$ (`1 / currency`).
    pub risk_aversion_gamma: f64,
    /// Daily par-rate normal volatility in basis points (`> 0`, e.g. `6.5` bp/day).
    pub daily_rate_vol_bp: f64,
    /// Holding horizon in trading days (`> 0`, e.g. `0.25` days).
    pub horizon_days: f64,
    /// Minimum baseline half-spread in basis points (`>= 0`, e.g. `0.25` bp).
    pub base_half_spread_bp: f64,
}

/// Computes an inventory-skewed electronic two-way par `Ois` quote (`RT09`).
///
/// Convention: when `current_inventory_dv01 < 0` (desk is net pay-fixed -> profits when rates rise,
/// loses when rates fall) vs `> 0` (net receive-fixed -> loses when rates rise):
/// - If `current_inventory_dv01 < 0` (wait: let's follow standard rates desk `DV01 = PV(+1bp) - PV(0)`:
///   for a receive-fixed swap, `PV(+1bp) - PV(0) < 0`; for a pay-fixed swap, `PV(+1bp) - PV(0) > 0`!).
/// - When `current_inventory_dv01 < 0` (desk is already long duration / receive-fixed), the desk
///   skews BOTH `bid` and `offer` **upward** in rate (`reservation > mid`) to encourage clients to
///   receive fixed (so desk pays fixed) and discourage clients from paying fixed!
///
/// # Errors
///
/// Returns an error if `current_inventory_dv01.abs() > max_inventory_dv01` or inputs are invalid.
pub fn quote_ois_electronic(
    ois: &Ois,
    market: &Market<f64>,
    context: &MarketContext,
    spec: &ElectronicSwapQuoteSpec,
) -> Result<ElectronicSwapQuote> {
    if spec.max_inventory_dv01 <= 0.0
        || spec.risk_aversion_gamma < 0.0
        || spec.daily_rate_vol_bp <= 0.0
        || spec.horizon_days <= 0.0
        || spec.base_half_spread_bp < 0.0
    {
        return Err(Error::InvalidSpecification(
            "invalid ElectronicSwapQuoteSpec parameters".into(),
        ));
    }
    if spec.current_inventory_dv01.abs() > spec.max_inventory_dv01 {
        return Err(Error::InvalidSpecification(format!(
            "inventory DV01 {:.1} breaches hard limit {:.1}",
            spec.current_inventory_dv01, spec.max_inventory_dv01
        )));
    }
    let mid = ois.par_rate(market, context)?;
    let var_bp2 = spec.daily_rate_vol_bp * spec.daily_rate_vol_bp * spec.horizon_days;
    // Negative DV01 (net receive-fixed) -> positive rate skew (+bp) to attract client receivers!
    let skew_bp = -spec.risk_aversion_gamma * spec.current_inventory_dv01 * var_bp2;
    let util_ratio = (spec.current_inventory_dv01.abs() / spec.max_inventory_dv01).clamp(0.0, 1.0);
    let half_spread_bp = spec.base_half_spread_bp * (1.0 + 0.5 * util_ratio * util_ratio);

    let reservation = mid + skew_bp * 1e-4;
    let bid = reservation - half_spread_bp * 1e-4;
    let offer = reservation + half_spread_bp * 1e-4;

    Ok(ElectronicSwapQuote {
        mid_par_rate: mid,
        reservation_par_rate: reservation,
        offer_par_rate: offer,
        bid_par_rate: bid,
        skew_bp,
        bid_offer_width_bp: 2.0 * half_spread_bp,
    })
}

impl SaCcrDecomposable for Ois {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let dc = DayCount::Act365F;
        let val = context.valuation;
        let s_years = dc
            .year_fraction(
                val,
                self.fixed.schedule.effective_date.max(val),
                DayCountContext::default(),
            )?
            .max(0.0);
        let e_years = dc
            .year_fraction(
                val,
                self.fixed.schedule.termination_date,
                DayCountContext::default(),
            )?
            .max(s_years + 10.0 / 250.0);
        let sign = if self.pay_fixed { 1.0 } else { -1.0 };
        let mtm = *self.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::InterestRate,
            hedging_set: self.fixed.currency.code().to_owned(),
            entity_or_subtype: String::new(),
            credit_quality: None,
            notional: self.fixed.notional,
            supervisory_delta: sign,
            start_years: s_years,
            end_years: e_years,
            maturity_years: e_years,
            current_mtm: mtm,
        })
    }
}

impl SaCcrDecomposable for Fra {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let dc = DayCount::Act365F;
        let val = context.valuation;
        let s_years = dc
            .year_fraction(val, self.accrual_start.max(val), DayCountContext::default())?
            .max(0.0);
        let e_years = dc
            .year_fraction(val, self.accrual_end, DayCountContext::default())?
            .max(s_years + 10.0 / 250.0);
        let mtm = *self.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::InterestRate,
            hedging_set: self.currency.code().to_owned(),
            entity_or_subtype: String::new(),
            credit_quality: None,
            notional: self.notional.abs(),
            supervisory_delta: self.notional.signum(),
            start_years: s_years,
            end_years: e_years,
            maturity_years: s_years.max(10.0 / 250.0),
            current_mtm: mtm,
        })
    }
}

impl SaCcrDecomposable for Swaption {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let dc = DayCount::Act365F;
        let val = context.valuation;
        let exp_y = dc
            .year_fraction(val, self.exercise_date, DayCountContext::default())?
            .max(10.0 / 250.0);
        let s_years = dc
            .year_fraction(
                val,
                self.underlying.fixed.schedule.effective_date.max(val),
                DayCountContext::default(),
            )?
            .max(0.0);
        let e_years = dc
            .year_fraction(
                val,
                self.underlying.fixed.schedule.termination_date,
                DayCountContext::default(),
            )?
            .max(s_years + 10.0 / 250.0);
        let v = self.valuation(market, context)?;
        // BCBS 279 Table 2 supervisory IR lognormal option volatility = 50% (shifted by 1% for low/zero rates)
        let shift = 0.01_f64;
        let sig_sup = 0.50_f64;
        let sd = sig_sup * exp_y.sqrt();
        let f_s = (v.forward_rate + shift).max(1e-6);
        let k_s = (v.strike_rate + shift).max(1e-6);
        let d1 = ((f_s / k_s).ln() + 0.5 * sd * sd) / sd;
        let raw_delta = if self.underlying.pay_fixed {
            d1.normal_cdf()
        } else {
            -(-d1).normal_cdf()
        };
        let long_sign = if self.long { 1.0 } else { -1.0 };
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::InterestRate,
            hedging_set: self.underlying.fixed.currency.code().to_owned(),
            entity_or_subtype: String::new(),
            credit_quality: None,
            notional: self.underlying.fixed.notional,
            supervisory_delta: long_sign * raw_delta,
            start_years: s_years,
            end_years: e_years,
            maturity_years: exp_y,
            current_mtm: v.pv,
        })
    }
}

impl SaCcrDecomposable for CapFloor {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let dc = DayCount::Act365F;
        let val = context.valuation;
        let s_years = dc
            .year_fraction(
                val,
                self.schedule.effective_date.max(val),
                DayCountContext::default(),
            )?
            .max(0.0);
        let e_years = dc
            .year_fraction(
                val,
                self.schedule.termination_date,
                DayCountContext::default(),
            )?
            .max(s_years + 10.0 / 250.0);
        let sign = match self.kind {
            CapFloorKind::Cap { .. } | CapFloorKind::Collar { .. } => 0.5,
            CapFloorKind::Floor { .. } => -0.5,
        } * if self.long { 1.0 } else { -1.0 };
        let mtm = *self.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::InterestRate,
            hedging_set: self.currency.code().to_owned(),
            entity_or_subtype: String::new(),
            credit_quality: None,
            notional: self.notional,
            supervisory_delta: sign,
            start_years: s_years,
            end_years: e_years,
            maturity_years: e_years,
            current_mtm: mtm,
        })
    }
}
