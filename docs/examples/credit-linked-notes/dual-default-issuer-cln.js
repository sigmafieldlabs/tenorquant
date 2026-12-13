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
  "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0095,
  "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0135,
  "HAZARD:ISSUERBK.SNRFOR.USD.XR14:1Y": 0.0065,
  "HAZARD:ISSUERBK.SNRFOR.USD.XR14:3Y": 0.0085,
});
const market = Market.calibrate(quotes, [
  { type: "rate_curve", convention: "USD.SOFR.OIS", tenors: ["1Y", "3Y"] },
  {
    type: "cds_curve",
    credit_id: "ACME.SNRFOR.USD.XR14",
    terms: ["1Y", "3Y"],
    running_coupon: 0.01,
    recovery_rate: 0.4,
  },
  {
    type: "direct_credit_curve",
    credit_id: "ISSUERBK.SNRFOR.USD.XR14",
    input_kind: "hazard_rate",
    recovery_rate: 0.4,
    pillars: ["1Y", "3Y"],
  },
]);

const setup = {
  schema_version: 1,
  name: "credit-analytic",
  category_assignments: {
    credit: {
      model_id: "CREDIT.CURVE",
      engine: { engine: "closed_form" },
    },
  },
};
const refKey = {
  entity: "ACME",
  tier: "SNRFOR",
  doc_clause: "XR14",
  currency: "USD",
};
const issKey = {
  entity: "ISSUERBK",
  tier: "SNRFOR",
  doc_clause: "XR14",
  currency: "USD",
};
const dates = ["2026-11-20", "2027-11-22", "2028-11-20", "2029-11-20"];

const spvCln = Trade.structured(
  {
    schema_version: 1,
    trade_id: "SPV-CLN-3Y",
    product_category: "credit",
    setup,
    spec: {
      type: "credit_linked_note",
      reference_credit: refKey,
      reference_recovery: 0.4,
      notional: 10_000_000,
      coupon_or_spread: 0.0535,
      is_floating_spread: false,
      schedule_dates: dates,
    },
  },
  [],
);
const bankCln = Trade.structured(
  {
    schema_version: 1,
    trade_id: "BANK-CLN-3Y",
    product_category: "credit",
    setup,
    spec: {
      type: "credit_linked_note",
      reference_credit: refKey,
      reference_recovery: 0.4,
      issuer_credit: [issKey, 0.4],
      notional: 10_000_000,
      coupon_or_spread: 0.0535,
      is_floating_spread: false,
      schedule_dates: dates,
    },
  },
  [],
);

const pvSpv = spvCln.valuation(market).pv;
const pvBnk = bankCln.valuation(market).pv;
const wedge = pvBnk - pvSpv;
const wSign = wedge >= 0 ? "+" : "";

console.log(`Collateralized SPV CLN PV    : ${fmtUsd(pvSpv)} USD`);
console.log(`Bank-Issued Dual-Default PV  : ${fmtUsd(pvBnk)} USD`);
console.log(`Issuer Credit Risk Discount  : ${wSign}${fmtUsd(wedge)} USD`);
