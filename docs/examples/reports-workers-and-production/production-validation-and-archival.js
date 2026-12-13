import { Book, Quotes, datasets } from "tenorquant";

const fmt = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const quotes = datasets.g10CrossCurrencyQuotes();
const snapJson = quotes.toSnapshotJson();
const book = datasets.sampleBook();
const bookJson = book.toJson();

const reloadedMkt = datasets.calibrateG10Market(
  Quotes.fromSnapshotJson(snapJson),
);
const reloadedBook = Book.fromJson(bookJson);

const pvOrig = book.valuation(
  datasets.calibrateG10Market(quotes),
  "USD",
).totalPv;
const pvReload = reloadedBook.valuation(reloadedMkt, "USD").totalPv;
const diff = (pvReload - pvOrig).toFixed(2);
console.log(`Original Book PV : ${fmt(pvOrig)} USD`);
console.log(`Reloaded Book PV : ${fmt(pvReload)} USD (diff ${diff})`);

const badCsv =
  "trade_id,kind,convention,tenor,notional,fixed_rate\n" +
  "BAD1,mystery,X,5Y,-10,0.04\n";
try {
  Book.fromCsv(badCsv);
} catch (err) {
  const ok = Array.isArray(err.issues) && err.issues.length >= 1;
  console.log(`Caught ValidationError with >= 1 structured issue : ${ok}`);
}
