import { Market, datasets } from "tenorquant";

const quotes = datasets.usdRatesQuotes();
const tenors = ["1Y", "2Y", "5Y", "10Y"];

const mktLoglin = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors,
    interpolation: "log_linear",
  },
]);
const mktMc = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors,
    interpolation: "monotone_convex",
  },
]);

const fLl =
  mktLoglin.forwardRate("USD.SOFR", "2029-11-20", "2030-11-20") * 100;
const fMc = mktMc.forwardRate("USD.SOFR", "2029-11-20", "2030-11-20") * 100;
const diffBp = (fMc - fLl) * 100;
const sign = diffBp >= 0 ? "+" : "";

const dStr = `${sign}${diffBp.toFixed(2)}`;

console.log(`3Y->4Y Forward (LogLinear DF)    : ${fLl.toFixed(4)}%`);
console.log(`3Y->4Y Forward (MonotoneConvex)  : ${fMc.toFixed(4)}%`);
console.log(`Off-pillar spline difference     : ${dStr} bp`);
