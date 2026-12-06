//! Explicit asset-pack registrations (`AP02` rates, `AP03` FX, `AP04` credit, `AP05` equity) and
//! manual snapshot overrides.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use tenorquant_commodity::{
    CommodityDocument, CommodityForwardQuote, CommodityFuture, commodity_future_contract,
};
use tenorquant_core::{
    BusinessDayConvention, CalendarId, ContractMonth, Currency, Date, DayCount, Real, Tenor,
};
use tenorquant_credit::{
    CdsIndexConstituent, CreditCurveKey, CreditDocument, DatedCdsIndex, ProtectionSide,
    StandardCds, StandardCdsConvention, cds_legal_convention, credit_index_series,
    entity_credit_fact,
};
use tenorquant_data::{ConventionId, CurrencyPair, IndexId, ReferenceDataBuilder, StrikeKind};
use tenorquant_equity::{
    EquityDocument, EquitySpotQuote, IndexForward, IndexFuture, ListedIndexOption,
    SingleStockForward, equity_index, listed_future_contract, parse_contract_month_code,
    single_stock,
};
use tenorquant_fx::{FxDeposit, FxDocument, FxForward, FxSmileObservable, FxSpotQuote};
use tenorquant_market::{
    CalibrationInstrument, CalibrationRegistry, InstrumentFactory, InstrumentSpec, MarketContext,
    Result, fx_settlement_calendar, fx_settlement_date,
};
use tenorquant_rates::{
    BasisSwap, Deposit, Fra, FuturesSpecCatalogue, InstrumentConvention,
    InstrumentConventionCatalogue, OisTrade, RatesDocument, StirFuture, StirFutureKind,
    ZeroCouponSwap,
};

use crate::conventions::{credit_convention_id, resolve_cds_maturity};
use crate::market::default_calendar_for_currency;

pub use tenorquant_data::QuoteOverride;

/// An explicit registration of rates products and calibration factories.
pub struct Registration {
    document: RatesDocument,
}

impl Registration {
    /// Creates a registration from a parsed rates document.
    pub fn new(document: RatesDocument) -> Self {
        Self { document }
    }

    /// Registers rates reference data and returns a rates calibration registry.
    ///
    /// # Errors
    ///
    /// Propagates reference-data and factory-construction errors.
    pub fn register_rates<T: Real>(
        &self,
        builder: &mut ReferenceDataBuilder,
    ) -> Result<CalibrationRegistry<T>> {
        self.document.clone().register(builder);
        let mut registry = CalibrationRegistry::new();
        for convention in &self.document.instruments {
            registry = registry.register(convention.id.clone(), Arc::new(RatesFactory));
        }
        for future in &self.document.futures {
            registry = registry.register(future.id.clone(), Arc::new(RatesFactory));
        }
        Ok(registry)
    }

    /// Registers rates, CMS, and CPI observables from this document into `registry` (`AP02`).
    pub fn register_observables(&self, registry: &mut tenorquant_pricing::ObservableRegistry) {
        crate::structured::register_rates_observables(registry, &self.document);
    }
}

struct RatesFactory;

