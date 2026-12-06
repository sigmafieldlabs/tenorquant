//! Official OIS clearing settlement profiles and cross-currency schedule alignment in WASM.
#![cfg(target_arch = "wasm32")]

use tenorquant::data::{ConventionVerification, CurrencyPair};
use tenorquant::fx::{CrossCurrencySwap, RfrXcsTrade};
use tenorquant::rates::{
    ClearingProfileCatalogue, InstrumentConventionCatalogue, Ois, OisTrade, RatesDocument,
    SpreadHandling,
};
use tenorquant::{Currency, Date, Frequency, ReferenceData, Tenor};
use wasm_bindgen_test::wasm_bindgen_test;

fn run_clearing_profile_checks() -> tenorquant_market::Result<()> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = base.overlay();
    RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?
        .register(&mut builder);
    let reference = builder.build()?;

    let trade_date = Date::from_ymd(2026, 11, 20)?;
    let estr_conv = reference.get::<InstrumentConventionCatalogue>(&"EUR.ESTR.OIS".parse()?)?;
    let sonia_conv = reference.get::<InstrumentConventionCatalogue>(&"GBP.SONIA.OIS".parse()?)?;
    let sofr_conv = reference.get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
    let saron_conv = reference.get::<InstrumentConventionCatalogue>(&"CHF.SARON.OIS".parse()?)?;
    let eurex_chf =
        reference.get::<ClearingProfileCatalogue>(&"EUREX.CHF.SARON.OIS.0D".parse()?)?;
    let xcs_profile =
        reference.get::<ClearingProfileCatalogue>(&"INTERDEALER.RFR.XCS.2D".parse()?)?;

    assert_eq!(estr_conv.status, ConventionVerification::Verified);
    assert_eq!(estr_conv.payment_lag, 1);
    assert_eq!(sonia_conv.status, ConventionVerification::Verified);
    assert_eq!(sonia_conv.spot_lag, 0);
    assert_eq!(sonia_conv.payment_lag, 0);
    assert_eq!(saron_conv.payment_lag, 2);
    assert_eq!(eurex_chf.payment_lag, 0);

    let eur = Currency::new("EUR")?;
    let gbp = Currency::new("GBP")?;
    let usd = Currency::new("USD")?;
    let chf = Currency::new("CHF")?;

    let estr_ois = Ois::from_convention(
        &estr_conv,
        OisTrade {
            date: trade_date,
            tenor: Tenor::Years(2),
            fixed_rate: 0.03,
            notional: 1_000_000.0,
            currency: eur,
            pay_fixed: true,
        },
        &reference,
    )?;
    let eurex_saron_ois = Ois::from_convention_with_profile(
        &saron_conv,
        OisTrade {
            date: trade_date,
            tenor: Tenor::Years(2),
            fixed_rate: 0.02,
            notional: 1_000_000.0,
            currency: chf,
            pay_fixed: true,
        },
        &reference,
        &eurex_chf,
    )?;
    assert_eq!(eurex_saron_ois.floating.fixing.payment_delay_days, 0);
    let estr_sched = reference.make_schedule(&estr_ois.fixed.schedule)?;
    let saron_sched = reference.make_schedule(&eurex_saron_ois.fixed.schedule)?;
    assert_eq!(
        estr_sched.periods().first().map(|p| p.payment),
        Some(Date::from_ymd(2027, 11, 25)?)
    );
    assert_eq!(
        saron_sched.periods().first().map(|p| p.payment),
        Some(Date::from_ymd(2027, 11, 24)?)
    );

    let gbpusd = CurrencyPair::new(gbp, usd)?;
    let (swap, xcs_ref) = CrossCurrencySwap::from_rfr_conventions(
        &sonia_conv,
        &sofr_conv,
        RfrXcsTrade {
            date: trade_date,
            tenor: Tenor::Years(1),
            frequency: Frequency::Quarterly,
            pair: gbpusd,
            base_notional: 1_000_000.0,
            initial_fx_rate: 1.25,
            base_spread: 0.0,
            spread_handling: SpreadHandling::FlatCompounding,
            exchange_notionals: true,
            pay_base: false,
        },
        &xcs_profile,
        &reference,
    )?;
    let base_sched = xcs_ref.make_schedule(&swap.base_leg.schedule)?;
    let quote_sched = xcs_ref.make_schedule(&swap.quote_leg.schedule)?;
    assert_eq!(base_sched.periods(), quote_sched.periods());
    assert_eq!(
        base_sched.periods().last().map(|p| p.payment),
        Some(Date::from_ymd(2027, 11, 29)?)
    );
    Ok(())
}

#[wasm_bindgen_test]
fn clearing_profiles_and_xcs_schedules_match_in_wasm() {
    let result = run_clearing_profile_checks();
    assert!(
        result.is_ok(),
        "clearing_profiles failed: {:?}",
        result.err()
    );
}
