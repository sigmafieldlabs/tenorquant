use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let season = [
        1.18, 1.14, 1.00, 0.88, 0.86, 0.92, 0.98, 1.00, 0.93, 0.91, 1.04, 1.16,
    ];
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:6M", 0.0425),
            ("USD.SOFR.OIS:1Y", 0.0410),
            ("USD.SOFR.OIS:2Y", 0.0395),
            ("CM.FWD:WTI:H27", 74.20),
            ("CM.FWD:WTI:M27", 72.60),
            ("CM.FWD:WTI:U27", 71.30),
            ("CM.FWD:WTI:Z27", 70.20),
            ("CM.FWD:HENRY_HUB:H27", 3.45),
            ("CM.FWD:HENRY_HUB:M27", 2.95),
            ("CM.FWD:HENRY_HUB:U27", 3.05),
            ("CM.FWD:HENRY_HUB:Z27", 3.85),
        ],
    )?;
    let mkt_seas = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y"])
        .commodity_forward_curve("WTI", ["H27", "M27", "U27", "Z27"], None)
        .commodity_forward_curve(
            "HENRY_HUB",
            ["H27", "M27", "U27", "Z27"],
            Some(season),
        )
        .build()?;
    let mkt_flat = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y"])
        .commodity_forward_curve(
            "HENRY_HUB",
            ["H27", "M27", "U27", "Z27"],
            None,
        )
        .build()?;

    let wti_h27 = mkt_seas.commodity_forward("WTI", "H27")?;
    let wti_k27 = mkt_seas.commodity_forward("WTI", "K27")?;
    let wti_z27 = mkt_seas.commodity_forward("WTI", "Z27")?;

    let ng_j27_s = mkt_seas.commodity_forward("HENRY_HUB", "J27")?;
    let ng_j27_f = mkt_flat.commodity_forward("HENRY_HUB", "J27")?;
    let ng_x27_s = mkt_seas.commodity_forward("HENRY_HUB", "X27")?;
    let ng_x27_f = mkt_flat.commodity_forward("HENRY_HUB", "X27")?;

    println!(
        "WTI Backwardation  : H27 {wti_h27:.2} | K27 {wti_k27:.2} | \
         Z27 {wti_z27:.2} USD/bbl (H27-Z27 {:+.2})",
        wti_h27 - wti_z27
    );
    println!(
        "Henry Hub Apr J27  : Seasonal {ng_j27_s:.4} vs \
         Unseasonal {ng_j27_f:.4} USD/MMBtu"
    );
    println!(
        "Henry Hub Nov X27  : Seasonal {ng_x27_s:.4} vs \
         Unseasonal {ng_x27_f:.4} USD/MMBtu"
    );
    Ok(())
}
