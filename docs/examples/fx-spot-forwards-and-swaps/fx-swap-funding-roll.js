import { Market, Quotes, Trade } from "tenorquant";

const fmtSigned = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x >= 0 ? "+" : "-"}${g}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:3M": 0.0442,
  "USD.SOFR.OIS:6M": 0.0432,
  "USD.SOFR.OIS:1Y": 0.0418,
  "EUR.ESTR.OIS:3M": 0.0252,
  "EUR.ESTR.OIS:6M": 0.0246,
  "EUR.ESTR.OIS:1Y": 0.0238,
  "FX.SPOT:EURUSD": 1.085,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["3M", "6M", "1Y"],
  },
  {
    type: "rate_curve",
    convention: "EUR.ESTR.OIS",
    tenors: ["3M", "6M", "1Y"],
  },
  { type: "fx_spot", pair: "EURUSD" },
]);

const outright = Trade.fxForward("OUTRIGHT-6M", "EURUSD", "6M", {
  baseNotional: 10_000_000,
  fixedForward: 1.095,
});
const fxSwap = Trade.fromPayload("FX-SWAP-3Mx6M", {
  type: "fx_swap",
  pair: "EURUSD",
  near_tenor: "3M",
  far_tenor: "6M",
  base_notional: 10_000_000,
  near_rate: 1.09,
  far_rate: 1.095,
});

function spotDelta(trade) {
  const r = trade.risk(market);
  const idx = r.quoteKeys.indexOf("FX.SPOT:EURUSD");
  return idx >= 0 ? r.delta[idx] : 0;
}

console.log(
  `Outright 6M Forward spot delta : ${fmtSigned(spotDelta(outright))} USD/bp`,
);
console.log(
  `3Mx6M FX Swap net spot delta   : ${fmtSigned(spotDelta(fxSwap))} USD/bp`,
);
const swapRisk = fxSwap.risk(market);
console.log(`${swapRisk}`);
swapRisk.show();
