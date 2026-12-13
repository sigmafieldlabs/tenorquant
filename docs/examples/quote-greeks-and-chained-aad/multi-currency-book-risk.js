import { Book, Trade, datasets } from "tenorquant";

const fmtUsd = (x) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  const s = v < 0 ? "-" : "+";
  const [i, d] = Math.abs(v).toFixed(2).split(".");
  return `${s}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const fmtPad = (x, width) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  return `${v < 0 ? "-" : "+"}${Math.abs(v).toFixed(2)}`.padStart(width);
};

const quotes = datasets.deskQuotes();
const market = datasets.calibrateDeskMarket(quotes);

const book = Book.fromTrades([
  Trade.ois("USD-OIS-5Y", "USD.SOFR.OIS", "5Y", {
    notional: 20_000_000,
    fixedRate: 0.0375,
    payFixed: true,
    desk: "Rates",
  }),
  Trade.fxOption("EURUSD-CALL-1Y", "EURUSD", "1Y", {
    strike: 1.09,
    baseNotional: 15_000_000,
    call: true,
    desk: "FX Vol",
  }),
  Trade.cds("ACME-CDS-5Y", "ACME.SNRFOR.USD.XR14", "2031-12-20", {
    notional: 15_000_000,
    coupon: 0.01,
    protectionBuyer: true,
    desk: "Credit",
  }),
]);

const risk = book.risk(market, "USD");
const deltaMap = Object.fromEntries(
  risk.quoteKeys.map((k, idx) => [k, risk.delta[idx]]),
);
const active = Array.from(risk.delta).filter((d) => Math.abs(d) > 1e-6).length;
const cs01 = risk.totalCs01 ?? 0;
const jtd = risk.totalJumpToDefault ?? 0;

console.log(`Book PV (USD)                : ${fmtUsd(risk.pv)} USD`);
console.log(
  `Active quote delta buckets   : ${active} / ${risk.quoteKeys.length}`,
);
for (const key of [
  "USD.SOFR.OIS:5Y",
  "FX.SPOT:EURUSD",
  "FXOPT:EURUSD:1Y:ATM",
  "FXOPT:EURUSD:1Y:25RR",
  "CDS.ACME.SNRFOR.USD.XR14:5Y",
]) {
  console.log(
    `  ${key.padEnd(28)} : ${fmtPad(deltaMap[key], 9)} USD / +1 bp`,
  );
}
console.log(`Aggregate Credit CS01        : ${fmtUsd(cs01)} USD / +1 bp`);
console.log(`Aggregate Jump-to-Default    : ${fmtUsd(jtd)} USD`);
