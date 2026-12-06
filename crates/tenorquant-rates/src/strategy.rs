//! Rates curve switches, butterflies, turn-preserving roll rules, swap-spread/STIR basis,
//! liquid OIS hedge projections, and reproducible rates strategy reports (`RT09`).

use std::sync::Arc;

use tenorquant_core::{Currency, Date, DayCount, DayCountContext, Tenor};
use tenorquant_data::{Fixing, IndexId, Timestamp};
use tenorquant_market::{Curve, CurveId, Market, MarketContext, Result, SlidCurve};

use crate::{
    BondYieldConvention, FixedRateBond, InstrumentConvention, InstrumentPackage, Ois, OisTrade,
    RateIndexCatalogue, RfrCoupon, StirFuture, Turn, TurnCurve,
};

/// Rates-specific horizon curve evolution rule (`RT09`).
#[derive(Debug, Clone, PartialEq)]
pub enum RatesRollRule {
    /// Curves evolve along forward rates (`Market::rolled`).
    RealisedForwards,
    /// Smooth constant-tenor slide (`Market::slid`).
    SlideConstantTenor,
    /// Slides the smooth base discount curve (`base_curve_id`) to `horizon_date` while keeping
    /// calendar-dated year-end/quarter-end/central-bank `turns` pinned to their fixed calendar dates.
    SlidePreservingTurns {
        /// Base smooth curve identifier (without turns) in `market`, or the routed index curve.
        index: IndexId,
        /// Fixed-date turn spikes retained on `date >= horizon_date`.
        turns: Vec<Turn>,
    },
}

/// Leg-weighting rule for a 2-leg [`CurveSwitchPackage`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SwitchWeighting {
    /// Exact DV01 neutrality (`short_dv01 + long_dv01 == 0`).
    Dv01Neutral,
    /// Cancels PC1 level exposure (`short_dv01 * short_pc1 + long_dv01 * long_pc1 == 0`).
    PcaLevelNeutral {
        /// PC1 loading of the short tenor.
        short_pc1: f64,
        /// PC1 loading of the long tenor.
        long_pc1: f64,
    },
    /// Empirical regression beta (`short_dv01 + beta * long_dv01 == 0`).
    RegressionWeighted {
        /// Regression slope `d(short_rate) / d(long_rate)`.
        beta: f64,
    },
}

/// Specification for constructing a par-struck 2-leg OIS curve switch (`2s10s`, `5s30s`, etc.).
#[derive(Debug, Clone, PartialEq)]
pub struct CurveSwitchSpec {
    /// Short-leg tenor (e.g. `2Y`).
    pub short_tenor: Tenor,
    /// Long-leg tenor (e.g. `10Y`).
    pub long_tenor: Tenor,
    /// Positive magnitude of long-leg fixed-rate DV01 in currency per +1bp (e.g. `10_000.0`).
    pub target_long_dv01: f64,
    /// `true` for steepener (receive short, pay long); `false` for flattener (pay short, receive long).
    pub steepener: bool,
    /// Weighting rule linking short-leg DV01 to long-leg DV01.
    pub weighting: SwitchWeighting,
}

/// Constructed 2-leg OIS curve switch and par/DV01 diagnostics.
#[derive(Debug, Clone)]
pub struct CurveSwitchPackage {
    /// Multi-leg [`InstrumentPackage`] (`[(1.0, short_ois), (1.0, long_ois)]`).
    pub package: InstrumentPackage,
    /// Par fixed rate of the short leg (decimal).
    pub short_par_rate: f64,
    /// Par fixed rate of the long leg (decimal).
    pub long_par_rate: f64,
    /// Curve slope `(long_par_rate - short_par_rate) * 1e4` in basis points.
    pub spread_bp: f64,
    /// Sizing notional of the short leg.
    pub short_notional: f64,
    /// Sizing notional of the long leg.
    pub long_notional: f64,
    /// Signed parallel-shift DV01 (`PV(+1bp) - PV(0)`) of the short leg.
    pub short_dv01: f64,
    /// Signed parallel-shift DV01 (`PV(+1bp) - PV(0)`) of the long leg.
    pub long_dv01: f64,
    /// Net parallel-shift DV01 (`short_dv01 + long_dv01`).
    pub net_parallel_dv01: f64,
}

