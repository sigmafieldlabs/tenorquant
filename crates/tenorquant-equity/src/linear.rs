//! OTC equity forwards, listed futures, Price/Total-Return equity swaps (`TRS`), and dividend swaps
//! across single stocks and equity indices (`EQ03` + `AN04` `SaCcrDecomposable`).

use tenorquant_core::{Currency, Date, DayCount, DayCountContext, Real};
use tenorquant_data::{ConventionId, IndexId, Measure, QuoteKey};
use tenorquant_market::{
    CalibrationInstrument, CurveId, Error, Market, MarketContext, MarketObjectId, Result,
};
use tenorquant_pricing::{
    Priceable, PricingResult, SaCcrAssetClass, SaCcrDecomposable, SaCcrTradeAttributes,
};

use crate::{
    DividendStoreKind, EQUITY_DIVIDENDS_ID, equity_forward_price, equity_spot,
    equity_underlying_currency_and_calendar, listed_future_contract, single_stock,
};

fn year_frac_365(start: Date, end: Date) -> Result<f64> {
    Ok(DayCount::Act365F.year_fraction(start, end, DayCountContext::default())?)
}

/// An OTC cash-settled equity-index forward contract (`EQ03`).
#[derive(Debug, Clone)]
pub struct IndexForward {
    /// Underlying equity index.
    pub index: IndexId,
    /// Settlement currency.
    pub currency: Currency,
    /// Positive currency multiplier per index point (`1.0` per unit index or contract multiplier).
    pub multiplier: f64,
    /// Contracted forward strike in index points.
    pub strike: f64,
    /// Forward fixing / expiry date.
    pub expiry: Date,
    /// Cash settlement date (`>= expiry`).
    pub settlement: Date,
    /// `true` for long forward (`F - K`), `false` for short forward (`K - F`).
    pub long: bool,
    /// Calibration quote key (`Measure::Price`).
    pub quote_key: QuoteKey,
}

impl IndexForward {
    fn validate(&self, context: &MarketContext) -> Result<()> {
        if !self.multiplier.is_finite()
            || self.multiplier <= 0.0
            || !self.strike.is_finite()
            || self.strike < 0.0
            || self.settlement < self.expiry
            || self.expiry < context.valuation
        {
            return Err(Error::InvalidSpecification(
                "IndexForward multiplier, strike, or dates are invalid".into(),
            ));
        }
        let (und_currency, _, _) =
            equity_underlying_currency_and_calendar(&context.reference_data, &self.index)?;
        if und_currency != self.currency {
            return Err(Error::InvalidSpecification(format!(
                "IndexForward currency {} does not match {} currency {}",
                self.currency, self.index, und_currency
            )));
        }
        Ok(())
    }

    /// Returns the fair forward index level `F(0, expiry)`.
    ///
    /// # Errors
    ///
    /// Propagates validation, spot, dividend, borrow, or discount-curve errors.
    pub fn fair_forward<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.validate(context)?;
        equity_forward_price(market, context, &self.index, self.expiry)
    }

    /// Prices the OTC index forward (`sign * multiplier * (F(expiry) - strike) * DF(settlement)`).
    ///
    /// # Errors
    ///
    /// Propagates validation or curve errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let fair = self.fair_forward(market, context)?;
        let df = market
            .discount(self.currency, self.currency)?
            .value(self.settlement)?;
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(PricingResult::new(
            T::from_f64(sign * self.multiplier) * (fair - T::from_f64(self.strike)) * df,
        ))
    }
}

impl Priceable for IndexForward {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        IndexForward::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for IndexForward {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        if self.quote_key.measure != Measure::Price {
            return Err(Error::InvalidSpecification(
                "IndexForward calibration requires Measure::Price".into(),
            ));
        }
        self.fair_forward(market, context)
    }
}

impl SaCcrDecomposable for IndexForward {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let spot = equity_spot(market, &self.index)?;
        let mtm = *self.price(market, context)?.pv();
        let mat = year_frac_365(context.valuation, self.expiry)?.max(10.0 / 250.0);
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::EquityIndex,
            hedging_set: "EQUITY".into(),
            entity_or_subtype: self.index.to_string(),
            credit_quality: None,
            notional: self.multiplier * spot,
            supervisory_delta: if self.long { 1.0 } else { -1.0 },
            start_years: 0.0,
            end_years: mat,
            maturity_years: mat,
            current_mtm: mtm,
        })
    }
}

