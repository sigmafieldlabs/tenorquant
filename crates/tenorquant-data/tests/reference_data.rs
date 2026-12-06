//! Built-in reference-data round trips and typed extension-overlay checks.

use tenorquant_core::{Currency, DayCount};
use tenorquant_data::{ConventionVerification, ReferenceData, ReferenceKind, Result};

struct TestKind;

impl ReferenceKind for TestKind {
    type Key = String;
    type Entry = String;
}

#[test]
fn initial_reference_data_loads_and_round_trips() -> Result<()> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    assert_eq!(data.version(), "2026.11.28");
    assert_eq!(data.currency(Currency::new("USD")?)?.minor_units, 2);
    assert_eq!(data.currency(Currency::new("JPY")?)?.minor_units, 0);
    assert_eq!(
        data.money_market(Currency::new("GBP")?)?.day_count,
        DayCount::Act365F
    );
    let text = data.to_json()?;
    let round_trip = ReferenceData::from_json(&text)?;
    assert_eq!(round_trip.to_json()?, text);
    assert!(data.calendar(&"UNKNOWN".parse()?).is_err());
    Ok(())
}

#[test]
fn fx_verification_is_pair_gated_and_administrator_specific() -> Result<()> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let cad = data.currency_pair(&tenorquant_data::CurrencyPair::new(
        Currency::new("USD")?,
        Currency::new("CAD")?,
    )?)?;
    assert_eq!(cad.spot_lag, 1);
    assert_eq!(cad.status, ConventionVerification::Verified);

    for (base, quote) in [
        ("EUR", "USD"),
        ("USD", "JPY"),
        ("GBP", "USD"),
        ("AUD", "USD"),
        ("NZD", "USD"),
        ("USD", "CHF"),
        ("EUR", "GBP"),
        ("EUR", "JPY"),
        ("USD", "HKD"),
        ("USD", "CNH"),
        ("USD", "CNY"),
        ("USD", "SGD"),
        ("USD", "KRW"),
    ] {
        let pair = tenorquant_data::CurrencyPair::new(Currency::new(base)?, Currency::new(quote)?)?;
        assert_eq!(
            data.currency_pair(&pair)?.status,
            ConventionVerification::Verified
        );
    }
    let cnh = data.currency_pair(&tenorquant_data::CurrencyPair::new(
        Currency::new("USD")?,
        Currency::new("CNH")?,
    )?)?;
    assert_eq!(
        cnh.settlement_calendars
            .iter()
            .map(|id| id.as_str())
            .collect::<Vec<_>>(),
        ["US.SETTLEMENT", "HK.HONGKONG"]
    );
    let cny = data.currency_pair(&tenorquant_data::CurrencyPair::new(
        Currency::new("USD")?,
        Currency::new("CNY")?,
    )?)?;
    assert_eq!(
        cny.settlement_calendars
            .iter()
            .map(|id| id.as_str())
            .collect::<Vec<_>>(),
        ["US.SETTLEMENT", "CN.CHINA"]
    );
    for quote in ["INR", "THB", "TWD", "IDR", "MYR", "PHP", "BRL"] {
        let pair =
            tenorquant_data::CurrencyPair::new(Currency::new("USD")?, Currency::new(quote)?)?;
        assert_eq!(
            data.currency_pair(&pair)?.status,
            ConventionVerification::Provisional
        );
    }

    for id in [
        "WMR.EURUSD.1600.LDN",
        "WMR.USDJPY.1600.LDN",
        "WMR.GBPUSD.1600.LDN",
        "WMR.AUDUSD.1600.LDN",
        "WMR.NZDUSD.1600.LDN",
        "WMR.USDCAD.1600.LDN",
        "WMR.USDCHF.1600.LDN",
        "WMR.EURGBP.1600.LDN",
        "WMR.EURJPY.1600.LDN",
        "WMR.USDHKD.1600.LDN",
    ] {
        let fixing = data.fx_fixing(&id.parse()?)?;
        assert_eq!(fixing.fixing_time, "16:00 London");
        assert_eq!(fixing.calendar.as_str(), "GB.LONDON");
        assert_eq!(fixing.status, ConventionVerification::Verified);
    }
    let ecb = data.fx_fixing(&"ECB.EURUSD.1410.CET".parse()?)?;
    assert_eq!(ecb.fixing_time, "14:10 CET");
    assert_eq!(ecb.calendar.as_str(), "EUR.TARGET");
    assert_eq!(ecb.status, ConventionVerification::Verified);
    let tma = data.fx_fixing(&"TMA.USDCNH.1100.HKG".parse()?)?;
    assert_eq!(tma.fixing_time, "11:00 Hong Kong");
    assert_eq!(tma.calendar.as_str(), "HK.HONGKONG");
    assert_eq!(tma.status, ConventionVerification::Verified);
    assert_eq!(
        data.fx_fixing(&"PTAX.USDBRL.1600.SAO".parse()?)?.status,
        ConventionVerification::Provisional
    );
    Ok(())
}

