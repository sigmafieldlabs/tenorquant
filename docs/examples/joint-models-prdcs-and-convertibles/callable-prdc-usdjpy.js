import { Market, Trade, datasets } from "tenorquant";

const fmt = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const quotes = datasets.hybridCrossAssetQuotes();
const market = Market.calibrate(quotes, {
  stages: [
    {
      type: "rate_curve",
      convention: "USD.SOFR.OIS",
      tenors: ["1Y", "2Y", "5Y"],
    },
    {
      type: "rate_curve",
      convention: "JPY.TONA.OIS",
      tenors: ["1Y", "2Y", "5Y"],
    },
    { type: "fx_spot", pair: "USDJPY" },
  ],
});

const models = [
  {
    schema_version: 1,
    id: "HYB.USDJPY.2CHW",
    spec: {
      type: "two_currency_rates_fx",
      pair: "USDJPY",
      a_dom: 0.03,
      sigma_dom: 0.007,
      a_for: 0.05,
      sigma_for: 0.01,
      sigma_fx: 0.11,
      rho_df: 0.25,
      rho_dx: -0.3,
      rho_fx: -0.2,
    },
  },
];
const setup = {
  schema_version: 1,
  name: "prdc-2chw",
  category_assignments: {
    prdc: {
      model_id: "HYB.USDJPY.2CHW",
      engine: {
        engine: "monte_carlo",
        paths: 1024,
        seed: 77,
        quasi_random: false,
        antithetic: true,
        brownian_bridge: false,
        lsmc_basis: null,
        smoothing_half_width: null,
      },
    },
  },
};

const buildPrdc = (callIdx, tarn) =>
  Trade.structured(
    {
      schema_version: 1,
      trade_id: "USDJPY-PRDC-3Y",
      product_category: "prdc",
      setup,
      spec: {
        type: "callable_prdc",
        pair: "USDJPY",
        notional: 100_000_000.0,
        initial_fx: 150.0,
        foreign_gearing: 0.08,
        domestic_deduction: 0.04,
        coupon_cap: 0.1,
        coupon_dates: ["2027-11-22", "2028-11-20", "2029-11-20"],
        accruals: [1.0, 1.0, 1.0],
        callable_from_index: callIdx,
        tarn_cap: tarn,
      },
    },
    models,
  );

const pvNc = buildPrdc(null, null).valuation(market).pv;
const pvCall = buildPrdc(1, null).valuation(market).pv;
const pvTarn = buildPrdc(null, 0.09).valuation(market).pv;

console.log(`Non-Callable 3Y USDJPY PRDC Coupon PV : ${fmt(pvNc)} JPY`);
console.log(`Bermudan Callable (Yr 2+) PRDC PV     : ${fmt(pvCall)} JPY`);
console.log(
  `Issuer Bermudan Call Option Value     : ${fmt(pvNc - pvCall)} JPY`,
);
console.log(`TARN-Capped (9% Target) PRDC PV       : ${fmt(pvTarn)} JPY`);
