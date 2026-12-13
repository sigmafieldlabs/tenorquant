use tenorquant::prelude::*;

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
            ("USD.SOFR.OIS:1Y", 0.0450),
            ("USD.SOFR.OIS:3Y", 0.0430),
            ("USD.SOFR.OIS:5Y", 0.0420),
            ("EUR.ESTR.OIS:1Y", 0.0280),
            ("EUR.ESTR.OIS:3Y", 0.0268),
            ("EUR.ESTR.OIS:5Y", 0.0260),
            ("FX.SPOT:EURUSD", 1.0800),
            ("CDS.ACME.SNRFOR.USD.XR14:1Y", 0.0120),
            ("CDS.ACME.SNRFOR.USD.XR14:3Y", 0.0145),
            ("CDS.ACME.SNRFOR.USD.XR14:5Y", 0.0165),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "3Y", "5Y"])
        .rate_curve("EUR.ESTR.OIS", ["1Y", "3Y", "5Y"])
        .fx_spot("EURUSD")
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .build()?;

    for fx_jump in [-0.20_f64, 0.00, 0.15] {
        let json = format!(
            r#"{{
              "schema_version": 1,
              "trade_id": "ACME-QCDS-EUR",
              "quantity": 1.0,
              "payload": {{
                "type": "quanto_cds",
                "credit_id": "ACME.SNRFOR.USD.XR14",
                "settlement_currency": "EUR",
                "maturity_or_tenor": "2031-12-20",
                "notional_settle_ccy": 10000000.0,
                "running_coupon": 0.0100,
                "recovery_rate": 0.40,
                "fx_jump_on_default": {fx_jump},
                "protection_buyer": true
              }}
            }}"#
        );
        let qcds = Trade::from_json(&json)?;
        let val = qcds.valuation(&market)?;
        let par_bp = val.par_rate_or_spread.unwrap_or(0.0) * 10_000.0;
        println!(
            "EUR Quanto CDS (fx_jump={fx_jump:+.2}) : \
             PV {} EUR | Par {par_bp:.2} bp",
            fmt_signed(*val.pv.amount())
        );
    }
    Ok(())
}