impl<T: Real> InstrumentFactory<T> for RatesFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        let reference = &context.reference_data;
        let trade_date = context.valuation;
        let template = match &spec.key.instrument {
            tenorquant_data::InstrumentKey::Template(template) => template,
            tenorquant_data::InstrumentKey::Security(_) => {
                return Err(tenorquant_market::Error::InvalidSpecification(
                    "security calibration is not supported by rates factories".into(),
                ));
            }
        };
        if template.convention.as_str() == "CME.SR3" {
            let _future_spec = reference.get::<FuturesSpecCatalogue>(&template.convention)?;
            let sofr = reference.get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
            let (start, end, _payment) =
                spot_period_dates(&sofr, trade_date, &template.term, reference)?;
            return Ok(Arc::new(StirFuture {
                index: sofr.index.clone(),
                calendar: sofr.accrual_calendar.clone(),
                accrual_start: start,
                accrual_end: end,
                day_count: sofr.floating_day_count,
                kind: StirFutureKind::Rfr(sofr.rfr_fixing.clone().ok_or_else(|| {
                    tenorquant_market::Error::MissingData("RFR fixing method".into())
                })?),
                convexity_adjustment: 0.0,
                quote_key: spec.key.clone(),
            }));
        }

        let convention = reference.get::<InstrumentConventionCatalogue>(&template.convention)?;
        let currency = currency_from_index(&convention.index)?;
        let id_str = convention.id.as_str();
        if id_str.ends_with(".OIS") {
            let tenor = expect_tenor(&template.term)?;
            return Ok(Arc::new(
                tenorquant_rates::Ois::from_convention(
                    &convention,
                    OisTrade {
                        date: trade_date,
                        tenor,
                        fixed_rate: 0.0,
                        notional: 1_000_000.0,
                        currency,
                        pay_fixed: true,
                    },
                    reference,
                )?
                .with_quote_key(spec.key.clone()),
            ));
        }
        if id_str.ends_with(".DEP") {
            let (start, end, _payment) =
                spot_period_dates(&convention, trade_date, &template.term, reference)?;
            return Ok(Arc::new(Deposit {
                start,
                end,
                payment: end,
                notional: 1_000_000.0,
                rate: 0.0,
                day_count: convention.floating_day_count,
                currency,
                quote_key: spec.key.clone(),
            }));
        }
        if id_str.ends_with(".FRA") {
            let (start, end, payment) =
                spot_period_dates(&convention, trade_date, &template.term, reference)?;
            return Ok(Arc::new(Fra {
                accrual_start: start,
                accrual_end: end,
                payment,
                notional: 1_000_000.0,
                fixed_rate: 0.0,
                index: convention.index.clone(),
                calendar: convention.accrual_calendar.clone(),
                day_count: convention.floating_day_count,
                currency,
                quote_key: spec.key.clone(),
            }));
        }
        if id_str.ends_with(".BASIS") {
            let tenor = expect_tenor(&template.term)?;
            let first = tenorquant_rates::Ois::from_convention(
                &convention,
                OisTrade {
                    date: trade_date,
                    tenor,
                    fixed_rate: 0.0,
                    notional: 1_000_000.0,
                    currency,
                    pay_fixed: true,
                },
                reference,
            )?;
            let second = tenorquant_rates::Ois::from_convention(
                &convention,
                OisTrade {
                    date: trade_date,
                    tenor,
                    fixed_rate: 0.01,
                    notional: 1_000_000.0,
                    currency,
                    pay_fixed: true,
                },
                reference,
            )?;
            return Ok(Arc::new(BasisSwap {
                first: first.floating,
                second: second.floating,
                spread_on_first: true,
                spread: 0.0,
                quote_key: spec.key.clone(),
            }));
        }
        if id_str.ends_with(".ZC") {
            let (start, end, payment) =
                spot_period_dates(&convention, trade_date, &template.term, reference)?;
            return Ok(Arc::new(ZeroCouponSwap {
                start,
                end,
                payment,
                notional: 1_000_000.0,
                fixed_rate: 0.0,
                day_count: convention.floating_day_count,
                currency,
                quote_key: spec.key.clone(),
            }));
        }
        Err(tenorquant_market::Error::InvalidSpecification(format!(
            "unsupported rates convention {}",
            convention.id
        )))
    }
}

fn expect_tenor(term: &tenorquant_data::Term) -> Result<Tenor> {
    match term {
        tenorquant_data::Term::Tenor(tenor) => Ok(*tenor),
        other => Err(tenorquant_market::Error::InvalidSpecification(format!(
            "expected tenor term for swap calibration, found {other}"
        ))),
    }
}

pub(crate) fn spot_period_dates(
    convention: &InstrumentConvention,
    trade_date: Date,
    term: &tenorquant_data::Term,
    reference: &tenorquant_data::ReferenceData,
) -> Result<(Date, Date, Date)> {
    let pay_cal = reference.calendar(&convention.payment_calendar)?;
    let acc_cal = reference.calendar(&convention.accrual_calendar)?;
    let spot_start = pay_cal.add_business_days(trade_date, convention.spot_lag)?;
    let (accrual_start, accrual_end) = match term {
        tenorquant_data::Term::Tenor(tenor) => {
            let unadj_end = tenor.add_to(spot_start)?;
            let adj_end = acc_cal.adjust(unadj_end, convention.business_day_convention)?;
            (spot_start, adj_end)
        }
        tenorquant_data::Term::Date(end_date) => (spot_start, *end_date),
        tenorquant_data::Term::ExpiryTenor(start_term, length_term) => {
            let start = match start_term.as_ref() {
                tenorquant_data::Term::Tenor(t) => {
                    acc_cal.adjust(t.add_to(spot_start)?, convention.business_day_convention)?
                }
                tenorquant_data::Term::Date(d) => *d,
                other => {
                    return Err(tenorquant_market::Error::InvalidSpecification(format!(
                        "unsupported start term {other}"
                    )));
                }
            };
            let end = match length_term.as_ref() {
                tenorquant_data::Term::Tenor(t) => {
                    acc_cal.adjust(t.add_to(start)?, convention.business_day_convention)?
                }
                tenorquant_data::Term::Date(d) => *d,
                other => {
                    return Err(tenorquant_market::Error::InvalidSpecification(format!(
                        "unsupported underlying term {other}"
                    )));
                }
            };
            (start, end)
        }
        tenorquant_data::Term::ContractMonth(_) => {
            let unadj_end = Tenor::Months(3).add_to(spot_start)?;
            let adj_end = acc_cal.adjust(unadj_end, convention.business_day_convention)?;
            (spot_start, adj_end)
        }
    };
    let payment = pay_cal.add_business_days(accrual_end, convention.payment_lag)?;
    Ok((accrual_start, accrual_end, payment))
}

