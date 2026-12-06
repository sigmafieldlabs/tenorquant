//! Causal static analyzer and [`MarketRequirements`] extractor for [`Payoff`] programs (`PR02`).

use std::collections::{BTreeSet, HashSet};

use tenorquant_core::{Currency, Date};
use tenorquant_market::{Error, MarketRequirements, Result};

use crate::payoff::{Cond, Expr, ObservableRegistry, PAYOFF_SCHEMA_VERSION, Payoff, Stmt};

/// Static metadata extracted by [`analyse_payoff`] (`PR02`).
#[derive(Debug, Clone)]
pub struct PayoffAnalysis {
    /// Sorted unique observation dates across all [`Expr::Observe`] nodes.
    pub observation_dates: BTreeSet<Date>,
    /// Sorted unique cash payment dates across all [`Stmt::Pay`] nodes.
    pub payment_dates: BTreeSet<Date>,
    /// Sorted unique decision dates across all [`crate::payoff::PayoffEvent`]s.
    pub decision_dates: BTreeSet<Date>,
    /// Sorted unique symbolic observable names referenced in the payoff.
    pub observables: BTreeSet<String>,
    /// Sorted unique payment currencies referenced in the payoff (plus `reporting_currency`).
    pub currencies: BTreeSet<Currency>,
    /// Whether the payoff contains any [`Stmt::Terminate`] statement.
    pub can_terminate_early: bool,
}

impl PayoffAnalysis {
    /// Builds [`MarketRequirements`] for pricing `payoff` as of `valuation`, adding discount routes
    /// for all active payment currencies and historical [`tenorquant_data::IndexId`] fixings for
    /// past observation dates (`obs_date < valuation`).
    pub fn market_requirements(
        &self,
        payoff: &Payoff,
        registry: &ObservableRegistry,
        valuation: Date,
    ) -> MarketRequirements {
        let mut reqs = MarketRequirements::new();
        for &ccy in &self.currencies {
            reqs.add_discount_route(ccy, payoff.collateral_currency);
        }
        for obs_name in &self.observables {
            if let Some(spec) = registry.get(obs_name)
                && let Some(idx_id) = &spec.index_id
            {
                for event in &payoff.events {
                    collect_historical_fixings_in_stmts(
                        &event.statements,
                        obs_name,
                        idx_id,
                        valuation,
                        &mut reqs,
                    );
                }
            }
        }
        reqs
    }
}

fn collect_historical_fixings_in_stmts(
    stmts: &[Stmt],
    target_obs: &str,
    idx_id: &tenorquant_data::IndexId,
    valuation: Date,
    reqs: &mut MarketRequirements,
) {
    for stmt in stmts {
        match stmt {
            Stmt::Let { value, .. } | Stmt::SetState { value, .. } => {
                collect_historical_fixings_in_expr(value, target_obs, idx_id, valuation, reqs);
            }
            Stmt::Pay { amount, .. } => {
                collect_historical_fixings_in_expr(amount, target_obs, idx_id, valuation, reqs);
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
            } => {
                collect_historical_fixings_in_cond(cond, target_obs, idx_id, valuation, reqs);
                collect_historical_fixings_in_stmts(then_body, target_obs, idx_id, valuation, reqs);
                collect_historical_fixings_in_stmts(else_body, target_obs, idx_id, valuation, reqs);
            }
            Stmt::Terminate => {}
        }
    }
}

fn collect_historical_fixings_in_cond(
    cond: &Cond,
    target_obs: &str,
    idx_id: &tenorquant_data::IndexId,
    valuation: Date,
    reqs: &mut MarketRequirements,
) {
    match cond {
        Cond::Compare { left, right, .. } => {
            collect_historical_fixings_in_expr(left, target_obs, idx_id, valuation, reqs);
            collect_historical_fixings_in_expr(right, target_obs, idx_id, valuation, reqs);
        }
        Cond::Between {
            value,
            lower,
            upper,
        } => {
            collect_historical_fixings_in_expr(value, target_obs, idx_id, valuation, reqs);
            collect_historical_fixings_in_expr(lower, target_obs, idx_id, valuation, reqs);
            collect_historical_fixings_in_expr(upper, target_obs, idx_id, valuation, reqs);
        }
        Cond::And { left, right } | Cond::Or { left, right } => {
            collect_historical_fixings_in_cond(left, target_obs, idx_id, valuation, reqs);
            collect_historical_fixings_in_cond(right, target_obs, idx_id, valuation, reqs);
        }
        Cond::Not { arg } => {
            collect_historical_fixings_in_cond(arg, target_obs, idx_id, valuation, reqs);
        }
    }
}

