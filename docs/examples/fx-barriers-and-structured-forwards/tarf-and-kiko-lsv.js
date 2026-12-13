import { Trade, datasets } from "tenorquant";

const fmtSigned = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x >= 0 ? "+" : "-"}${g}.${d}`;
};

const quotes = datasets.deskQuotes();
const market = datasets.calibrateDeskMarket(quotes);

const schedule = [
  ["2027-02-18", "2027-02-22"],
  ["2027-05-20", "2027-05-24"],
  ["2027-08-20", "2027-08-24"],
  ["2027-11-18", "2027-11-22"],
];

function lsvContext(mix) {
  const models = [
    {
      schema_version: 1,
      id: "EURUSD.LSV",
      spec: {
        type: "local_stochastic_vol",
        pair: "EURUSD",
        v0: 0.007,
        kappa: 1.8,
        theta: 0.0072,
        xi: 0.28,
        rho: -0.35,
        mixing_factor: mix,
      },
    },
  ];
  const setup = {
    schema_version: 1,
    name: "fx-lsv-mc",
    category_assignments: {
      fx_mc: {
        model_id: "EURUSD.LSV",
        engine: {
          engine: "monte_carlo",
          paths: 512,
          seed: 77,
          quasi_random: true,
          antithetic: true,
          brownian_bridge: true,
          lsmc_basis: null,
          smoothing_half_width: 0.002,
        },
      },
    },
  };
  return [models, setup];
}

function buildTarf(mix, paid) {
  const [models, setup] = lsvContext(mix);
  return Trade.structured(
    {
      schema_version: 1,
      trade_id: "EURUSD-TARF-1Y",
      product_category: "fx_mc",
      setup,
      state: {
        schema_version: 1,
        alive: true,
        exercised: false,
        exercise_date: null,
        knocked_in: false,
        paid_to_date: paid,
        accumulated_units: 0,
      },
      spec: {
        type: "fx_tarf",
        fx_observable: "SPOT",
        settlement_currency: "USD",
        base_notional: 1_000_000,
        strike: 1.075,
        downside_gearing: 2.0,
        target_profit: 60_000,
        exact_cap: true,
        schedule,
      },
    },
    models,
  );
}

const [models55, setup55] = lsvContext(0.55);
const kiko = Trade.structured(
  {
    schema_version: 1,
    trade_id: "EURUSD-KIKO-1Y",
    product_category: "fx_mc",
    setup: setup55,
    spec: {
      type: "fx_kiko",
      fx_observable: "SPOT",
      settlement_currency: "USD",
      base_notional: 1_000_000,
      strike: 1.08,
      knock_in_lower: 1.03,
      knock_out_upper: 1.14,
      is_forward_payoff: true,
      observation_dates: schedule.map((r) => r[0]),
      delivery_date: "2027-11-22",
    },
  },
  models55,
);

const pvLv = buildTarf(0.0, 0.0).valuation(market).pv;
const pvLsv = buildTarf(0.55, 0.0).valuation(market).pv;
const pvSv = buildTarf(1.0, 0.0).valuation(market).pv;
const pvSeasoned = buildTarf(0.55, 40_000.0).valuation(market).pv;
const pvKiko = kiko.valuation(market).pv;

console.log(`TARF PV @ Dupire Local Vol (mix=0.00) : ${fmtSigned(pvLv)} USD`);
console.log(`TARF PV @ Blended LSV      (mix=0.55) : ${fmtSigned(pvLsv)} USD`);
console.log(`TARF PV @ Full Heston SV   (mix=1.00) : ${fmtSigned(pvSv)} USD`);
console.log(
  `Seasoned TARF ($40k/$60k paid) PV     : ${fmtSigned(pvSeasoned)} USD`,
);
console.log(
  `1Y KIKO Forward [1.03 KI / 1.14 KO]   : ${fmtSigned(pvKiko)} USD`,
);
