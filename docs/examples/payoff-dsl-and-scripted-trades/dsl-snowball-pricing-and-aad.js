import { Market, Quotes, Trade } from "tenorquant";

const fmt = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:6M": 0.0435,
  "USD.SOFR.OIS:1Y": 0.042,
  "EUR.ESTR.OIS:6M": 0.024,
  "EUR.ESTR.OIS:1Y": 0.023,
  "FX.SPOT:EURUSD": 1.085,
});
const market = Market.calibrate(quotes, {
  stages: [
    { type: "rate_curve", convention: "USD.SOFR.OIS", tenors: ["6M", "1Y"] },
    { type: "rate_curve", convention: "EUR.ESTR.OIS", tenors: ["6M", "1Y"] },
    { type: "fx_spot", pair: "EURUSD" },
  ],
});
const models = [
  {
    schema_version: 1,
    id: "EURUSD.GK",
    spec: { type: "garman_kohlhagen", pair: "EURUSD", volatility: 0.085 },
  },
];
const setup = {
  schema_version: 1,
  name: "dsl-mc",
  category_assignments: {
    scripted: {
      model_id: "EURUSD.GK",
      engine: {
        engine: "monte_carlo",
        paths: 1024,
        seed: 42,
        quasi_random: true,
        antithetic: true,
        brownian_bridge: true,
        lsmc_basis: null,
        smoothing_half_width: 0.005,
      },
    },
  },
};

const buildDslTrade = (initPaid) => {
  const script = `
  payoff "EURUSD_SNOWBALL_TARF" currency USD collateral USD {
    state paid = ${initPaid.toFixed(1)};
    event 2027-05-20 {
      let s = observe("FX.EURUSD", 2027-05-20);
      let raw = select(s > 1.07, 1000000.0 * (s - 1.07), 0.0);
      let cpn = min(raw, max(0.0, 40000.0 - paid));
      set paid = (paid + cpn);
      pay cpn USD on 2027-05-24;
      if paid >= 40000.0 {
        terminate;
      }
    }
    event 2027-11-22 {
      let s = observe("FX.EURUSD", 2027-11-22);
      if between(s, 1.05, 1.18) {
        let cpn = min(25000.0, max(0.0, 40000.0 - paid));
        set paid = (paid + cpn);
        pay cpn USD on 2027-11-24;
      }
    }
  }
  `;
  return Trade.structured(
    {
      schema_version: 1,
      trade_id: "DSL-EURUSD-TARF",
      product_category: "scripted",
      setup,
      spec: { type: "payoff_dsl", script },
    },
    models,
  );
};

const fresh = buildDslTrade(0.0);
const seasoned = buildDslTrade(25000.0);
console.log(
  `Fresh DSL TARF (paid=$0)        PV : ${fmt(fresh.valuation(market).pv)} USD`,
);
console.log(
  `Seasoned DSL TARF (paid=$25,000) PV : ` +
    `${fmt(seasoned.valuation(market).pv)} USD`,
);
const risk = fresh.risk(market);
console.log(`${risk}`);
risk.show();
