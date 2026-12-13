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
    id: "USD.HW1F",
    spec: {
      type: "hull_white1_f",
      currency: "USD",
      mean_reversion: 0.04,
      volatility: 0.0085,
      terminal_horizon: 6.0,
    },
  },
];
const setup = {
  schema_version: 1,
  name: "hw-tree-setup",
  category_assignments: {
    rates_tree: {
      model_id: "USD.HW1F",
      engine: { engine: "trinomial_tree", steps: 120 },
    },
  },
};

const euro1y3y = Trade.structured(
  {
    schema_version: 1,
    trade_id: "EURO-1Y3Y",
    product_category: "rates_tree",
    setup,
    spec: {
      type: "bermudan_swaption",
      currency: "USD",
      is_payer: true,
      notional: 10_000_000,
      fixed_rate: 0.0395,
      start_date: "2027-11-22",
      payment_dates: ["2028-11-20", "2029-11-20", "2030-11-20"],
      accruals: [1.0, 1.0, 1.0],
      exercise_dates: ["2027-11-22"],
    },
  },
  models,
);
const berm3nc1 = Trade.structured(
  {
    schema_version: 1,
    trade_id: "BERM-4NC1",
    product_category: "rates_tree",
    setup,
    spec: {
      type: "bermudan_swaption",
      currency: "USD",
      is_payer: true,
      notional: 10_000_000,
      fixed_rate: 0.0395,
      start_date: "2027-11-22",
      payment_dates: ["2028-11-20", "2029-11-20", "2030-11-20"],
      accruals: [1.0, 1.0, 1.0],
      exercise_dates: ["2027-11-22", "2028-11-20", "2029-11-20"],
    },
  },
  models,
);
const callableBond = Trade.structured(
  {
    schema_version: 1,
    trade_id: "CALL-BOND-4NC1",
    product_category: "rates_tree",
    setup,
    spec: {
      type: "callable_bond",
      currency: "USD",
      face_amount: 10_000_000,
      coupon_rate: 0.044,
      payment_dates: [
        "2027-11-22",
        "2028-11-20",
        "2029-11-20",
        "2030-11-20",
      ],
      accruals: [1.0, 1.0, 1.0, 1.0],
      call_schedule: [
        ["2027-11-22", 1.0],
        ["2028-11-20", 1.0],
        ["2029-11-20", 1.0],
      ],
    },
  },
  models,
);

const pvEuro = euro1y3y.valuation(market).pv;
const pvBerm = berm3nc1.valuation(market).pv;
const switchVal = pvBerm - pvEuro;
const pvCall = callableBond.valuation(market).pv;
const risk = berm3nc1.risk(market);
const swStr = `${switchVal >= 0 ? "+" : ""}${fmtUsd(switchVal)}`;

console.log(`Co-terminal 1Yx3Y European PV : ${fmtUsd(pvEuro)} USD`);
console.log(`Annual 4NC1 Bermudan PV       : ${fmtUsd(pvBerm)} USD`);
console.log(`Multi-date switch optionity   : ${swStr} USD`);
console.log(`4.40% Callable Bond (par call): ${fmtUsd(pvCall)} USD`);
console.log(`${risk}`);
risk.show();
