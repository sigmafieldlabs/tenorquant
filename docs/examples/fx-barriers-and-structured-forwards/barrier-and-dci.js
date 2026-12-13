import { Trade, datasets } from "tenorquant";

const fmtUsd = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const quotes = datasets.deskQuotes();
const market = datasets.calibrateDeskMarket(quotes);

const models = [
  {
    schema_version: 1,
    id: "EURUSD.GK",
    spec: {
      type: "garman_kohlhagen",
      pair: "EURUSD",
      volatility: 0.0845,
    },
  },
];
const setup = {
  schema_version: 1,
  name: "fx-closed-form",
  category_assignments: {
    fx_analytic: {
      model_id: "EURUSD.GK",
      engine: { engine: "closed_form" },
    },
  },
};

function makeBarrier(tid, knock) {
  return Trade.structured(
    {
      schema_version: 1,
      trade_id: tid,
      product_category: "fx_analytic",
      setup,
      spec: {
        type: "fx_barrier_option",
        pair: "EURUSD",
        option_type: "call",
        strike: 1.09,
        base_notional: 5_000_000,
        expiry_date: "2027-11-20",
        barrier: {
          knock,
          lower_level: 1.03,
          upper_level: null,
          rebate: 0,
          monitoring: { kind: "continuous" },
        },
      },
    },
    models,
  );
}

const dko = makeBarrier("EURUSD-DKO-103", "out");
const dki = makeBarrier("EURUSD-DKI-103", "in");
const van = Trade.fxOption("EURUSD-VAN-109", "EURUSD", "2027-11-20", {
  strike: 1.09,
  baseNotional: 5_000_000,
  call: true,
  volatility: 0.0845,
});
const dnt = Trade.structured(
  {
    schema_version: 1,
    trade_id: "EURUSD-DNT",
    product_category: "fx_analytic",
    setup,
    spec: {
      type: "fx_touch_option",
      pair: "EURUSD",
      touch_kind: {
        kind: "double_no_touch",
        lower: 1.04,
        upper: 1.13,
      },
      payout: 250_000,
      expiry_date: "2027-05-20",
    },
  },
  models,
);
const dci = Trade.structured(
  {
    schema_version: 1,
    trade_id: "EURUSD-DCI-6M",
    product_category: "fx_analytic",
    setup,
    spec: {
      type: "dual_currency_investment",
      pair: "EURUSD",
      principal_quote: 1_085_000,
      enhanced_coupon_rate: 0.078,
      accrual_fraction: 0.5,
      conversion_strike: 1.085,
      start_date: "2026-11-20",
      expiry_date: "2027-05-20",
      delivery_date: "2027-05-24",
    },
  },
  models,
);

const pvKo = dko.valuation(market).pv;
const pvKi = dki.valuation(market).pv;
const pvVan = van.valuation(market).pv;
const pvDnt = dnt.valuation(market).pv;
const pvDci = dci.valuation(market).pv;

console.log(`Down-and-Out Call (1.03 B) : ${fmtUsd(pvKo)} USD`);
console.log(`Down-and-In  Call (1.03 B) : ${fmtUsd(pvKi)} USD`);
console.log(
  `DKO + DKI vs Vanilla Call  : ${fmtUsd(pvKo + pvKi)} vs ` +
    `${fmtUsd(pvVan)} USD`,
);
console.log(`6M Double-No-Touch [1.04, 1.13] ($250k) : ${fmtUsd(pvDnt)} USD`);
console.log(`6M 7.80% Dual Currency Deposit ($1.085M): ${fmtUsd(pvDci)} USD`);
const risk = dko.risk(market);
console.log(`${risk}`);
risk.show();
