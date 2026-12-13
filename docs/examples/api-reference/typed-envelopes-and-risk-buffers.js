import { Market, Quotes, Trade, datasets } from "tenorquant";

const fmtNum = (x) => {
  const [i, d] = Math.abs(x).toFixed(2).split(".");
  return `${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const quotes = datasets.usdRatesQuotes();
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
]);

const swap = Trade.ois("USD-OIS-10Y", "USD.SOFR.OIS", "10Y", {
  notional: 10_000_000,
  fixedRate: 0.041,
  payFixed: true,
});
const reloaded = Trade.fromJson(swap.toJson());
const risk = reloaded.risk(market);
const maxDelta = Math.max(...Array.from(risk.delta, (d) => Math.abs(d)));

let badRejected = false;
try {
  Quotes.fromPairs("2026-11-20", { "BAD.KEY": 0.05 });
} catch (err) {
  badRejected = Array.isArray(err.issues) && err.issues.length >= 1;
}

const pvDiff = Math.abs(swap.valuation(market).pv - risk.pv).toFixed(8);
console.log(`JSON round-trip PV diff : ${pvDiff}`);
console.log(`Peak quote bucket DV01  : ${fmtNum(maxDelta)} USD / +1 bp`);
console.log(`Structured issue caught : ${badRejected}`);
