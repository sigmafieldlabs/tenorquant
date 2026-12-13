use tenorquant::prelude::*;

fn main() -> Result<()> {
    let report = inspect_schedule_report(
        r#"{
            "effective_date": "2026-11-24",
            "termination_date": "2029-11-24",
            "frequency": "semi_annual",
            "calendar": "US.SETTLEMENT",
            "business_day_convention": "modified_following",
            "notional": 10000000.0,
            "coupon_rate": 0.04
        }"#,
    )?;
    println!("{report}");
    report.show();
    Ok(())
}