#[test]
fn extension_catalogues_and_overlays_are_typed_and_immutable() -> Result<()> {
    let original = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut overlay = original.overlay();
    overlay.with_extension::<TestKind>("key".into(), "original".into());
    let first = overlay.build()?;
    assert!(original.get::<TestKind>(&"key".into()).is_err());
    assert_eq!(first.get::<TestKind>(&"key".into())?.as_str(), "original");

    let mut second_overlay = first.overlay();
    second_overlay.with_extension::<TestKind>("key".into(), "replacement".into());
    let second = second_overlay.build()?;
    assert_eq!(
        second.get::<TestKind>(&"key".into())?.as_str(),
        "replacement"
    );
    assert_eq!(first.get::<TestKind>(&"key".into())?.as_str(), "original");
    Ok(())
}

#[test]
fn apac_calendars_pairs_and_fx_fixings_are_available() -> Result<()> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    for calendar in [
        "HK.HONGKONG",
        "CN.CHINA",
        "SG.SINGAPORE",
        "KR.KOREA",
        "IN.INDIA",
        "TH.THAILAND",
        "TW.TAIWAN",
        "ID.INDONESIA",
        "MY.MALAYSIA",
        "PH.PHILIPPINES",
    ] {
        assert!(
            data.calendar(&calendar.parse()?).is_ok(),
            "missing {calendar}"
        );
    }
    for currency in [
        "HKD", "CNY", "CNH", "SGD", "KRW", "INR", "THB", "TWD", "IDR", "MYR", "PHP",
    ] {
        assert!(data.currency(Currency::new(currency)?).is_ok());
    }
    let pair = tenorquant_data::CurrencyPair::new(Currency::new("USD")?, Currency::new("CNH")?)?;
    assert_eq!(data.currency_pair(&pair)?.forward_point_scale, 1.0);
    let fixing = data.fx_fixing(&"PTAX.USDBRL.1600.SAO".parse()?)?;
    assert_eq!(fixing.pair.code(), "USDBRL");
    assert_eq!(
        data.fx_fixing(&"WMR.EURUSD.1600.LDN".parse()?)?.fixing_time,
        "16:00 London"
    );
    Ok(())
}

#[test]
fn generated_calendars_declare_their_authoritative_coverage() -> Result<()> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let us = data.calendar(&"US.SETTLEMENT".parse()?)?;
    let coverage = us
        .coverage()
        .ok_or_else(|| tenorquant_data::Error::MissingData("calendar coverage".into()))?;
    assert_eq!(coverage.start.to_string(), "2024-01-01");
    assert_eq!(coverage.end.to_string(), "2030-12-31");
    assert!(us.has_recurring_rules());
    // Cross-year Friday substitution beyond 2030: Jan 1, 2033 is Saturday -> Dec 31, 2032 is a Fed holiday;
    // Good Friday 2045 (2045-04-07) is a TARGET holiday via statutory recurrence rules.
    assert!(!us.is_business_day("2032-12-31".parse()?)?);
    let target = data.calendar(&"EUR.TARGET".parse()?)?;
    assert!(target.has_recurring_rules());
    assert!(!target.is_business_day("2045-04-07".parse()?)?);
    let gb = data.calendar(&"GB.LONDON".parse()?)?;
    assert!(gb.has_recurring_rules());
    // In 2032, Dec 25 is Saturday and Dec 26 is Sunday -> Mon Dec 27 and Tue Dec 28 observed!
    assert!(!gb.is_business_day("2032-12-27".parse()?)?);
    assert!(!gb.is_business_day("2032-12-28".parse()?)?);
    Ok(())
}

#[test]
fn brazil_currency_pair_and_ptax_adjustment_are_registered() -> Result<()> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    assert!(data.calendar(&"BR.BRAZIL".parse()?).is_ok());
    assert_eq!(
        data.money_market(Currency::new("BRL")?)?.day_count,
        DayCount::Bus252
    );
    let pair = tenorquant_data::CurrencyPair::new(Currency::new("USD")?, Currency::new("BRL")?)?;
    assert_eq!(data.currency_pair(&pair)?.settlement_calendars.len(), 2);
    assert_eq!(
        data.fx_fixing(&"PTAX.USDBRL.1600.SAO".parse()?)?.adjustment,
        tenorquant_core::BusinessDayConvention::Preceding
    );
    Ok(())
}