/// Leg-weighting rule for a 3-leg [`CurveButterflyPackage`] (`2s5s10s`, `5s10s30s`, etc.).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ButterflyWeighting {
    /// Equal 50/50 wing DV01s (`wing_dv01 = -0.5 * belly_dv01` on both short and long wings).
    FiftyFiftyDv01,
    /// Cancels both parallel level (`[1, 1, 1]`) and linear maturity slope (`[T_s, T_b, T_l]`).
    DurationSlopeNeutral,
    /// Cancels both PC1 level and PC2 slope simultaneously (`sum_i dv01_i * pc1_i = 0` and
    /// `sum_i dv01_i * pc2_i = 0`).
    PcaLevelSlopeNeutral {
        /// PC1 loadings `[short, belly, long]`.
        pc1: [f64; 3],
        /// PC2 loadings `[short, belly, long]`.
        pc2: [f64; 3],
    },
}

/// Specification for constructing a par-struck 3-leg OIS curve butterfly.
#[derive(Debug, Clone, PartialEq)]
pub struct CurveButterflySpec {
    /// `[short_tenor, belly_tenor, long_tenor]`.
    pub tenors: [Tenor; 3],
    /// Positive magnitude of belly fixed-rate DV01 in currency per +1bp (e.g. `10_000.0`).
    pub target_belly_dv01: f64,
    /// `true` to receive fixed in the belly and pay fixed on both wings; `false` to pay belly / receive wings.
    pub receive_belly: bool,
    /// Wing-to-belly DV01 weighting rule.
    pub weighting: ButterflyWeighting,
}

/// Constructed 3-leg OIS butterfly and par/DV01 diagnostics.
#[derive(Debug, Clone)]
pub struct CurveButterflyPackage {
    /// Multi-leg [`InstrumentPackage`] (`[short, belly, long]`).
    pub package: InstrumentPackage,
    /// Par fixed rates `[short, belly, long]` (decimal).
    pub par_rates: [f64; 3],
    /// Quoted 2-belly fly `(2 * r_belly - r_short - r_long) * 1e4` in basis points.
    pub butterfly_bp: f64,
    /// Sizing notionals `[short, belly, long]`.
    pub notionals: [f64; 3],
    /// Signed parallel-shift DV01s `[short, belly, long]`.
    pub leg_dv01s: [f64; 3],
    /// Net parallel-shift DV01 across all 3 legs.
    pub net_parallel_dv01: f64,
}

/// Swap-spread valuation comparing a [`FixedRateBond`] against a DV01-matched [`Ois`].
#[derive(Debug, Clone, PartialEq)]
pub struct SwapSpreadReport {
    /// Bond clean price per 100 face.
    pub bond_clean_price: f64,
    /// Bond ICMA yield to maturity (decimal).
    pub bond_ytm: f64,
    /// Benchmark OIS par rate (decimal).
    pub swap_par_rate: f64,
    /// Yield-curve swap spread `(swap_par_rate - bond_ytm) * 1e4` in basis points.
    pub swap_spread_bp: f64,
    /// Zero-volatility Z-spread of the bond over the OIS curve in basis points.
    pub bond_z_spread_bp: f64,
    /// Pay-fixed OIS notional matching the bond's parallel DV01.
    pub matched_swap_notional: f64,
    /// Parallel +1bp DV01 of the long bond position.
    pub bond_dv01: f64,
    /// Parallel +1bp DV01 of the pay-fixed matched OIS hedge.
    pub swap_dv01: f64,
    /// Residual parallel DV01 (`bond_dv01 + swap_dv01`).
    pub net_parallel_dv01: f64,
}

/// STIR futures vs forward OIS basis summary (`RT09`).
#[derive(Debug, Clone, PartialEq)]
pub struct StirOisBasisReport {
    /// Model fair STIR futures price (`100 * (1 - futures_rate)`).
    pub futures_price: f64,
    /// Futures implied rate `1 - futures_price / 100` (decimal).
    pub futures_implied_rate: f64,
    /// Unadjusted forward RFR rate over the identical accrual window (decimal).
    pub forward_ois_rate: f64,
    /// STIR–OIS basis `(futures_implied_rate - forward_ois_rate) * 1e4` in basis points.
    pub basis_bp: f64,
}

