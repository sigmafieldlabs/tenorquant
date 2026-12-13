use tenorquant::prelude::*;

fn fmt_num(x: f64) -> String {
    let sign = if x < 0.0 { "-" } else { "" };
    let s = format!("{:.2}", x.abs());
    let (int_part, dec_part) = s.split_once('.').unwrap_or((&s, "00"));
    let mut rev = String::new();
    for (idx, ch) in int_part.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev.push(',');
        }
        rev.push(ch);
    }
    let grouped: String = rev.chars().rev().collect();
    format!("{sign}{grouped}.{dec_part}")
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:3M", 0.0435),
            ("USD.SOFR.OIS:6M", 0.0425),
            ("USD.SOFR.OIS:1Y", 0.0410),
            ("USD.SOFR.OIS:2Y", 0.0395),
            ("EQ.SPOT:SPX", 5900.0),
            ("EQ.FWD:SPX:3M", 5942.0),
            ("EQ.FWD:SPX:6M", 5982.0),
            ("EQ.FWD:SPX:1Y", 6060.0),
            ("EQOPT:CBOE.SPX.OPT:H27:5500", 0.2240),
            ("EQOPT:CBOE.SPX.OPT:H27:5900", 0.1720),
            ("EQOPT:CBOE.SPX.OPT:H27:6300", 0.1460),
            ("EQOPT:CBOE.SPX.OPT:M27:5500", 0.2280),
            ("EQOPT:CBOE.SPX.OPT:M27:5900", 0.1790),
            ("EQOPT:CBOE.SPX.OPT:M27:6300", 0.1540),
            ("EQOPT:CBOE.SPX.OPT:Z27:5500", 0.2320),
            ("EQOPT:CBOE.SPX.OPT:Z27:5900", 0.1860),
            ("EQOPT:CBOE.SPX.OPT:Z27:6300", 0.1630),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y", "2Y"])
        .equity_spot("SPX")
        .equity_dividend_curve("SPX", ["3M", "6M", "1Y"])
        .equity_ssvi_surface(
            "CBOE.SPX.OPT",
            ["H27", "M27", "Z27"],
            [5500.0, 5900.0, 6300.0],
        )
        .build()?;

    let m27_date = Date::from_ymd(2027, 6, 18)?;
    let m27_fwd = market.equity_forward("SPX", m27_date)?;
    println!("M27 (2027-06-18) SPX forward : {}", fmt_num(m27_fwd));
    for k in [5300.0, 5500.0, 5700.0, 5900.0, 6100.0, 6300.0] {
        let iv = market.equity_vol("CBOE.SPX.OPT", m27_date, k)? * 100.0;
        println!("  Strike {k:6.1} -> SSVI implied vol {iv:5.2}%");
    }

    let put_5500 =
        Trade::index_option("SPX-M27-5500P", "CBOE.SPX.OPT", "M27", 5500.0)
            .call(false)
            .contracts(10.0)
            .long(true)
            .build()?;
    let call_6300 =
        Trade::index_option("SPX-M27-6300C", "CBOE.SPX.OPT", "M27", 6300.0)
            .call(true)
            .contracts(10.0)
            .long(true)
            .build()?;

    let pv_put = *put_5500.valuation(&market)?.pv.amount();
    let pv_call = *call_6300.valuation(&market)?.pv.amount();
    println!("10x SPX M27 5500 Put  ($100x) : {} USD", fmt_num(pv_put));
    println!("10x SPX M27 6300 Call ($100x) : {} USD", fmt_num(pv_call));

    let risk = put_5500.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
