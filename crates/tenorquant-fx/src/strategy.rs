//! FX carry, carry-to-vol, EM settlement-venue routing, volatility relative value (`IV` vs `RV`,
//! `25RR` / `25BF` skew), pair-convention-aware vanilla hedge sets (`Spot` + `ATM` + `25RR` +
//! `25BF`), systematic FX carry baskets, and `BCBS 279 SA-CCR` regulatory attributes (`FX06`).

use tenorquant_core::{Date, DayCount, DayCountContext, Dual, Real, VariableId};
use tenorquant_data::{CurrencyPair, MarketHistory, Measure, QuoteKey, Side, template_key};
use tenorquant_market::{
    Curve, EM_FX_ROUTES_ID, EmFxRouteStoreKind, EmSettlementVenue, Error, Market, MarketContext,
    MarketObjectId, OptionType, Result, fx_forward_curve, fx_spot,
};
use tenorquant_pricing::{Priceable, SaCcrAssetClass, SaCcrDecomposable, SaCcrTradeAttributes};

use crate::{
    CrossCurrencySwap, FxDeltaType, FxForward, FxMarketInputs, FxOptionStrategy, FxSwap,
    FxVanillaOption, NonDeliverableForward, fx_atm_strike, fx_option_convention,
    fx_strike_from_delta, fx_vol_surface,
};

/// Horizon FX spot/forward evolution assumption (`FX06`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxForwardRollRule {
    /// Holds spot FX unchanged ($S_{T_h} = S_0$), realising forward-points carry $F(0, T_h) - S_0$.
    SpotUnchanged,
    /// Evolves spot FX to today's covered-interest-parity forward ($S_{T_h} = F(0, T_h)$), producing zero forward carry P&L.
    ForwardsRealised,
}

/// Horizon FX implied-volatility surface roll rule (`FX06`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxSurfaceRollRule {
    /// Preserves ATM and delta-space RR/BF quotes across constant tenors (`StickyDelta`).
    StickyDelta,
    /// Preserves implied volatility at fixed absolute FX strikes (`StickyStrike`).
    StickyStrike,
}

/// Forward carry and `carry_to_vol` breakdown for one currency pair (`FX06`).
#[derive(Debug, Clone, PartialEq)]
pub struct FxCarryReport {
    /// Currency pair (`base/quote`).
    pub pair: CurrencyPair,
    /// Current spot rate $S_0$.
    pub spot: f64,
    /// Outright forward rate $F(0, T_h)$ at `horizon_date`.
    pub forward: f64,
    /// Forward points $F(0, T_h) - S_0$ in raw exchange-rate units.
    pub forward_points: f64,
    /// Annualised long-base carry `(S_0 - F) / (S_0 * tau)`? Note: buying `base` forward at `F`
    /// and selling at `S_0` (`SpotUnchanged`) earns `(S_0 - F) / S_0` per unit base; hence
    /// annualised long-base carry is `(S_0 - F) / (S_0 * tau)` (`> 0` when `r_base > r_quote`, i.e. `F < S_0`!).
    pub annualised_long_base_carry: f64,
    /// Horizon P&L per `1.0` base notional of a par long-base forward under `roll_rule` (in `quote` currency).
    pub unit_horizon_pnl_quote: f64,
    /// Annualised ATM implied volatility $\sigma_{\mathrm{ATM}}(T_h)$ (if available).
    pub atm_vol: Option<f64>,
    /// Annualised `carry / atm_vol` ratio (`Some` when `atm_vol > 0`).
    pub carry_to_vol: Option<f64>,
    /// Resolved EM settlement venue from `EmFxRouteStore` when configured (`None` for G10 deliverable default).
    pub settlement_venue: Option<EmSettlementVenue>,
}

