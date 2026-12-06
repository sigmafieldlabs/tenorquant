//! First-order quote-risk P&L explain for single-stage and chained calibration.

use std::collections::BTreeMap;

use tenorquant_core::{Currency, Date, Dual, Dual2, Matrix, ResidualScalar, VariableId};
use tenorquant_data::{FixingStore, MarketSnapshot, QuoteChange, QuoteKey};
use tenorquant_market::{
    ChainSolveResult, Error, Market, MarketContext, Result, SolverProgram, SolverStage, solve,
    solve_chain,
};

use crate::portfolio::{Portfolio, PortfolioCashflow, convert_amount};
use crate::risk::{chained_quote_hessian_matrix, quote_second_derivative};

/// A complete first-order P&L attribution in reporting-currency units.
#[derive(Debug, Clone, PartialEq)]
pub struct PnlExplain {
    /// Previous close PV.
    pub previous_pv: f64,
    /// Current close PV.
    pub current_pv: f64,
    /// Realised contractual cash between closes, converted at current FX.
    pub cashflows: f64,
    /// PV change from rolling the previous market to the current valuation date.
    pub carry: f64,
    /// Current PV minus rolled previous PV, before adding realised cash.
    pub market_move: f64,
    /// Sum of first-order quote-risk contributions.
    pub risk_explained: f64,
    /// Market move not captured by first-order quote risk, including convexity.
    pub unexplained: f64,
    /// `current_pv - previous_pv + cashflows`.
    pub total_pnl: f64,
    /// Quantity-adjusted cashflows included in `cashflows`.
    pub settled_cashflows: Vec<PortfolioCashflow>,
    /// Quote-keyed first-order P&L contributions.
    pub contributions: BTreeMap<QuoteKey, f64>,
}

/// A second-order Taylor P&L attribution, including implicit solver and cross-quote terms.
#[derive(Debug, Clone, PartialEq)]
pub struct SecondOrderPnlExplain {
    /// First-order attribution and shared accounting components.
    pub base: PnlExplain,
    /// Sum of `0.5 × quote_hessian × quote_change²` contributions, including cross terms.
    pub second_order_risk: f64,
    /// First-order plus second-order explained market move.
    pub risk_explained: f64,
    /// Market move remaining after the second-order Taylor attribution.
    pub unexplained: f64,
    /// Quote-pair second-order P&L contributions.
    pub second_order_contributions: BTreeMap<(QuoteKey, QuoteKey), f64>,
}

struct PreviousPnl<'a, T: ResidualScalar> {
    market: &'a Market<T>,
    variables: &'a [VariableId],
    parameter_sensitivity: &'a Matrix,
    quote_keys: &'a [QuoteKey],
    changes: BTreeMap<QuoteKey, QuoteChange>,
    date: Date,
    context: &'a MarketContext,
}

/// Current snapshot, calibrated market, and valuation context used for P&L explain.
pub struct PnlMarket<'a> {
    /// Current immutable market snapshot.
    pub snapshot: &'a MarketSnapshot,
    /// Current calibrated market.
    pub market: &'a Market<f64>,
    /// Current valuation and data-policy context.
    pub context: &'a MarketContext,
}

struct CurrentPnl<'a> {
    market: &'a Market<f64>,
    context: &'a MarketContext,
}

