import { Book, Trade, datasets } from "tenorquant";

const quotes = datasets.g10CrossCurrencyQuotes();
const market = datasets.calibrateG10Market(quotes);

const book = Book.fromTrades([
  Trade.ois("USD-OIS-5Y", "USD.SOFR.OIS", "5Y", {
    notional: 20_000_000,
    fixedRate: 0.0375,
    payFixed: true,
    desk: "Rates",
  }),
  Trade.ois("EUR-OIS-5Y", "EUR.ESTR.OIS", "5Y", {
    notional: 15_000_000,
    fixedRate: 0.025,
    payFixed: false,
    desk: "Rates",
  }),
  Trade.fxForward("EURUSD-FWD-1Y", "EURUSD", "1Y", {
    baseNotional: 10_000_000,
    fixedForward: 1.095,
    desk: "FX",
  }),
  Trade.cds("ACME-CDS-5Y", "ACME.SNRFOR.USD.XR14", "2031-12-20", {
    notional: 15_000_000,
    coupon: 0.01,
    protectionBuyer: true,
    desk: "Credit",
  }),
]);

const rep = book.report(market, "USD");
console.log(`${rep}`);
rep.show();