/// Evaluates FX forward carry, `carry_to_vol`, and `EmFxRouteStore` venue metadata at `horizon_date` (`FX06`).
///
/// # Errors
///
/// Propagates missing spot, forward-curve, or date validation errors.
pub fn evaluate_fx_carry(
    pair: CurrencyPair,
    horizon_date: Date,
    roll_rule: FxForwardRollRule,
    vol_override: Option<f64>,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<FxCarryReport> {
    if horizon_date <= context.valuation {
        return Err(Error::InvalidSpecification(
            "evaluate_fx_carry requires horizon_date > context.valuation".into(),
        ));
    }
    let tau = DayCount::Act365F.year_fraction(
        context.valuation,
        horizon_date,
        DayCountContext::default(),
    )?;
    let spot = fx_spot(market, &pair)?;
    let forward = fx_forward_curve(market, &pair)?.value(horizon_date)?;
    let forward_points = forward - spot;
    // When r_base > r_quote, F = S_0 * exp((r_quote - r_base)*tau) < S_0, so buying base forward at F
    // and realising S_T = S_0 earns +(S_0 - F)!
    let annualised_long_base_carry = (spot - forward) / (spot * tau);
    let unit_horizon_pnl_quote = match roll_rule {
        FxForwardRollRule::SpotUnchanged => spot - forward,
        FxForwardRollRule::ForwardsRealised => 0.0,
    };

    let atm_vol = match vol_override {
        Some(v) if v.is_finite() && v > 0.0 => Some(v),
        _ => fx_vol_surface(market, &pair)
            .ok()
            .and_then(|s| s.volatility(horizon_date, forward, forward).ok()),
    };
    let carry_to_vol = atm_vol.and_then(|v| {
        if v > 1e-12 {
            Some(annualised_long_base_carry / v)
        } else {
            None
        }
    });

    let settlement_venue = MarketObjectId::<EmFxRouteStoreKind>::new(EM_FX_ROUTES_ID)
        .ok()
        .and_then(|id| market.get(&id).ok())
        .and_then(|store| {
            store
                .routes_for_pair(&pair)
                .first()
                .map(|r| r.venue.clone())
        });

    Ok(FxCarryReport {
        pair,
        spot,
        forward,
        forward_points,
        annualised_long_base_carry,
        unit_horizon_pnl_quote,
        atm_vol,
        carry_to_vol,
        settlement_venue,
    })
}

/// Volatility relative-value report comparing current FX surface implied vol/skew against historical
/// realized spot volatility (`FX06`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FxVolRelativeValueReport {
    /// Currency pair.
    pub pair: CurrencyPair,
    /// Annualised ATM implied volatility at `expiry_date`.
    pub implied_atm_vol: f64,
    /// Annualised historical realized log-return volatility (`sqrt(252) * std(log(S_t / S_{t-1}))`).
    pub realized_vol: f64,
    /// Implied minus realized volatility spread (`implied_atm_vol - realized_vol`).
    pub vol_risk_premium: f64,
    /// Ratio `implied_atm_vol / realized_vol`.
    pub implied_to_realized_ratio: f64,
    /// Current 25-delta Risk Reversal (`vol_25c - vol_25p`).
    pub risk_reversal_25d: f64,
    /// Current 25-delta Smile Butterfly (`0.5 * (vol_25c + vol_25p) - vol_atm`).
    pub butterfly_25d: f64,
}