/// Explains portfolio P&L using a single previous-day calibration program.
///
/// The identity `total_pnl = carry + market_move + cashflows` holds by construction. First-order
/// quote risk explains `market_move`; convexity and unmodelled changes remain in `unexplained`.
/// Added or removed quotes are rejected because their previous/current pair is incomplete.
///
/// # Errors
///
/// Propagates calibration, pricing, FX, snapshot-diff, and matrix errors.
pub fn explain(
    portfolio: &Portfolio,
    program: &SolverProgram<Dual>,
    previous_snapshot: &MarketSnapshot,
    previous_context: &MarketContext,
    current: PnlMarket<'_>,
    reporting_currency: Currency,
) -> Result<PnlExplain> {
    if current.snapshot.as_of().date != current.context.valuation
        || current.market.fixings() != current.snapshot.fixings()
    {
        return Err(Error::InvalidSpecification(
            "current P&L snapshot, fixings, and valuation are inconsistent".into(),
        ));
    }
    let previous = solve(program.clone(), previous_snapshot, previous_context)?;
    explain_solved(
        portfolio,
        PreviousPnl {
            market: &previous.market,
            variables: &previous.variables,
            parameter_sensitivity: &previous.parameter_sensitivity,
            quote_keys: &previous.quote_keys,
            changes: previous_snapshot.diff(current.snapshot).changes,
            date: previous_snapshot.as_of().date,
            context: previous_context,
        },
        CurrentPnl {
            market: current.market,
            context: current.context,
        },
        reporting_currency,
    )
}

/// Explains portfolio P&L with a second-order Taylor expansion in canonical quote changes.
///
/// Every ordered quote pair contributes `0.5 × H_ij × Δq_i × Δq_j`, where the Hessian includes
/// direct PV second derivatives and implicit calibration terms. The first-order accounting,
/// carry, cash conversion, and incomplete-diff validation are identical to [`explain`].
/// Chained second-order attribution is intentionally a separate design step.
///
/// # Errors
///
/// Propagates calibration, pricing, FX, snapshot-diff, Hessian, and matrix errors.
pub fn explain_second_order(
    portfolio: &Portfolio,
    program: &SolverProgram<Dual2>,
    previous_snapshot: &MarketSnapshot,
    previous_context: &MarketContext,
    current: PnlMarket<'_>,
    reporting_currency: Currency,
) -> Result<SecondOrderPnlExplain> {
    if current.snapshot.as_of().date != current.context.valuation
        || current.market.fixings() != current.snapshot.fixings()
    {
        return Err(Error::InvalidSpecification(
            "current P&L snapshot, fixings, and valuation are inconsistent".into(),
        ));
    }
    let previous = solve(program.clone(), previous_snapshot, previous_context)?;
    let changes = previous_snapshot.diff(current.snapshot).changes;
    let base = explain_solved(
        portfolio,
        PreviousPnl {
            market: &previous.market,
            variables: &previous.variables,
            parameter_sensitivity: &previous.parameter_sensitivity,
            quote_keys: &previous.quote_keys,
            changes: changes.clone(),
            date: previous_snapshot.as_of().date,
            context: previous_context,
        },
        CurrentPnl {
            market: current.market,
            context: current.context,
        },
        reporting_currency,
    )?;
    let hessians = previous
        .model_hessians
        .as_ref()
        .ok_or_else(|| Error::InvalidSpecification("Dual2 solve did not return Hessians".into()))?;
    let pv = portfolio.pv(&previous.market, previous_context, reporting_currency)?;
    let mut second_order_contributions = BTreeMap::new();
    let mut second_order_risk = 0.0;
    for (first_index, first_key) in previous.quote_keys.iter().enumerate() {
        let first_change = canonical_change(&changes, first_key)?;
        for (second_index, second_key) in previous.quote_keys.iter().enumerate() {
            let second_change = canonical_change(&changes, second_key)?;
            let second_derivative = quote_second_derivative(
                &pv.total,
                &previous.variables,
                &previous.parameter_sensitivity,
                hessians,
                first_index,
                second_index,
            )?;
            let contribution = 0.5 * second_derivative * first_change * second_change;
            second_order_risk += contribution;
            second_order_contributions
                .insert((first_key.clone(), second_key.clone()), contribution);
        }
    }
    let risk_explained = base.risk_explained + second_order_risk;
    Ok(SecondOrderPnlExplain {
        unexplained: base.market_move - risk_explained,
        base,
        second_order_risk,
        risk_explained,
        second_order_contributions,
    })
}

fn canonical_change(changes: &BTreeMap<QuoteKey, QuoteChange>, key: &QuoteKey) -> Result<f64> {
    let Some(change) = changes.get(key) else {
        return Ok(0.0);
    };
    let from = change.from.as_ref().ok_or_else(|| {
        Error::InvalidSpecification(format!("quote {key} was added between closes"))
    })?;
    let to = change.to.as_ref().ok_or_else(|| {
        Error::InvalidSpecification(format!("quote {key} was removed between closes"))
    })?;
    Ok(to.value - from.value)
}

