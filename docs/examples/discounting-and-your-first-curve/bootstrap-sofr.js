import { Market, Quotes, Trade } from "tenorquant";

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:3M": 0.043,
  "USD.SOFR.OIS:6M": 0.0418,
  "USD.SOFR.OIS:1Y": 0.0405,
  "USD.SOFR.OIS:2Y": 0.0392,
  "USD.SOFR.OIS:5Y": 0.0388,
  "USD.SOFR.OIS:10Y": 0.0402,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["3M", "6M", "1Y", "2Y", "5Y", "10Y"],
  },
]);

const bench5y = Trade.ois("CHK-5Y", "USD.SOFR.OIS", "5Y", {
  notional: 10_000_000,
});
const par5y = (bench5y.valuation(market).parRateOrSpread ?? 0) * 100;
const fwd2y3y =
  market.forwardRate("USD.SOFR", "2028-11-20", "2031-11-20") * 100;

const p5 = par5y.toFixed(4);
const f25 = fwd2y3y.toFixed(4);
console.log(`Repriced 5Y OIS par : ${p5}% | 2Y->5Y fwd : ${f25}%`);
const rep = market.report();
console.log(`${rep}`);
rep.show();
