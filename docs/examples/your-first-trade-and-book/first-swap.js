import { Market, Trade, datasets } from "tenorquant";

const quotes = datasets.usdRatesQuotes();
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
]);

const parSwap = Trade.ois("SOFR-5Y-PAR", "USD.SOFR.OIS", "5Y", {
  notional: 25_000_000,
  payFixed: true,
});
const parVal = parSwap.valuation(market);

const offMkt = Trade.ois("SOFR-5Y-365", "USD.SOFR.OIS", "5Y", {
  notional: 25_000_000,
  fixedRate: 0.0365,
  payFixed: true,
});
const risk = offMkt.risk(market);

const parPct = ((parVal.parRateOrSpread ?? 0) * 100).toFixed(4);
const pvStr = `${parVal.pv >= 0 ? "+" : ""}${parVal.pv.toFixed(2)}`;
console.log(`Par-struck 5Y OIS : PV ${pvStr} USD | Par ${parPct}%`);
console.log(`${risk}`);