/// Reproducible rates strategy horizon report (`RT09`).
#[derive(Debug, Clone, PartialEq)]
pub struct RatesStrategyReport {
    /// Strategy valuation date.
    pub valuation_date: Date,
    /// Strategy horizon date.
    pub horizon_date: Date,
    /// Horizon length in `Act/365F` years.
    pub horizon_years: f64,
    /// Initial present value (currency units; `0.0` for freshly par-struck packages).
    pub base_pv: f64,
    /// Horizon PV under [`RatesRollRule::RealisedForwards`].
    pub realised_forward_pv: f64,
    /// Horizon PV under `roll_rule` (e.g. constant-tenor slide or turn-preserving slide).
    pub rolled_down_pv: f64,
    /// Pure carry (`realised_forward_pv - base_pv`).
    pub carry: f64,
    /// Pure curve roll-down (`rolled_down_pv - realised_forward_pv`).
    pub roll_down: f64,
    /// Total expected horizon P&L (`carry + roll_down`).
    pub total_expected_pnl: f64,
    /// Reference DV01 scale (currency per bp) used to express carry/roll in basis points.
    pub reference_dv01: f64,
    /// Carry expressed in basis points of `reference_dv01`.
    pub carry_bp: f64,
    /// Roll-down expressed in basis points of `reference_dv01`.
    pub roll_down_bp: f64,
    /// Total expected return in basis points of `reference_dv01` (breakeven adverse move!).
    pub total_expected_bp: f64,
    /// Equivalent pay-fixed benchmark OIS hedge notionals `(tenor, pay_fixed_notional)` cancelling
    /// parallel and key-tenor exposures.
    pub benchmark_hedge_notionals: Vec<(Tenor, f64)>,
}

fn currency_from_convention(convention: &InstrumentConvention) -> Result<Currency> {
    let code = convention.index.as_str().split('.').next().unwrap_or("USD");
    Ok(Currency::new(code)?)
}

fn shifted_single_currency_market(
    market: &Market<f64>,
    currency: Currency,
    index: &IndexId,
    parallel_bp: f64,
) -> Result<Market<f64>> {
    let shift = parallel_bp * 1e-4;
    let disc = market.discount(currency, currency)?;
    let shifted_disc = Arc::new(tenorquant_market::ShiftedCurve::new(disc, shift));
    let mut builder = market.to_builder();
    let disc_id = CurveId::new(index.as_str())?;
    builder = builder
        .replace_curve(disc_id.clone(), shifted_disc)
        .with_discount_route(currency, currency, disc_id);
    builder.build()
}

