import { Market, Quotes, Trade } from "tenorquant";

const fmtUsd = (x, signed = false) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  const s = v < 0 ? "-" : signed ? "+" : "";
  const [i, d] = Math.abs(v).toFixed(2).split(".");
  return `${s}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:6M": 0.0425,
  "USD.SOFR.OIS:1Y": 0.041,
  "CM.FWD:HENRY_HUB:F27": 4.1,
  "CM.FWD:HENRY_HUB:G27": 3.95,
  "CM.FWD:HENRY_HUB:H27": 3.45,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["6M", "1Y"],
  },
  {
    type: "commodity_forward_curve",
    index: "HENRY_HUB",
    contract_months: ["F27", "G27", "H27"],
  },
]);

const baseTop = Trade.fromPayload("HH-TOP-BASE-F27", {
  type: "commodity_swing",
  index: "HENRY_HUB",
  contract_month: "F27",
  maturity_date: "2026-12-29",
  strike: 4.0,
  volatility: 0.55,
  min_daily_quantity: 10_000,
  max_daily_quantity: 10_000,
  min_cumulative_quantity: 310_000,
  max_cumulative_quantity: 310_000,
  exercise_dates_count: 31,
  long: true,
});
const swingDec = Trade.fromPayload("HH-SWING-DEC-F27", {
  type: "commodity_swing",
  index: "HENRY_HUB",
  contract_month: "F27",
  maturity_date: "2026-12-29",
  strike: 4.0,
  volatility: 0.55,
  min_daily_quantity: 10_000,
  max_daily_quantity: 25_000,
  min_cumulative_quantity: 310_000,
  max_cumulative_quantity: 775_000,
  exercise_dates_count: 31,
  long: true,
});
const coupled = Trade.fromPayload("HH-SWING-COUPLED", {
  type: "commodity_swing",
  index: "HENRY_HUB",
  contract_month: "F27",
  maturity_date: "2026-12-29",
  strike: 4.0,
  volatility: 0.55,
  min_daily_quantity: 10_000,
  max_daily_quantity: 25_000,
  min_cumulative_quantity: 310_000,
  max_cumulative_quantity: 500_000,
  exercise_dates_count: 31,
  long: true,
});

const pvBase = baseTop.valuation(market).pv;
const pvSwing = swingDec.valuation(market).pv;
const flexPv = pvSwing - pvBase;

let guardTriggered = false;
try {
  coupled.valuation(market);
} catch {
  guardTriggered = true;
}

console.log(
  `Mandatory 310k MMBtu Take-or-Pay : PV ${fmtUsd(pvBase, true)} USD`,
);
console.log(
  `Decoupled 310k-775k Gas Swing    : PV ${fmtUsd(pvSwing, true)} USD ` +
    `(Flex +${fmtUsd(flexPv)} USD)`,
);
console.log(`CM06 coupled-ACQ guard triggered : ${guardTriggered}`);
