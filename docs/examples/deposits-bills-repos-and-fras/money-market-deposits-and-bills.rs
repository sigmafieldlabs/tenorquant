use tenorquant::prelude::*;

fn fmt_usd(x: f64, signed: bool) -> String {
    let sign = if x < 0.0 {
        "-"
    } else if signed {
        "+"
    } else {
        ""
    };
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
            ("USD.SOFR.OIS:6M", 0.0422),
            ("USD.SOFR.OIS:1Y", 0.0405),
            ("USD.SOFR.OIS:2Y", 0.0390),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y", "2Y"])
        .build()?;

    let dep = Trade::deposit("DEP-3M", "USD.SOFR.OIS", "3M")
        .notional(10_000_000.0)
        .rate(0.0450)
        .build()?;
    let dep_val = dep.valuation(&market)?;
    let dep_par = dep_val.par_rate_or_spread.unwrap_or(0.0) * 100.0;

    let mat = Date::from_ymd(2027, 2, 19)?;
    let bill = Trade::bill("TBILL-91D", "USD", as_of, mat)
        .notional(10_000_000.0)
        .day_count(DayCount::Act360)
        .build()?;
    let bill_val = bill.valuation(&market)?;
    let clean_px = *bill_val.pv.amount() / 100_000.0;
    let tau = 91.0 / 360.0;
    let disc_yld = ((100.0 - clean_px) / (100.0 * tau)) * 100.0;
    let mm_yld = ((100.0 - clean_px) / (clean_px * tau)) * 100.0;
    let bey = bill_val.par_rate_or_spread.unwrap_or(0.0) * 100.0;

    let repo = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "REPO-3M-SPEC",
          "quantity": 1.0,
          "payload": {
            "type": "bond_repo",
            "currency": "USD",
            "bond_issue_date": "2025-11-15",
            "bond_maturity_date": "2030-11-15",
            "bond_coupon_rate": 0.0400,
            "bond_frequency": "semi_annual",
            "bond_day_count": "act_act_icma",
            "notional": 10000000.0,
            "start_date": "2026-11-20",
            "end_date": "2027-02-19",
            "repo_rate": 0.0395,
            "haircut": 0.02,
            "repo_day_count": "act_360",
            "reverse_repo": true
          }
        }"#,
    )?;
    let repo_val = repo.valuation(&market)?;
    let gc_par = repo_val.par_rate_or_spread.unwrap_or(0.0) * 100.0;

    let dep_pv = fmt_usd(*dep_val.pv.amount(), false);
    let repo_pv = fmt_usd(*repo_val.pv.amount(), true);
    println!("3M Deposit   : PV {dep_pv} USD | Par {dep_par:.4}%");
    println!(
        "91D T-Bill   : Price {clean_px:.4} | Disc {disc_yld:.4}% | \
         MM {mm_yld:.4}% | BEY {bey:.4}%"
    );
    println!(
        "Special Repo : PV {repo_pv} USD | GC break-even {gc_par:.4}%"
    );
    Ok(())
}