/// Evaluates FX implied vs realized volatility and 25-delta smile skew (`25RR`, `25BF`) (`FX06`).
///
/// # Errors
///
/// Propagates surface, curve, convention, or insufficient-history errors.
pub fn evaluate_fx_vol_relative_value(
    convention_id: &tenorquant_data::ConventionId,
    expiry_date: Date,
    delivery_date: Date,
    spot_quote_key: &QuoteKey,
    history: &MarketHistory,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<FxVolRelativeValueReport> {
    let conv = fx_option_convention(&context.reference_data, convention_id)?;
    let pair = conv.pair;
    let surface = fx_vol_surface(market, &pair)?;
    let spot = fx_spot(market, &pair)?;
    let dom_df = market
        .discount(pair.quote, pair.quote)?
        .value(delivery_date)?;
    let for_df = market
        .discount(pair.base, pair.base)?
        .value(delivery_date)?;
    let forward = spot * for_df / dom_df;
    let time = conv.volatility_day_count.year_fraction(
        context.valuation,
        expiry_date,
        DayCountContext::default(),
    )?;
    let delta_type = conv.delta_type_for_expiry(context.valuation, expiry_date)?;

    let mut atm_vol = surface.volatility(expiry_date, forward, forward)?;
    for _ in 0..3 {
        let inp = FxMarketInputs {
            spot,
            dom_df,
            for_df,
            volatility: atm_vol,
            time,
        };
        let k_atm = fx_atm_strike(&inp, conv.atm_type, delta_type)?;
        atm_vol = surface.volatility(expiry_date, forward, k_atm)?;
    }

    let solve_wing = |signed_d: f64, opt: OptionType| -> Result<f64> {
        let mut v = atm_vol;
        for _ in 0..6 {
            let inp = FxMarketInputs {
                spot,
                dom_df,
                for_df,
                volatility: v,
                time,
            };
            let k = fx_strike_from_delta(&inp, signed_d, opt, delta_type)?;
            v = surface.volatility(expiry_date, forward, k)?;
        }
        Ok(v)
    };
    let v25c = solve_wing(0.25, OptionType::Call)?;
    let v25p = solve_wing(-0.25, OptionType::Put)?;
    let rr25 = v25c - v25p;
    let bf25 = 0.5 * (v25c + v25p) - atm_vol;

    let mut spots_hist = Vec::with_capacity(history.len());
    for snap in history.snapshots() {
        if let Some(q) = snap.quote(spot_quote_key)
            && q.value > 0.0
        {
            spots_hist.push(q.value);
        }
    }
    if spots_hist.len() < 3 {
        return Err(Error::InvalidSpecification(
            "evaluate_fx_vol_relative_value requires >= 3 historical spot observations".into(),
        ));
    }
    let log_rets: Vec<f64> = spots_hist.windows(2).map(|w| (w[1] / w[0]).ln()).collect();
    let n = log_rets.len() as f64;
    let mean = log_rets.iter().sum::<f64>() / n;
    let var = log_rets
        .iter()
        .map(|r| (r - mean) * (r - mean))
        .sum::<f64>()
        / (n - 1.0);
    let rv = (var * 252.0).sqrt();

    Ok(FxVolRelativeValueReport {
        pair,
        implied_atm_vol: atm_vol,
        realized_vol: rv,
        vol_risk_premium: atm_vol - rv,
        implied_to_realized_ratio: if rv > 1e-12 { atm_vol / rv } else { 0.0 },
        risk_reversal_25d: rr25,
        butterfly_25d: bf25,
    })
}

/// Pair-convention-aware liquid FX vanilla hedge set (`Spot/Forward`, `ATM Straddle`, `25d RR`, `25d BF`) (`FX06`).
#[derive(Debug, Clone)]
pub struct FxVanillaHedgeSet {
    /// Currency pair.
    pub pair: CurrencyPair,
    /// Active delta convention resolved for `expiry_date` (e.g. `SpotPremiumAdjusted` for EURUSD/USDJPY).
    pub delta_type: FxDeltaType,
    /// Par FX forward hedge (`1.0 * base_notional`).
    pub forward_hedge: FxForward,
    /// Delta-neutral or convention ATM strike $K_{\mathrm{ATM}}$.
    pub atm_strike: f64,
    /// 25-delta Call strike $K_{25C}$ (honouring premium adjustment when applicable).
    pub call_25d_strike: f64,
    /// 25-delta Put strike $K_{25P}$ (honouring premium adjustment when applicable).
    pub put_25d_strike: f64,
    /// ATM straddle (`Call(K_ATM) + Put(K_ATM)`).
    pub atm_straddle: FxOptionStrategy,
    /// 25-delta Risk Reversal (`Call(K_25C) - Put(K_25P)`).
    pub risk_reversal_25d: FxOptionStrategy,
    /// 25-delta Butterfly (`0.5*(Call(K_25C) + Put(K_25P)) - 0.5*(Call(K_ATM) + Put(K_ATM))`).
    pub butterfly_25d: FxOptionStrategy,
    /// Analytical `dPV/dSpot` of the ATM straddle in quote currency.
    pub atm_straddle_spot_delta: f64,
}

/// Constructs a liquid market-standard FX vanilla hedge set (`Forward + ATM Straddle + 25RR + 25BF`)
/// honouring the pair's [`FxDeltaType`] (including premium-adjusted delta!) (`FX06` / `AN07`).
///
/// # Errors
///
/// Propagates convention, curve, or surface lookup errors.
pub fn build_fx_vanilla_hedge_set(
    convention_id: &tenorquant_data::ConventionId,
    expiry_date: Date,
    delivery_date: Date,
    base_notional: f64,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<FxVanillaHedgeSet> {
    let conv = fx_option_convention(&context.reference_data, convention_id)?;
    let pair = conv.pair;
    let surface = fx_vol_surface(market, &pair)?;
    let spot = fx_spot(market, &pair)?;
    let dom_df = market
        .discount(pair.quote, pair.quote)?
        .value(delivery_date)?;
    let for_df = market
        .discount(pair.base, pair.base)?
        .value(delivery_date)?;
    let forward = spot * for_df / dom_df;
    let time = conv.volatility_day_count.year_fraction(
        context.valuation,
        expiry_date,
        DayCountContext::default(),
    )?;
    let delta_type = conv.delta_type_for_expiry(context.valuation, expiry_date)?;

    let mut atm_vol = surface.volatility(expiry_date, forward, forward)?;
    let mut k_atm = forward;
    for _ in 0..4 {
        let inp = FxMarketInputs {
            spot,
            dom_df,
            for_df,
            volatility: atm_vol,
            time,
        };
        k_atm = fx_atm_strike(&inp, conv.atm_type, delta_type)?;
        atm_vol = surface.volatility(expiry_date, forward, k_atm)?;
    }

    let solve_wing_strike = |signed_d: f64, opt: OptionType| -> Result<f64> {
        let mut v = atm_vol;
        let mut k = forward;
        for _ in 0..6 {
            let inp = FxMarketInputs {
                spot,
                dom_df,
                for_df,
                volatility: v,
                time,
            };
            k = fx_strike_from_delta(&inp, signed_d, opt, delta_type)?;
            v = surface.volatility(expiry_date, forward, k)?;
        }
        Ok(k)
    };
    let k_25c = solve_wing_strike(0.25, OptionType::Call)?;
    let k_25p = solve_wing_strike(-0.25, OptionType::Put)?;

    let make_opt = |strike: f64, opt: OptionType| FxVanillaOption {
        pair,
        base_notional,
        strike,
        option_type: opt,
        expiry: expiry_date,
        delivery: delivery_date,
        settlement_currency: pair.quote,
        day_count: conv.volatility_day_count,
        volatility_override: None,
    };

    let c_atm = make_opt(k_atm, OptionType::Call);
    let p_atm = make_opt(k_atm, OptionType::Put);
    let c_25 = make_opt(k_25c, OptionType::Call);
    let p_25 = make_opt(k_25p, OptionType::Put);

    let atm_straddle = FxOptionStrategy {
        legs: vec![(1.0, c_atm.clone()), (1.0, p_atm.clone())],
    };
    let risk_reversal_25d = FxOptionStrategy {
        legs: vec![(1.0, c_25.clone()), (-1.0, p_25.clone())],
    };
    let butterfly_25d = FxOptionStrategy {
        legs: vec![(0.5, c_25), (0.5, p_25), (-0.5, c_atm), (-0.5, p_atm)],
    };

    // Compute exact Dual spot delta of the ATM straddle (under flat vol slice)
    let s_var = VariableId::new("spot")?;
    let mut spots_d = std::collections::BTreeMap::new();
    spots_d.insert(pair, Dual::variable(s_var.clone(), spot));
    let mut mkt_d_builder = tenorquant_market::MarketBuilder::<Dual>::new()
        .with_curve(
            tenorquant_market::CurveId::new("DOM.TMP")?,
            std::sync::Arc::new(tenorquant_market::ConstantCurve::new(
                context.valuation,
                Dual::from_f64(-dom_df.ln() / time.max(1e-8)),
                conv.volatility_day_count,
            )),
        )?
        .with_curve(
            tenorquant_market::CurveId::new("FOR.TMP")?,
            std::sync::Arc::new(tenorquant_market::ConstantCurve::new(
                context.valuation,
                Dual::from_f64(-for_df.ln() / time.max(1e-8)),
                conv.volatility_day_count,
            )),
        )?
        .with_discount_route(
            pair.quote,
            pair.quote,
            tenorquant_market::CurveId::new("DOM.TMP")?,
        )
        .with_discount_route(
            pair.base,
            pair.base,
            tenorquant_market::CurveId::new("FOR.TMP")?,
        );
    mkt_d_builder = mkt_d_builder.with_object(
        MarketObjectId::<tenorquant_market::FxRatesKind>::new(tenorquant_market::FX_RATES_ID)?,
        tenorquant_market::FxRates::new(spots_d, std::collections::BTreeMap::new()),
    );
    let mkt_d = mkt_d_builder.build()?;
    let strad_flat = FxOptionStrategy {
        legs: vec![
            (
                1.0,
                FxVanillaOption {
                    volatility_override: Some(atm_vol),
                    ..make_opt(k_atm, OptionType::Call)
                },
            ),
            (
                1.0,
                FxVanillaOption {
                    volatility_override: Some(atm_vol),
                    ..make_opt(k_atm, OptionType::Put)
                },
            ),
        ],
    };
    let strad_pv_d = strad_flat.price(&mkt_d, context)?;
    let atm_straddle_spot_delta = strad_pv_d.pv().derivative(&s_var);

    let fwd_qk = template_key(
        &format!("FX.FWD.{}", pair.code()),
        &delivery_date.to_string(),
        Measure::FxRate,
        Side::Mid,
    )
    .map_err(|e| Error::InvalidSpecification(e.to_string()))?;
    let forward_hedge = FxForward {
        pair,
        base_notional,
        fixed_forward: forward,
        settlement: delivery_date,
        quote_key: fwd_qk,
    };

    Ok(FxVanillaHedgeSet {
        pair,
        delta_type,
        forward_hedge,
        atm_strike: k_atm,
        call_25d_strike: k_25c,
        put_25d_strike: k_25p,
        atm_straddle,
        risk_reversal_25d,
        butterfly_25d,
        atm_straddle_spot_delta,
    })
}

/// Allocated leg inside a systematic `carry_to_vol` FX carry basket (`FX06`).
#[derive(Debug, Clone)]
pub struct FxCarryBasketLeg {
    /// Pair carry report.
    pub report: FxCarryReport,
    /// Signed base-currency notional (`> 0` long high-carry base, `< 0` short low-carry base).
    pub signed_base_notional: f64,
    /// Inverse-vol portfolio weight (`sum |w_i| == 1`).
    pub abs_risk_weight: f64,
}

/// Ranks candidate `pairs` (sharing a common `quote` currency, e.g. `USD`) by `carry_to_vol` and
/// constructs an inverse-volatility-weighted long/short carry basket (`FX06`).
///
/// # Errors
///
/// Returns an error if `pairs.len() < 2 * top_n`, `top_n == 0`, or any pair lacks `carry_to_vol`.
pub fn build_fx_carry_basket(
    pairs_and_vols: &[(CurrencyPair, Option<f64>)],
    horizon_date: Date,
    gross_quote_notional: f64,
    top_n: usize,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<Vec<FxCarryBasketLeg>> {
    if top_n == 0 || pairs_and_vols.len() < 2 * top_n || gross_quote_notional <= 0.0 {
        return Err(Error::InvalidSpecification(
            "build_fx_carry_basket requires top_n >= 1, pairs.len() >= 2 * top_n, and gross_quote_notional > 0"
                .into(),
        ));
    }
    let mut reports = Vec::with_capacity(pairs_and_vols.len());
    for &(pair, v_ovr) in pairs_and_vols {
        let rep = evaluate_fx_carry(
            pair,
            horizon_date,
            FxForwardRollRule::SpotUnchanged,
            v_ovr,
            market,
            context,
        )?;
        if rep.carry_to_vol.is_none() {
            return Err(Error::InvalidSpecification(format!(
                "pair {} has no ATM vol for carry_to_vol ranking",
                pair.code()
            )));
        }
        reports.push(rep);
    }
    reports.sort_by(|a, b| {
        b.carry_to_vol
            .unwrap_or(0.0)
            .total_cmp(&a.carry_to_vol.unwrap_or(0.0))
    });

    let mut selected: Vec<(FxCarryReport, f64)> = Vec::with_capacity(2 * top_n);
    for rep in reports.iter().take(top_n) {
        selected.push((rep.clone(), 1.0));
    }
    for rep in reports.iter().rev().take(top_n) {
        selected.push((rep.clone(), -1.0));
    }

    let inv_vol_sum: f64 = selected
        .iter()
        .map(|(r, _)| 1.0 / r.atm_vol.unwrap_or(0.10).max(1e-6))
        .sum();
    let mut legs = Vec::with_capacity(selected.len());
    for (rep, dir) in selected {
        let w = (1.0 / rep.atm_vol.unwrap_or(0.10).max(1e-6)) / inv_vol_sum;
        let quote_alloc = gross_quote_notional * w;
        let signed_base = dir * (quote_alloc / rep.spot);
        legs.push(FxCarryBasketLeg {
            report: rep,
            signed_base_notional: signed_base,
            abs_risk_weight: w,
        });
    }
    Ok(legs)
}

impl SaCcrDecomposable for FxForward {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let mat = DayCount::Act365F
            .year_fraction(
                context.valuation,
                self.settlement,
                DayCountContext::default(),
            )?
            .max(10.0 / 250.0);
        let spot = fx_spot(market, &self.pair)?;
        let mtm = *self.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::ForeignExchange,
            hedging_set: self.pair.code(),
            entity_or_subtype: String::new(),
            credit_quality: None,
            notional: self.base_notional * spot,
            supervisory_delta: 1.0,
            start_years: 0.0,
            end_years: mat,
            maturity_years: mat,
            current_mtm: mtm,
        })
    }
}

