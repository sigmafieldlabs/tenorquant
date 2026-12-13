import { Market, Quotes, Trade } from "tenorquant";

const fmtSigned = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x >= 0 ? "+" : "-"}${g}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.042,
  "USD.SOFR.OIS:2Y": 0.0405,
  "USD.SOFR.OIS:3Y": 0.0398,
  "USD.SOFR.OIS:5Y": 0.0392,
  "CAP:USD.SOFR.OIS:1Y:0.04": 0.0078,
  "CAP:USD.SOFR.OIS:2Y:0.04": 0.0084,
  "CAP:USD.SOFR.OIS:3Y:0.04": 0.0088,
  "CAP:USD.SOFR.OIS:5Y:0.04": 0.0091,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "3Y", "5Y"],
  },
  {
    type: "caplet_surface",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "3Y", "5Y"],
    strike: 0.04,
    model: { type: "normal" },
  },
]);

const cap400 = Trade.fromPayload("CAP-5Y-400", {
  type: "cap_floor",
  convention: "USD.SOFR.OIS",
  tenor: "5Y",
  notional: 10_000_000,
  cap_strike: 0.04,
  long: true,
});
const flr400 = Trade.fromPayload("FLR-5Y-400", {
  type: "cap_floor",
  convention: "USD.SOFR.OIS",
  tenor: "5Y",
  notional: 10_000_000,
  floor_strike: 0.04,
  long: true,
});
const flr350 = Trade.fromPayload("FLR-5Y-350", {
  type: "cap_floor",
  convention: "USD.SOFR.OIS",
  tenor: "5Y",
  notional: 10_000_000,
  floor_strike: 0.035,
  long: true,
});
const collar = Trade.fromPayload("COLLAR-5Y", {
  type: "cap_floor",
  convention: "USD.SOFR.OIS",
  tenor: "5Y",
  notional: 10_000_000,
  cap_strike: 0.04,
  floor_strike: 0.035,
  long: true,
});
const swap400 = Trade.ois("OIS-5Y-400", "USD.SOFR.OIS", "5Y", {
  notional: 10_000_000,
  fixedRate: 0.04,
  payFixed: true,
});

const pvCap = cap400.valuation(market).pv;
const pvFlr4 = flr400.valuation(market).pv;
const pvFlr35 = flr350.valuation(market).pv;
const pvCol = collar.valuation(market).pv;
const pvSwp = swap400.valuation(market).pv;
const colErr = Math.abs(pvCol - (pvCap - pvFlr35));
console.log(`5Y 4.00% Cap PV            : ${fmtSigned(pvCap)} USD`);
console.log(`5Y 4.00% Floor PV          : ${fmtSigned(pvFlr4)} USD`);
console.log(`Cap - Floor (4.00% K)      : ${fmtSigned(pvCap - pvFlr4)} USD`);
console.log(`5Y 4.00% Payer OIS PV      : ${fmtSigned(pvSwp)} USD`);
console.log(
  `4.00%/3.50% Collar PV      : ${fmtSigned(pvCol)} USD ` +
    `(decomp diff ${colErr.toFixed(2)} USD)`,
);
