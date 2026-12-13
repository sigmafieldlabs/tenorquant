import { Book, Market, Trade, datasets } from "tenorquant";

const fmtInt = (x) =>
  Math.round(x)
    .toString()
    .replace(/\B(?=(\d{3})+(?!\d))/g, ",");

const quotes = datasets.usdRatesQuotes();
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
]);

const n10y = 10_000_000;
const probe2y = Trade.ois("PROBE-2Y", "USD.SOFR.OIS", "2Y", {
  notional: n10y,
  payFixed: false,
});
const probe10y = Trade.ois("PROBE-10Y", "USD.SOFR.OIS", "10Y", {
  notional: n10y,
  payFixed: true,
});
const sumArr = (arr) => arr.reduce((a, b) => a + b, 0);
const dv012y = Math.abs(sumArr(probe2y.risk(market).delta));
const dv0110y = sumArr(probe10y.risk(market).delta);
const n2y = Math.round((n10y * dv0110y) / dv012y);

const steepener = Book.fromTrades([
  Trade.ois("REC-SOFR-2Y", "USD.SOFR.OIS", "2Y", {
    notional: n2y,
    fixedRate: 0.041,
    payFixed: false,
    desk: "USD Swaps",
    strategy: "2s10s Steepener",
  }),
  Trade.ois("PAY-SOFR-10Y", "USD.SOFR.OIS", "10Y", {
    notional: n10y,
    fixedRate: 0.0405,
    payFixed: true,
    desk: "USD Swaps",
    strategy: "2s10s Steepener",
  }),
]);

const bookRisk = steepener.risk(market, "USD");
const rawNet = sumArr(bookRisk.delta);
const netDv01 = Math.abs(rawNet) < 1e-9 ? 0 : rawNet;
const netStr = `${netDv01 >= 0 ? "+" : ""}${netDv01.toFixed(2)}`;
console.log(
  `2Y Rec notional : ${fmtInt(n2y)} USD | ` +
    `10Y Pay notional : ${fmtInt(n10y)} USD`,
);
console.log(`Net parallel DV01 : ${netStr} USD/bp`);
const rep = steepener.report(market, "USD");
console.log(`${rep}`);
rep.show();
