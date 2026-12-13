import { Market, Quotes, Trade } from "tenorquant";

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.042,
  "USD.SOFR.OIS:3Y": 0.0402,
  "USD.SOFR.OIS:5Y": 0.0392,
  "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.007,
  "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0095,
  "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.012,
  "HAZARD:BETA.SNRFOR.USD.XR14:1Y": 0.01,
  "HAZARD:BETA.SNRFOR.USD.XR14:3Y": 0.013,
  "HAZARD:BETA.SNRFOR.USD.XR14:5Y": 0.0155,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "3Y", "5Y"],
  },
  {
    type: "cds_curve",
    credit_id: "ACME.SNRFOR.USD.XR14",
    terms: ["1Y", "3Y", "5Y"],
    running_coupon: 0.01,
    recovery_rate: 0.4,
  },
  {
    type: "direct_credit_curve",
    credit_id: "BETA.SNRFOR.USD.XR14",
    input_kind: "hazard_rate",
    recovery_rate: 0.4,
    pillars: ["1Y", "3Y", "5Y"],
  },
]);

const cdx = Trade.fromPayload("CDX-IG43-5Y", {
  type: "credit_index",
  family: "CDX.NA.IG",
  series: 43,
  version: 1,
  currency: "USD",
  maturity_or_tenor: "2031-12-20",
  notional: 20_000_000,
  coupon: 0.01,
  quoted_index_spread: 0.0092,
  constituents: [
    ["ACME.SNRFOR.USD.XR14", 0.5, 0.4],
    ["BETA.SNRFOR.USD.XR14", 0.5, 0.4],
  ],
  protection_buyer: true,
});
const val = cdx.valuation(market);
const parBp = (val.parRateOrSpread ?? 0) * 10_000;
const skewBp = 92.0 - parBp;
const sStr = `${skewBp >= 0 ? "+" : ""}${skewBp.toFixed(2)}`;

console.log(
  `Intrinsic CDX Par Spread : ${parBp.toFixed(2)} bps | ` +
    `Index Skew vs 92bp Quote : ${sStr} bps`,
);
const risk = cdx.risk(market);
console.log(`${risk}`);
risk.show();