pub(crate) fn currency_from_index(
    index: &tenorquant_data::IndexId,
) -> Result<tenorquant_core::Currency> {
    let text = index.as_str();
    let code = text.split('.').next().unwrap_or("USD");
    tenorquant_core::Currency::new(code).map_err(Into::into)
}

/// Explicit registration of FX option conventions and spot/forward/deposit/smile factories (`FX02/AP03`).
pub struct FxRegistration {
    document: FxDocument,
    extra_pairs: Vec<CurrencyPair>,
    extra_currencies: Vec<Currency>,
}

impl FxRegistration {
    /// Creates an FX registration from a parsed [`FxDocument`].
    pub fn new(document: FxDocument) -> Self {
        Self {
            document,
            extra_pairs: Vec::new(),
            extra_currencies: Vec::new(),
        }
    }

    /// Registers additional deliverable FX pairs (`FX.SPOT.<PAIR>`, `FX.FWD.<PAIR>`) beyond those
    /// listed in `document.option_conventions`.
    pub fn with_pairs<I: IntoIterator<Item = CurrencyPair>>(mut self, pairs: I) -> Self {
        self.extra_pairs.extend(pairs);
        self
    }

    /// Registers additional FX money-market deposit currencies (`FX.DEP.<CCY>`).
    pub fn with_currencies<I: IntoIterator<Item = Currency>>(mut self, currencies: I) -> Self {
        self.extra_currencies.extend(currencies);
        self
    }

    /// Registers FX option conventions into `builder` and returns a scalar-generic FX calibration
    /// registry covering `FX.SPOT.<PAIR>`, `FX.FWD.<PAIR>`, `FX.DEP.<CCY>`, and `FX.<PAIR>.OPT`.
    ///
    /// # Errors
    ///
    /// Propagates convention-ID formatting errors.
    pub fn register_fx<T: Real>(
        &self,
        builder: &mut ReferenceDataBuilder,
    ) -> Result<CalibrationRegistry<T>> {
        self.document.register(builder);
        let mut registry = CalibrationRegistry::new();
        let mut pairs = BTreeSet::new();
        let mut currencies = BTreeSet::new();
        for conv in &self.document.option_conventions {
            registry = registry.register(conv.id.clone(), Arc::new(FxSmileFactory));
            pairs.insert(conv.pair);
        }
        for pair in &self.extra_pairs {
            pairs.insert(*pair);
        }
        for ccy in &self.extra_currencies {
            currencies.insert(*ccy);
        }
        for pair in pairs {
            currencies.insert(pair.base);
            currencies.insert(pair.quote);
            let spot_id: ConventionId = format!("FX.SPOT.{}", pair.code()).parse()?;
            let fwd_id: ConventionId = format!("FX.FWD.{}", pair.code()).parse()?;
            registry = registry.register(spot_id, Arc::new(FxSpotFactory { pair }));
            registry = registry.register(fwd_id, Arc::new(FxForwardFactory { pair }));
        }
        for currency in currencies {
            let dep_id: ConventionId = format!("FX.DEP.{currency}").parse()?;
            registry = registry.register(dep_id, Arc::new(FxDepositFactory { currency }));
        }
        Ok(registry)
    }

    /// Registers deliverable and NDF FX spot observables from this document into `registry` (`AP03`).
    pub fn register_observables(&self, registry: &mut tenorquant_pricing::ObservableRegistry) {
        crate::structured::register_fx_observables(registry, &self.document, &self.extra_pairs);
    }
}

struct FxSpotFactory {
    pair: CurrencyPair,
}

