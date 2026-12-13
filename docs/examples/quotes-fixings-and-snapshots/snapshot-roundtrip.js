import { Market, Quotes, Trade } from "tenorquant";

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:3M": 0.043,
  "USD.SOFR.OIS:6M": 0.0418,
  "USD.SOFR.OIS:1Y": 0.0405,
  "USD.SOFR.OIS:2Y": 0.0392,
  "USD.SOFR.OIS:5Y": 0.0388,
  "FIXING:USD.SOFR:2026-11-18": 0.0455,
  "FIXING:USD.SOFR:2026-11-19": 0.0455,
});

const snapshotJson = quotes.toSnapshotJson();
const reloaded = Quotes.fromSnapshotJson(snapshotJson);
const sameHash = quotes.hash() === reloaded.hash() ? "yes" : "no";

const market = Market.calibrate(reloaded, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["3M", "6M", "1Y", "2Y", "5Y"],
  },
]);
const seasoned = Trade.ois("SOFR-SEASONED-1Y", "USD.SOFR.OIS", "1Y", {
  notional: 10_000_000,
  fixedRate: 0.0405,
  payFixed: true,
  tradeDate: "2026-11-16",
});
const val = seasoned.valuation(market);

const nb = snapshotJson.length;
const h12 = reloaded.hash().slice(0, 12);
const pvStr = `${val.pv >= 0 ? "+" : ""}${val.pv.toFixed(2)}`;
console.log(`Snapshot JSON : ${nb} bytes | hash=${h12} | verified=${sameHash}`);
console.log(`Seasoned 1Y   : PV ${pvStr} ${val.currency}`);
console.log(`${val}`);
val.show();