/// Exchange-listed equity-index futures position (`EQ03`, e.g. `CME.ES.FUT`, `HKEX.HSI.FUT`).
#[derive(Debug, Clone)]
pub struct IndexFuture {
    /// Listed futures contract convention ID in [`ReferenceData`](tenorquant_data::ReferenceData).
    pub contract_id: ConventionId,
    /// Contract expiry date.
    pub expiry: Date,
    /// Trade / entry futures price in index points.
    pub quoted_price: f64,
    /// Number of contracts (`> 0.0`).
    pub contracts: f64,
    /// `true` for long futures, `false` for short futures.
    pub long: bool,
    /// Calibration quote key (`Measure::Price`).
    pub quote_key: QuoteKey,
}

impl IndexFuture {
    /// Returns the model fair futures price in index points at `self.expiry`.
    ///
    /// # Errors
    ///
    /// Propagates contract lookup or forward-curve errors.
    pub fn fair_price<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        if !self.contracts.is_finite()
            || self.contracts <= 0.0
            || !self.quoted_price.is_finite()
            || self.quoted_price <= 0.0
            || self.expiry < context.valuation
        {
            return Err(Error::InvalidSpecification(
                "IndexFuture contracts, quoted_price, or expiry is invalid".into(),
            ));
        }
        let spec = listed_future_contract(&context.reference_data, &self.contract_id)?;
        spec.validate()?;
        equity_forward_price(market, context, &spec.underlying, self.expiry)
    }

    /// Returns mark-to-market futures value `sign * contracts * multiplier * (fair_price - quoted_price)`.
    ///
    /// # Errors
    ///
    /// Propagates contract lookup or forward-curve errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let spec = listed_future_contract(&context.reference_data, &self.contract_id)?;
        let fair = self.fair_price(market, context)?;
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(PricingResult::new(
            T::from_f64(sign * self.contracts * spec.multiplier)
                * (fair - T::from_f64(self.quoted_price)),
        ))
    }
}

impl Priceable for IndexFuture {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        IndexFuture::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for IndexFuture {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        if self.quote_key.measure != Measure::Price {
            return Err(Error::InvalidSpecification(
                "IndexFuture calibration requires Measure::Price".into(),
            ));
        }
        self.fair_price(market, context)
    }
}

impl SaCcrDecomposable for IndexFuture {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let spec = listed_future_contract(&context.reference_data, &self.contract_id)?;
        let spot = equity_spot(market, &spec.underlying)?;
        let mtm = *self.price(market, context)?.pv();
        let mat = year_frac_365(context.valuation, self.expiry)?.max(10.0 / 250.0);
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::EquityIndex,
            hedging_set: "EQUITY".into(),
            entity_or_subtype: spec.underlying.to_string(),
            credit_quality: None,
            notional: self.contracts * spec.multiplier * spot,
            supervisory_delta: if self.long { 1.0 } else { -1.0 },
            start_years: 0.0,
            end_years: mat,
            maturity_years: mat,
            current_mtm: mtm,
        })
    }
}

/// Single-stock forward contract (`EQ02` / `EQ03`, cash or physical share settlement).
#[derive(Debug, Clone)]
pub struct SingleStockForward {
    /// Registered single-stock identifier (`AAPL`, `0700.HK`).
    pub stock: IndexId,
    /// Share count (`> 0`).
    pub shares: f64,
    /// Contracted forward price per share.
    pub strike: f64,
    /// Expiry / forward determination date.
    pub expiry: Date,
    /// Cash or physical share delivery date (`>= expiry`).
    pub settlement: Date,
    /// `true` for long forward (`F - K`), `false` for short forward (`K - F`).
    pub long: bool,
    /// Calibration quote key (`Measure::Price`).
    pub quote_key: QuoteKey,
}

impl SingleStockForward {
    /// Arbitrage-free forward share price `F(0, expiry)` accounting for discrete cash/proportional
    /// ex-dividends and stock-borrow/repo cost (`EQ02`).
    ///
    /// # Errors
    ///
    /// Propagates validation, reference-data, or curve errors.
    pub fn fair_forward<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        if !self.shares.is_finite()
            || self.shares <= 0.0
            || !self.strike.is_finite()
            || self.strike < 0.0
            || self.settlement < self.expiry
            || self.expiry < context.valuation
        {
            return Err(Error::InvalidSpecification(
                "SingleStockForward shares, strike, or dates are invalid".into(),
            ));
        }
        let _ = single_stock(&context.reference_data, &self.stock)?;
        equity_forward_price(market, context, &self.stock, self.expiry)
    }

    /// Present value of the single-stock forward (`sign * shares * (F(expiry) - K) * DF(settlement)`).
    ///
    /// # Errors
    ///
    /// Propagates forward or discount-curve errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let stk = single_stock(&context.reference_data, &self.stock)?;
        let fair = self.fair_forward(market, context)?;
        let df = market
            .discount(stk.currency, stk.currency)?
            .value(self.settlement)?;
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(PricingResult::new(
            T::from_f64(sign * self.shares) * (fair - T::from_f64(self.strike)) * df,
        ))
    }
}