fn par_ois_and_unit_dv01(
    convention: &InstrumentConvention,
    tenor: Tenor,
    pay_fixed: bool,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<(f64, f64, f64)> {
    let currency = currency_from_convention(convention)?;
    let unit_notional = 1_000_000.0;
    let probe = Ois::from_convention(
        convention,
        OisTrade {
            date: context.valuation,
            tenor,
            fixed_rate: 0.0,
            notional: unit_notional,
            currency,
            pay_fixed,
        },
        &context.reference_data,
    )?;
    let par = probe.par_rate(market, context)?;
    let par_swap = Ois::from_convention(
        convention,
        OisTrade {
            date: context.valuation,
            tenor,
            fixed_rate: par,
            notional: unit_notional,
            currency,
            pay_fixed,
        },
        &context.reference_data,
    )?;
    let up_mkt = shifted_single_currency_market(market, currency, &convention.index, 0.5)?;
    let dn_mkt = shifted_single_currency_market(market, currency, &convention.index, -0.5)?;
    let dv01_per_million =
        *par_swap.price(&up_mkt, context)?.pv() - *par_swap.price(&dn_mkt, context)?.pv();
    let sched = context
        .reference_data
        .make_schedule(&par_swap.fixed.schedule)?;
    let mat = sched
        .periods()
        .last()
        .map(|p| p.payment)
        .unwrap_or(context.valuation);
    let years =
        DayCount::Act365F.year_fraction(context.valuation, mat, DayCountContext::default())?;
    Ok((par, dv01_per_million, years))
}

/// Builds a par-struck 2-leg OIS [`CurveSwitchPackage`] (`2s10s`, `5s30s`, etc.) under
/// [`SwitchWeighting`].
///
/// # Errors
///
/// Returns an error if `short_tenor == long_tenor`, `target_long_dv01 <= 0`, or weighting
/// parameters are degenerate.
pub fn build_curve_switch(
    convention: &InstrumentConvention,
    spec: &CurveSwitchSpec,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<CurveSwitchPackage> {
    if spec.short_tenor == spec.long_tenor
        || !spec.target_long_dv01.is_finite()
        || spec.target_long_dv01 <= 0.0
    {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "CurveSwitchSpec requires distinct tenors and positive target_long_dv01".into(),
        ));
    }
    let currency = currency_from_convention(convention)?;
    let pay_long = spec.steepener;
    let pay_short = !spec.steepener;

    let (short_par, short_unit_dv01, _) =
        par_ois_and_unit_dv01(convention, spec.short_tenor, pay_short, market, context)?;
    let (long_par, long_unit_dv01, _) =
        par_ois_and_unit_dv01(convention, spec.long_tenor, pay_long, market, context)?;

    if short_unit_dv01.abs() <= 1e-12 || long_unit_dv01.abs() <= 1e-12 {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "curve switch leg has zero DV01".into(),
        ));
    }

    let long_scale = spec.target_long_dv01 / long_unit_dv01.abs();
    let long_dv01 = long_scale * long_unit_dv01;

    let ratio = match spec.weighting {
        SwitchWeighting::Dv01Neutral => 1.0,
        SwitchWeighting::PcaLevelNeutral {
            short_pc1,
            long_pc1,
        } => {
            if !short_pc1.is_finite() || !long_pc1.is_finite() || short_pc1.abs() <= 1e-12 {
                return Err(tenorquant_market::Error::InvalidSpecification(
                    "PCA switch weighting requires nonzero finite short_pc1".into(),
                ));
            }
            long_pc1 / short_pc1
        }
        SwitchWeighting::RegressionWeighted { beta } => {
            if !beta.is_finite() || beta <= 0.0 {
                return Err(tenorquant_market::Error::InvalidSpecification(
                    "regression switch beta must be positive and finite".into(),
                ));
            }
            beta
        }
    };
    let target_short_dv01 = -ratio * long_dv01;
    let short_scale = (target_short_dv01 / short_unit_dv01).abs();
    let short_notional = short_scale * 1_000_000.0;
    let long_notional = long_scale * 1_000_000.0;

    let short_ois = Ois::from_convention(
        convention,
        OisTrade {
            date: context.valuation,
            tenor: spec.short_tenor,
            fixed_rate: short_par,
            notional: short_notional,
            currency,
            pay_fixed: pay_short,
        },
        &context.reference_data,
    )?;
    let long_ois = Ois::from_convention(
        convention,
        OisTrade {
            date: context.valuation,
            tenor: spec.long_tenor,
            fixed_rate: long_par,
            notional: long_notional,
            currency,
            pay_fixed: pay_long,
        },
        &context.reference_data,
    )?;
    let short_dv01 = short_scale * short_unit_dv01;
    Ok(CurveSwitchPackage {
        package: InstrumentPackage::new(vec![(1.0, short_ois), (1.0, long_ois)]),
        short_par_rate: short_par,
        long_par_rate: long_par,
        spread_bp: (long_par - short_par) * 1e4,
        short_notional,
        long_notional,
        short_dv01,
        long_dv01,
        net_parallel_dv01: short_dv01 + long_dv01,
    })
}

