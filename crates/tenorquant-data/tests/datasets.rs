//! Tests for DA02 volatility/credit keys, listed-option chains, histories, and scenario datasets.

use std::collections::BTreeMap;

use tenorquant_core::{Date, Tenor};
use tenorquant_data::{
    AsOf, CloseId, ConventionId, IndexId, InputUnit, ListedOptionChain, ListedOptionObservation,
    ListedOptionRight, MarketHistory, Measure, MissingHistoryPolicy, PointInTimeScenario,
    Provenance, QuoteStatus, Result, ReturnTransform, ScenarioDataset, ScenarioShockEntry,
    ScenarioShockKind, SecurityId, Side, SnapshotBuilder, SourceId, Strike, StrikeKind, Term,
    Timestamp, cap_floor_vol_key, cds_quote_key, fx_smile_key, swaption_vol_key,
};

fn provenance() -> Result<Provenance> {
    Ok(Provenance {
        source: "https://tenorquant.dev/tests/da02".into(),
        verified: "2026-11-28".parse()?,
        notes: Some("DA02 unit test fixture.".into()),
    })
}

#[test]
fn volatility_and_credit_quote_key_builders_validate_and_round_trip() -> Result<()> {
    let swpt = swaption_vol_key(
        ConventionId::new("USD.SOFR.SWAPTION")?,
        Tenor::Years(1),
        Tenor::Years(10),
        Some(Strike::new(StrikeKind::RelativeToAtm, 0.005)?),
        Measure::NormalVol,
        Side::Mid,
    )?;
    assert_eq!(swpt.to_string().parse::<tenorquant_data::QuoteKey>()?, swpt);

    let cap = cap_floor_vol_key(
        ConventionId::new("USD.SOFR.CAP")?,
        Tenor::Years(5),
        Some(Strike::new(StrikeKind::Absolute, 0.04)?),
        Measure::NormalVol,
        Side::Mid,
    )?;
    assert_eq!(cap.to_string().parse::<tenorquant_data::QuoteKey>()?, cap);

    let fx_atm = fx_smile_key(
        ConventionId::new("FX.EURUSD.OPT")?,
        Term::Tenor(Tenor::Months(3)),
        None,
        Measure::LognormalVol,
        Side::Mid,
    )?;
    let fx_rr = fx_smile_key(
        ConventionId::new("FX.EURUSD.OPT")?,
        Term::Tenor(Tenor::Months(3)),
        Some(0.25),
        Measure::RiskReversal,
        Side::Mid,
    )?;
    assert_ne!(fx_atm, fx_rr);
    assert!(
        fx_smile_key(
            ConventionId::new("FX.EURUSD.OPT")?,
            Term::Tenor(Tenor::Months(3)),
            Some(0.65),
            Measure::RiskReversal,
            Side::Mid,
        )
        .is_err()
    );

    let cds_100 = cds_quote_key(
        ConventionId::new("CDS.NA.CORP")?,
        Term::Tenor(Tenor::Years(5)),
        Some(0.01),
        Measure::Upfront,
        Side::Mid,
    )?;
    let cds_500 = cds_quote_key(
        ConventionId::new("CDS.NA.CORP")?,
        Term::Tenor(Tenor::Years(5)),
        Some(0.05),
        Measure::Upfront,
        Side::Mid,
    )?;
    assert_ne!(cds_100, cds_500);
    Ok(())
}

