import { Book, Market, Quotes, Trade } from "tenorquant";

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:6M": 0.0425,
  "USD.SOFR.OIS:1Y": 0.041,
  "USD.SOFR.OIS:2Y": 0.0395,
  "EUR.ESTR.OIS:6M": 0.0245,
  "EUR.ESTR.OIS:1Y": 0.0235,
  "EUR.ESTR.OIS:2Y": 0.023,
  "FX.SPOT:EURUSD": 1.085,
  "CM.FWD:BRENT:Q27": 76.2,
  "CM.FWD:BRENT:U27": 75.6,
  "CM.FWD:BRENT:V27": 75.1,
  "CM.FWD:BRENT:Z27": 74.2,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["6M", "1Y", "2Y"],
  },
  {
    type: "rate_curve",
    convention: "EUR.ESTR.OIS",
    tenors: ["6M", "1Y", "2Y"],
  },
  { type: "fx_spot", pair: "EURUSD" },
  {
    type: "commodity_forward_curve",
    index: "BRENT",
    contract_months: ["Q27", "U27", "V27", "Z27"],
  },
]);

const book = Book.fromTrades([
  Trade.fromPayload(
    "BRENT-APS-JUN27",
    {
      type: "average_price_swap",
      index: "BRENT",
      start_date: "2027-06-01",
      end_date: "2027-06-30",
      payment_date: "2027-07-06",
      quantity: 100_000,
      fixed_price: 74.5,
      pay_fixed: true,
    },
    { desk: "Fuel Hedging", strategy: "Peak Summer" },
  ),
  Trade.fromPayload(
    "BRENT-CAP-JUL27",
    {
      type: "average_price_option",
      index: "BRENT",
      start_date: "2027-07-01",
      end_date: "2027-07-31",
      payment_date: "2027-08-05",
      quantity: 100_000,
      strike: 78.0,
      call: true,
      volatility: 0.28,
      past_fixing_count: 0,
      past_running_sum: 0.0,
      long: true,
    },
    { desk: "Fuel Hedging", strategy: "Peak Summer" },
  ),
  Trade.fxForward("EURUSD-FX-HEDGE", "EURUSD", "2027-07-06", {
    baseNotional: 7_000_000,
    fixedForward: 1.096,
    quantity: -1.0,
    desk: "FX Treasury",
    strategy: "USD Fuel Cover",
  }),
  Trade.ois("EUR-DEBT-OIS-2Y", "EUR.ESTR.OIS", "2Y", {
    notional: 10_000_000,
    fixedRate: 0.0225,
    payFixed: true,
    desk: "FX Treasury",
    strategy: "Debt Hedge",
  }),
]);

const rep = book.report(market, "EUR");
console.log(`${rep}`);
rep.show();
