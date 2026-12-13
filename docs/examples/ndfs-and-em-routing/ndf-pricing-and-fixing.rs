use tenorquant::prelude::*;
use tenorquant::{
    DirectRateInputKind, MarketSpec, MarketStageSpec, ZeroCompoundingKind,
};

fn fmt_signed(x: f64) -> String {
    let s = format!("{:.2}", x.abs());
    let (i, d) = s.split_once('.').unwrap_or((&s, "00"));
    let mut rev = String::new();
    for (idx, ch) in i.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev.push(',');
        }
        rev.push(ch);
    }
    let grouped: String = rev.chars().rev().collect();
    let sign = if x >= 0.0 { "+" } else { "-" };
    format!("{sign}{grouped}.{d}")
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:3M", 0.0440),
            ("USD.SOFR.OIS:6M", 0.0430),
            ("USD.SOFR.OIS:1Y", 0.0418),
            ("ZERO:BRL.NDF.IMPL:3M", 0.1120),
            ("ZERO:BRL.NDF.IMPL:6M", 0.1145),
            ("ZERO:BRL.NDF.IMPL:1Y", 0.1170),
            ("FX.SPOT:USDBRL", 5.8000),
        ],
    )?;
    let mut spec = MarketSpec::new(vec![
        MarketStageSpec::RateCurve {
            convention: "USD.SOFR.OIS".into(),
            tenors: vec!["3M".into(), "6M".into(), "1Y".into()],
            interpolation: None,
            day_count: None,
        },
        MarketStageSpec::DirectRateCurve {
            curve_id: "BRL.NDF.IMPL".into(),
            currency: Some("BRL".into()),
            is_discount_default: true,
            route_index: None,
            input_kind: DirectRateInputKind::ZeroRate,
            compounding: ZeroCompoundingKind::Continuous,
            day_count: None,
            interpolation: None,
            pillars: vec!["3M".into(), "6M".into(), "1Y".into()],
        },
        MarketStageSpec::FxSpot {
            pair: "USDBRL".into(),
        },
    ]);
    spec.allow_provisional = true;
    let market = Market::calibrate_spec(&quotes, &spec)?;

    let ndf_6m = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "USDBRL-NDF-6M",
          "quantity": 1.0,
          "payload": {
            "type": "fx_ndf",
            "pair": "USDBRL",
            "settlement_or_tenor": "6M",
            "base_notional": 10000000.0,
            "fixed_forward": 5.9500,
            "long_base": true
          }
        }"#,
    )?;
    let val = ndf_6m.valuation(&market)?;
    let par_ndf = val.par_rate_or_spread.unwrap_or(0.0);

    println!(
        "6M USDBRL NDF (K=5.9500) : PV {} {} | Par NDF {par_ndf:.4}",
        fmt_signed(*val.pv.amount()),
        val.pv.currency().code()
    );
    let risk = ndf_6m.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
