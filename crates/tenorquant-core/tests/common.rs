//! Unit and property checks for shared vocabulary types.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tenorquant_core::{
    Currency, Diagnostic, DiagnosticCode, Diagnostics, LogLevel, Logger, Money, Result, Severity,
    StrongId, Tolerance, compensated_sum, is_close,
};

#[derive(Debug)]
struct TestTag;

#[test]
fn strong_ids_validate_and_round_trip_through_json() -> Result<()> {
    let id = StrongId::<TestTag>::new("USD.SOFR")?;
    let text = serde_json::to_string(&id).map_err(|error| {
        tenorquant_core::Error::InvalidInput(format!("serialisation failed: {error}"))
    })?;
    let found: StrongId<TestTag> = serde_json::from_str(&text).map_err(|error| {
        tenorquant_core::Error::InvalidInput(format!("deserialisation failed: {error}"))
    })?;
    assert_eq!(id, found);
    assert!(StrongId::<TestTag>::new("").is_err());
    assert!(StrongId::<TestTag>::new(" USD.SOFR").is_err());
    Ok(())
}

#[test]
fn currency_contains_only_the_code() -> Result<()> {
    let usd = Currency::new("USD")?;
    assert_eq!(usd.code(), "USD");
    assert_eq!(usd.to_string(), "USD");
    for invalid in ["usd", "US", "USDT", "U$D", ""] {
        assert!(Currency::new(invalid).is_err(), "{invalid} should fail");
    }
    assert!(Currency::new("CNH").is_ok());
    Ok(())
}

#[test]
fn money_checks_currency_before_combining() -> Result<()> {
    let usd = Currency::new("USD")?;
    let eur = Currency::new("EUR")?;
    let left = Money::new(10.0, usd);
    let right = Money::new(2.5, usd);
    assert_eq!(left.clone().checked_add(right.clone())?.amount(), &12.5);
    assert_eq!(left.clone().checked_sub(right)?.amount(), &7.5);
    assert_eq!(left.clone().multiply(2.0).amount(), &20.0);
    assert_eq!(left.clone().negate().amount(), &-10.0);
    assert!(left.checked_add(Money::new(1.0, eur)).is_err());
    Ok(())
}

#[test]
fn tolerance_validation_and_comparison_cover_boundaries() -> Result<()> {
    let tolerance = Tolerance::new(1e-9, 1e-12)?;
    assert!(is_close(1.0, 1.0 + 1e-10, tolerance));
    assert!(is_close(0.0, 1e-13, tolerance));
    assert!(!is_close(f64::NAN, f64::NAN, tolerance));
    assert!(is_close(f64::INFINITY, f64::INFINITY, tolerance));
    assert!(!is_close(f64::INFINITY, 1.0, tolerance));
    assert!(Tolerance::new(0.0, 0.0).is_err());
    assert!(Tolerance::new(-1.0, 0.0).is_err());
    assert!(Tolerance::new(1.0, 0.0).is_err());
    assert!(Tolerance::new(f64::NAN, 0.0).is_err());
    Ok(())
}

#[test]
fn compensated_sum_recovers_lost_low_order_terms() {
    let found = compensated_sum([1e100, 1.0, -1e100]);
    assert_eq!(found, 1.0);
}

#[test]
fn diagnostics_preserve_order_and_severity() -> Result<()> {
    let mut diagnostics = Diagnostics::new();
    diagnostics.add(Diagnostic::new(
        Severity::Warning,
        DiagnosticCode::new("test.first")?,
        "first",
        None,
    ));
    diagnostics.add(Diagnostic::new(
        Severity::Error,
        DiagnosticCode::new("test.second")?,
        "second",
        Some("trade-1".into()),
    ));
    assert_eq!(diagnostics.entries().len(), 2);
    assert!(diagnostics.has_warnings());
    assert!(diagnostics.has_errors());
    assert_eq!(
        diagnostics
            .entries()
            .first()
            .map(|entry| entry.message.as_str()),
        Some("first")
    );
    Ok(())
}

#[test]
fn logger_is_silent_by_default_and_honours_threshold() {
    let count = Arc::new(AtomicUsize::new(0));
    let sink_count = Arc::clone(&count);
    let logger = Logger::with_sink(LogLevel::Info, move |_, _| {
        sink_count.fetch_add(1, Ordering::SeqCst);
    });
    logger.log(LogLevel::Debug, "hidden");
    logger.log(LogLevel::Info, "shown");
    logger.log(LogLevel::Error, "shown");
    Logger::default().log(LogLevel::Error, "silent");
    assert_eq!(count.load(Ordering::SeqCst), 2);
}
