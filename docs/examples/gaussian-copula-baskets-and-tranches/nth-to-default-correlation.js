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
  "HAZARD:NAME1.SNRFOR.USD.XR14:5Y": 0.018,
  "HAZARD:NAME2.SNRFOR.USD.XR14:5Y": 0.02,
  "HAZARD:NAME3.SNRFOR.USD.XR14:5Y": 0.022,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "3Y", "5Y"],
  },
  ...[1, 2, 3].map((i) => ({
    type: "direct_credit_curve",
    credit_id: `NAME${i}.SNRFOR.USD.XR14`,
    input_kind: "hazard_rate",
    recovery_rate: 0.4,
    pillars: ["5Y"],
  })),
]);

const setup = {
  schema_version: 1,
  name: "copula-setup",
  category_assignments: {
    credit: {
      model_id: "CREDIT.COPULA",
      engine: { engine: "closed_form" },
    },
  },
};
const constituents = [1, 2, 3].map((i) => ({
  credit: {
    entity: `NAME${i}`,
    tier: "SNRFOR",
    doc_clause: "XR14",
    currency: "USD",
  },
  weight: 1 / 3,
  recovery_rate: 0.4,
}));
const dates = ["2026-11-20", "2028-11-20", "2030-11-20", "2031-11-20"];

function ntdPv(k, rho) {
  const t = Trade.structured(
    {
      schema_version: 1,
      trade_id: `NTD-${k}`,
      product_category: "credit",
      setup,
      spec: {
        type: "nth_to_default_basket",
        basket_id: "CORP-3NAME",
        constituents,
        k,
        correlation: rho,
        notional: 10_000_000,
        coupon: 0.01,
        currency: "USD",
        schedule_dates: dates,
        is_protection_buyer: true,
      },
    },
    [],
  );
  return t.valuation(market).pv;
}

for (const rho of [0.05, 0.4, 0.8]) {
  const pv1 = ntdPv(1, rho);
  const pv3 = ntdPv(3, rho);
  console.log(
    `Corr rho=${rho.toFixed(2)} | 1st-to-Default PV ${fmtSigned(pv1)} | ` +
      `3rd-to-Default PV ${fmtSigned(pv3)} USD`,
  );
}
