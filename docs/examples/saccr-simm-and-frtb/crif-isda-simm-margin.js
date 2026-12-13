import { computeSimm } from "tenorquant";

const fmt = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const unhedgedRecords = [
  {
    risk_type: "Risk_IRCurve",
    qualifier: "USD",
    bucket: "USD",
    label1: "5Y",
    label2: "OIS",
    amount_usd: 45_000.0,
  },
  {
    risk_type: "Risk_FX",
    qualifier: "EUR",
    bucket: "1",
    label1: "",
    label2: "",
    amount_usd: 12_000_000.0,
  },
];
const hedgedRecords = [
  ...unhedgedRecords,
  {
    risk_type: "Risk_IRCurve",
    qualifier: "USD",
    bucket: "USD",
    label1: "10Y",
    label2: "OIS",
    amount_usd: -40_000.0,
  },
];

const imUnhedged = computeSimm({
  schema_version: 1,
  portfolio_id: "NS-UNHEDGED",
  calculation_currency: "USD",
  records: unhedgedRecords,
});
const imHedged = computeSimm({
  schema_version: 1,
  portfolio_id: "NS-CURVE-HEDGED",
  calculation_currency: "USD",
  records: hedgedRecords,
});

console.log(`Unhedged 5Y IR + EUR FX SIMM IM   : ${fmt(imUnhedged)} USD`);
console.log(`5s10s Curve-Hedged Book SIMM IM   : ${fmt(imHedged)} USD`);
console.log(
  `Initial Margin Saved by 10Y Hedge : ${fmt(imUnhedged - imHedged)} USD`,
);
