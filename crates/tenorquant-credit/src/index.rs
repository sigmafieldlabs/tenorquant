//! Dated CDS-index identities and immutable default-driven constituent versions.

use std::collections::BTreeSet;

use tenorquant_core::{
    BusinessDayConvention, Date, Frequency, GenerationDirection, Real, RollConvention,
    ScheduleSpec, StubConvention,
};
use tenorquant_data::QuoteKey;
use tenorquant_market::{Error, Market, MarketContext, Result};

use crate::{
    CdsIndex, CdsIndexConstituent, CreditDefaultSwap, CreditEvent, CreditEventBook,
    CreditEventKind, CreditEventStatus, CreditIndexSeriesSpec, DefaultEventPosition,
    ProtectionSide, cds_legal_convention,
};

/// An intrinsic CDS index with an explicit family, series, version, and effective date.
#[derive(Debug, Clone)]
pub struct DatedCdsIndex {
    /// Index family, for example a dealer-agreed index family identifier.
    pub family: String,
    /// Positive series number within the family.
    pub series: u32,
    /// Positive constituent-version number within the series.
    pub version: u32,
    /// Date from which this constituent version is effective.
    pub effective_date: Date,
    /// Intrinsic index terms and the constituents effective at `effective_date`.
    pub index: CdsIndex,
}

impl DatedCdsIndex {
    /// Creates and validates a live or terminal dated index version.
    ///
    /// A live version has positive notional and non-empty, positive weights. A terminal version
    /// has zero notional and no constituents. The intrinsic valuation engine remains live-only.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty family, zero series/version, an effective date before the
    /// schedule start, a mixed live/terminal state, duplicate entities, or invalid weights.
    pub fn new(
        family: impl Into<String>,
        series: u32,
        version: u32,
        effective_date: Date,
        index: CdsIndex,
    ) -> Result<Self> {
        let dated = Self {
            family: family.into(),
            series,
            version,
            effective_date,
            index,
        };
        dated.validate()?;
        Ok(dated)
    }

