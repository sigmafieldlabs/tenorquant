use tenorquant::prelude::*;

fn fmt_pad(x: f64, width: usize) -> String {
    let v = if x.abs() < 1e-9 { 0.0 } else { x };
    let sign = if v < 0.0 { "-" } else { "+" };
    let s = format!("{:.2}", v.abs());
    let (int_part, dec_part) = s.split_once('.').unwrap_or((&s, "00"));
    let mut rev = String::new();
    for (idx, ch) in int_part.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev.push(',');
        }
        rev.push(ch);
    }
    let grouped: String = rev.chars().rev().collect();
    let full = format!("{sign}{grouped}.{dec_part}");
    format!("{full:>width$}")
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:3M", 0.0320),
            ("USD.SOFR.OIS:6M", 0.0335),
            ("USD.SOFR.OIS:1Y", 0.0355),
            ("USD.SOFR.OIS:2Y", 0.0385),
            ("USD.SOFR.OIS:5Y", 0.0435),
            ("EUR.ESTR.OIS:3M", 0.0245),
            ("EUR.ESTR.OIS:1Y", 0.0235),
            ("FX.SPOT:EURUSD", 1.0850),
            ("FXOPT:EURUSD:3M:ATM", 0.0820),
            ("FXOPT:EURUSD:3M:25RR", -0.0065),
            ("FXOPT:EURUSD:3M:25BF", 0.0022),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y", "2Y", "5Y"])
        .rate_curve("EUR.ESTR.OIS", ["3M", "1Y"])
        .fx_spot("EURUSD")
        .fx_vol_surface("EURUSD", ["3M"])
        .build()?;

    let carry_leg = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "USD-BOND-5Y",
          "quantity": 1.0,
          "payload": {
            "type": "fixed_bond",
            "currency": "USD",
            "issue_date": "2026-11-20",
            "maturity_date": "2031-11-20",
            "coupon_rate": 0.0450,
            "notional": 25000000.0,
            "frequency": "semi_annual",
            "day_count": "act_act_icma"
          }
        }"#,
    )?;
    let opt_leg = Trade::fx_option(
        "EURUSD-3M-CALL",
        "EURUSD",
        "2027-02-22",
        1.0880,
    )
    .base_notional(25_000_000.0)
    .call(true)
    .trade_date(as_of)
    .build()?;

    let b_carry = Book::from_trades([carry_leg.clone()])?;
    let b_opt = Book::from_trades([opt_leg.clone()])?;
    let b_comb = Book::from_trades([carry_leg, opt_leg])?;

    let usd = Currency::new("USD")?;
    let horizons = [
        ("1D  (2026-11-21)", Date::from_ymd(2026, 11, 21)?),
        ("7D  (2026-11-27)", Date::from_ymd(2026, 11, 27)?),
        ("30D (2026-12-20)", Date::from_ymd(2026, 12, 20)?),
    ];
    for (label, dt) in horizons {
        let th_c = *b_carry.theta(&market, dt, usd)?.amount();
        let th_o = *b_opt.theta(&market, dt, usd)?.amount();
        let th_n = *b_comb.theta(&market, dt, usd)?.amount();
        println!(
            "{label} | Carry {} | Option {} | Net {} USD",
            fmt_pad(th_c, 10),
            fmt_pad(th_o, 10),
            fmt_pad(th_n, 10)
        );
    }
    Ok(())
}
