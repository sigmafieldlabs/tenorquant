import { Book, Market, Quotes, Trade, version } from "tenorquant";

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.0418,
  "USD.SOFR.OIS:2Y": 0.0402,
  "USD.SOFR.OIS:5Y": 0.0388,
  "EUR.ESTR.OIS:1Y": 0.0238,
  "EUR.ESTR.OIS:2Y": 0.0228,
  "FX.SPOT:EURUSD": 1.085,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y"],
  },
  {
    type: "rate_curve",
    convention: "EUR.ESTR.OIS",
    tenors: ["1Y", "2Y"],
  },
  { type: "fx_spot", pair: "EURUSD" },
]);

const book = Book.fromTrades([
  Trade.ois("USD-OIS-5Y", "USD.SOFR.OIS", "5Y", {
    notional: 10_000_000,
    fixedRate: 0.0375,
    payFixed: true,
    desk: "Rates",
  }),
  Trade.fxForward("EURUSD-FWD-1Y", "EURUSD", "1Y", {
    baseNotional: 10_000_000,
    fixedForward: 1.1,
    desk: "FX",
  }),
]);

console.log(`TenorQuant version : ${version()}`);
console.log(`Snapshot SHA-256   : ${quotes.hash().slice(0, 16)}...`);
const rep = book.report(market, "USD");
console.log(`${rep}`);
rep.show();