    /// Validates identity, chronology, and live or terminal constituent composition.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid identity, dates, notional, weights, or duplicate entities.
    pub fn validate(&self) -> Result<()> {
        let mut entities = BTreeSet::new();
        let live = self.index.notional > 0.0
            && !self.index.constituents.is_empty()
            && !self.index.constituents.iter().any(|constituent| {
                !constituent.weight.is_finite()
                    || constituent.weight <= 0.0
                    || !entities.insert(&constituent.credit.entity)
            })
            && (self
                .index
                .constituents
                .iter()
                .map(|constituent| constituent.weight)
                .sum::<f64>()
                - 1.0)
                .abs()
                <= 1e-12;
        let terminal = self.index.notional == 0.0 && self.index.constituents.is_empty();
        if self.family.trim().is_empty()
            || self.series == 0
            || self.version == 0
            || self.effective_date < self.index.schedule.effective_date
            || !self.index.notional.is_finite()
            || !(live || terminal)
        {
            return Err(Error::InvalidSpecification(
                "dated CDS index requires valid identity/dates and either positive notional with unique positive weights summing to one, or zero notional with no constituents"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Applies a constituent default and returns a new dated version plus its separate settlement.
    ///
    /// The successor's notional is multiplied by `1 - w`, where `w` is the defaulted constituent's
    /// weight in this version. Surviving weights are divided by the same factor and therefore sum
    /// to one. The defaulted position uses notional `N × w`, so recovery and accrued premium are
    /// excluded from the successor without being rescaled or counted twice.
    ///
    /// The method does not mutate `self`. Reapplying an identical event to the same predecessor
    /// through the same event book returns `AlreadyApplied` and the same successor and settlement.
    /// Only default determinations change constituent versions; auction settlement does not cause a
    /// second notional reduction. A final-constituent default produces a terminal version with zero
    /// notional and no constituents, while retaining its separate default-settlement position.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid versions, an unknown entity, a non-default event, an event
    /// outside this version's effective/protection interval, a future determination, invalid
    /// surviving-weight normalization, conflicting event IDs, or settlement-construction failures.
    pub fn apply_default(
        &self,
        book: &mut CreditEventBook,
        event: CreditEvent,
        context: &MarketContext,
    ) -> Result<CdsIndexDefaultApplication> {
        self.validate()?;
        if event.kind != CreditEventKind::Default
            || event.determination_date < self.effective_date
            || event.determination_date > self.index.schedule.termination_date
            || event.determination_date > context.valuation
        {
            return Err(Error::InvalidSpecification(
                "index default must be determined within the version's effective/protection interval and no later than valuation"
                    .into(),
            ));
        }
        let constituent = self
            .index
            .constituents
            .iter()
            .find(|constituent| constituent.credit.entity == event.entity)
            .ok_or_else(|| {
                Error::InvalidSpecification(
                    "defaulted entity is not present in this dated index version".into(),
                )
            })?;
        let notional_factor = if self.index.constituents.len() == 1 {
            0.0
        } else {
            1.0 - constituent.weight
        };
        if !notional_factor.is_finite() || notional_factor < 0.0 {
            return Err(Error::InvalidSpecification(
                "default leaves an invalid surviving index-weight normalization".into(),
            ));
        }
        let mut defaulted_cds = self.index.constituent_cds(constituent)?;
        defaulted_cds.notional *= constituent.weight;
        let successor = successor_version(self, constituent, &event, notional_factor)?;
        let event_application = book.apply(event.clone())?;
        let defaulted_position = DefaultEventPosition::new(defaulted_cds, event)?;
        Ok(CdsIndexDefaultApplication {
            status: event_application.status,
            version: successor,
            defaulted_position,
            notional_factor,
        })
    }
}

/// Result of applying one default to a dated CDS-index version.
#[derive(Debug, Clone)]
pub struct CdsIndexDefaultApplication {
    /// Whether the shared event book inserted the event or found an identical existing event.
    pub status: CreditEventStatus,
    /// Surviving constituent version; the predecessor remains unchanged.
    pub version: DatedCdsIndex,
    /// Separate default recovery and accrued-premium position for the defaulted constituent.
    pub defaulted_position: DefaultEventPosition<CreditDefaultSwap>,
    /// Surviving notional factor, equal to `successor.notional / predecessor.notional`.
    pub notional_factor: f64,
}

fn successor_version(
    predecessor: &DatedCdsIndex,
    defaulted: &CdsIndexConstituent,
    event: &CreditEvent,
    notional_factor: f64,
) -> Result<DatedCdsIndex> {
    let version = predecessor.version.checked_add(1).ok_or_else(|| {
        Error::InvalidSpecification("dated CDS-index version number overflow".into())
    })?;
    let constituents = predecessor
        .index
        .constituents
        .iter()
        .filter(|constituent| constituent.credit.entity != defaulted.credit.entity)
        .map(|constituent| CdsIndexConstituent {
            credit: constituent.credit.clone(),
            recovery_rate: constituent.recovery_rate,
            weight: constituent.weight / notional_factor,
        })
        .collect();
    let mut index = predecessor.index.clone();
    index.notional *= notional_factor;
    index.constituents = constituents;
    DatedCdsIndex::new(
        predecessor.family.clone(),
        predecessor.series,
        version,
        event.determination_date,
        index,
    )
}

impl DatedCdsIndex {
    /// Constructs a Version 1 [`DatedCdsIndex`] from an official [`CreditIndexSeriesSpec`] and
    /// caller-supplied constituent curve keys (using equal weights `1 / constituents.len()` and
    /// the series' conventional recovery rate unless overridden).
    ///
    /// # Errors
    ///
    /// Returns an error if `constituents` is empty, its governing [`crate::CdsLegalConvention`] is
    /// absent from `context.reference_data`, or schedule/index validation fails.
    pub fn from_series_spec(
        spec: &CreditIndexSeriesSpec,
        notional: f64,
        side: ProtectionSide,
        constituents: Vec<CdsIndexConstituent>,
        use_10y_maturity: bool,
        quote_key: QuoteKey,
        context: &MarketContext,
    ) -> Result<Self> {
        spec.validate()?;
        if constituents.is_empty() {
            return Err(Error::InvalidSpecification(
                "DatedCdsIndex::from_series_spec requires at least one constituent".into(),
            ));
        }
        let legal = cds_legal_convention(&context.reference_data, &spec.legal_convention)?;
        let maturity = if use_10y_maturity {
            spec.maturity_10y.ok_or_else(|| {
                Error::InvalidSpecification(format!(
                    "index series {} S{} has no 10Y maturity",
                    spec.family, spec.series
                ))
            })?
        } else {
            spec.maturity_5y
        };
        let effective = spec.effective_date.max(context.valuation);
        let schedule = ScheduleSpec {
            effective_date: effective,
            termination_date: maturity,
            frequency: Frequency::Quarterly,
            roll: RollConvention::Day(20),
            business_day_convention: BusinessDayConvention::Following,
            accrual_calendar: legal.calendar.clone(),
            payment_calendar: legal.calendar.clone(),
            payment_lag: 0,
            fixing_offset: 0,
            generation: GenerationDirection::Forward,
            stub: StubConvention::Short,
        };
        let index = CdsIndex {
            schedule,
            currency: spec.currency,
            notional,
            coupon: spec.running_coupon,
            day_count: legal.premium_day_count,
            settles_accrual: true,
            pays_at_default_time: true,
            payment_convention: BusinessDayConvention::Following,
            side,
            constituents,
            quote_key,
        };
        Self::new(spec.family.as_str(), spec.series, 1, effective, index)
    }
}

/// Valuation and spread-roll summary when rolling an off-the-run [`DatedCdsIndex`] position into
/// an on-the-run [`DatedCdsIndex`] series (`CR03/AP04`).
#[derive(Debug, Clone, PartialEq)]
pub struct CreditIndexRollReport<T: Real> {
    /// Present value of closing out the off-the-run series (`-old.npv`).
    pub close_old_pv: T,
    /// Present value of entering the on-the-run series (`+new.npv`).
    pub enter_new_pv: T,
    /// Net present-value change of executing the roll (`enter_new_pv - old.npv_change`, i.e. `new_npv - old_npv`).
    pub net_roll_pv: T,
    /// Intrinsic par spread of the off-the-run series.
    pub old_intrinsic_spread: T,
    /// Intrinsic par spread of the on-the-run series.
    pub new_intrinsic_spread: T,
    /// Intrinsic roll spread pick-up (`new_intrinsic_spread - old_intrinsic_spread`).
    pub intrinsic_roll_spread: T,
}

/// Evaluates an official CDX/iTraxx series roll from `off_the_run` into `on_the_run`.
///
/// Requires matching index family, currency, and protection direction (`off_the_run.series < on_the_run.series`).
///
/// # Errors
///
/// Returns an error if family, currency, series ordering, or valuation invariants fail.
pub fn evaluate_index_roll<T: Real>(
    off_the_run: &DatedCdsIndex,
    on_the_run: &DatedCdsIndex,
    market: &Market<T>,
    context: &MarketContext,
) -> Result<CreditIndexRollReport<T>> {
    off_the_run.validate()?;
    on_the_run.validate()?;
    if off_the_run.family != on_the_run.family
        || off_the_run.index.currency != on_the_run.index.currency
        || off_the_run.index.side != on_the_run.index.side
        || off_the_run.series >= on_the_run.series
    {
        return Err(Error::InvalidSpecification(
            "credit index roll requires matching family/currency/side and strictly increasing series"
                .into(),
        ));
    }
    let old_val = off_the_run.index.valuation(market, context)?;
    let new_val = on_the_run.index.valuation(market, context)?;
    let old_spread = off_the_run.index.intrinsic_spread(market, context)?;
    let new_spread = on_the_run.index.intrinsic_spread(market, context)?;
    Ok(CreditIndexRollReport {
        close_old_pv: -old_val.npv.clone(),
        enter_new_pv: new_val.npv.clone(),
        net_roll_pv: new_val.npv - old_val.npv,
        old_intrinsic_spread: old_spread.clone(),
        new_intrinsic_spread: new_spread.clone(),
        intrinsic_roll_spread: new_spread - old_spread,
    })
}