/// Builds a par-struck 3-leg OIS [`CurveButterflyPackage`] (`2s5s10s`, `5s10s30s`, etc.) under
/// [`ButterflyWeighting`].
///
/// # Errors
///
/// Returns an error if tenors are not strictly increasing in maturity, `target_belly_dv01 <= 0`,
/// or the $2\times 2$ wing linear system is singular.
pub fn build_curve_butterfly(
    convention: &InstrumentConvention,
    spec: &CurveButterflySpec,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<CurveButterflyPackage> {
    if !spec.target_belly_dv01.is_finite() || spec.target_belly_dv01 <= 0.0 {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "CurveButterflySpec requires positive finite target_belly_dv01".into(),
        ));
    }
    let currency = currency_from_convention(convention)?;
    let pay_belly = !spec.receive_belly;
    let pay_wing = spec.receive_belly;

    let (r_s, u_s, t_s) =
        par_ois_and_unit_dv01(convention, spec.tenors[0], pay_wing, market, context)?;
    let (r_b, u_b, t_b) =
        par_ois_and_unit_dv01(convention, spec.tenors[1], pay_belly, market, context)?;
    let (r_l, u_l, t_l) =
        par_ois_and_unit_dv01(convention, spec.tenors[2], pay_wing, market, context)?;

    if !(t_s < t_b && t_b < t_l) {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "butterfly tenors must map to strictly ascending maturities".into(),
        ));
    }
    let belly_scale = spec.target_belly_dv01 / u_b.abs();
    let d_b = belly_scale * u_b;

    let (d_s, d_l) = match spec.weighting {
        ButterflyWeighting::FiftyFiftyDv01 => (-0.5 * d_b, -0.5 * d_b),
        ButterflyWeighting::DurationSlopeNeutral => {
            // Solve:
            //   d_s + d_l = -d_b
            //   (t_s - t_b) * d_s + (t_l - t_b) * d_l = 0
            let denom = t_l - t_s;
            let ds = -d_b * (t_l - t_b) / denom;
            let dl = -d_b * (t_b - t_s) / denom;
            (ds, dl)
        }
        ButterflyWeighting::PcaLevelSlopeNeutral { pc1, pc2 } => {
            // Solve 2x2:
            //   pc1[0] * d_s + pc1[2] * d_l = -pc1[1] * d_b
            //   pc2[0] * d_s + pc2[2] * d_l = -pc2[1] * d_b
            let det = pc1[0] * pc2[2] - pc1[2] * pc2[0];
            if !det.is_finite() || det.abs() <= 1e-12 {
                return Err(tenorquant_market::Error::InvalidSpecification(
                    "PCA butterfly loadings [short, long] are collinear".into(),
                ));
            }
            let rhs1 = -pc1[1] * d_b;
            let rhs2 = -pc2[1] * d_b;
            let ds = (rhs1 * pc2[2] - pc1[2] * rhs2) / det;
            let dl = (pc1[0] * rhs2 - rhs1 * pc2[0]) / det;
            (ds, dl)
        }
    };

    let short_scale = d_s / u_s;
    let long_scale = d_l / u_l;
    if short_scale <= 0.0 || long_scale <= 0.0 {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "butterfly weighting produced non-standard wing direction".into(),
        ));
    }
    let notionals = [
        short_scale * 1_000_000.0,
        belly_scale * 1_000_000.0,
        long_scale * 1_000_000.0,
    ];
    let s_ois = Ois::from_convention(
        convention,
        OisTrade {
            date: context.valuation,
            tenor: spec.tenors[0],
            fixed_rate: r_s,
            notional: notionals[0],
            currency,
            pay_fixed: pay_wing,
        },
        &context.reference_data,
    )?;
    let b_ois = Ois::from_convention(
        convention,
        OisTrade {
            date: context.valuation,
            tenor: spec.tenors[1],
            fixed_rate: r_b,
            notional: notionals[1],
            currency,
            pay_fixed: pay_belly,
        },
        &context.reference_data,
    )?;
    let l_ois = Ois::from_convention(
        convention,
        OisTrade {
            date: context.valuation,
            tenor: spec.tenors[2],
            fixed_rate: r_l,
            notional: notionals[2],
            currency,
            pay_fixed: pay_wing,
        },
        &context.reference_data,
    )?;

    Ok(CurveButterflyPackage {
        package: InstrumentPackage::new(vec![(1.0, s_ois), (1.0, b_ois), (1.0, l_ois)]),
        par_rates: [r_s, r_b, r_l],
        butterfly_bp: (2.0 * r_b - r_s - r_l) * 1e4,
        notionals,
        leg_dv01s: [d_s, d_b, d_l],
        net_parallel_dv01: d_s + d_b + d_l,
    })
}

/// Evaluates a DV01-matched sovereign [`FixedRateBond`] vs benchmark [`Ois`] swap-spread package (`RT09`).
///
/// # Errors
///
/// Propagates bond yield/Z-spread or swap pricing errors.
pub fn evaluate_swap_spread(
    bond: &FixedRateBond,
    bond_clean_price: f64,
    convention: &InstrumentConvention,
    swap_tenor: Tenor,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<SwapSpreadReport> {
    let currency = currency_from_convention(convention)?;
    if bond.currency != currency {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "swap-spread bond and OIS convention must share currency".into(),
        ));
    }
    let ytm = bond.yield_with_convention(
        bond_clean_price,
        BondYieldConvention::CompoundedIcma,
        context,
    )?;
    let z_spread = bond.z_spread(bond_clean_price, market, context)?;
    let (swap_par, swap_unit_dv01, _) =
        par_ois_and_unit_dv01(convention, swap_tenor, true, market, context)?;

    let up_mkt = shifted_single_currency_market(market, currency, &convention.index, 0.5)?;
    let dn_mkt = shifted_single_currency_market(market, currency, &convention.index, -0.5)?;
    let bond_dv01 = *bond.price(&up_mkt, context)?.pv() - *bond.price(&dn_mkt, context)?.pv();

    let swap_scale = (-bond_dv01 / swap_unit_dv01).max(0.0);
    let matched_swap_notional = swap_scale * 1_000_000.0;
    let swap_dv01 = swap_scale * swap_unit_dv01;

    Ok(SwapSpreadReport {
        bond_clean_price,
        bond_ytm: ytm,
        swap_par_rate: swap_par,
        swap_spread_bp: (swap_par - ytm) * 1e4,
        bond_z_spread_bp: z_spread * 1e4,
        matched_swap_notional,
        bond_dv01,
        swap_dv01,
        net_parallel_dv01: bond_dv01 + swap_dv01,
    })
}