fn collect_historical_fixings_in_expr(
    expr: &Expr,
    target_obs: &str,
    idx_id: &tenorquant_data::IndexId,
    valuation: Date,
    reqs: &mut MarketRequirements,
) {
    match expr {
        Expr::Const { .. } | Expr::Var { .. } => {}
        Expr::Observe { observable, date } => {
            if observable == target_obs && *date < valuation {
                reqs.add_fixing(idx_id.clone(), *date);
            }
        }
        Expr::Unary { arg, .. } => {
            collect_historical_fixings_in_expr(arg, target_obs, idx_id, valuation, reqs);
        }
        Expr::Binary { left, right, .. } => {
            collect_historical_fixings_in_expr(left, target_obs, idx_id, valuation, reqs);
            collect_historical_fixings_in_expr(right, target_obs, idx_id, valuation, reqs);
        }
        Expr::Select {
            cond,
            then_expr,
            else_expr,
        } => {
            collect_historical_fixings_in_cond(cond, target_obs, idx_id, valuation, reqs);
            collect_historical_fixings_in_expr(then_expr, target_obs, idx_id, valuation, reqs);
            collect_historical_fixings_in_expr(else_expr, target_obs, idx_id, valuation, reqs);
        }
    }
}

/// Validates causal structure, variable scoping, finite constants, and payment dates of `payoff`,
/// returning a [`PayoffAnalysis`] summary (`PR02`).
///
/// Enforces:
/// 1. `schema_version == 1` and non-empty `name` / `events`;
/// 2. Non-decreasing chronological `decision_date` across events;
/// 3. **No lookahead**: every `Observe { date }` inside an event satisfies `date <= event.decision_date`;
/// 4. **Causal settlement**: every `Pay { payment_date }` satisfies `payment_date >= event.decision_date`;
/// 5. **Defined variables**: every `Var { name }` is either a declared `initial_state` register or
///    bound by a preceding in-scope `Let`, and every `SetState { name }` targets a declared
///    `initial_state` register.
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] with a descriptive diagnostic on any violation.
pub fn analyse_payoff(payoff: &Payoff) -> Result<PayoffAnalysis> {
    if payoff.schema_version != PAYOFF_SCHEMA_VERSION {
        return Err(Error::InvalidSpecification(format!(
            "unsupported Payoff schema_version {} (expected {})",
            payoff.schema_version, PAYOFF_SCHEMA_VERSION
        )));
    }
    if payoff.name.trim().is_empty() {
        return Err(Error::InvalidSpecification(
            "Payoff name must not be empty".into(),
        ));
    }
    if payoff.events.is_empty() {
        return Err(Error::InvalidSpecification(
            "Payoff must contain at least one PayoffEvent".into(),
        ));
    }
    for (reg, val) in &payoff.initial_state {
        if reg.trim().is_empty() || !val.is_finite() {
            return Err(Error::InvalidSpecification(format!(
                "Payoff initial_state register {reg:?} must be non-empty and finite"
            )));
        }
    }

    let state_vars: HashSet<String> = payoff.initial_state.keys().cloned().collect();
    let mut analysis = PayoffAnalysis {
        observation_dates: BTreeSet::new(),
        payment_dates: BTreeSet::new(),
        decision_dates: BTreeSet::new(),
        observables: BTreeSet::new(),
        currencies: BTreeSet::new(),
        can_terminate_early: false,
    };
    analysis.currencies.insert(payoff.reporting_currency);

    let mut prev_decision: Option<Date> = None;
    for event in &payoff.events {
        if let Some(prev) = prev_decision
            && event.decision_date < prev
        {
            return Err(Error::InvalidSpecification(format!(
                "Payoff events must be in chronological order: {} precedes {}",
                event.decision_date, prev
            )));
        }
        prev_decision = Some(event.decision_date);
        analysis.decision_dates.insert(event.decision_date);

        let mut locals = HashSet::new();
        check_stmts(
            &event.statements,
            event.decision_date,
            &state_vars,
            &mut locals,
            &mut analysis,
        )?;
    }

    Ok(analysis)
}