#[test]
fn listed_option_chain_enforces_status_separation_and_hashes_round_trip() -> Result<()> {
    let as_of = AsOf {
        date: "2026-11-20".parse()?,
        close: CloseId::new("HK_CLOSE")?,
    };
    let hsi = IndexId::new("EQ.HK.HSI")?;
    let obs_call = ListedOptionObservation {
        security: SecurityId::new("HSI-20261230-C-20000")?,
        underlying: hsi.clone(),
        expiry: "2026-12-30".parse()?,
        strike: 20_000.0,
        right: ListedOptionRight::Call,
        bid_price: Some(410.0),
        ask_price: Some(420.0),
        mid_price: None,
        settlement_price: Some(415.0),
        implied_volatility: Some(0.215),
        volume: Some(1_250),
        open_interest: Some(8_400),
        observed: Timestamp::new("2026-11-20T08:15:00Z")?,
        source: SourceId::new("HKEX_OFFICIAL")?,
        status: QuoteStatus::Live,
    };
    let obs_put = ListedOptionObservation {
        security: SecurityId::new("HSI-20261230-P-20000")?,
        underlying: hsi.clone(),
        expiry: "2026-12-30".parse()?,
        strike: 20_000.0,
        right: ListedOptionRight::Put,
        bid_price: Some(390.0),
        ask_price: Some(400.0),
        mid_price: None,
        settlement_price: Some(395.0),
        implied_volatility: Some(0.216),
        volume: Some(980),
        open_interest: Some(7_100),
        observed: Timestamp::new("2026-11-20T08:15:00Z")?,
        source: SourceId::new("HKEX_OFFICIAL")?,
        status: QuoteStatus::Live,
    };

    let chain = ListedOptionChain::new(
        as_of.clone(),
        hsi.clone(),
        Some(20_020.0),
        "2026.11.28",
        provenance()?,
        vec![obs_put.clone(), obs_call.clone()],
    )?;
    assert!(!chain.is_synthetic());
    assert_eq!(chain.expiries(), vec!["2026-12-30".parse::<Date>()?]);
    assert_eq!(chain.slice("2026-12-30".parse()?).len(), 2);
    let json = chain.to_json()?;
    let restored = ListedOptionChain::from_json(&json)?;
    assert_eq!(restored, chain);

    // Mixing Live and Synthetic observations in one chain must fail
    let mut mixed_put = obs_put;
    mixed_put.status = QuoteStatus::Synthetic;
    assert!(
        ListedOptionChain::new(
            as_of,
            hsi,
            Some(20_020.0),
            "2026.11.28",
            provenance()?,
            vec![obs_call, mixed_put],
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn market_history_extracts_changes_filters_point_in_time_and_round_trips() -> Result<()> {
    let close = CloseId::new("NY_EOD")?;
    let source = SourceId::new("DESK")?;
    let key_rate: tenorquant_data::QuoteKey = "USD.SOFR.OIS|2Y|ParRate|Mid".parse()?;
    let key_fx: tenorquant_data::QuoteKey = "FX.EURUSD|ON|FxRate|Mid".parse()?;

    let s1 = SnapshotBuilder::new(AsOf {
        date: "2026-11-18".parse()?,
        close: close.clone(),
    })
    .with_quote(
        key_rate.clone(),
        -0.0020,
        InputUnit::Decimal,
        Timestamp::new("2026-11-18T21:00:00Z")?,
        source.clone(),
        QuoteStatus::Live,
    )?
    .with_quote(
        key_fx.clone(),
        1.08,
        InputUnit::Decimal,
        Timestamp::new("2026-11-18T21:00:00Z")?,
        source.clone(),
        QuoteStatus::Live,
    )?
    .build("2026.11.28")?;

    // Day 2 omits FX to test Strict vs ForwardFill
    let s2 = SnapshotBuilder::new(AsOf {
        date: "2026-11-19".parse()?,
        close: close.clone(),
    })
    .with_quote(
        key_rate.clone(),
        -0.0010,
        InputUnit::Decimal,
        Timestamp::new("2026-11-19T21:00:00Z")?,
        source.clone(),
        QuoteStatus::Live,
    )?
    .build("2026.11.28")?;

    let s3 = SnapshotBuilder::new(AsOf {
        date: "2026-11-20".parse()?,
        close,
    })
    .with_quote(
        key_rate.clone(),
        0.0005,
        InputUnit::Decimal,
        Timestamp::new("2026-11-20T21:00:00Z")?,
        source.clone(),
        QuoteStatus::Live,
    )?
    .with_quote(
        key_fx.clone(),
        1.1016,
        InputUnit::Decimal,
        Timestamp::new("2026-11-20T21:00:00Z")?,
        source.clone(),
        QuoteStatus::Live,
    )?
    .build("2026.11.28")?;

    let history = MarketHistory::new("HIST.MULTI", provenance()?, vec![s3, s1.clone(), s2])?;
    assert_eq!(history.len(), 3);
    let json = history.to_json()?;
    assert_eq!(MarketHistory::from_json(&json)?, history);

    let keys = vec![key_rate.clone(), key_fx.clone()];
    let mut transforms = BTreeMap::new();
    transforms.insert(
        key_rate.clone(),
        ReturnTransform::ShiftedLog { shift: 0.03 },
    );
    transforms.insert(key_fx.clone(), ReturnTransform::Relative);

    assert!(
        history
            .extract_changes(&keys, &transforms, MissingHistoryPolicy::Strict)
            .is_err()
    );
    let series = history.extract_changes(&keys, &transforms, MissingHistoryPolicy::ForwardFill)?;
    assert_eq!(series.rows(), 2);
    assert_eq!(series.cols(), 2);
    // Row 0: FX forward-filled at 1.08 -> 0.0 relative move; Row 1: 1.08 -> 1.1016 = +0.02!
    assert!((series.row(0)?[1]).abs() < 1e-15);
    assert!((series.row(1)?[1] - 0.02).abs() < 1e-12);

    let pit = history.as_known_at(&Timestamp::new("2026-11-19T22:00:00Z")?)?;
    assert_eq!(pit.len(), 2);

    // Scenario dataset point-in-time filtering and application
    let scen_early = PointInTimeScenario {
        id: "RATES_UP_50BP".into(),
        description: "Parallel +50bp rate shock".into(),
        historical_as_of: None,
        published: Timestamp::new("2026-11-18T12:00:00Z")?,
        provenance: provenance()?,
        shocks: vec![ScenarioShockEntry {
            key: key_rate.clone(),
            kind: ScenarioShockKind::Absolute,
            magnitude: 0.0050,
        }],
    };
    let scen_late = PointInTimeScenario {
        id: "FX_DOWN_5PCT".into(),
        description: "EURUSD -5% relative shock".into(),
        historical_as_of: None,
        published: Timestamp::new("2026-11-25T12:00:00Z")?,
        provenance: provenance()?,
        shocks: vec![ScenarioShockEntry {
            key: key_fx.clone(),
            kind: ScenarioShockKind::Relative,
            magnitude: -0.05,
        }],
    };
    let dataset = ScenarioDataset::new("STRESS.V1", provenance()?, vec![scen_early, scen_late])?;
    let ds_json = dataset.to_json()?;
    assert_eq!(ScenarioDataset::from_json(&ds_json)?, dataset);

    let pit_ds = dataset.as_known_at(&Timestamp::new("2026-11-20T00:00:00Z")?)?;
    assert!(pit_ds.scenario("RATES_UP_50BP").is_ok());
    assert!(pit_ds.scenario("FX_DOWN_5PCT").is_err());

    let shocked = dataset.apply_to_snapshot("RATES_UP_50BP", &s1, source)?;
    let shocked_val = shocked
        .quote(&key_rate)
        .ok_or_else(|| tenorquant_data::Error::MissingData("missing shocked quote".into()))?
        .value;
    assert!((shocked_val - 0.0030).abs() < 1e-15);
    Ok(())
}
