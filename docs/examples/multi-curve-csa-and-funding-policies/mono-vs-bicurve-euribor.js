import { Market, Quotes, Trade } from "tenorquant";

const tenors = ["1Y", "2Y", "5Y", "10Y"];
const quotes = Quotes.fromPairs("2026-12-12", {
  "EUR.ESTR.OIS:1Y": 0.022,
  "EUR.ESTR.OIS:2Y": 0.0215,
  "EUR.ESTR.OIS:5Y": 0.0225,
  "EUR.ESTR.OIS:10Y": 0.0245,
  "EUR.EURIBOR.6M.IRS:1Y": 0.0248,
  "EUR.EURIBOR.6M.IRS:2Y": 0.0246,
  "EUR.EURIBOR.6M.IRS:5Y": 0.026,
  "EUR.EURIBOR.6M.IRS:10Y": 0.0282,
});
const market = Market.calibrate(quotes, [
  { type: "rate_curve", convention: "EUR.ESTR.OIS", tenors },
  {
    type: "ibor_curve",
    convention: "EUR.EURIBOR.6M.IRS",
    tenors,
    interpolation: "monotone_convex",
  },
]);

const parIrs = Trade.fromPayload("EUR-IRS-PAR", {
  type: "ibor_swap",
  convention: "EUR.EURIBOR.6M.IRS",
  tenor: "5Y",
  notional: 10_000_000,
  fixed_or_spread: 0.026,
  pay_first: true,
});
const itmBi = Trade.fromPayload("EUR-IRS-ITM", {
  type: "ibor_swap",
  convention: "EUR.EURIBOR.6M.IRS",
  tenor: "5Y",
  notional: 10_000_000,
  fixed_or_spread: 0.022,
  pay_first: true,
});
const itmMono = itmBi.withPolicy({
  curve_framework: "mono_curve",
  discount_curve_id: "EUR.EURIBOR.6M",
});

const rawPar = parIrs.valuation(market).pv;
const pvPar = Math.abs(rawPar) < 1e-8 ? 0.0 : rawPar;
const pvBi = itmBi.valuation(market).pv;
const pvMono = itmMono.valuation(market).pv;
const biRisk = itmBi.risk(market);
const fmt = (x) => `${x >= 0 ? "+" : ""}${x.toFixed(2)}`;

console.log(`5Y Par IRS (2.60%) : PV ${fmt(pvPar)} EUR`);
console.log(`5Y ITM Bi-Curve    : PV ${fmt(pvBi)} EUR`);
console.log(`5Y ITM Mono-Curve  : PV ${fmt(pvMono)} EUR`);
console.log(`${biRisk}`);
biRisk.show();
