import { Market, Quotes, Trade } from "tenorquant";

const tenors = ["1Y", "2Y", "5Y", "10Y"];
const quotes = Quotes.fromPairs("2026-12-12", {
  "USD.SOFR.OIS:1Y": 0.043,
  "USD.SOFR.OIS:2Y": 0.0415,
  "USD.SOFR.OIS:5Y": 0.0405,
  "USD.SOFR.OIS:10Y": 0.042,
  "EUR.ESTR.OIS:1Y": 0.022,
  "EUR.ESTR.OIS:2Y": 0.0215,
  "EUR.ESTR.OIS:5Y": 0.0225,
  "EUR.ESTR.OIS:10Y": 0.0245,
  "FX.SPOT:EURUSD": 1.065,
  "EURUSD.XCS:1Y": -0.0018,
  "EURUSD.XCS:2Y": -0.002,
  "EURUSD.XCS:5Y": -0.0024,
  "EURUSD.XCS:10Y": -0.0026,
});
const market = Market.calibrate(quotes, [
  { type: "rate_curve", convention: "USD.SOFR.OIS", tenors },
  { type: "rate_curve", convention: "EUR.ESTR.OIS", tenors },
  { type: "fx_spot", pair: "EURUSD" },
  {
    type: "xcs_curve",
    base_ois_convention: "EUR.ESTR.OIS",
    quote_ois_convention: "USD.SOFR.OIS",
    tenors,
  },
]);

const usdClean = Trade.ois("USD-5Y-ITM", "USD.SOFR.OIS", "5Y", {
  notional: 20_000_000,
  fixedRate: 0.036,
  payFixed: true,
});
const usdEurCsa = usdClean.withPolicy({
  curve_framework: "multi_curve_csa",
  collateral_currency: "EUR",
});
const usdExpFva = usdClean.withPolicy({
  funding_mode: "explicit_fva",
  funding_spread: 0.008,
});
const usdFunded = usdClean.withPolicy({
  funding_mode: "discount_on_funding",
  funding_spread: 0.008,
});

const pvUsd = usdClean.valuation(market).pv;
const pvEurCsa = usdEurCsa.valuation(market).pv;
const pvFunded = usdFunded.valuation(market).pv;
const fva = usdExpFva.valuation(market).pv - pvFunded;

const csaRisk = usdEurCsa.risk(market);
const iXcs = csaRisk.quoteKeys.indexOf("EURUSD.XCS:5Y");
const xcs5y = csaRisk.delta[iXcs];
const fmt = (x) => `${x >= 0 ? "+" : ""}${x.toFixed(2)}`;

console.log(`USD CSA clean PV   : ${fmt(pvUsd)} USD`);
console.log(
  `EUR CSA PV         : ${fmt(pvEurCsa)} USD` +
    ` | EURUSD.XCS:5Y delta ${fmt(xcs5y)} USD/bp`,
);
console.log(
  `Funded (+80bp) PV  : ${fmt(pvFunded)} USD | Explicit FVA ${fmt(fva)} USD`,
);