impl SaCcrDecomposable for NonDeliverableForward {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let mat = DayCount::Act365F
            .year_fraction(
                context.valuation,
                self.settlement,
                DayCountContext::default(),
            )?
            .max(10.0 / 250.0);
        let spot = fx_spot(market, &self.pair)?;
        let mtm = *self.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::ForeignExchange,
            hedging_set: self.pair.code(),
            entity_or_subtype: String::new(),
            credit_quality: None,
            notional: self.base_notional * spot,
            supervisory_delta: 1.0,
            start_years: 0.0,
            end_years: mat,
            maturity_years: mat,
            current_mtm: mtm,
        })
    }
}

impl SaCcrDecomposable for FxSwap {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let mat = DayCount::Act365F
            .year_fraction(context.valuation, self.far_date, DayCountContext::default())?
            .max(10.0 / 250.0);
        let spot = fx_spot(market, &self.pair)?;
        let mtm = *self.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::ForeignExchange,
            hedging_set: self.pair.code(),
            entity_or_subtype: String::new(),
            credit_quality: None,
            notional: self.base_notional * spot,
            supervisory_delta: -1.0,
            start_years: 0.0,
            end_years: mat,
            maturity_years: mat,
            current_mtm: mtm,
        })
    }
}

impl SaCcrDecomposable for FxVanillaOption {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let exp_y = DayCount::Act365F
            .year_fraction(context.valuation, self.expiry, DayCountContext::default())?
            .max(10.0 / 250.0);
        let spot = fx_spot(market, &self.pair)?;
        let dom_df = market
            .discount(self.pair.quote, self.pair.quote)?
            .value(self.delivery)?;
        let for_df = market
            .discount(self.pair.base, self.pair.base)?
            .value(self.delivery)?;
        let fwd = spot * for_df / dom_df;
        // BCBS 279 Table 2 supervisory option volatility for FX = 15%
        let sig_sup = 0.15_f64;
        let sd = sig_sup * exp_y.sqrt();
        let d1 = ((fwd / self.strike).ln() + 0.5 * sd * sd) / sd;
        let sup_delta = match self.option_type {
            OptionType::Call => d1.normal_cdf(),
            OptionType::Put => -(-d1).normal_cdf(),
        };
        let mtm = *self.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::ForeignExchange,
            hedging_set: self.pair.code(),
            entity_or_subtype: String::new(),
            credit_quality: None,
            notional: self.base_notional * spot,
            supervisory_delta: sup_delta,
            start_years: 0.0,
            end_years: exp_y,
            maturity_years: exp_y,
            current_mtm: mtm,
        })
    }
}

impl SaCcrDecomposable for CrossCurrencySwap {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let mat = DayCount::Act365F
            .year_fraction(
                context.valuation,
                self.base_leg.schedule.termination_date,
                DayCountContext::default(),
            )?
            .max(10.0 / 250.0);
        let spot = fx_spot(market, &self.pair)?;
        let mtm = *self.price(market, context)?.pv();
        let sign = if self.pay_base { -1.0 } else { 1.0 };
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::ForeignExchange,
            hedging_set: self.pair.code(),
            entity_or_subtype: String::new(),
            credit_quality: None,
            notional: self.base_leg.notional * spot,
            supervisory_delta: sign,
            start_years: 0.0,
            end_years: mat,
            maturity_years: mat,
            current_mtm: mtm,
        })
    }
}
