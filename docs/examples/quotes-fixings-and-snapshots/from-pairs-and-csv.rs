use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let q_pairs = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0405),
            ("USD.SOFR.OIS:5Y", 0.0388),
            ("FX.SPOT:EURUSD", 1.0850),
            ("GBPUSD.XCS:5Y", -0.0014),
            ("CDS.ACME.SNRFOR.USD.XR14:5Y", 0.0095),
            ("SWAPTION:USD.SOFR.OIS:1Yx5Y", 0.0082),
            ("FXOPT:EURUSD:6M:25RR", -0.0045),
            ("EQ.SPOT:SPX", 5950.0),
            ("FIXING:USD.SOFR:2026-11-19", 0.0432),
        ],
    )?;

    let csv_text = [
        "instrument,value,unit",
        "USD.SOFR.OIS:1Y,4.05,percent",
        "USD.SOFR.OIS:5Y,3.88,percent",
        "FX.SPOT:EURUSD,1.0850,price",
        "GBPUSD.XCS:5Y,-14.0,bp",
        "CDS.ACME.SNRFOR.USD.XR14:5Y,95.0,bp",
        "SWAPTION:USD.SOFR.OIS:1Yx5Y,82.0,bp",
        "FXOPT:EURUSD:6M:25RR,-0.45,percent",
        "EQ.SPOT:SPX,5950.0,price",
        "FIXING:USD.SOFR:2026-11-19,0.0432,2026-11-20T17:00:00Z",
    ]
    .join("\n");
    let q_csv = Quotes::from_csv_shorthand(as_of, &csv_text)?;

    let target = Date::from_ymd(2031, 11, 24)?;
    let m_pairs = Market::calibrate(&q_pairs)
        .rate_curve("USD.SOFR.OIS", ["1Y", "5Y"])
        .build()?;
    let m_csv = Market::calibrate(&q_csv)
        .rate_curve("USD.SOFR.OIS", ["1Y", "5Y"])
        .build()?;
    let usd = Currency::new("USD")?;
    let df_pairs = m_pairs.discount_factor(usd, target)?;
    let df_csv = m_csv.discount_factor(usd, target)?;

    println!(
        "from_pairs : as_of={} | quotes={} | hash={}",
        q_pairs.as_of_date(),
        q_pairs.len(),
        &q_pairs.hash()[..12]
    );
    println!(
        "from_csv   : as_of={} | quotes={} | hash={}",
        q_csv.as_of_date(),
        q_csv.len(),
        &q_csv.hash()[..12]
    );
    println!("5Y USD DF  : pairs={df_pairs:.6} | csv={df_csv:.6}");
    Ok(())
}
