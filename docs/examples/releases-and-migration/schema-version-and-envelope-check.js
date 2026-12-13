import { Book, Market, Quotes, Trade, datasets, version } from "tenorquant";

const quotes = datasets.usdRatesQuotes();
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
]);

const swap = Trade.ois("USD-OIS-5Y", "USD.SOFR.OIS", "5Y", {
  notional: 10_000_000,
  fixedRate: 0.0375,
  payFixed: true,
});
const book = Book.fromTrades([swap]);

const snapJson = quotes.toSnapshotJson();
const tradeJson = swap.toJson();
const bookJson = book.toJson();

const snapV = JSON.parse(snapJson).schema_version;
const tradeV = JSON.parse(tradeJson).schema_version;
const bookV = JSON.parse(bookJson).schema_version;

const qReload = Quotes.fromSnapshotJson(snapJson);
const bReload = Book.fromJson(bookJson);
const hashOk = qReload.hash() === quotes.hash();
const pvDiff = Math.abs(
  bReload.valuation(market, "USD").totalPv -
    book.valuation(market, "USD").totalPv,
);

const futureDoc = JSON.parse(tradeJson);
futureDoc.schema_version = 99;
let v99Rejected = false;
try {
  Trade.fromJson(JSON.stringify(futureDoc));
} catch (err) {
  v99Rejected =
    Array.isArray(err.issues) &&
    err.issues.some((i) => i.path === "schema_version");
}

console.log(`Engine release version       : ${version()}`);
console.log(
  `Envelope schema versions     : ` +
    `snap=${snapV} trade=${tradeV} book=${bookV}`,
);
console.log(`Snapshot SHA-256 preserved   : ${hashOk}`);
console.log(`Book round-trip PV diff      : ${pvDiff.toFixed(8)} USD`);
console.log(`Unknown schema_version=99    : rejected=${v99Rejected}`);