impl<T: Real> InstrumentFactory<T> for FxSpotFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        _context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        Ok(Arc::new(FxSpotQuote {
            pair: self.pair,
            quote_key: spec.key.clone(),
        }))
    }
}

struct FxForwardFactory {
    pair: CurrencyPair,
}

impl<T: Real> InstrumentFactory<T> for FxForwardFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        let template = expect_template(spec)?;
        let settlement = match &template.term {
            tenorquant_data::Term::Date(d) => *d,
            tenorquant_data::Term::Tenor(tenor) => {
                let spot =
                    fx_settlement_date(&context.reference_data, &self.pair, context.valuation)?;
                let joint = fx_settlement_calendar(&context.reference_data, &self.pair)?;
                joint.adjust(
                    tenor.add_to(spot)?,
                    BusinessDayConvention::ModifiedFollowing,
                )?
            }
            other => {
                return Err(tenorquant_market::Error::InvalidSpecification(format!(
                    "unsupported FX forward term {other}"
                )));
            }
        };
        Ok(Arc::new(FxForward {
            pair: self.pair,
            base_notional: 1_000_000.0,
            fixed_forward: 1.0,
            settlement,
            quote_key: spec.key.clone(),
        }))
    }
}

struct FxDepositFactory {
    currency: Currency,
}

impl<T: Real> InstrumentFactory<T> for FxDepositFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        let template = expect_template(spec)?;
        let cal_id: CalendarId = default_calendar_for_currency(self.currency).parse()?;
        let cal = context.reference_data.calendar(&cal_id)?;
        let spot_lag = match self.currency.code().as_str() {
            "GBP" => 0,
            "CAD" => 1,
            _ => 2,
        };
        let start = cal.add_business_days(context.valuation, spot_lag)?;
        let end = match &template.term {
            tenorquant_data::Term::Date(d) => *d,
            tenorquant_data::Term::Tenor(tenor) => match tenor {
                Tenor::Overnight => cal.next_business_day(context.valuation)?,
                other => cal.adjust(
                    other.add_to(start)?,
                    BusinessDayConvention::ModifiedFollowing,
                )?,
            },
            other => {
                return Err(tenorquant_market::Error::InvalidSpecification(format!(
                    "unsupported FX deposit term {other}"
                )));
            }
        };
        let eff_start = if matches!(
            template.term,
            tenorquant_data::Term::Tenor(Tenor::Overnight)
        ) {
            context.valuation
        } else {
            start
        };
        let day_count = match self.currency.code().as_str() {
            "GBP" | "AUD" | "NZD" | "CAD" | "HKD" | "SGD" => DayCount::Act365F,
            _ => DayCount::Act360,
        };
        Ok(Arc::new(FxDeposit {
            currency: self.currency,
            start: eff_start,
            end,
            notional: 1_000_000.0,
            rate: 0.0,
            day_count,
            quote_key: spec.key.clone(),
        }))
    }
}

struct FxSmileFactory;

impl<T: Real> InstrumentFactory<T> for FxSmileFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        Ok(Arc::new(FxSmileObservable::from_quote_key(
            spec.key.clone(),
            context,
        )?))
    }
}

/// Explicit registration of regional CDS legal conventions, reference entities, and index series (`CR03/AP04`).
pub struct CreditRegistration {
    document: CreditDocument,
    extra_keys: Vec<CreditCurveKey>,
    index_constituents: BTreeMap<(IndexId, u32), Vec<CdsIndexConstituent>>,
}

impl CreditRegistration {
    /// Creates a credit registration from a parsed [`CreditDocument`].
    pub fn new(document: CreditDocument) -> Self {
        Self {
            document,
            extra_keys: Vec::new(),
            index_constituents: BTreeMap::new(),
        }
    }

    /// Registers additional single-name [`CreditCurveKey`] identifiers (`CDS.<ENTITY>.<TIER>.<CCY>.<DOC>`).
    pub fn with_credit_keys<I: IntoIterator<Item = CreditCurveKey>>(mut self, keys: I) -> Self {
        self.extra_keys.extend(keys);
        self
    }

    /// Supplies explicit caller-owned constituent weights for an index series (`<FAMILY>.S<SERIES>`).
    ///
    /// TenorQuant never bundles restricted Markit/S&P index constituent lists; callers supply open
    /// or licensed constituent baskets explicitly through this builder.
    pub fn with_index_constituents(
        mut self,
        family: IndexId,
        series: u32,
        constituents: Vec<CdsIndexConstituent>,
    ) -> Self {
        self.index_constituents
            .insert((family, series), constituents);
        self
    }