fn check_stmts(
    stmts: &[Stmt],
    decision_date: Date,
    state_vars: &HashSet<String>,
    locals: &mut HashSet<String>,
    analysis: &mut PayoffAnalysis,
) -> Result<()> {
    for stmt in stmts {
        match stmt {
            Stmt::Let { name, value } => {
                if name.trim().is_empty() {
                    return Err(Error::InvalidSpecification(
                        "Let binding variable name must not be empty".into(),
                    ));
                }
                if state_vars.contains(name) {
                    return Err(Error::InvalidSpecification(format!(
                        "Let binding {name:?} shadows persistent state register; use `set {name} = ...`"
                    )));
                }
                check_expr(value, decision_date, state_vars, locals, analysis)?;
                locals.insert(name.clone());
            }
            Stmt::SetState { name, value } => {
                if !state_vars.contains(name) {
                    return Err(Error::InvalidSpecification(format!(
                        "SetState targets undeclared state register {name:?}"
                    )));
                }
                check_expr(value, decision_date, state_vars, locals, analysis)?;
            }
            Stmt::Pay {
                amount,
                currency,
                payment_date,
            } => {
                if *payment_date < decision_date {
                    return Err(Error::InvalidSpecification(format!(
                        "Pay payment_date {} precedes event decision_date {}",
                        payment_date, decision_date
                    )));
                }
                check_expr(amount, decision_date, state_vars, locals, analysis)?;
                analysis.payment_dates.insert(*payment_date);
                analysis.currencies.insert(*currency);
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
            } => {
                check_cond(cond, decision_date, state_vars, locals, analysis)?;
                let mut then_locals = locals.clone();
                check_stmts(
                    then_body,
                    decision_date,
                    state_vars,
                    &mut then_locals,
                    analysis,
                )?;
                let mut else_locals = locals.clone();
                check_stmts(
                    else_body,
                    decision_date,
                    state_vars,
                    &mut else_locals,
                    analysis,
                )?;
            }
            Stmt::Terminate => {
                analysis.can_terminate_early = true;
            }
        }
    }
    Ok(())
}

fn check_cond(
    cond: &Cond,
    decision_date: Date,
    state_vars: &HashSet<String>,
    locals: &HashSet<String>,
    analysis: &mut PayoffAnalysis,
) -> Result<()> {
    match cond {
        Cond::Compare { left, right, .. } => {
            check_expr(left, decision_date, state_vars, locals, analysis)?;
            check_expr(right, decision_date, state_vars, locals, analysis)?;
        }
        Cond::Between {
            value,
            lower,
            upper,
        } => {
            check_expr(value, decision_date, state_vars, locals, analysis)?;
            check_expr(lower, decision_date, state_vars, locals, analysis)?;
            check_expr(upper, decision_date, state_vars, locals, analysis)?;
        }
        Cond::And { left, right } | Cond::Or { left, right } => {
            check_cond(left, decision_date, state_vars, locals, analysis)?;
            check_cond(right, decision_date, state_vars, locals, analysis)?;
        }
        Cond::Not { arg } => {
            check_cond(arg, decision_date, state_vars, locals, analysis)?;
        }
    }
    Ok(())
}

fn check_expr(
    expr: &Expr,
    decision_date: Date,
    state_vars: &HashSet<String>,
    locals: &HashSet<String>,
    analysis: &mut PayoffAnalysis,
) -> Result<()> {
    match expr {
        Expr::Const { value } => {
            if !value.is_finite() {
                return Err(Error::InvalidSpecification(
                    "Payoff literal constant must be finite".into(),
                ));
            }
        }
        Expr::Var { name } => {
            if !locals.contains(name) && !state_vars.contains(name) {
                return Err(Error::InvalidSpecification(format!(
                    "Payoff references undefined variable {name:?} on {decision_date}"
                )));
            }
        }
        Expr::Observe { observable, date } => {
            if observable.trim().is_empty() {
                return Err(Error::InvalidSpecification(
                    "Observe observable identifier must not be empty".into(),
                ));
            }
            if *date > decision_date {
                return Err(Error::InvalidSpecification(format!(
                    "causal lookahead violation: observe({observable:?}, {date}) > decision_date {decision_date}"
                )));
            }
            analysis.observation_dates.insert(*date);
            analysis.observables.insert(observable.clone());
        }
        Expr::Unary { arg, .. } => {
            check_expr(arg, decision_date, state_vars, locals, analysis)?;
        }
        Expr::Binary { left, right, .. } => {
            check_expr(left, decision_date, state_vars, locals, analysis)?;
            check_expr(right, decision_date, state_vars, locals, analysis)?;
        }
        Expr::Select {
            cond,
            then_expr,
            else_expr,
        } => {
            check_cond(cond, decision_date, state_vars, locals, analysis)?;
            check_expr(then_expr, decision_date, state_vars, locals, analysis)?;
            check_expr(else_expr, decision_date, state_vars, locals, analysis)?;
        }
    }
    Ok(())
}