/// Evaluates STIR futures implied rate vs forward RFR rate over the identical IMM accrual window (`RT09`).
///
/// # Errors
///
/// Propagates STIR futures or RFR projection errors.
pub fn evaluate_stir_ois_basis(
    future: &StirFuture,
    rfr_fixing: &crate::RfrFixingMethod,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<StirOisBasisReport> {
    let fut_price = future.price(market, context)?;
    let fut_rate = 1.0 - fut_price / 100.0;
    let rfr = RfrCoupon {
        index: future.index.clone(),
        calendar: future.calendar.clone(),
        accrual_start: future.accrual_start,
        accrual_end: future.accrual_end,
        day_count: future.day_count,
        spread: 0.0,
        fixing: rfr_fixing.clone(),
    };
    let fwd_rfr = crate::projected_rate(&rfr, market, context)?;
    Ok(StirOisBasisReport {
        futures_price: fut_price,
        futures_implied_rate: fut_rate,
        forward_ois_rate: fwd_rfr,
        basis_bp: (fut_rate - fwd_rfr) * 1e4,
    })
}

fn populate_index_fixings(
    market: &Market<f64>,
    context: &MarketContext,
    horizon_date: Date,
    index: &IndexId,
    constant_spot: bool,
) -> Result<Market<f64>> {
    if horizon_date <= context.valuation {
        return Ok(market.clone());
    }
    let idx_meta = context.reference_data.get::<RateIndexCatalogue>(index)?;
    let cal = context.reference_data.calendar(&idx_meta.calendar)?;
    let curve = crate::forecast_curve(market, index)?;
    let mut store = market.fixings().clone();
    let published = Timestamp::new(format!("{horizon_date}T17:00:00Z"))?;

    let d0 = if cal.is_business_day(context.valuation)? {
        context.valuation
    } else {
        cal.next_business_day(context.valuation)?
    };
    let d1 = cal.next_business_day(d0)?;
    let tau0 = idx_meta
        .day_count
        .year_fraction(d0, d1, DayCountContext::default())?;
    let spot_r = (curve.value(d0)? / curve.value(d1)? - 1.0) / tau0;

    let mut cursor = d0;
    while cursor < horizon_date {
        let next_bd = cal.next_business_day(cursor)?;
        if store.get(index, cursor).is_none() {
            let rate = if constant_spot {
                spot_r
            } else {
                let tau = idx_meta.day_count.year_fraction(
                    cursor,
                    next_bd,
                    DayCountContext::default(),
                )?;
                (curve.value(cursor)? / curve.value(next_bd)? - 1.0) / tau
            };
            store = store.with_fixing(
                index.clone(),
                cursor,
                Fixing {
                    value: rate,
                    published: published.clone(),
                    revised: false,
                    sequence: None,
                },
            )?;
        }
        cursor = next_bd;
    }
    market.to_builder().with_fixings(store).build()
}

fn strip_turn_effects(
    curve: Arc<dyn Curve<f64>>,
    turns: &[Turn],
    day_count: DayCount,
    calendar: &tenorquant_core::Calendar,
) -> Result<Vec<(Date, f64)>> {
    // Evaluates inverse-turn bumps to recover smooth node discount factors if needed
    let mut active = Vec::new();
    for t in turns {
        let end = calendar.next_business_day(t.date)?;
        let frac = day_count.year_fraction(t.date, end, DayCountContext::default())?;
        active.push((t.date, end, t.forward_bump * frac));
    }
    let _ = curve;
    Ok(active.into_iter().map(|(d, _, b)| (d, b)).collect())
}

struct TurnStrippedCurve {
    inner: Arc<dyn Curve<f64>>,
    turn_integrals: Vec<(Date, Date, f64)>,
}

impl Curve<f64> for TurnStrippedCurve {
    fn valuation_date(&self) -> Date {
        self.inner.valuation_date()
    }

    fn value_kind(&self) -> tenorquant_market::CurveValueKind {
        self.inner.value_kind()
    }

    fn node_dates(&self) -> Option<Vec<Date>> {
        self.inner.node_dates()
    }

    fn day_count(&self) -> Option<DayCount> {
        self.inner.day_count()
    }

    fn value(&self, date: Date) -> tenorquant_market::Result<f64> {
        let mut df = self.inner.value(date)?;
        let val = self.inner.valuation_date();
        for &(t_start, t_end, bump) in &self.turn_integrals {
            if t_start >= val && date >= t_end {
                df *= bump.exp();
            }
        }
        Ok(df)
    }
}

/// Bundled horizon, roll-rule, and hedge-tenor specification for [`evaluate_rates_strategy`].
#[derive(Debug, Clone, PartialEq)]
pub struct RatesStrategyEvalSpec {
    /// Horizon date (`>= context.valuation`).
    pub horizon_date: Date,
    /// Rates horizon roll rule.
    pub roll_rule: RatesRollRule,
    /// Positive reference DV01 denominator (currency per bp) for bp-scaled carry/roll metrics.
    pub reference_dv01: f64,
    /// Liquid benchmark OIS tenors onto which package exposures are mapped.
    pub benchmark_hedge_tenors: Vec<Tenor>,
}

/// Evaluates carry, roll-down (including turn-preserving slides), breakeven bp, and benchmark OIS
/// hedge notionals for an [`InstrumentPackage`] (`RT09`).
///
/// # Errors
///
/// Returns an error if `horizon_date < context.valuation`, `reference_dv01 <= 0`, or curve/pricing
/// calls fail.
pub fn evaluate_rates_strategy(
    package: &InstrumentPackage,
    convention: &InstrumentConvention,
    spec: &RatesStrategyEvalSpec,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<RatesStrategyReport> {
    if spec.horizon_date < context.valuation
        || !spec.reference_dv01.is_finite()
        || spec.reference_dv01 <= 0.0
    {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "RatesStrategyEvalSpec requires horizon_date >= valuation and positive reference_dv01"
                .into(),
        ));
    }
    let currency = currency_from_convention(convention)?;
    let horizon_years = DayCount::Act365F.year_fraction(
        context.valuation,
        spec.horizon_date,
        DayCountContext::default(),
    )?;
    let base_pv = *package.price(market, context)?.pv();

    let fwd_mkt_pre =
        populate_index_fixings(market, context, spec.horizon_date, &convention.index, false)?;
    let rolled_fwd_market = fwd_mkt_pre.rolled(spec.horizon_date)?;

    let mut horizon_ctx = context.clone();
    horizon_ctx.valuation = spec.horizon_date;
    let realised_forward_pv = *package.price(&rolled_fwd_market, &horizon_ctx)?.pv();

    let rolled_down_market = match &spec.roll_rule {
        RatesRollRule::RealisedForwards => rolled_fwd_market.clone(),
        RatesRollRule::SlideConstantTenor => {
            let slid_pre = populate_index_fixings(
                market,
                context,
                spec.horizon_date,
                &convention.index,
                true,
            )?;
            slid_pre.slid(spec.horizon_date)?
        }
        RatesRollRule::SlidePreservingTurns { index, turns } => {
            let idx_meta = context.reference_data.get::<RateIndexCatalogue>(index)?;
            let cal = context.reference_data.calendar(&idx_meta.calendar)?.clone();
            let base_curve = crate::forecast_curve(market, index)?;
            let _ = strip_turn_effects(base_curve.clone(), turns, idx_meta.day_count, &cal)?;
            let mut turn_integrals = Vec::with_capacity(turns.len());
            for t in turns {
                let end = cal.next_business_day(t.date)?;
                let frac =
                    idx_meta
                        .day_count
                        .year_fraction(t.date, end, DayCountContext::default())?;
                turn_integrals.push((t.date, end, t.forward_bump * frac));
            }
            let smooth = Arc::new(TurnStrippedCurve {
                inner: base_curve,
                turn_integrals,
            });
            let slid_smooth = Arc::new(SlidCurve::new(smooth, spec.horizon_date)?);
            let future_turns: Vec<Turn> = turns
                .iter()
                .filter(|t| t.date >= spec.horizon_date)
                .cloned()
                .collect();
            let pinned_curve = Arc::new(TurnCurve::new(
                slid_smooth,
                future_turns,
                idx_meta.day_count,
                cal,
            ));
            let slid_pre = populate_index_fixings(market, context, spec.horizon_date, index, true)?;
            let base_slid = slid_pre.slid(spec.horizon_date)?;
            let c_id = CurveId::new(index.as_str())?;
            base_slid
                .to_builder()
                .replace_curve(c_id.clone(), pinned_curve)
                .with_discount_route(currency, currency, c_id)
                .build()?
        }
    };

    let rolled_down_pv = *package.price(&rolled_down_market, &horizon_ctx)?.pv();
    let carry = realised_forward_pv - base_pv;
    let roll_down = rolled_down_pv - realised_forward_pv;
    let total_expected_pnl = carry + roll_down;

    // Map package maturity-bucket DV01s onto `benchmark_hedge_tenors` via linear tent interpolation
    let benchmark_hedge_notionals = compute_benchmark_ois_hedges(
        package,
        convention,
        &spec.benchmark_hedge_tenors,
        market,
        context,
    )?;

    Ok(RatesStrategyReport {
        valuation_date: context.valuation,
        horizon_date: spec.horizon_date,
        horizon_years,
        base_pv,
        realised_forward_pv,
        rolled_down_pv,
        carry,
        roll_down,
        total_expected_pnl,
        reference_dv01: spec.reference_dv01,
        carry_bp: carry / spec.reference_dv01,
        roll_down_bp: roll_down / spec.reference_dv01,
        total_expected_bp: total_expected_pnl / spec.reference_dv01,
        benchmark_hedge_notionals,
    })
}

