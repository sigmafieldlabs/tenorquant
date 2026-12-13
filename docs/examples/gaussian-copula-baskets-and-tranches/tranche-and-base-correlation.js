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
  "HAZARD:NAME1.SNRFOR.USD.XR14:5Y": 0.02,
  "HAZARD:NAME2.SNRFOR.USD.XR14:5Y": 0.022,
  "HAZARD:NAME3.SNRFOR.USD.XR14:5Y": 0.024,
  "HAZARD:NAME4.SNRFOR.USD.XR14:5Y": 0.026,
  "HAZARD:NAME5.SNRFOR.USD.XR14:5Y": 0.028,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "3Y", "5Y"],
  },
  ...[1, 2, 3, 4, 5].map((i) => ({
    type: "direct_credit_curve",
    credit_id: `NAME${i}.SNRFOR.USD.XR14`,
    input_kind: "hazard_rate",
    recovery_rate: 0.4,
    pillars: ["5Y"],
  })),
]);

const setup = {
  schema_version: 1,
  name: "tranche-setup",
  category_assignments: {
    credit: {
      model_id: "CREDIT.COPULA",
      engine: { engine: "closed_form" },
    },
  },
};
const pool = [1, 2, 3, 4, 5].map((i) => ({
  credit: {
    entity: `NAME${i}`,
    tier: "SNRFOR",
    doc_clause: "XR14",
    currency: "USD",
  },
  weight: 0.2,
  recovery_rate: 0.4,
}));
const dates = ["2026-11-20", "2028-11-20", "2030-11-20", "2031-11-20"];

function makeTranche(tid, att, det, cpn, rho) {
  return Trade.structured(
    {
      schema_version: 1,
      trade_id: tid,
      product_category: "credit",
      setup,
      spec: {
        type: "cds_index_tranche",
        index_name: "BESPOKE-5",
        constituents: pool,
        attach: att,
        detach: det,
        notional: 10_000_000,
        running_coupon: cpn,
        upfront_fee_fraction: 0,
        compound_correlation: rho,
        currency: "USD",
        schedule_dates: dates,
        is_protection_buyer: true,
      },
    },
    [],
  );
}

for (const rho of [0.15, 0.55]) {
  const eq = makeTranche("EQ-0-15", 0.0, 0.15, 0.05, rho).valuation(market).pv;
  const sr = makeTranche("SR-30-60", 0.3, 0.6, 0.01, rho).valuation(market).pv;
  console.log(
    `Corr rho=${rho.toFixed(2)} | Equity [0-15%] PV ${fmtSigned(eq)} | ` +
      `Senior [30-60%] PV ${fmtSigned(sr)} USD`,
  );
}

const mezz = makeTranche("MEZZ-15-30", 0.15, 0.3, 0.01, 0.3);
const risk = mezz.risk(market);
console.log(`${risk}`);
risk.show();