impl Priceable for SingleStockForward {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        SingleStockForward::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for SingleStockForward {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        if self.quote_key.measure != Measure::Price {
            return Err(Error::InvalidSpecification(
                "SingleStockForward calibration requires Measure::Price".into(),
            ));
        }
        self.fair_forward(market, context)
    }
}

impl SaCcrDecomposable for SingleStockForward {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let spot = equity_spot(market, &self.stock)?;
        let mtm = *self.price(market, context)?.pv();
        let mat = year_frac_365(context.valuation, self.expiry)?.max(10.0 / 250.0);
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::EquitySingleName,
            hedging_set: "EQUITY".into(),
            entity_or_subtype: self.stock.to_string(),
            credit_quality: None,
            notional: self.shares * spot,
            supervisory_delta: if self.long { 1.0 } else { -1.0 },
            start_years: 0.0,
            end_years: mat,
            maturity_years: mat,
            current_mtm: mtm,
        })
    }
}

/// Listed single-stock futures (`SSF`) contract (`EQ03`, futures-style daily margining).
#[derive(Debug, Clone)]
pub struct SingleStockFuture {
    /// Registered single-stock identifier.
    pub stock: IndexId,
    /// Shares per futures contract (`100.0` standard).
    pub lot_size: f64,
    /// Number of contracts (`> 0`).
    pub contracts: f64,
    /// Quoted entry futures price per share.
    pub quoted_price: f64,
    /// Expiry date.
    pub expiry: Date,
    /// `true` for long futures, `false` for short futures.
    pub long: bool,
}

impl SingleStockFuture {
    /// Model fair futures price per share `F(0, expiry)`.
    ///
    /// # Errors
    ///
    /// Propagates stock lookup or forward errors.
    pub fn fair_price<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        if !self.lot_size.is_finite()
            || self.lot_size <= 0.0
            || !self.contracts.is_finite()
            || self.contracts <= 0.0
            || !self.quoted_price.is_finite()
            || self.quoted_price <= 0.0
            || self.expiry < context.valuation
        {
            return Err(Error::InvalidSpecification(
                "SingleStockFuture lot_size, contracts, quoted_price, or expiry invalid".into(),
            ));
        }
        let _ = single_stock(&context.reference_data, &self.stock)?;
        equity_forward_price(market, context, &self.stock, self.expiry)
    }
}

impl Priceable for SingleStockFuture {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let fair = self.fair_price(market, context)?;
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(PricingResult::new(
            T::from_f64(sign * self.contracts * self.lot_size)
                * (fair - T::from_f64(self.quoted_price)),
        ))
    }
}

impl SaCcrDecomposable for SingleStockFuture {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let spot = equity_spot(market, &self.stock)?;
        let mtm = *self.price(market, context)?.pv();
        let mat = year_frac_365(context.valuation, self.expiry)?.max(10.0 / 250.0);
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::EquitySingleName,
            hedging_set: "EQUITY".into(),
            entity_or_subtype: self.stock.to_string(),
            credit_quality: None,
            notional: self.contracts * self.lot_size * spot,
            supervisory_delta: if self.long { 1.0 } else { -1.0 },
            start_years: 0.0,
            end_years: mat,
            maturity_years: mat,
            current_mtm: mtm,
        })
    }
}

/// Price-return vs Total-return leg convention on an [`EquitySwap`] (`EQ03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EquityReturnKind {
    /// Pays clean price appreciation `(S(t_k) - S(t_{k-1})) * shares` only.
    PriceReturn,
    /// Pays price appreciation plus `dividend_pass_through` (`1.0` = 100%) of dividends in `(t_{k-1}, t_k]`.
    TotalReturn {
        /// Net dividend pass-through ratio in `[0, 1]` (`1.0` gross, `0.85` 85% net-of-withholding).
        dividend_pass_through_bps: u32,
    },
}

