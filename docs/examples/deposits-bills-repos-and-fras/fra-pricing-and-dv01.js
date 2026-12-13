import { Market, Quotes, Trade } from "tenorquant";

const fmtSigned = (x) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  return `${v >= 0 ? "+" : ""}${v.toFixed(2)}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:3M": 0.0435,
  "USD.SOFR.OIS:6M": 0.0422,
  "USD.SOFR.OIS:1Y": 0.0405,
  "USD.SOFR.OIS:2Y": 0.039,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["3M", "6M", "1Y", "2Y"],
  },
]);

const fra3x6 = Trade.fromPayload("FRA-3X6", {
  type: "fra",
  convention: "USD.SOFR.OIS",
  start_tenor: "3M",
  length_tenor: "3M",
  notional: 25_000_000,
  fixed_rate: 0.039,
});
const val3x6 = fra3x6.valuation(market);
const par3x6 = ((val3x6.parRateOrSpread ?? 0) * 100).toFixed(4);

const fra6x12 = Trade.fromPayload("FRA-6X12", {
  type: "fra",
  convention: "USD.SOFR.OIS",
  start_tenor: "6M",
  length_tenor: "6M",
  notional: 25_000_000,
});
const val6x12 = fra6x12.valuation(market);
const par6x12 = ((val6x12.parRateOrSpread ?? 0) * 100).toFixed(4);

console.log(
  `3x6 FRA (3.90% K) : PV ${fmtSigned(val3x6.pv)} USD | ` +
    `Par fwd ${par3x6}%`,
);
console.log(
  `6x12 FRA (at par) : PV ${fmtSigned(val6x12.pv)} USD | ` +
    `Par fwd ${par6x12}%`,
);
const risk = fra3x6.risk(market);
console.log(`${risk}`);
risk.show();