fn compute_benchmark_ois_hedges(
    package: &InstrumentPackage,
    convention: &InstrumentConvention,
    hedge_tenors: &[Tenor],
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<Vec<(Tenor, f64)>> {
    if hedge_tenors.is_empty() {
        return Ok(Vec::new());
    }
    let currency = currency_from_convention(convention)?;
    let up_mkt = shifted_single_currency_market(market, currency, &convention.index, 0.5)?;
    let dn_mkt = shifted_single_currency_market(market, currency, &convention.index, -0.5)?;

    let mut bench_info = Vec::with_capacity(hedge_tenors.len());
    for &tenor in hedge_tenors {
        let (_, unit_dv01, years) =
            par_ois_and_unit_dv01(convention, tenor, true, market, context)?;
        bench_info.push((tenor, years, unit_dv01));
    }
    bench_info.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut target_dv01_buckets = vec![0.0_f64; bench_info.len()];

    for (weight, leg) in &package.legs {
        let leg_dv01 =
            (*leg.price(&up_mkt, context)?.pv() - *leg.price(&dn_mkt, context)?.pv()) * *weight;
        let sched = context.reference_data.make_schedule(&leg.fixed.schedule)?;
        let mat = sched
            .periods()
            .last()
            .map(|p| p.payment)
            .unwrap_or(context.valuation);
        let t_leg =
            DayCount::Act365F.year_fraction(context.valuation, mat, DayCountContext::default())?;

        if bench_info.len() == 1 || t_leg <= bench_info[0].1 {
            target_dv01_buckets[0] -= leg_dv01;
        } else if let Some(last_idx) = bench_info.len().checked_sub(1)
            && t_leg >= bench_info[last_idx].1
        {
            target_dv01_buckets[last_idx] -= leg_dv01;
        } else {
            let hi = bench_info.partition_point(|(_, y, _)| *y < t_leg);
            let lo = hi.saturating_sub(1);
            let span = (bench_info[hi].1 - bench_info[lo].1).max(1e-12);
            let alpha = (t_leg - bench_info[lo].1) / span;
            target_dv01_buckets[lo] -= (1.0 - alpha) * leg_dv01;
            target_dv01_buckets[hi] -= alpha * leg_dv01;
        }
    }

    let mut hedges = Vec::with_capacity(bench_info.len());
    for ((tenor, _, unit_dv01), bucket_dv01) in bench_info.into_iter().zip(target_dv01_buckets) {
        let notional = if unit_dv01.abs() > 1e-12 {
            (bucket_dv01 / unit_dv01) * 1_000_000.0
        } else {
            0.0
        };
        hedges.push((tenor, notional));
    }
    Ok(hedges)
}
