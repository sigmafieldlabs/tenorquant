use tenorquant::CurveFrameworkMode;
use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 12, 12)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0430),
            ("USD.SOFR.OIS:2Y", 0.0415),
            ("USD.SOFR.OIS:5Y", 0.0405),
            ("EUR.ESTR.OIS:1Y", 0.0220),
            ("EUR.ESTR.OIS:2Y", 0.0215),
            ("EUR.ESTR.OIS:5Y", 0.0225),
            ("FX.SPOT:EURUSD", 1.0650),
            ("EURUSD.XCS:1Y", -0.0018),
            ("EURUSD.XCS:2Y", -0.0020),
            ("EURUSD.XCS:5Y", -0.0024),
            ("CDS.ACME.SNRFOR.USD.XR14:1Y", 0.0065),
            ("CDS.ACME.SNRFOR.USD.XR14:3Y", 0.0082),
            ("CDS.ACME.SNRFOR.USD.XR14:5Y", 0.0098),
        ],
    )?;
    let tenors = ["1Y", "2Y", "5Y"];
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", tenors)
        .rate_curve("EUR.ESTR.OIS", tenors)
        .fx_spot("EURUSD")
        .xcs_curve("EUR.ESTR.OIS", "USD.SOFR.OIS", tenors)
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .build()?;

    let csa_swap = Trade::ois("CSA-EUR-5Y", "USD.SOFR.OIS", "5Y")
        .notional(10_000_000.0)
        .fixed_rate(0.0380)
        .build()?
        .with_valuation_policy(ValuationPolicySpec {
            curve_framework: CurveFrameworkMode::MultiCurveCsa,
            collateral_currency: Some("EUR".into()),
            ..Default::default()
        });
    let reloaded_swap = Trade::from_json(&csa_swap.to_json()?)?;
    let pv_orig = *csa_swap.valuation(&market)?.pv.amount();
    let pv_load = *reloaded_swap.valuation(&market)?.pv.amount();

    let csv_rows = [
        "id,type,instrument,term,notional,strike_or_rate,side,desk,strategy",
        "OIS-USD-5Y,ois,USD.SOFR.OIS,5Y,10000000,0.0380,pay,Rates,Macro",
        "FWD-EUR-1Y,fx_forward,EURUSD,1Y,5000000,1.0800,buy,FX,G10Carry",
        concat!(
            "CDS-ACME-5Y,cds,ACME.SNRFOR.USD.XR14,5Y,10000000,",
            "0.0100,buy,Credit,Flow"
        ),
    ];
    let book = Book::from_csv(&csv_rows.join("\n"))?;
    let reloaded_book = Book::from_json(&book.to_json()?)?;
    let usd = Currency::new("USD")?;
    let bval = reloaded_book.valuation(&market, usd)?;

    println!(
        "Trade JSON roundtrip : orig={pv_orig:+.2} | reloaded={pv_load:+.2} USD"
    );
    println!(
        "Book JSON ({} trades) : Total PV {:+.2} {}",
        reloaded_book.len(),
        *bval.total.amount(),
        bval.reporting_currency.code()
    );
    println!("{bval}");
    bval.show();
    Ok(())
}
