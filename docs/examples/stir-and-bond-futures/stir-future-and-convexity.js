import { Market, Quotes, Trade } from "tenorquant";

const fmtSigned = (x) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  return `${v >= 0 ? "+" : ""}${v.toFixed(2)}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:6M": 0.0422,
  "USD.SOFR.OIS:1Y": 0.0405,
  "USD.SOFR.OIS:2Y": 0.039,
  "USD.SOFR.OIS:3Y": 0.0386,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["6M", "1Y", "2Y", "3Y"],
  },
]);

const rawStir = Trade.fromPayload("SR3-2YX3M-RAW", {
  type: "stir_future",
  convention: "USD.SOFR.OIS",
  start_tenor: "2Y",
  length_tenor: "3M",
  quoted_price: 96.2,
  contracts: 40,
  contract_notional: 1_000_000,
  convexity_adjustment: 0.0,
  long: true,
});
const adjStir = Trade.fromPayload("SR3-2YX3M-CONV", {
  type: "stir_future",
  convention: "USD.SOFR.OIS",
  start_tenor: "2Y",
  length_tenor: "3M",
  quoted_price: 96.2,
  contracts: 40,
  contract_notional: 1_000_000,
  convexity_adjustment: 0.03,
  long: true,
});

const vRaw = rawStir.valuation(market);
const vAdj = adjStir.valuation(market);
const pxRaw = vRaw.parRateOrSpread ?? 0;
const pxAdj = vAdj.parRateOrSpread ?? 0;

console.log(
  `Unadjusted 2Yx3M STIR : Fair IMM ${pxRaw.toFixed(4)} | ` +
    `Impl rate ${(100 - pxRaw).toFixed(4)}% | PV ${fmtSigned(vRaw.pv)} USD`,
);
console.log(
  `Convexity-adj (+3bp)  : Fair IMM ${pxAdj.toFixed(4)} | ` +
    `Impl rate ${(100 - pxAdj).toFixed(4)}% | PV ${fmtSigned(vAdj.pv)} USD`,
);
console.log(`Convexity PV drag     : ${fmtSigned(vAdj.pv - vRaw.pv)} USD`);