/// Explains portfolio P&L through a previous-day calibration chain.
///
/// Previous and current stage lists must have matching names and a common close date within each
/// list. Quote diffs are merged in chain order and risk includes implicit upstream dependencies.
///
/// # Errors
///
/// Propagates chain, pricing, FX, snapshot-diff, and matrix errors.
pub fn explain_chain(
    portfolio: &Portfolio,
    previous_stages: &[SolverStage<Dual>],
    current_stages: &[SolverStage<Dual>],
    previous_context: &MarketContext,
    current_market: &Market<f64>,
    current_context: &MarketContext,
    reporting_currency: Currency,
) -> Result<PnlExplain> {
    let (changes, previous_date) = chain_pnl_inputs(
        previous_stages,
        current_stages,
        current_market,
        current_context,
    )?;
    let previous = solve_chain(previous_stages, previous_context)?;
    explain_solved(
        portfolio,
        PreviousPnl {
            market: &previous.market,
            variables: &previous.variables,
            parameter_sensitivity: &previous.parameter_sensitivity,
            quote_keys: &previous.quote_keys,
            changes,
            date: previous_date,
            context: previous_context,
        },
        CurrentPnl {
            market: current_market,
            context: current_context,
        },
        reporting_currency,
    )
}

/// Explains portfolio P&L to second order through every ordered calibration stage.
///
/// Every ordered quote pair contributes `0.5 × H_ij × Δq_i × Δq_j`. The Hessian composes direct
/// parameter curvature with the full parent-Hessian recurrence, including mixed cross-stage gamma.
/// Carry, realised cashflows, FX conversion, and incomplete-diff checks match [`explain_chain`].
///
/// # Errors
///
/// Propagates chain, pricing, FX, snapshot-diff, Hessian, and matrix errors.
pub fn explain_chain_second_order(
    portfolio: &Portfolio,
    previous_stages: &[SolverStage<Dual2>],
    current_stages: &[SolverStage<Dual2>],
    previous_context: &MarketContext,
    current_market: &Market<f64>,
    current_context: &MarketContext,
    reporting_currency: Currency,
) -> Result<SecondOrderPnlExplain> {
    let previous = solve_chain(previous_stages, previous_context)?;
    explain_solved_second_order(
        portfolio,
        PreSolvedPrevious {
            chain: &previous,
            scalar_market: None,
            stages: previous_stages,
            context: previous_context,
        },
        current_stages,
        current_market,
        current_context,
        reporting_currency,
    )
}

/// Pre-solved previous `Dual2` chain, stage inputs, and optional scalar market for
/// [`explain_solved_second_order`].
pub struct PreSolvedPrevious<'a> {
    /// Solved previous-close `Dual2` chain.
    pub chain: &'a ChainSolveResult<Dual2>,
    /// Optional scalar `Market<f64>` on the previous close for fast rolled-carry evaluation.
    pub scalar_market: Option<&'a Market<f64>>,
    /// Ordered previous-close calibration stages.
    pub stages: &'a [SolverStage<Dual2>],
    /// Previous-close valuation context.
    pub context: &'a MarketContext,
}

