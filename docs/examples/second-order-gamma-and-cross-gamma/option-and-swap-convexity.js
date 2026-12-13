import { Book, Market, Quotes, Trade } from "tenorquant";

const fmtG = (x) => {
  const v = Math.abs(x) < 1e-12 ? 0 : x;
  return `${v < 0 ? "-" : "+"}${Math.abs(v).toFixed(4)}`.padStart(8);
};

const pairs = {
  "USD.SOFR.OIS:1Y": 0.0418,
  "USD.SOFR.OIS:2Y": 0.0402,
  "USD.SOFR.OIS:5Y": 0.0388,
  "USD.SOFR.OIS:10Y": 0.0398,
  "EUR.ESTR.OIS:1Y": 0.0238,
  "EUR.ESTR.OIS:2Y": 0.0228,
  "FX.SPOT:EURUSD": 1.085,
  "FXOPT:EURUSD:1Y:ATM": 0.0845,
  "FXOPT:EURUSD:1Y:25RR": -0.0095,
  "FXOPT:EURUSD:1Y:25BF": 0.0032,
};
const market = Market.calibrate(Quotes.fromPairs("2026-11-20", pairs), [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
  {
    type: "rate_curve",
    convention: "EUR.ESTR.OIS",
    tenors: ["1Y", "2Y"],
  },
  { type: "fx_spot", pair: "EURUSD" },
  { type: "fx_vol_surface", pair: "EURUSD", expiries: ["1Y"] },
]);

const book = Book.fromTrades([
  Trade.fxOption("EURUSD-CALL-1Y", "EURUSD", "1Y", {
    strike: 1.13,
    baseNotional: 25_000_000,
    call: true,
    desk: "FX Vol",
  }),
  Trade.ois("USD-OIS-10Y", "USD.SOFR.OIS", "10Y", {
    notional: 25_000_000,
    fixedRate: 0.0398,
    payFixed: false,
    desk: "Rates",
  }),
]);

const risk = book.risk(market, { reportingCurrency: "USD", gamma: true });
const keys = risk.quoteKeys;
const n = keys.length;
const idx = Object.fromEntries(keys.map((k, i) => [k, i]));
const g = risk.gamma;

console.log("Diagonal Gamma (USD / +1 bp^2):");
for (const k of [
  "FX.SPOT:EURUSD",
  "FXOPT:EURUSD:1Y:ATM",
  "USD.SOFR.OIS:10Y",
]) {
  const i = idx[k];
  console.log(`  ${k.padEnd(22)} : ${fmtG(g[i * n + i])}`);
}

console.log("Off-Diagonal Cross-Gamma (USD / +1 bp^2):");
for (const [k1, k2] of [
  ["FX.SPOT:EURUSD", "FXOPT:EURUSD:1Y:ATM"],
  ["FX.SPOT:EURUSD", "USD.SOFR.OIS:1Y"],
  ["USD.SOFR.OIS:1Y", "FXOPT:EURUSD:1Y:ATM"],
]) {
  const i = idx[k1];
  const j = idx[k2];
  const label = `${k1} x ${k2}`;
  console.log(`  ${label.padEnd(45)} : ${fmtG(g[i * n + j])}`);
}

console.log(`${risk}`);
risk.show();
