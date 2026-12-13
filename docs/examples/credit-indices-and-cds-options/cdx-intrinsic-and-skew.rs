use tenorquant::prelude::*;
use tenorquant::{DirectCreditInputKind, MarketSpec, MarketStageSpec};

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:3Y", 0.0402),
            ("USD.SOFR.OIS:5Y", 0.0392),
            ("CDS.ACME.SNRFOR.USD.XR14:1Y", 0.0070),
            ("CDS.ACME.SNRFOR.USD.XR14:3Y", 0.0095),
            ("CDS.ACME.SNRFOR.USD.XR14:5Y", 0.0120),
            ("HAZARD:BETA.SNRFOR.USD.XR14:1Y", 0.0100),
            ("HAZARD:BETA.SNRFOR.USD.XR14:3Y", 0.0130),
            ("HAZARD:BETA.SNRFOR.USD.XR14:5Y", 0.0155),
        ],
    )?;
    let spec = MarketSpec::new(vec![
        MarketStageSpec::RateCurve {
            convention: "USD.SOFR.OIS".into(),
            tenors: vec!["1Y".into(), "3Y".into(), "5Y".into()],
            interpolation: None,
            day_count: None,
        },
        MarketStageSpec::CdsCurve {
            credit_id: "ACME.SNRFOR.USD.XR14".into(),
            terms: vec!["1Y".into(), "3Y".into(), "5Y".into()],
            running_coupon: 0.01,
            recovery_rate: 0.40,
            use_upfront: false,
        },
        MarketStageSpec::DirectCreditCurve {
            credit_id: "BETA.SNRFOR.USD.XR14".into(),
            input_kind: DirectCreditInputKind::HazardRate,
            recovery_rate: 0.40,
            interpolation: None,
            pillars: vec!["1Y".into(), "3Y".into(), "5Y".into()],
        },
    ]);
    let market = Market::calibrate_spec(&quotes, &spec)?;

    let cdx = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "CDX-IG43-5Y",
          "quantity": 1.0,
          "payload": {
            "type": "credit_index",
            "family": "CDX.NA.IG",
            "series": 43,
            "version": 1,
            "currency": "USD",
            "maturity_or_tenor": "2031-12-20",
            "notional": 20000000.0,
            "coupon": 0.0100,
            "quoted_index_spread": 0.0092,
            "constituents": [
              ["ACME.SNRFOR.USD.XR14", 0.50, 0.40],
              ["BETA.SNRFOR.USD.XR14", 0.50, 0.40]
            ],
            "protection_buyer": true
          }
        }"#,
    )?;
    let val = cdx.valuation(&market)?;
    let par_bp = val.par_rate_or_spread.unwrap_or(0.0) * 10_000.0;
    let skew_bp = 92.0 - par_bp;

    println!(
        "Intrinsic CDX Par Spread : {par_bp:.2} bps | \
         Index Skew vs 92bp Quote : {skew_bp:+.2} bps"
    );
    let risk = cdx.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