/// Explains portfolio P&L to second order reusing a pre-solved [`ChainSolveResult<Dual2>`] and an
/// optional scalar previous market for fast rolled-carry evaluation.
///
/// # Errors
///
/// Propagates pricing, FX, snapshot-diff, Hessian, and matrix errors.
pub fn explain_solved_second_order(
    portfolio: &Portfolio,
    pre_solved: PreSolvedPrevious<'_>,
    current_stages: &[SolverStage<Dual2>],
    current_market: &Market<f64>,
    current_context: &MarketContext,
    reporting_currency: Currency,
) -> Result<SecondOrderPnlExplain> {
    let previous = pre_solved.chain;
    let previous_context = pre_solved.context;
    let (changes, previous_date) = chain_pnl_inputs(
        pre_solved.stages,
        current_stages,
        current_market,
        current_context,
    )?;
    if previous_date >= current_context.valuation || previous_context.valuation != previous_date {
        return Err(Error::InvalidSpecification(
            "P&L dates are not strictly ordered with valuation contexts".into(),
        ));
    }
    let parameter_hessians = previous.parameter_hessians.as_ref().ok_or_else(|| {
        Error::InvalidSpecification("Dual2 chain solve did not return parameter Hessians".into())
    })?;
    let pv = portfolio.pv(&previous.market, previous_context, reporting_currency)?;
    let previous_pv = pv.total.value();
    let mut rolled_context = previous_context.clone();
    rolled_context.valuation = current_context.valuation;
    let rolled_pv = if let Some(scalar_mkt) = pre_solved.scalar_market {
        let rolled = scalar_mkt.rolled(current_context.valuation)?;
        portfolio
            .pv(&rolled, &rolled_context, reporting_currency)?
            .total
    } else {
        let rolled = previous.market.rolled(current_context.valuation)?;
        portfolio
            .pv(&rolled, &rolled_context, reporting_currency)?
            .total
            .value()
    };
    let current_pv = portfolio
        .pv(current_market, current_context, reporting_currency)?
        .total;

    let mut gradient = vec![0.0; previous.variables.len()];
    for (index, variable) in previous.variables.iter().enumerate() {
        *gradient.get_mut(index).ok_or_else(dimension_error)? = pv.total.derivative(variable);
    }
    if previous.parameter_sensitivity.rows() != previous.variables.len()
        || previous.parameter_sensitivity.columns() != previous.quote_keys.len()
    {
        return Err(dimension_error());
    }
    let mut contributions = BTreeMap::new();
    let mut first_order_risk = 0.0;
    for (key, change) in &changes {
        let from = change.from.as_ref().ok_or_else(|| {
            Error::InvalidSpecification(format!("quote {key} was added between closes"))
        })?;
        let to = change.to.as_ref().ok_or_else(|| {
            Error::InvalidSpecification(format!("quote {key} was removed between closes"))
        })?;
        let column = previous
            .quote_keys
            .iter()
            .position(|candidate| candidate == key)
            .ok_or_else(|| Error::MissingData(format!("previous quote-risk column for {key}")))?;
        let mut sensitivity = 0.0;
        for (row, derivative) in gradient.iter().enumerate() {
            sensitivity += derivative * previous.parameter_sensitivity.get(row, column)?;
        }
        let contribution = sensitivity * (to.value - from.value);
        first_order_risk += contribution;
        contributions.insert(key.clone(), contribution);
    }
    let settled_cashflows =
        portfolio.cashflows_between(previous_date, current_context.valuation)?;
    let mut cashflows = 0.0;
    for flow in &settled_cashflows {
        cashflows += convert_amount(
            current_market,
            flow.currency,
            reporting_currency,
            flow.conversion,
            flow.amount,
        )?;
    }
    let carry = rolled_pv - previous_pv;
    let market_move = current_pv - rolled_pv;
    let base = PnlExplain {
        previous_pv,
        current_pv,
        cashflows,
        carry,
        market_move,
        risk_explained: first_order_risk,
        unexplained: market_move - first_order_risk,
        total_pnl: current_pv - previous_pv + cashflows,
        settled_cashflows,
        contributions,
    };

    let hess_mat = chained_quote_hessian_matrix(
        &pv.total,
        &previous.variables,
        &previous.parameter_sensitivity,
        parameter_hessians,
    )?;
    let mut quote_changes = Vec::with_capacity(previous.quote_keys.len());
    for key in &previous.quote_keys {
        quote_changes.push(canonical_change(&changes, key)?);
    }
    let mut second_order_contributions = BTreeMap::new();
    let mut second_order_risk = 0.0;
    for (first_index, (first_key, &first_change)) in
        previous.quote_keys.iter().zip(&quote_changes).enumerate()
    {
        for (second_index, (second_key, &second_change)) in
            previous.quote_keys.iter().zip(&quote_changes).enumerate()
        {
            let second_derivative = hess_mat.get(first_index, second_index)?;
            let contribution = 0.5 * second_derivative * first_change * second_change;
            second_order_risk += contribution;
            second_order_contributions
                .insert((first_key.clone(), second_key.clone()), contribution);
        }
    }
    let risk_explained = base.risk_explained + second_order_risk;
    Ok(SecondOrderPnlExplain {
        unexplained: base.market_move - risk_explained,
        base,
        second_order_risk,
        risk_explained,
        second_order_contributions,
    })
}

