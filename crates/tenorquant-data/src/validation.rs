//! Snapshot validation with stable, ordered diagnostics.

use std::collections::{BTreeMap, BTreeSet};

use tenorquant_core::{Date, Diagnostic, DiagnosticCode, Diagnostics, Severity};

use crate::{
    ConventionId, IndexId, InstrumentKey, MarketSnapshot, Measure, QuoteKey, Result, Side,
};

/// Rules controlling which snapshot conditions produce warnings or errors.
#[derive(Debug, Clone)]
pub struct ValidationRules {
    /// Maximum quote age in calendar days before an additional age warning.
    pub max_quote_age_days: i64,
    /// Relative move from the previous snapshot that triggers an outlier warning.
    pub outlier_fraction: f64,
    /// Quotes required by a calculation or curveset.
    pub required_quotes: BTreeSet<QuoteKey>,
    /// Fixings required by a calculation or portfolio.
    pub required_fixings: BTreeSet<(IndexId, Date)>,
    /// Known conventions. An empty set disables the unknown-convention check.
    pub known_conventions: BTreeSet<ConventionId>,
}

impl Default for ValidationRules {
    fn default() -> Self {
        Self {
            max_quote_age_days: 1,
            outlier_fraction: 0.25,
            required_quotes: BTreeSet::new(),
            required_fixings: BTreeSet::new(),
            known_conventions: BTreeSet::new(),
        }
    }
}

/// Validates a snapshot, optionally comparing quotes with a previous close.
///
/// # Errors
///
/// Returns an error only for malformed timestamps or stable diagnostic-code construction. Snapshot
/// problems are returned as diagnostics rather than promoted automatically to errors.
pub fn validate(
    snapshot: &MarketSnapshot,
    previous: Option<&MarketSnapshot>,
    rules: &ValidationRules,
) -> Result<Diagnostics> {
    let mut diagnostics = Diagnostics::new();
    for key in &rules.required_quotes {
        if snapshot.quote(key).is_none() {
            add(
                &mut diagnostics,
                Severity::Error,
                "data.marketdata.missing-quote",
                format!("required quote {key} is missing"),
                Some(key.to_string()),
            )?;
        }
    }
    for (index, date) in &rules.required_fixings {
        if snapshot.fixings().get(index, *date).is_none() {
            let context = format!("{index}|{date}");
            add(
                &mut diagnostics,
                Severity::Error,
                "data.marketdata.missing-fixing",
                format!("required fixing {index} on {date} is missing"),
                Some(context),
            )?;
        }
    }

    let mut bid_ask: BTreeMap<(InstrumentKey, Measure), (Option<QuoteKey>, Option<QuoteKey>)> =
        BTreeMap::new();
    for (key, quote) in snapshot.quotes() {
        if let InstrumentKey::Template(template) = &key.instrument
            && !rules.known_conventions.is_empty()
            && !rules.known_conventions.contains(&template.convention)
        {
            add(
                &mut diagnostics,
                Severity::Error,
                "data.marketdata.unknown-convention",
                format!("unknown convention {}", template.convention),
                Some(template.convention.to_string()),
            )?;
        }
        if matches!(key.measure, Measure::NormalVol | Measure::LognormalVol) && quote.value < 0.0 {
            add(
                &mut diagnostics,
                Severity::Error,
                "data.marketdata.unit-sanity",
                format!("negative volatility for {key}"),
                Some(key.to_string()),
            )?;
        }
        if matches!(
            key.measure,
            Measure::ParRate | Measure::ZeroRate | Measure::Spread
        ) && quote.value.abs() > 1.0
        {
            add(
                &mut diagnostics,
                Severity::Warning,
                "data.marketdata.unit-sanity",
                format!("rate magnitude exceeds 100% for {key}"),
                Some(key.to_string()),
            )?;
        }
        if quote.status == crate::QuoteStatus::Stale {
            add(
                &mut diagnostics,
                Severity::Warning,
                "data.marketdata.stale-quote",
                format!("quote {key} is marked stale"),
                Some(key.to_string()),
            )?;
        }
        let age = quote.observed.date()?.days_until(snapshot.as_of().date);
        if i64::from(age) > rules.max_quote_age_days {
            add(
                &mut diagnostics,
                Severity::Warning,
                "data.marketdata.stale-quote",
                format!("quote {key} is {age} calendar days old"),
                Some(key.to_string()),
            )?;
        }
        if let Some(previous) = previous
            && let Some(before) = previous.quote(key)
        {
            let scale = before.value.abs().max(1e-12);
            let change = (quote.value - before.value).abs() / scale;
            if change > rules.outlier_fraction {
                add(
                    &mut diagnostics,
                    Severity::Warning,
                    "data.marketdata.outlier",
                    format!("quote {key} moves by {:.4}%", change * 100.0),
                    Some(key.to_string()),
                )?;
            }
        }
        let entry = bid_ask
            .entry((key.instrument.clone(), key.measure))
            .or_default();
        match key.side {
            Side::Bid => entry.0 = Some(key.clone()),
            Side::Ask => entry.1 = Some(key.clone()),
            Side::Mid | Side::Settle => {}
        }
    }

    for ((_, _), (bid, ask)) in bid_ask {
        if let (Some(bid), Some(ask)) = (bid, ask) {
            let bid_value = snapshot.quote(&bid).map(|quote| quote.value);
            let ask_value = snapshot.quote(&ask).map(|quote| quote.value);
            if let (Some(bid_value), Some(ask_value)) = (bid_value, ask_value)
                && bid_value > ask_value
            {
                let context = format!("{bid}|{ask}");
                add(
                    &mut diagnostics,
                    Severity::Error,
                    "data.marketdata.crossed-quote",
                    format!("bid {bid_value} exceeds ask {ask_value}"),
                    Some(context),
                )?;
            }
        }
    }
    Ok(diagnostics)
}

fn add(
    diagnostics: &mut Diagnostics,
    severity: Severity,
    code: &str,
    message: String,
    context: Option<String>,
) -> Result<()> {
    diagnostics.add(Diagnostic::new(
        severity,
        DiagnosticCode::new(code)?,
        message,
        context,
    ));
    Ok(())
}
