//! Standard reference-data loading, convention gating, and identifier parsers.

use tenorquant_commodity::CommodityDocument;
use tenorquant_core::{Currency, Date, Diagnostic, Diagnostics, Severity, Tenor};
use tenorquant_credit::{CreditCurveKey, CreditDocument};
use tenorquant_data::{ConventionVerification, CurrencyPair, ReferenceData};
use tenorquant_equity::EquityDocument;
use tenorquant_fx::FxDocument;
use tenorquant_rates::RatesDocument;

use crate::{Result, ValidationReport};

/// Stable diagnostic code emitted when `allow_provisional(true)` admits a provisional convention.
pub const PROVISIONAL_CONVENTION_DIAGNOSTIC_CODE: &str = "api.conventions.provisional-admitted";

/// Extension constructor loading TenorQuant's bundled reference data and asset-pack catalogues.
pub trait StandardReferenceData {
    /// Loads the immutable bundled reference-data catalogue (`initial.json`, `rates.json`,
    /// `fx.json`, `credit.json`, and `equity.json`).
    ///
    /// Provisional conventions remain present in the catalogue so callers opting in via
    /// `allow_provisional(true)` can inspect and run them, while Tier 1 workflows reject them by
    /// default when `allow_provisional` is `false`.
    ///
    /// # Errors
    ///
    /// Propagates reference-data or pack-document validation failures.
    fn standard() -> Result<ReferenceData>;
}

impl StandardReferenceData for ReferenceData {
    fn standard() -> Result<ReferenceData> {
        standard_reference_data()
    }
}

/// Loads the immutable bundled reference-data catalogue (`initial.json`, `rates.json`, `fx.json`,
/// `credit.json`, and `equity.json`).
///
/// # Errors
///
/// Propagates reference-data or pack-document validation failures.
pub fn standard_reference_data() -> Result<ReferenceData> {
    let base = ReferenceData::from_json(include_str!("../data/reference/initial.json"))?;
    let mut builder = base.overlay();
    RatesDocument::from_json(include_str!("../data/reference/rates.json"))?.register(&mut builder);
    FxDocument::from_json(include_str!("../data/reference/fx.json"))?.register(&mut builder);
    CreditDocument::from_json(include_str!("../data/reference/credit.json"))?
        .register(&mut builder);
    EquityDocument::from_json(include_str!("../data/reference/equity.json"))?
        .register(&mut builder);
    CommodityDocument::from_json(include_str!("../data/reference/commodity.json"))?
        .install(&mut builder)?;
    Ok(builder.build()?)
}

/// Checks convention verification status, rejecting `Provisional` entries unless opted in.
pub(crate) fn enforce_convention_verification(
    status: ConventionVerification,
    kind: &str,
    identifier: &str,
    path: &str,
    allow_provisional: bool,
    validation: &mut ValidationReport,
    diagnostics: &mut Diagnostics,
) {
    if status == ConventionVerification::Provisional {
        if allow_provisional {
            if let Ok(code) =
                tenorquant_core::diagnostic_code(PROVISIONAL_CONVENTION_DIAGNOSTIC_CODE)
            {
                diagnostics.add(Diagnostic::new(
                    Severity::Warning,
                    code,
                    format!(
                        "{kind} {identifier} is Provisional and has not completed primary-source verification"
                    ),
                    Some(path.to_owned()),
                ));
            }
        } else {
            validation.push(
                path,
                format!(
                    "{kind} {identifier} is marked Provisional; set allow_provisional(true) to admit unverified conventions"
                ),
            );
        }
    }
}

/// Parses a currency pair from `"EURUSD"` or `"EUR/USD"`.
pub(crate) fn parse_currency_pair(code: &str) -> std::result::Result<CurrencyPair, String> {
    let trimmed = code.trim();
    let (base_code, quote_code) = if let Some((left, right)) = trimmed.split_once('/') {
        (left, right)
    } else if trimmed.len() == 6 && trimmed.is_ascii() {
        (&trimmed[0..3], &trimmed[3..6])
    } else {
        return Err(format!(
            "currency pair {code:?} must have 6-letter form EURUSD or EUR/USD"
        ));
    };
    let base = Currency::new(base_code).map_err(|error| error.to_string())?;
    let quote = Currency::new(quote_code).map_err(|error| error.to_string())?;
    CurrencyPair::new(base, quote).map_err(|error| error.to_string())
}