fn chain_pnl_inputs<T: tenorquant_core::Real>(
    previous_stages: &[SolverStage<T>],
    current_stages: &[SolverStage<T>],
    current_market: &Market<f64>,
    current_context: &MarketContext,
) -> Result<(BTreeMap<QuoteKey, QuoteChange>, Date)> {
    if previous_stages.len() != current_stages.len() || previous_stages.is_empty() {
        return Err(Error::InvalidSpecification(
            "P&L chains must be non-empty and have matching stage counts".into(),
        ));
    }
    let mut changes = BTreeMap::new();
    for (previous, current) in previous_stages.iter().zip(current_stages) {
        if previous.name != current.name {
            return Err(Error::InvalidSpecification(
                "P&L chain stage names differ".into(),
            ));
        }
        for (key, change) in previous.snapshot.diff(&current.snapshot).changes {
            if changes.insert(key, change).is_some() {
                return Err(Error::InvalidSpecification(
                    "P&L chain repeats a quote across stages".into(),
                ));
            }
        }
    }
    let previous_date = chain_date(previous_stages)?;
    let current_date = chain_date(current_stages)?;
    let current_fixings =
        merged_snapshot_fixings(current_stages.iter().map(|stage| &stage.snapshot))?;
    if current_date != current_context.valuation || current_market.fixings() != &current_fixings {
        return Err(Error::InvalidSpecification(
            "current chain close, fixings, and valuation are inconsistent".into(),
        ));
    }
    Ok((changes, previous_date))
}

fn merged_snapshot_fixings<'a>(
    snapshots: impl IntoIterator<Item = &'a MarketSnapshot>,
) -> Result<FixingStore> {
    let mut result = FixingStore::new();
    for snapshot in snapshots {
        for (index, date, fixing) in snapshot.fixings().publications() {
            result = result.with_fixing(index, date, fixing)?;
        }
    }
    Ok(result)
}

fn chain_date<T: tenorquant_core::Real>(stages: &[SolverStage<T>]) -> Result<Date> {
    let first = stages
        .first()
        .ok_or_else(|| Error::InvalidSpecification("calibration chain is empty".into()))?
        .snapshot
        .as_of()
        .date;
    if stages
        .iter()
        .any(|stage| stage.snapshot.as_of().date != first)
    {
        return Err(Error::InvalidSpecification(
            "calibration stages have different close dates".into(),
        ));
    }
    Ok(first)
}