/// Single reset/settlement period of an [`EquitySwap`] (`EQ03`).
#[derive(Debug, Clone, PartialEq)]
pub struct EquitySwapPeriod {
    /// Equity valuation start date $t_{k-1}$.
    pub start: Date,
    /// Equity valuation end date $t_k > t_{k-1}$.
    pub end: Date,
    /// Cash settlement date (`>= end`).
    pub payment: Date,
    /// Funding-leg accrual year fraction (`Act/360` or `Act/365F`).
    pub funding_accrual: f64,
    /// Optional known historical reset level $S(t_{k-1})$ when `start <= valuation`.
    pub initial_reset_price: Option<f64>,
}

/// Resettable Price-Return or Total-Return Equity Swap (`TRS`, `EQ03`).
///
/// Exchanges periodic equity return on `shares` of `underlying` against a floating funding leg
/// (`forecast_curve` + `funding_spread`) on resettable notional `shares * S(t_{k-1})`.
#[derive(Debug, Clone)]
pub struct EquitySwap {
    /// Underlying single stock or equity index.
    pub underlying: IndexId,
    /// Number of shares or index units (`> 0`).
    pub shares: f64,
    /// Price-return vs Total-return leg definition.
    pub return_kind: EquityReturnKind,
    /// Floating funding forecast curve ID (e.g. `"USD.SOFR"`).
    pub forecast_curve: CurveId,
    /// Fixed spread (decimal, e.g. `0.0025` = `+25bp`) added to the floating funding rate.
    pub funding_spread: f64,
    /// `true` = receive equity return & pay funding; `false` = pay equity return & receive funding.
    pub receive_equity: bool,
    /// Ordered reset periods.
    pub periods: Vec<EquitySwapPeriod>,
}

impl EquitySwap {
    fn leg_components<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<(T, T, T)> {
        if !self.shares.is_finite() || self.shares <= 0.0 || self.periods.is_empty() {
            return Err(Error::InvalidSpecification(
                "EquitySwap requires shares > 0 and non-empty periods".into(),
            ));
        }
        let (ccy, _, _) =
            equity_underlying_currency_and_calendar(&context.reference_data, &self.underlying)?;
        let disc = market.discount(ccy, ccy)?;
        let fcast = market.curve(&self.forecast_curve)?;
        let div_store = market
            .get::<DividendStoreKind>(&MarketObjectId::new(EQUITY_DIVIDENDS_ID)?)
            .ok();

        let mut eq_pv = T::from_f64(0.0);
        let mut float_base_pv = T::from_f64(0.0);
        let mut spread_annuity = T::from_f64(0.0);

        for p in &self.periods {
            if p.end <= p.start || p.payment < p.end || p.funding_accrual <= 0.0 {
                return Err(Error::InvalidSpecification(
                    "invalid EquitySwapPeriod dates or accrual".into(),
                ));
            }
            if p.payment <= context.valuation {
                continue;
            }
            let s_start = if p.start <= context.valuation {
                match p.initial_reset_price {
                    Some(px) if px.is_finite() && px > 0.0 => T::from_f64(px),
                    _ => {
                        if let Some(fx) = market.fixings().get(&self.underlying, p.start) {
                            T::from_f64(fx.value)
                        } else if p.start == context.valuation {
                            equity_spot(market, &self.underlying)?
                        } else {
                            return Err(Error::MissingData(format!(
                                "missing historical reset fixing for {} on {}",
                                self.underlying, p.start
                            )));
                        }
                    }
                }
            } else {
                equity_forward_price(market, context, &self.underlying, p.start)?
            };

            let s_end = if p.end <= context.valuation {
                if let Some(fx) = market.fixings().get(&self.underlying, p.end) {
                    T::from_f64(fx.value)
                } else {
                    equity_spot(market, &self.underlying)?
                }
            } else {
                equity_forward_price(market, context, &self.underlying, p.end)?
            };

            let df_pay = disc.value(p.payment)?;
            let mut period_eq =
                (s_end - s_start.clone()) * T::from_f64(self.shares) * df_pay.clone();

            if let EquityReturnKind::TotalReturn {
                dividend_pass_through_bps,
            } = self.return_kind
            {
                let pass = f64::from(dividend_pass_through_bps) / 10_000.0;
                if let Some(ds) = &div_store
                    && let Some(sched) = ds.get(&self.underlying)
                {
                    for d in &sched.discrete_dividends {
                        if d.ex_date > p.start
                            && d.ex_date <= p.end
                            && d.ex_date > context.valuation
                        {
                            let div_df = disc.value(d.payment_date.max(p.payment))?;
                            let cash_part =
                                T::from_f64(pass * self.shares * d.cash_amount) * div_df.clone();
                            let prop_part = if d.proportional_yield > 0.0 {
                                let s_pre = equity_forward_price(
                                    market,
                                    context,
                                    &self.underlying,
                                    d.ex_date.add_days(-1)?.max(context.valuation),
                                )?;
                                s_pre
                                    * T::from_f64(pass * self.shares * d.proportional_yield)
                                    * div_df
                            } else {
                                T::from_f64(0.0)
                            };
                            period_eq = period_eq + cash_part + prop_part;
                        }
                    }
                    if let Some(q_curve) = &sched.continuous_curve
                        && p.end > context.valuation
                    {
                        let q_start = if p.start <= context.valuation {
                            T::from_f64(1.0)
                        } else {
                            q_curve.value(p.start)?
                        };
                        let q_end = q_curve.value(p.end)?;
                        let cont_div = s_start.clone()
                            * (q_start / q_end - T::from_f64(1.0))
                            * T::from_f64(pass * self.shares)
                            * df_pay.clone();
                        period_eq = period_eq + cont_div;
                    }
                }
            }
            eq_pv = eq_pv + period_eq;

            // Resettable notional on funding leg: `N_k = shares * S(t_{k-1})`
            let notional_k = s_start * T::from_f64(self.shares);
            let d_f0 = if p.start <= context.valuation {
                T::from_f64(1.0)
            } else {
                fcast.value(p.start)?
            };
            let d_f1 = fcast.value(p.end)?;
            let flt_period = (d_f0 / d_f1 - T::from_f64(1.0)) * notional_k.clone() * df_pay.clone();
            float_base_pv = float_base_pv + flt_period;
            spread_annuity = spread_annuity + notional_k * T::from_f64(p.funding_accrual) * df_pay;
        }
        Ok((eq_pv, float_base_pv, spread_annuity))
    }