    /// Registers credit legal conventions, entities, index series, and auctions into `builder`,
    /// returning a scalar-generic credit calibration registry.
    ///
    /// # Errors
    ///
    /// Propagates convention-ID formatting errors.
    pub fn register_credit<T: Real>(
        &self,
        builder: &mut ReferenceDataBuilder,
    ) -> Result<CalibrationRegistry<T>> {
        self.document.register(builder);
        let mut registry = CalibrationRegistry::new();
        for entity in &self.document.entities {
            let key = entity.default_curve_key();
            let conv_id: ConventionId = credit_convention_id(&key).parse()?;
            registry = registry.register(
                conv_id,
                Arc::new(StandardCdsFactory {
                    key,
                    legal_id: Some(entity.legal_convention.clone()),
                }),
            );
        }
        for key in &self.extra_keys {
            let conv_id: ConventionId = credit_convention_id(key).parse()?;
            registry = registry.register(
                conv_id,
                Arc::new(StandardCdsFactory {
                    key: key.clone(),
                    legal_id: None,
                }),
            );
        }
        for series in &self.document.index_series {
            let conv_id: ConventionId = format!("{}.S{}", series.family, series.series).parse()?;
            let constituents = self
                .index_constituents
                .get(&(series.family.clone(), series.series))
                .cloned();
            registry = registry.register(
                conv_id,
                Arc::new(CdsIndexFactory {
                    family: series.family.clone(),
                    series: series.series,
                    constituents,
                }),
            );
        }
        Ok(registry)
    }

    /// Registers single-name default-indicator and CDS-index spread observables from this credit
    /// registration into `registry` (`AP04`).
    pub fn register_observables(&self, registry: &mut tenorquant_pricing::ObservableRegistry) {
        crate::structured::register_credit_observables(registry, &self.document, &self.extra_keys);
    }
}

struct StandardCdsFactory {
    key: CreditCurveKey,
    legal_id: Option<ConventionId>,
}

impl<T: Real> InstrumentFactory<T> for StandardCdsFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        let template = expect_template(spec)?;
        let maturity_token = template.term.to_string();
        let maturity = resolve_cds_maturity(context.valuation, &maturity_token)
            .map_err(tenorquant_market::Error::InvalidSpecification)?;

        let resolved_legal = match &self.legal_id {
            Some(id) => Some(cds_legal_convention(&context.reference_data, id)?),
            None => entity_credit_fact(&context.reference_data, &self.key.entity)
                .ok()
                .and_then(|fact| {
                    cds_legal_convention(&context.reference_data, &fact.legal_convention).ok()
                }),
        };

        let (convention, default_coupon, recovery_rate) = if let Some(legal) = resolved_legal {
            let coupon_bp = legal.standard_coupons_bps.first().copied().unwrap_or(100);
            let is_sub = self.key.tier.as_str().starts_with("SUB");
            let rec = if is_sub {
                legal.subordinated_recovery
            } else {
                legal.senior_recovery
            };
            (
                legal.to_standard_cds_convention(),
                f64::from(coupon_bp) * 1e-4,
                rec,
            )
        } else {
            let cal: CalendarId = default_calendar_for_currency(self.key.currency).parse()?;
            (
                StandardCdsConvention {
                    calendar: cal,
                    currency: self.key.currency,
                    premium_day_count: DayCount::Act360,
                    discount_day_count: DayCount::Act365F,
                    cash_settlement_days: 3,
                },
                0.01,
                0.40,
            )
        };

        let coupon = match template.strike {
            Some(strike) if strike.kind == StrikeKind::Absolute => strike.value,
            _ => default_coupon,
        };

        Ok(Arc::new(StandardCds {
            credit: self.key.clone(),
            convention,
            trade_date: context.valuation,
            maturity,
            notional: 10_000_000.0,
            coupon,
            recovery_rate,
            side: ProtectionSide::Buyer,
            quote_key: spec.key.clone(),
        }))
    }
}

struct CdsIndexFactory {
    family: IndexId,
    series: u32,
    constituents: Option<Vec<CdsIndexConstituent>>,
}

impl<T: Real> InstrumentFactory<T> for CdsIndexFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        let template = expect_template(spec)?;
        let constituents = self.constituents.clone().ok_or_else(|| {
            tenorquant_market::Error::MissingData(format!(
                "credit index {} S{} requires caller-supplied constituents via CreditRegistration::with_index_constituents",
                self.family, self.series
            ))
        })?;
        let series_spec = credit_index_series(&context.reference_data, &self.family, self.series)?;
        let use_10y = matches!(
            template.term,
            tenorquant_data::Term::Tenor(Tenor::Years(10))
        );
        let dated = DatedCdsIndex::from_series_spec(
            &series_spec,
            10_000_000.0,
            ProtectionSide::Buyer,
            constituents,
            use_10y,
            spec.key.clone(),
            context,
        )?;
        Ok(Arc::new(dated.index))
    }
}