fn explain_solved<T: ResidualScalar + tenorquant_pricing::InstrumentScalar>(
    portfolio: &Portfolio,
    previous: PreviousPnl<'_, T>,
    current: CurrentPnl<'_>,
    reporting_currency: Currency,
) -> Result<PnlExplain> {
    if previous.date >= current.context.valuation || previous.context.valuation != previous.date {
        return Err(Error::InvalidSpecification(
            "P&L dates are not strictly ordered with valuation contexts".into(),
        ));
    }
    let previous_value = portfolio.pv(previous.market, previous.context, reporting_currency)?;
    let previous_pv = previous_value.total.value();
    let rolled_market = previous.market.rolled(current.context.valuation)?;
    let mut rolled_context = previous.context.clone();
    rolled_context.valuation = current.context.valuation;
    let rolled_pv = portfolio
        .pv(&rolled_market, &rolled_context, reporting_currency)?
        .total
        .value();
    let current_pv = portfolio
        .pv(current.market, current.context, reporting_currency)?
        .total;

    let mut gradient = vec![0.0; previous.variables.len()];
    for (index, variable) in previous.variables.iter().enumerate() {
        *gradient.get_mut(index).ok_or_else(dimension_error)? =
            previous_value.total.derivative(variable);
    }
    if previous.parameter_sensitivity.rows() != previous.variables.len()
        || previous.parameter_sensitivity.columns() != previous.quote_keys.len()
    {
        return Err(dimension_error());
    }
    let mut contributions = BTreeMap::new();
    let mut risk_explained = 0.0;
    for (key, change) in previous.changes {
        let from = change.from.ok_or_else(|| {
            Error::InvalidSpecification(format!("quote {key} was added between closes"))
        })?;
        let to = change.to.ok_or_else(|| {
            Error::InvalidSpecification(format!("quote {key} was removed between closes"))
        })?;
        let column = previous
            .quote_keys
            .iter()
            .position(|candidate| *candidate == key)
            .ok_or_else(|| Error::MissingData(format!("previous quote-risk column for {key}")))?;
        let mut sensitivity = 0.0;
        for (row, derivative) in gradient.iter().enumerate() {
            sensitivity += derivative * previous.parameter_sensitivity.get(row, column)?;
        }
        let contribution = sensitivity * (to.value - from.value);
        risk_explained += contribution;
        contributions.insert(key, contribution);
    }

    let settled_cashflows =
        portfolio.cashflows_between(previous.date, current.context.valuation)?;
    let mut cashflows = 0.0;
    for flow in &settled_cashflows {
        cashflows += convert_amount(
            current.market,
            flow.currency,
            reporting_currency,
            flow.conversion,
            flow.amount,
        )?;
    }
    let carry = rolled_pv - previous_pv;
    let market_move = current_pv - rolled_pv;
    let unexplained = market_move - risk_explained;
    Ok(PnlExplain {
        previous_pv,
        current_pv,
        cashflows,
        carry,
        market_move,
        risk_explained,
        unexplained,
        total_pnl: current_pv - previous_pv + cashflows,
        settled_cashflows,
        contributions,
    })
}

fn dimension_error() -> Error {
    Error::InvalidSpecification("P&L quote-risk dimensions are inconsistent".into())
}

#[cfg(test)]
mod tests {
    use super::merged_snapshot_fixings;
    use tenorquant_core::Date;
    use tenorquant_data::{AsOf, Fixing, IndexId, MarketSnapshot, SnapshotBuilder, Timestamp};

    fn snapshot(fixing: Fixing) -> tenorquant_market::Result<MarketSnapshot> {
        Ok(SnapshotBuilder::new(AsOf {
            date: Date::from_ymd(2026, 1, 31)?,
            close: "TEST".parse()?,
        })
        .with_fixing("US.CPI".parse()?, Date::from_ymd(2026, 1, 1)?, fixing)?
        .build("2026.01")?)
    }

    #[test]
    fn pnl_merge_preserves_all_fixing_vintages() -> tenorquant_market::Result<()> {
        let original = snapshot(Fixing {
            value: 100.0,
            published: Timestamp::new("2026-01-10T12:00:00Z")?,
            revised: false,
            sequence: None,
        })?;
        let revised = snapshot(Fixing {
            value: 101.0,
            published: Timestamp::new("2026-01-20T12:00:00Z")?,
            revised: true,
            sequence: None,
        })?;
        let merged = merged_snapshot_fixings([&original, &revised])?;
        assert_eq!(merged.publications().len(), 2);
        let index: IndexId = "US.CPI".parse()?;
        let date = Date::from_ymd(2026, 1, 1)?;
        assert_eq!(
            merged.get(&index, date).map(|fixing| fixing.value),
            Some(101.0)
        );
        let cutoff = Timestamp::new("2026-01-15T12:00:00Z")?;
        assert_eq!(
            merged
                .get_known_at(&index, date, &cutoff)
                .map(|fixing| fixing.value),
            Some(100.0)
        );
        Ok(())
    }
}