/// Parses a four-part credit curve identifier `"ENTITY.TIER.CCY.DOC"` (or `"CDS.ENTITY.TIER.CCY.DOC"`).
pub(crate) fn parse_credit_curve_key(spec: &str) -> std::result::Result<CreditCurveKey, String> {
    let stripped = spec.trim().strip_prefix("CDS.").unwrap_or(spec.trim());
    let parts: Vec<&str> = stripped.split('.').collect();
    if parts.len() != 4 {
        return Err(format!(
            "credit identifier {spec:?} must have 4 dot-separated parts ENTITY.TIER.CCY.DOC"
        ));
    }
    let entity = parts[0]
        .parse()
        .map_err(|error: tenorquant_core::Error| error.to_string())?;
    let tier = parts[1]
        .parse()
        .map_err(|error: tenorquant_core::Error| error.to_string())?;
    let currency = Currency::new(parts[2]).map_err(|error| error.to_string())?;
    let doc_clause = parts[3]
        .parse()
        .map_err(|error: tenorquant_core::Error| error.to_string())?;
    Ok(CreditCurveKey {
        entity,
        tier,
        doc_clause,
        currency,
    })
}

/// Formats a canonical convention string `CDS.<ENTITY>.<TIER>.<CCY>.<DOC>` for a credit key.
pub(crate) fn credit_convention_id(key: &CreditCurveKey) -> String {
    format!(
        "CDS.{}.{}.{}.{}",
        key.entity, key.tier, key.currency, key.doc_clause
    )
}

/// Resolves an unadjusted quarterly IMM CDS maturity (`20th` of Mar/Jun/Sep/Dec) from a tenor or ISO date.
///
/// Follows the ISDA standard CDS roll rule: from `trade_date`, find the next IMM 20th strictly on or
/// after `trade_date + 1D` (`next_imm`), then advance by `tenor` (so on `2026-11-20`, `next_imm` is
/// `2026-12-20` and a `5Y` standard CDS matures `2031-12-20`; on `2026-12-20`, `next_imm` is
/// `2027-03-20` and `1Y` matures `2028-03-20` or standard roll). Specifically, under ISDA 2014
/// standard roll dates (Mar 20 and Sep 20 semi-annual roll, or quarterly IMM 20th), adding `tenor`
/// to the on-or-after IMM date `imm_roll_anchor(trade_date)` yields an exact quarterly IMM 20th.
pub(crate) fn resolve_cds_maturity(
    trade_date: Date,
    maturity_or_tenor: &str,
) -> std::result::Result<Date, String> {
    let trimmed = maturity_or_tenor.trim();
    if trimmed.len() == 10 && trimmed.as_bytes().get(4) == Some(&b'-') {
        return trimmed.parse::<Date>().map_err(|error| error.to_string());
    }
    let tenor: Tenor = trimmed
        .parse()
        .map_err(|error: tenorquant_core::Error| error.to_string())?;
    let anchor = next_quarterly_imm_on_or_after(trade_date)?;
    let raw = tenor.add_to(anchor).map_err(|error| error.to_string())?;
    Date::from_ymd(raw.year(), raw.month(), 20).map_err(|error| error.to_string())
}

fn next_quarterly_imm_on_or_after(date: Date) -> std::result::Result<Date, String> {
    let year = date.year();
    let candidates = [
        (year, 3_u32),
        (year, 6),
        (year, 9),
        (year, 12),
        (year + 1, 3),
    ];
    for (cand_year, cand_month) in candidates {
        let imm = Date::from_ymd(cand_year, cand_month, 20).map_err(|error| error.to_string())?;
        if imm > date {
            return Ok(imm);
        }
    }
    Err("unable to resolve next quarterly IMM date".into())
}
