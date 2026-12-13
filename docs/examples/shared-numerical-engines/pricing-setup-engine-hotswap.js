import { Market, Quotes, Trade } from "tenorquant";

const fmt = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.042,
  "USD.SOFR.OIS:2Y": 0.0405,
  "USD.SOFR.OIS:5Y": 0.039,
});
const market = Market.calibrate(quotes, {
  stages: [
    {
      type: "rate_curve",
      convention: "USD.SOFR.OIS",
      tenors: ["1Y", "2Y", "5Y"],
    },
  ],
});
const models = [
  {
    schema_version: 1,
    id: "USD.HW1F",
    spec: {
      type: "hull_white1_f",
      currency: "USD",
      discount_curve: null,
      mean_reversion: 0.03,
      volatility: 0.0085,
      terminal_horizon: 6.0,
    },
  },
];
const bermSpec = {
  type: "bermudan_swaption",
  currency: "USD",
  is_payer: true,
  notional: 10_000_000.0,
  fixed_rate: 0.039,
  start_date: "2027-11-22",
  payment_dates: ["2028-11-20", "2029-11-20", "2030-11-20"],
  accruals: [1.0, 1.0, 1.0],
  exercise_dates: ["2027-11-22", "2028-11-20", "2029-11-20"],
};

const priceWithEngine = (engineCfg) => {
  const setup = {
    schema_version: 1,
    name: "hotswap-setup",
    category_assignments: {
      rates_berm: { model_id: "USD.HW1F", engine: engineCfg },
    },
  };
  return Trade.structured(
    {
      schema_version: 1,
      trade_id: "BERM-1Y3Y-USD",
      product_category: "rates_berm",
      setup,
      spec: bermSpec,
    },
    models,
  );
};

const treeTrd = priceWithEngine({ engine: "trinomial_tree", steps: 120 });
const pdeTrd = priceWithEngine({
  engine: "pde1_d",
  space_steps: 120,
  time_steps: 80,
  std_devs: 5.0,
  rannacher_steps: 2,
});
const lsmcTrd = priceWithEngine({
  engine: "monte_carlo",
  paths: 2048,
  seed: 42,
  quasi_random: true,
  antithetic: true,
  brownian_bridge: true,
  lsmc_basis: { kind: "laguerre", degree: 2 },
  smoothing_half_width: null,
});

console.log(
  `Trinomial Tree (120 steps) Bermudan PV : ` +
    `${fmt(treeTrd.valuation(market).pv)} USD`,
);
console.log(
  `1D Rannacher PDE (120x80)  Bermudan PV : ` +
    `${fmt(pdeTrd.valuation(market).pv)} USD`,
);
console.log(
  `Sobol LSMC (2048 paths)    Bermudan PV : ` +
    `${fmt(lsmcTrd.valuation(market).pv)} USD`,
);
