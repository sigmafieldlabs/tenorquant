import { Market, Trade, datasets } from "tenorquant";

const fmtUsd = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const quotes = datasets.equityAndSingleStockQuotes();
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["6M", "1Y", "2Y"],
  },
  { type: "equity_spot", index: "SPX" },
]);

const models = [
  {
    schema_version: 1,
    id: "SPX.HESTON",
    spec: {
      type: "equity_heston",
      underlying: "SPX",
      currency: "USD",
      dividend_plus_borrow_rate: 0.015,
      v0: 0.0324,
      kappa: 2.0,
      theta: 0.0361,
      xi: 0.38,
      rho: -0.7,
    },
  },
];
const setup = {
  schema_version: 1,
  name: "eq-heston-mc",
  category_assignments: {
    eq_note: {
      model_id: "SPX.HESTON",
      engine: {
        engine: "monte_carlo",
        paths: 1024,
        seed: 42,
        quasi_random: true,
        antithetic: true,
        brownian_bridge: true,
        lsmc_basis: null,
        smoothing_half_width: 0.01,
      },
    },
  },
};

function buildPhoenix(memory) {
  return Trade.structured(
    {
      schema_version: 1,
      trade_id: "SPX-PHOENIX-2Y",
      product_category: "eq_note",
      setup,
      spec: {
        type: "equity_autocallable",
        currency: "USD",
        notional: 10_000_000,
        initial_spot: 5900,
        observation_dates: [
          "2027-05-20",
          "2027-11-22",
          "2028-05-22",
          "2028-11-20",
        ],
        autocall_barrier_ratios: [1.0, 0.98, 0.95, 0.92],
        coupon_barrier_ratio: 0.75,
        periodic_coupon: 0.045,
        memory_coupon: memory,
        put_knock_in_ratio: 0.65,
        put_strike_ratio: 1.0,
        smoothing_width_ratio: 0.01,
      },
    },
    models,
  );
}

const phxNoMem = buildPhoenix(false);
const phxMem = buildPhoenix(true);
const pvNo = phxNoMem.valuation(market).pv;
const pvMem = phxMem.valuation(market).pv;
const diff = pvMem - pvNo;
const dSign = diff >= 0 ? "+" : "";

console.log(`Step-Down Phoenix (No Memory) PV : ${fmtUsd(pvNo)} USD`);
console.log(`Step-Down Phoenix (Memory)    PV : ${fmtUsd(pvMem)} USD`);
console.log(`Snowball Memory Coupon Value     : ${dSign}${fmtUsd(diff)} USD`);
const risk = phxMem.risk(market);
console.log(`${risk}`);
risk.show();
