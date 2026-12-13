import { Market, Quotes, Trade } from "tenorquant";

const fmtUsd = (x, signed = false) => {
  const s = x < 0 ? "-" : signed ? "+" : "";
  const [i, d] = Math.abs(x).toFixed(2).split(".");
  return `${s}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.0425,
  "USD.SOFR.OIS:2Y": 0.041,
  "USD.SOFR.OIS:5Y": 0.0395,
  "USD.SOFR.OIS:10Y": 0.0405,
  "ZCINF:US.CPI.U:1Y": 0.026,
  "ZCINF:US.CPI.U:2Y": 0.0245,
  "ZCINF:US.CPI.U:5Y": 0.0235,
  "ZCINF:US.CPI.U:10Y": 0.024,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
  {
    type: "cpi_curve",
    index: "US.CPI.U",
    currency: "USD",
    base_cpi: 315.0,
    observation_lag_months: 3,
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
]);

const tipsNew = Trade.fromPayload("TIPS-175-NEW", {
  type: "inflation_linked_bond",
  cpi_index: "US.CPI.U",
  currency: "USD",
  issue_date: "2026-11-20",
  maturity_date: "2031-11-20",
  real_coupon_rate: 0.0175,
  notional: 10_000_000,
  base_cpi: 315.0,
  observation_lag_months: 3,
  deflation_floor: true,
});
const tipsFlr = Trade.fromPayload("TIPS-DEF-FLOORED", {
  type: "inflation_linked_bond",
  cpi_index: "US.CPI.U",
  currency: "USD",
  issue_date: "2026-11-20",
  maturity_date: "2031-11-20",
  real_coupon_rate: 0.0175,
  notional: 10_000_000,
  base_cpi: 365.0,
  observation_lag_months: 3,
  deflation_floor: true,
});
const tipsUnflr = Trade.fromPayload("TIPS-DEF-UNFLOORED", {
  type: "inflation_linked_bond",
  cpi_index: "US.CPI.U",
  currency: "USD",
  issue_date: "2026-11-20",
  maturity_date: "2031-11-20",
  real_coupon_rate: 0.0175,
  notional: 10_000_000,
  base_cpi: 365.0,
  observation_lag_months: 3,
  deflation_floor: false,
});
const zcFloor = Trade.fromPayload("ZC-DEF-FLOOR-0PCT", {
  type: "inflation_cap_floor",
  cpi_index: "US.CPI.U",
  currency: "USD",
  tenor: "5Y",
  notional: 10_000_000,
  strike: 0.0,
  is_cap: false,
  is_yoy: false,
  cpi_volatility: 0.015,
  base_cpi: 315.0,
  observation_lag_months: 3,
  long: true,
});
const yoyCap = Trade.fromPayload("YOY-CAP-3PCT", {
  type: "inflation_cap_floor",
  cpi_index: "US.CPI.U",
  currency: "USD",
  tenor: "5Y",
  notional: 10_000_000,
  strike: 0.03,
  is_cap: true,
  is_yoy: true,
  cpi_volatility: 0.015,
  base_cpi: 315.0,
  observation_lag_months: 3,
  long: true,
});

const pvNew = tipsNew.valuation(market).pv;
const pvFlr = tipsFlr.valuation(market).pv;
const pvUnflr = tipsUnflr.valuation(market).pv;
const pvZcf = zcFloor.valuation(market).pv;
const pvYoyc = yoyCap.valuation(market).pv;

console.log(`5Y 1.75% New TIPS (Base 315)   : PV ${fmtUsd(pvNew)} USD`);
console.log(
  `Deflated-Base TIPS (Base 365)  : Floored ${fmtUsd(pvFlr)} | ` +
    `Unfloored ${fmtUsd(pvUnflr)} | ` +
    `Floor lift ${fmtUsd(pvFlr - pvUnflr, true)} USD`,
);
console.log(
  `5Y 0% ZC Deflation Floor       : PV ${fmtUsd(pvZcf)} USD | ` +
    `5Y 3% YoY Cap : PV ${fmtUsd(pvYoyc)} USD`,
);
