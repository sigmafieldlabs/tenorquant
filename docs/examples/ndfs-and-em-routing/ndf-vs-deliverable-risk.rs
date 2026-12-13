use tenorquant::format_shorthand_key;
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
    let csv_quotes = [
        "instrument,value",
        "USD.SOFR.OIS:1M,0.0445",
        "USD.SOFR.OIS:3M,0.0440",
        "ZERO:BRL.NDF.IMPL:1M,0.1110",
        "ZERO:BRL.NDF.IMPL:3M,0.1120",
        "FX.SPOT:USDBRL,5.8000",
        "FIXING:PTAX.USDBRL:2026-11-20,6.0500",
    ]
    .join("\n");
    let quotes = Quotes::from_csv_shorthand(as_of, &csv_quotes)?;
    let mut spec = MarketSpec::new(vec![
        MarketStageSpec::RateCurve {
            convention: "USD.SOFR.OIS".into(),
            tenors: vec!["1M".into(), "3M".into()],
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
            pillars: vec!["1M".into(), "3M".into()],
        },
        MarketStageSpec::FxSpot {
            pair: "USDBRL".into(),
        },
    ]);
    spec.allow_provisional = true;
    let market = Market::calibrate_spec(&quotes, &spec)?;

    let fixed_today = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "NDF-FIXED-TODAY",
          "quantity": 1.0,
          "payload": {
            "type": "fx_ndf",
            "pair": "USDBRL",
            "fixing_index": "PTAX.USDBRL",
            "settlement_or_tenor": "2026-11-24",
            "base_notional": 10000000.0,
            "fixed_forward": 5.8000,
            "long_base": true
          }
        }"#,
    )?;
    let val_fix = fixed_today.valuation(&market)?;
    let risk_fix = fixed_today.risk(&market, RiskOptions::new())?;
    let spot_d = risk_fix
        .delta
        .values
        .iter()
        .find(|(k, _)| format_shorthand_key(k) == "FX.SPOT:USDBRL")
        .map(|(_, &v)| v)
        .unwrap_or(0.0);

    println!(
        "Fixed PTAX=6.0500 NDF (K=5.8000) : PV {} {}",
        fmt_signed(*val_fix.pv.amount()),
        val_fix.pv.currency().code()
    );
    println!("Post-fixing USDBRL spot delta    : {spot_d:+.2} USD/bp");
    Ok(())
}
