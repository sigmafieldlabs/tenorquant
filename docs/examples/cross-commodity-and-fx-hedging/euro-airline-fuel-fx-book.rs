use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:6M", 0.0425),
            ("USD.SOFR.OIS:1Y", 0.0410),
            ("USD.SOFR.OIS:2Y", 0.0395),
            ("EUR.ESTR.OIS:6M", 0.0245),
            ("EUR.ESTR.OIS:1Y", 0.0235),
            ("EUR.ESTR.OIS:2Y", 0.0230),
            ("FX.SPOT:EURUSD", 1.0850),
            ("CM.FWD:BRENT:Q27", 76.20),
            ("CM.FWD:BRENT:U27", 75.60),
            ("CM.FWD:BRENT:V27", 75.10),
            ("CM.FWD:BRENT:Z27", 74.20),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y"])
        .rate_curve("EUR.ESTR.OIS", ["6M", "1Y", "2Y"])
        .fx_spot("EURUSD")
        .commodity_forward_curve("BRENT", ["Q27", "U27", "V27", "Z27"], None)
        .build()?;

    let aps = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "BRENT-APS-JUN27",
          "quantity": 1.0,
          "metadata": {
            "desk": "Fuel Hedging",
            "strategy": "Peak Summer"
          },
          "payload": {
            "type": "average_price_swap",
            "index": "BRENT",
            "start_date": "2027-06-01",
            "end_date": "2027-06-30",
            "payment_date": "2027-07-06",
            "quantity": 100000.0,
            "fixed_price": 74.50,
            "pay_fixed": true
          }
        }"#,
    )?;
    let apo = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "BRENT-CAP-JUL27",
          "quantity": 1.0,
          "metadata": {
            "desk": "Fuel Hedging",
            "strategy": "Peak Summer"
          },
          "payload": {
            "type": "average_price_option",
            "index": "BRENT",
            "start_date": "2027-07-01",
            "end_date": "2027-07-31",
            "payment_date": "2027-08-05",
            "quantity": 100000.0,
            "strike": 78.00,
            "call": true,
            "volatility": 0.28,
            "past_fixing_count": 0,
            "past_running_sum": 0.0,
            "long": true
          }
        }"#,
    )?;
    let fx_hedge = Trade::fx_forward("EURUSD-FX-HEDGE", "EURUSD", "2027-07-06")
        .base_notional(7_000_000.0)
        .fixed_forward(1.0960)
        .quantity(-1.0)
        .desk("FX Treasury")
        .strategy("USD Fuel Cover")
        .build()?;
    let eur_ois = Trade::ois("EUR-DEBT-OIS-2Y", "EUR.ESTR.OIS", "2Y")
        .notional(10_000_000.0)
        .fixed_rate(0.0225)
        .pay_fixed(true)
        .desk("FX Treasury")
        .strategy("Debt Hedge")
        .build()?;

    let book = Book::from_trades([aps, apo, fx_hedge, eur_ois])?;
    let rep = book.report(&market, None, Currency::new("EUR")?)?;
    println!("{rep}");
    rep.show();
    Ok(())
}
