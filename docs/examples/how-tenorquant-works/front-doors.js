import { Trade, datasets } from "tenorquant";

const fmt = (x) =>
  x.toLocaleString("en-US", {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  });

const quotes = datasets.deskQuotes();
const market = datasets.calibrateDeskMarket(quotes);
const book = datasets.deskBook();

const swap = Trade.ois("USD-OIS-5Y-SAMPLE", "USD.SOFR.OIS", "5Y", {
  notional: 25_000_000,
  fixedRate: 0.0365,
  payFixed: true,
});
const val = swap.valuation(market);
const bookVal = book.valuation(market, "USD");
const bookRisk = book.risk(market, "USD");

const parPct = ((val.parRateOrSpread ?? 0) * 100).toFixed(4);
console.log(
  `Single 5Y OIS PV : ${fmt(val.pv)} ${val.currency} (par ${parPct}%)`,
);
console.log(`20-trade Book PV : ${fmt(bookVal.totalPv)} ${bookVal.currency}`);
const cs01 = fmt(bookRisk.totalCs01 ?? 0);
const jtd = fmt(bookRisk.totalJumpToDefault ?? 0);
console.log(`Book Credit Risk : CS01 ${cs01} USD | JTD ${jtd} USD`);