    /// Solves for the par funding spread (decimal) setting `EquitySwap` PV to zero.
    ///
    /// # Errors
    ///
    /// Propagates leg evaluation errors or degenerate annuity.
    pub fn fair_funding_spread<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        let (eq_pv, float_base_pv, annuity) = self.leg_components(market, context)?;
        if annuity.value().abs() <= 1e-14 {
            return Err(Error::InvalidSpecification(
                "EquitySwap funding annuity is zero".into(),
            ));
        }
        Ok((eq_pv - float_base_pv) / annuity)
    }

    /// Evaluates present value of the [`EquitySwap`].
    ///
    /// # Errors
    ///
    /// Propagates leg evaluation errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let (eq_pv, float_base_pv, annuity) = self.leg_components(market, context)?;
        let funding_pv = float_base_pv + T::from_f64(self.funding_spread) * annuity;
        let net = if self.receive_equity {
            eq_pv - funding_pv
        } else {
            funding_pv - eq_pv
        };
        Ok(PricingResult::new(net))
    }
}

impl Priceable for EquitySwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        EquitySwap::price(self, market, context)
    }
}

impl SaCcrDecomposable for EquitySwap {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let (_, _, is_stock) =
            equity_underlying_currency_and_calendar(&context.reference_data, &self.underlying)?;
        let spot = equity_spot(market, &self.underlying)?;
        let mtm = *self.price(market, context)?.pv();
        let last_end = self
            .periods
            .last()
            .map(|p| p.end)
            .unwrap_or(context.valuation);
        let mat = year_frac_365(context.valuation, last_end)?.max(10.0 / 250.0);
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: if is_stock {
                SaCcrAssetClass::EquitySingleName
            } else {
                SaCcrAssetClass::EquityIndex
            },
            hedging_set: "EQUITY".into(),
            entity_or_subtype: self.underlying.to_string(),
            credit_quality: None,
            notional: self.shares * spot,
            supervisory_delta: if self.receive_equity { 1.0 } else { -1.0 },
            start_years: 0.0,
            end_years: mat,
            maturity_years: mat,
            current_mtm: mtm,
        })
    }
}