fn expect_template(spec: &InstrumentSpec) -> Result<&tenorquant_data::Template> {
    match &spec.key.instrument {
        tenorquant_data::InstrumentKey::Template(template) => Ok(template),
        tenorquant_data::InstrumentKey::Security(_) => {
            Err(tenorquant_market::Error::InvalidSpecification(
                "security calibration is not supported by template factories".into(),
            ))
        }
    }
}

/// Explicit registration of published equity indices, listed futures, and listed option contracts (`AP05`).
pub struct EquityRegistration {
    document: EquityDocument,
    extra_indices: Vec<IndexId>,
}

impl EquityRegistration {
    /// Creates an equity registration from a parsed [`EquityDocument`].
    pub fn new(document: EquityDocument) -> Self {
        Self {
            document,
            extra_indices: Vec::new(),
        }
    }

    /// Registers additional published equity index IDs (`EQ.SPOT.<INDEX>`, `EQ.FWD.<INDEX>`).
    pub fn with_indices<I: IntoIterator<Item = IndexId>>(mut self, indices: I) -> Self {
        self.extra_indices.extend(indices);
        self
    }

    /// Registers equity indices, listed futures, and listed option contracts into `builder`,
    /// returning a scalar-generic equity calibration registry covering `EQ.SPOT.<INDEX>`,
    /// `EQ.FWD.<INDEX>`, `<FUTURE_ID>`, and `<OPTION_ID>`.
    ///
    /// # Errors
    ///
    /// Propagates convention-ID formatting errors.
    pub fn register_equity<T: Real>(
        &self,
        builder: &mut ReferenceDataBuilder,
    ) -> Result<CalibrationRegistry<T>> {
        self.document.register(builder);
        let mut registry = CalibrationRegistry::new();
        let mut indices = BTreeSet::new();
        for idx in &self.document.indices {
            indices.insert(idx.id.clone());
        }
        for idx in &self.extra_indices {
            indices.insert(idx.clone());
        }
        for index in indices {
            let spot_id: ConventionId = format!("EQ.SPOT.{index}").parse()?;
            let fwd_id: ConventionId = format!("EQ.FWD.{index}").parse()?;
            registry = registry.register(
                spot_id,
                Arc::new(EquitySpotFactory {
                    index: index.clone(),
                }),
            );
            registry = registry.register(fwd_id, Arc::new(IndexForwardFactory { index }));
        }
        for fut in &self.document.future_contracts {
            registry = registry.register(
                fut.id.clone(),
                Arc::new(IndexFutureFactory {
                    contract_id: fut.id.clone(),
                }),
            );
        }
        for stk in &self.document.stocks {
            let spot_id: ConventionId = format!("EQ.SPOT.{}", stk.id).parse()?;
            let fwd_id: ConventionId = format!("EQ.FWD.{}", stk.id).parse()?;
            registry = registry.register(
                spot_id,
                Arc::new(EquitySpotFactory {
                    index: stk.id.clone(),
                }),
            );
            registry = registry.register(
                fwd_id,
                Arc::new(SingleStockForwardFactory {
                    stock: stk.id.clone(),
                }),
            );
        }
        for opt in &self.document.option_contracts {
            registry = registry.register(opt.id.clone(), Arc::new(ListedIndexOptionFactory));
        }
        Ok(registry)
    }

    /// Registers equity index and single-stock observables from this document into `registry` (`AP05`).
    pub fn register_observables(&self, registry: &mut tenorquant_pricing::ObservableRegistry) {
        crate::structured::register_equity_observables(registry, &self.document);
    }
}

struct EquitySpotFactory {
    index: IndexId,
}

impl<T: Real> InstrumentFactory<T> for EquitySpotFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        _context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        Ok(Arc::new(EquitySpotQuote {
            index: self.index.clone(),
            quote_key: spec.key.clone(),
        }))
    }
}

struct IndexForwardFactory {
    index: IndexId,
}

