import { Market, Trade, datasets } from "tenorquant";

const fmtUsd = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const quotes = datasets.usdRatesQuotes();
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
]);

const models = [
  {
    schema_version: 1,
    id: "USD.G2PP",
    spec: {
      type: "g2_plus_plus",
      currency: "USD",
      a: 0.05,
      sigma: 0.0075,
      b: 0.35,
      eta: 0.006,
      rho: -0.65,
      terminal_horizon: 4.0,
    },
  },
];
const setup = {
  schema_version: 1,
  name: "g2-mc-setup",
  category_assignments: {
    rates_mc: {
      model_id: "USD.G2PP",
      engine: {
        engine: "monte_carlo",
        paths: 1024,
        seed: 42,
        quasi_random: true,
        antithetic: true,
        brownian_bridge: true,
        lsmc_basis: null,
        smoothing_half_width: 0.001,
      },
    },
  },
};

const rangeNote = Trade.structured(
  {
    schema_version: 1,
    trade_id: "RA-CORRIDOR-1Y",
    product_category: "rates_mc",
    setup,
    spec: {
      type: "range_accrual",
      currency: "USD",
      notional: 10_000_000,
      max_coupon_rate: 0.058,
      primary_corridor: ["RATE:0.5", 0.03, 0.0525],
      periods: [
        {
          observation_dates: [
            "2027-02-22",
            "2027-05-20",
            "2027-08-20",
            "2027-11-18",
          ],
          payment_date: "2027-11-22",
          year_fraction: 1.0,
        },
      ],
    },
  },
  models,
);
const tarnNote = Trade.structured(
  {
    schema_version: 1,
    trade_id: "TARN-3Y-CAP",
    product_category: "rates_mc",
    setup,
    spec: {
      type: "target_redemption_note",
      currency: "USD",
      notional: 10_000_000,
      rate_observable: "RATE:1.0",
      strike_rate: 0.09,
      gearing: 1.5,
      target_coupon_amount: 800_000,
      include_principal_redemption: true,
      schedule: [
        ["2027-11-18", "2027-11-22", 1.0],
        ["2028-11-16", "2028-11-20", 1.0],
        ["2029-11-16", "2029-11-20", 1.0],
      ],
    },
  },
  models,
);

const pvRa = rangeNote.valuation(market).pv;
const pvTarn = tarnNote.valuation(market).pv;
console.log(`1Y Corridor Range Accrual Coupon PV : ${fmtUsd(pvRa)} USD`);
console.log(`3Y Inverse-Floater TARN Note PV     : ${fmtUsd(pvTarn)} USD`);
