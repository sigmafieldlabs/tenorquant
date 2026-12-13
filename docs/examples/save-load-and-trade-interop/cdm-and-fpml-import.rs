use tenorquant::prelude::*;
use tenorquant::{import_cdm_trade_json, import_fpml_trade_xml};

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
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .build()?;

    let cdm_irs = r#"{
        "tradeId": "CDM-IRS-5Y",
        "tradeDate": "2026-12-12",
        "counterparty": "ALPHA_BANK",
        "payout": {
            "payoutType": "interestRateSwap",
            "convention": "USD.SOFR.OIS",
            "tenor": "5Y",
            "notional": 15000000.0,
            "fixedRate": 0.0385,
            "payFixed": true
        }
    }"#;
    let fpml_fx = [
        "<FpML><trade>",
        "  <tradeId>FPML-FX-2027</tradeId><tradeDate>2026-12-12</tradeDate>",
        "  <fxSingleLeg>",
        "    <currencyPair>EURUSD</currencyPair>",
        "    <valueDate>2027-12-16</valueDate>",
        "    <baseNotional>8000000</baseNotional>",
        "    <exchangeRate>1.0820</exchangeRate>",
        "  </fxSingleLeg>",
        "</trade></FpML>",
    ]
    .join("\n");
    let fpml_cds = [
        "<FpML><trade>",
        "  <tradeId>FPML-CDS-5Y</tradeId><tradeDate>2026-12-12</tradeDate>",
        "  <creditDefaultSwap>",
        "    <referenceEntity>ACME.SNRFOR.USD.XR14</referenceEntity>",
        "    <scheduledTerminationDate>5Y</scheduledTerminationDate>",
        "    <notional>10000000</notional><fixedRate>0.0100</fixedRate>",
        "    <protectionBuyer>true</protectionBuyer>",
        "  </creditDefaultSwap>",
        "</trade></FpML>",
    ]
    .join("\n");

    let env_irs = validate_trade_import_json("cdm", cdm_irs)?;
    let t_irs = Trade::from_json(&env_irs)?;
    let _ = import_cdm_trade_json(cdm_irs)?;
    let t_fx = import_fpml_trade_xml(&fpml_fx)?;
    let t_cds = import_fpml_trade_xml(&fpml_cds)?;
    let trades = vec![t_irs, t_fx, t_cds];

    for t in &trades {
        let v = t.valuation(&market)?;
        println!(
            "{:<13} | {:<21} | PV {:+.2} {}",
            t.id(),
            t.product_summary(),
            *v.pv.amount(),
            v.pv.currency().code()
        );
    }
    let ibook = Book::from_trades(trades)?;
    let usd = Currency::new("USD")?;
    let tot = *ibook.valuation(&market, usd)?.total.amount();
    println!(
        "Imported Book : {} trades | Total PV {tot:+.2} USD",
        ibook.len()
    );
    Ok(())
}