impl<T: Real> InstrumentFactory<T> for IndexForwardFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        let template = expect_template(spec)?;
        let idx_meta = equity_index(&context.reference_data, &self.index)?;
        let cal = context.reference_data.calendar(&idx_meta.calendar)?;
        let expiry = match &template.term {
            tenorquant_data::Term::Date(d) => *d,
            tenorquant_data::Term::Tenor(tenor) => cal.adjust(
                tenor.add_to(context.valuation)?,
                BusinessDayConvention::ModifiedFollowing,
            )?,
            other => {
                return Err(tenorquant_market::Error::InvalidSpecification(format!(
                    "unsupported equity index forward term {other}"
                )));
            }
        };
        Ok(Arc::new(IndexForward {
            index: self.index.clone(),
            currency: idx_meta.currency,
            multiplier: 1.0,
            strike: 0.0,
            expiry,
            settlement: expiry,
            long: true,
            quote_key: spec.key.clone(),
        }))
    }
}

struct IndexFutureFactory {
    contract_id: ConventionId,
}

impl<T: Real> InstrumentFactory<T> for IndexFutureFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        let template = expect_template(spec)?;
        let fut_spec = listed_future_contract(&context.reference_data, &self.contract_id)?;
        let expiry = match &template.term {
            tenorquant_data::Term::Date(d) => *d,
            tenorquant_data::Term::ContractMonth(code) => {
                let (year, month) = parse_contract_month_code(code)?;
                fut_spec.expiry_date_with_reference_data(year, month, &context.reference_data)?
            }
            tenorquant_data::Term::Tenor(tenor) => {
                let cal = context.reference_data.calendar(&fut_spec.calendar)?;
                cal.adjust(
                    tenor.add_to(context.valuation)?,
                    BusinessDayConvention::ModifiedFollowing,
                )?
            }
            other => {
                return Err(tenorquant_market::Error::InvalidSpecification(format!(
                    "unsupported listed index future term {other}"
                )));
            }
        };
        Ok(Arc::new(IndexFuture {
            contract_id: self.contract_id.clone(),
            expiry,
            quoted_price: 1.0,
            contracts: 1.0,
            long: true,
            quote_key: spec.key.clone(),
        }))
    }
}

struct ListedIndexOptionFactory;

impl<T: Real> InstrumentFactory<T> for ListedIndexOptionFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        Ok(Arc::new(ListedIndexOption::from_quote_key(
            spec.key.clone(),
            context,
        )?))
    }
}

struct SingleStockForwardFactory {
    stock: IndexId,
}

impl<T: Real> InstrumentFactory<T> for SingleStockForwardFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        let template = expect_template(spec)?;
        let stk_meta = single_stock(&context.reference_data, &self.stock)?;
        let cal = context.reference_data.calendar(&stk_meta.calendar)?;
        let expiry = match &template.term {
            tenorquant_data::Term::Date(d) => *d,
            tenorquant_data::Term::Tenor(tenor) => cal.adjust(
                tenor.add_to(context.valuation)?,
                BusinessDayConvention::ModifiedFollowing,
            )?,
            other => {
                return Err(tenorquant_market::Error::InvalidSpecification(format!(
                    "unsupported single-stock forward term {other}"
                )));
            }
        };
        Ok(Arc::new(SingleStockForward {
            stock: self.stock.clone(),
            shares: 1.0,
            strike: 0.0,
            expiry,
            settlement: expiry,
            long: true,
            quote_key: spec.key.clone(),
        }))
    }
}

/// Explicit registration of commodity indices, futures, options, calibration factories, and
/// payoff observables (`AP06`).
#[derive(Debug, Clone)]
pub struct CommodityRegistration {
    document: CommodityDocument,
}

impl CommodityRegistration {
    /// Creates a commodity registration from a parsed [`CommodityDocument`].
    pub fn new(document: CommodityDocument) -> Self {
        Self { document }
    }

    /// Installs commodity reference data into `builder` and returns a scalar-generic calibration
    /// registry covering `<FUTURE_ID>` and `COMMOD.FWD.<INDEX>` (`AP06`).
    ///
    /// # Errors
    ///
    /// Propagates convention installation or ID formatting errors.
    pub fn register_commodities<T: Real>(
        &self,
        builder: &mut ReferenceDataBuilder,
    ) -> Result<CalibrationRegistry<T>> {
        self.document.install(builder)?;
        let mut registry = CalibrationRegistry::new();
        for idx in &self.document.indices {
            let fwd_id: ConventionId = format!("COMMOD.FWD.{}", idx.id).parse()?;
            registry = registry.register(
                fwd_id,
                Arc::new(CommodityForwardQuoteFactory {
                    index: idx.id.clone(),
                }),
            );
        }
        for fut in &self.document.future_contracts {
            registry = registry.register(
                fut.id.clone(),
                Arc::new(CommodityFutureFactory {
                    contract_id: fut.id.clone(),
                }),
            );
        }
        Ok(registry)
    }

