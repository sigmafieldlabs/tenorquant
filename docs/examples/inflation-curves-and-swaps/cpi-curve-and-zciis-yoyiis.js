import { Market, Quotes, Trade } from "tenorquant";

const fmtSigned = (x) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  return `${v >= 0 ? "+" : ""}${v.toFixed(2)}`;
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

const cpi5yLag = market.cpiValue("US.CPI.U", "2031-08-20");

const zciis = Trade.fromPayload("ZCIIS-5Y-215", {
  type: "zc_inflation_swap",
  cpi_index: "US.CPI.U",
  currency: "USD",
  tenor: "5Y",
  notional: 20_000_000,
  fixed_rate: 0.0215,
  base_cpi: 315.0,
  observation_lag_months: 3,
  pay_fixed: true,
});
const zVal = zciis.valuation(market);
const zPar = ((zVal.parRateOrSpread ?? 0) * 100).toFixed(4);

const yoyiis = Trade.fromPayload("YOYIIS-5Y-PAR", {
  type: "yoy_inflation_swap",
  cpi_index: "US.CPI.U",
  currency: "USD",
  tenor: "5Y",
  notional: 20_000_000,
  observation_lag_months: 3,
  pay_fixed: true,
});
const yPar = ((yoyiis.valuation(market).parRateOrSpread ?? 0) * 100).toFixed(4);

console.log(
  `5Y Lagged CPI (Aug 2031) : ${cpi5yLag.toFixed(4)} (Base 315.0000)`,
);
console.log(
  `5Y ZCIIS (2.15% K)       : PV ${fmtSigned(zVal.pv)} USD | Par ${zPar}%`,
);
console.log(`5Y YoYIIS (annual)       : Par YoY rate ${yPar}%`);
const risk = zciis.risk(market);
console.log(`${risk}`);
risk.show();
