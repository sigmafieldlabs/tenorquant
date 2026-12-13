use tenorquant::prelude::*;

fn main() -> Result<()> {
    let report = analyze_credit_event_report(
        r#"{
          "credit_id": "ACME.SNRFOR.USD.XR14",
          "event_id": "ISDA-DC-2027-014",
          "effective_date": "2026-11-20",
          "maturity_date": "2031-12-20",
          "determination_date": "2027-05-05",
          "settlement_date": "2027-05-12",
          "notional": 10000000.0,
          "coupon": 0.0100,
          "auction_recovery": 0.365,
          "protection_buyer": true
        }"#,
    )?;
    println!("{report}");
    report.show();
    Ok(())
}
