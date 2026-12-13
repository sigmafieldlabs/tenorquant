import {
  Market,
  Quotes,
  Trade,
  covered_interest_forward,
} from "tenorquant";

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.0425,
  "USD.SOFR.OIS:2Y": 0.041,
  "USD.SOFR.OIS:5Y": 0.0395,
  "EUR.ESTR.OIS:1Y": 0.0245,
  "EUR.ESTR.OIS:2Y": 0.0235,
  "EUR.ESTR.OIS:5Y": 0.023,
  "FX.SPOT:EURUSD": 1.085,
  "EURUSD.XCS:1Y": -0.0018,
  "EURUSD.XCS:2Y": -0.0022,
  "EURUSD.XCS:5Y": -0.0026,
});
const mktBasis = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y"],
  },
  {
    type: "rate_curve",
    convention: "EUR.ESTR.OIS",
    tenors: ["1Y", "2Y", "5Y"],
  },
  { type: "fx_spot", pair: "EURUSD" },
  {
    type: "xcs_curve",
    base_ois_convention: "EUR.ESTR.OIS",
    quote_ois_convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y"],
  },
]);

const d5y = "2031-11-20";
const spot = mktBasis.fxSpot("EURUSD");
const dfUsd = mktBasis.discountFactor("USD", d5y);
const dfEurOis = mktBasis.discountFactor("EUR", d5y);
const dfEurCsa = mktBasis.curveDiscountFactor("EURUSD.XCS.DISC", d5y);

const fwdNaive = covered_interest_forward(spot, dfEurOis, dfUsd);
const fwdBasis = covered_interest_forward(spot, dfEurCsa, dfUsd);
const wedgePips = (fwdBasis - fwdNaive) * 10_000;

const xcs5y = Trade.rfrXcs(
  "EURUSD-XCS-5Y",
  "EUR.ESTR.OIS",
  "USD.SOFR.OIS",
  "5Y",
  {
    baseNotional: 10_000_000,
    payBase: true,
  },
);
const parBp = (xcs5y.valuation(mktBasis).parRateOrSpread ?? 0) * 10_000;

const wStr = `${wedgePips >= 0 ? "+" : ""}${wedgePips.toFixed(1)}`;
const bStr = `${parBp >= 0 ? "+" : ""}${parBp.toFixed(2)}`;

console.log(
  `5Y EUR DF (EUR-CSA vs USD-CSA) : ${dfEurOis.toFixed(6)} vs ` +
    `${dfEurCsa.toFixed(6)}`,
);
console.log(`5Y EURUSD Naive OIS-CIP Fwd    : ${fwdNaive.toFixed(4)}`);
console.log(
  `5Y EURUSD Basis-Adjusted Fwd   : ${fwdBasis.toFixed(4)} (${wStr} pips)`,
);
console.log(`Repriced 5Y EURUSD XCS Basis   : ${bStr} bps`);
