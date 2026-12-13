import { Market, Quotes, Trade } from "tenorquant";

const fmtSigned = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x >= 0 ? "+" : "-"}${g}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.042,
  "USD.SOFR.OIS:3Y": 0.0402,
  "USD.SOFR.OIS:5Y": 0.0392,
  "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0075,
  "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.011,
  "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0145,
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

for (const [dt, lbl] of [
  ["2027-12-20", "1Y"],
  ["2029-12-20", "3Y"],
  ["2031-12-20", "5Y"],
]) {
  const qSurv = market.survivalProbability("ACME.SNRFOR.USD.XR14", dt) * 100;
  console.log(`ACME ${lbl} IMM Survival Q(0, ${dt}) : ${qSurv.toFixed(3)}%`);
}

const cds5y = Trade.cds("ACME-CDS-5Y", "ACME.SNRFOR.USD.XR14", "2031-12-20", {
  notional: 10_000_000,
  coupon: 0.01,
  recoveryRate: 0.4,
  protectionBuyer: true,
});
const val = cds5y.valuation(market);
const parBp = (val.parRateOrSpread ?? 0) * 10_000;
console.log(
  `5Y CDS (100bp Cpn) Upfront PV : ${fmtSigned(val.pv)} USD | ` +
    `Par ${parBp.toFixed(2)} bp`,
);
const risk = cds5y.risk(market);
console.log(`${risk}`);
risk.show();