/// Cash-settled single-stock or equity-index Dividend Swap (`EQ03`).
///
/// Exchanges realised cumulative gross cash dividends per share/index-point over `(start_date, maturity]`
/// against a fixed `dividend_strike`, settled on `payment_date >= maturity`.
#[derive(Debug, Clone)]
pub struct DividendSwap {
    /// Underlying stock or equity index.
    pub underlying: IndexId,
    /// Notional multiplier (`shares` or index currency multiplier `> 0`).
    pub multiplier: f64,
    /// Accrual window start date (exclusive).
    pub start_date: Date,
    /// Accrual window end date (inclusive).
    pub maturity: Date,
    /// Cash settlement date (`>= maturity`).
    pub payment_date: Date,
    /// Fixed strike in dividend points / currency per share.
    pub dividend_strike: f64,
    /// Realised dividends already gone ex in `(start_date, min(valuation, maturity)]`.
    pub realised_dividends_to_date: f64,
    /// `true` = receive realised dividends & pay fixed strike; `false` = pay floating & receive fixed.
    pub long_dividends: bool,
}

impl DividendSwap {
    /// Expected cumulative dividend points (`realised + projected future dividends`) over `(start_date, maturity]`.
    ///
    /// # Errors
    ///
    /// Propagates underlying, spot, or curve lookup errors.
    pub fn fair_strike<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        if !self.multiplier.is_finite()
            || self.multiplier <= 0.0
            || self.maturity <= self.start_date
            || self.payment_date < self.maturity
            || !self.realised_dividends_to_date.is_finite()
            || self.realised_dividends_to_date < 0.0
        {
            return Err(Error::InvalidSpecification(
                "invalid DividendSwap dates, multiplier, or realised_dividends_to_date".into(),
            ));
        }
        let (ccy, _, _) =
            equity_underlying_currency_and_calendar(&context.reference_data, &self.underlying)?;
        let _ = ccy;
        let mut expected = T::from_f64(self.realised_dividends_to_date);

        if self.maturity > context.valuation
            && let Ok(div_store) =
                market.get::<DividendStoreKind>(&MarketObjectId::new(EQUITY_DIVIDENDS_ID)?)
            && let Some(sched) = div_store.get(&self.underlying)
        {
            let eff_start = self.start_date.max(context.valuation);
            for d in &sched.discrete_dividends {
                if d.ex_date > eff_start && d.ex_date <= self.maturity {
                    expected = expected + T::from_f64(d.cash_amount);
                    if d.proportional_yield > 0.0 {
                        let s_pre = equity_forward_price(
                            market,
                            context,
                            &self.underlying,
                            d.ex_date.add_days(-1)?.max(context.valuation),
                        )?;
                        expected = expected + s_pre * T::from_f64(d.proportional_yield);
                    }
                }
            }
            if sched.discrete_dividends.is_empty()
                && let Some(q_curve) = &sched.continuous_curve
            {
                let spot = equity_spot(market, &self.underlying)?;
                let q_s = if eff_start <= context.valuation {
                    T::from_f64(1.0)
                } else {
                    q_curve.value(eff_start)?
                };
                let q_e = q_curve.value(self.maturity)?;
                expected = expected + spot * (T::from_f64(1.0) - q_e / q_s);
            }
        }
        Ok(expected)
    }

    /// Evaluates present value `sign * multiplier * (fair_strike - dividend_strike) * DF(payment_date)`.
    ///
    /// # Errors
    ///
    /// Propagates `fair_strike` or discount-curve errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let (ccy, _, _) =
            equity_underlying_currency_and_calendar(&context.reference_data, &self.underlying)?;
        let fair = self.fair_strike(market, context)?;
        let df = market.discount(ccy, ccy)?.value(self.payment_date)?;
        let sign = if self.long_dividends { 1.0 } else { -1.0 };
        Ok(PricingResult::new(
            T::from_f64(sign * self.multiplier) * (fair - T::from_f64(self.dividend_strike)) * df,
        ))
    }
}

impl Priceable for DividendSwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        DividendSwap::price(self, market, context)
    }
}

impl SaCcrDecomposable for DividendSwap {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let (_, _, is_stock) =
            equity_underlying_currency_and_calendar(&context.reference_data, &self.underlying)?;
        let fair = self.fair_strike(market, context)?;
        let mtm = *self.price(market, context)?.pv();
        let mat = year_frac_365(context.valuation, self.maturity)?.max(10.0 / 250.0);
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: if is_stock {
                SaCcrAssetClass::EquitySingleName
            } else {
                SaCcrAssetClass::EquityIndex
            },
            hedging_set: "EQUITY".into(),
            entity_or_subtype: self.underlying.to_string(),
            credit_quality: None,
            notional: (self.multiplier * fair.max(self.dividend_strike)).max(1.0),
            supervisory_delta: if self.long_dividends { 1.0 } else { -1.0 },
            start_years: 0.0,
            end_years: mat,
            maturity_years: mat,
            current_mtm: mtm,
        })
    }
}