    /// Registers commodity index and listed futures observables into `registry` (`AP06`).
    pub fn register_observables(&self, registry: &mut tenorquant_pricing::ObservableRegistry) {
        crate::structured::register_commodity_observables(registry, &self.document);
    }
}

struct CommodityForwardQuoteFactory {
    index: IndexId,
}

impl<T: Real> InstrumentFactory<T> for CommodityForwardQuoteFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        let template = expect_template(spec)?;
        let (cm, expiry_date) = match &template.term {
            tenorquant_data::Term::ContractMonth(code) => {
                let cm: ContractMonth = code.parse()?;
                (cm, cm.last_day()?)
            }
            tenorquant_data::Term::Date(d) => {
                let cm = ContractMonth::from_ym(d.year(), d.month() as u8)?;
                (cm, *d)
            }
            other => {
                return Err(tenorquant_market::Error::InvalidSpecification(format!(
                    "unsupported commodity forward term {other}"
                )));
            }
        };
        let _ = context.valuation;
        Ok(Arc::new(CommodityForwardQuote {
            index: self.index.clone(),
            contract_month: cm,
            expiry_date,
            quote_key: spec.key.clone(),
        }))
    }
}

struct CommodityFutureFactory {
    contract_id: ConventionId,
}

impl<T: Real> InstrumentFactory<T> for CommodityFutureFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        let template = expect_template(spec)?;
        let _ = commodity_future_contract(&context.reference_data, &self.contract_id)?;
        let cm = match &template.term {
            tenorquant_data::Term::ContractMonth(code) => code.parse::<ContractMonth>()?,
            other => {
                return Err(tenorquant_market::Error::InvalidSpecification(format!(
                    "listed commodity future requires contract month term, found {other}"
                )));
            }
        };
        Ok(Arc::new(CommodityFuture {
            contract_id: self.contract_id.clone(),
            contract_month: cm,
            contracts: 1.0,
            trade_price: 0.0,
            long: true,
            quote_key: spec.key.clone(),
        }))
    }
}

/// Explicit stateless registration of cross-asset hybrid observables and joint-model templates (`AP07`).
#[derive(Debug, Clone, Default)]
pub struct HybridRegistration {
    extra_fx_pairs: Vec<CurrencyPair>,
    extra_quanto_assets: Vec<(IndexId, Currency)>,
}

impl HybridRegistration {
    /// Creates an empty [`HybridRegistration`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an additional FX pair for stochastic-rates FX / PRDC payoff observables.
    pub fn with_fx_pair(mut self, pair: CurrencyPair) -> Self {
        if !self.extra_fx_pairs.contains(&pair) {
            self.extra_fx_pairs.push(pair);
        }
        self
    }

    /// Registers an additional quanto/composite underlying `(index_id, domestic_settlement_ccy)`.
    pub fn with_quanto_asset(mut self, asset: IndexId, domestic_currency: Currency) -> Self {
        self.extra_quanto_assets.push((asset, domestic_currency));
        self
    }

    /// Registers hybrid observables (`HYBRID.*`, `QUANTO.*`, `COMPOSITE.*`) into `registry` (`AP07`).
    pub fn register_observables(&self, registry: &mut tenorquant_pricing::ObservableRegistry) {
        crate::structured::register_hybrid_observables(registry);
        for pair in &self.extra_fx_pairs {
            let code = pair.code();
            registry.register(tenorquant_pricing::ObservableSpec {
                id: format!("HYBRID.FX.{code}"),
                kind: tenorquant_pricing::ObservableKind::FxRate,
                index_id: code.parse().ok(),
                currency: Some(pair.quote),
            });
        }
        for (asset, dom_ccy) in &self.extra_quanto_assets {
            registry.register(tenorquant_pricing::ObservableSpec {
                id: format!("QUANTO.{}.{dom_ccy}", asset),
                kind: tenorquant_pricing::ObservableKind::Spot,
                index_id: Some(asset.clone()),
                currency: Some(*dom_ccy),
            });
            registry.register(tenorquant_pricing::ObservableSpec {
                id: format!("COMPOSITE.{}.{dom_ccy}", asset),
                kind: tenorquant_pricing::ObservableKind::Spot,
                index_id: Some(asset.clone()),
                currency: Some(*dom_ccy),
            });
        }
    }
}
