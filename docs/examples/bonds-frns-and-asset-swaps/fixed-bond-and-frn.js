import { Market, Trade, datasets } from "tenorquant";

const fmtSigned = (x) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  return `${v >= 0 ? "+" : ""}${v.toFixed(2)}`;
};
const fmtUsd = (x) => {
  const [i, d] = Math.abs(x).toFixed(2).split(".");
  return `${x < 0 ? "-" : ""}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const quotes = datasets.usdRatesQuotes();
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
]);

const bond = Trade.fromPayload("UST-425-31", {
  type: "fixed_bond",
  currency: "USD",
  issue_date: "2026-05-15",
  maturity_date: "2031-11-15",
  coupon_rate: 0.0425,
  notional: 10_000_000,
  frequency: "semi_annual",
  day_count: "act_act_icma",
});
const frn = Trade.fromPayload("SOFR-FRN-31", {
  type: "frn",
  convention: "USD.SOFR.OIS",
  issue_date: "2026-11-20",
  maturity_date: "2031-11-20",
  quoted_margin: 0.0035,
  notional: 10_000_000,
  frequency: "quarterly",
});

const bVal = bond.valuation(market);
const fVal = frn.valuation(market);
const bRisk = bond.risk(market);
const fRisk = frn.risk(market);
const sumArr = (arr) => arr.reduce((a, b) => a + b, 0);
const bDv01 = sumArr(bRisk.delta);
const fDv01 = sumArr(fRisk.delta);

const dirty100 = bVal.pv / 100_000;
const ai100 = 100 * 0.0425 * (5 / (2 * 181));
const clean100 = dirty100 - ai100;

console.log(
  `5Y 4.25% Bond : Dirty ${dirty100.toFixed(4)} | ` +
    `Clean ${clean100.toFixed(4)} | AI ${ai100.toFixed(4)} | ` +
    `DV01 ${fmtSigned(bDv01)} USD/bp`,
);
console.log(
  `5Y SOFR+35bp  : Dirty ${(fVal.pv / 100_000).toFixed(4)} | ` +
    `PV ${fmtUsd(fVal.pv)} USD | DV01 ${fmtSigned(fDv01)} USD/bp`,
);
console.log(`${bRisk}`);
