import { Market, Quotes, Trade } from "tenorquant";

const fmtUsd = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.042,
  "USD.SOFR.OIS:2Y": 0.0408,
  "USD.SOFR.OIS:3Y": 0.0402,
  "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0095,
  "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0135,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "3Y"],
  },
  {
    type: "cds_curve",
    credit_id: "ACME.SNRFOR.USD.XR14",
    terms: ["1Y", "3Y"],
    running_coupon: 0.01,
    recovery_rate: 0.4,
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
const dates = ["2026-11-20", "2027-11-22", "2028-11-20", "2029-11-20"];

const clnFloat = Trade.structured(
  {
    schema_version: 1,
    trade_id: "CLN-FLOAT-3Y",
    product_category: "credit",
    setup,
    spec: {
      type: "credit_linked_note",
      reference_credit: refKey,
      reference_recovery: 0.4,
      notional: 10_000_000,
      coupon_or_spread: 0.0135,
      is_floating_spread: true,
      schedule_dates: dates,
    },
  },
  [],
);
const clnFixed = Trade.structured(
  {
    schema_version: 1,
    trade_id: "CLN-FIXED-3Y",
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

const pvFlt = clnFloat.valuation(market).pv;
const pvFix = clnFixed.valuation(market).pv;
console.log(`3Y Floating CLN (SOFR + 135bp) PV : ${fmtUsd(pvFlt)} USD`);
console.log(`3Y Fixed-Coupon CLN (5.35%)    PV : ${fmtUsd(pvFix)} USD`);
const risk = clnFixed.risk(market);
console.log(`${risk}`);
risk.show();
