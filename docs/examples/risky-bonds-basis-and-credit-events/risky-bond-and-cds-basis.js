import { Market, Quotes, Trade } from "tenorquant";

const fmtUsd = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.042,
  "USD.SOFR.OIS:3Y": 0.0402,
  "USD.SOFR.OIS:5Y": 0.0392,
  "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0085,
  "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0115,
  "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.014,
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
]);

const riskyBond = Trade.fromPayload("ACME-BOND-5Y", {
  type: "risky_bond",
  credit_id: "ACME.SNRFOR.USD.XR14",
  issue_date: "2026-11-20",
  maturity_date: "2031-11-20",
  coupon_rate: 0.0525,
  notional: 10_000_000,
  recovery_rate: 0.4,
});
const creditAsw = Trade.fromPayload("ACME-ASW-5Y", {
  type: "credit_asset_swap",
  credit_id: "ACME.SNRFOR.USD.XR14",
  issue_date: "2026-11-20",
  maturity_date: "2031-11-20",
  coupon_rate: 0.0525,
  notional: 10_000_000,
  recovery_rate: 0.4,
  bond_clean_price: 98.4,
  float_convention: "USD.SOFR.OIS",
  market_value_mode: false,
});

const pvBond = riskyBond.valuation(market).pv;
const aswSpBp = (creditAsw.valuation(market).parRateOrSpread ?? 0) * 10_000;
const cds5yBp = 140.0;
const basisBp = cds5yBp - aswSpBp;

const aStr = `${aswSpBp >= 0 ? "+" : ""}${aswSpBp.toFixed(2)}`;
const bStr = `${basisBp >= 0 ? "+" : ""}${basisBp.toFixed(2)}`;

console.log(`5.25% Risky Corporate Bond PV : ${fmtUsd(pvBond)} USD`);
console.log(`Par-Par ASW Spread @ 98.40 Px : ${aStr} bps`);
console.log(`5Y CDS - ASW Bond Basis       : ${bStr} bps`);
