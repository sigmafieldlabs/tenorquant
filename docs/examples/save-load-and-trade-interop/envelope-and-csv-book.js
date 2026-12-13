import { Book, Market, Quotes, Trade } from "tenorquant";

const tenors = ["1Y", "2Y", "5Y"];
const quotes = Quotes.fromPairs("2026-12-12", {
  "USD.SOFR.OIS:1Y": 0.043,
  "USD.SOFR.OIS:2Y": 0.0415,
  "USD.SOFR.OIS:5Y": 0.0405,
  "EUR.ESTR.OIS:1Y": 0.022,
  "EUR.ESTR.OIS:2Y": 0.0215,
  "EUR.ESTR.OIS:5Y": 0.0225,
  "FX.SPOT:EURUSD": 1.065,
  "EURUSD.XCS:1Y": -0.0018,
  "EURUSD.XCS:2Y": -0.002,
  "EURUSD.XCS:5Y": -0.0024,
  "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0065,
  "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0082,
  "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0098,
});
const market = Market.calibrate(quotes, [
  { type: "rate_curve", convention: "USD.SOFR.OIS", tenors },
  { type: "rate_curve", convention: "EUR.ESTR.OIS", tenors },
  { type: "fx_spot", pair: "EURUSD" },
  {
    type: "xcs_curve",
    base_ois_convention: "EUR.ESTR.OIS",
    quote_ois_convention: "USD.SOFR.OIS",
    tenors,
  },
  {
    type: "cds_curve",
    credit_id: "ACME.SNRFOR.USD.XR14",
    terms: ["1Y", "3Y", "5Y"],
    running_coupon: 0.01,
    recovery_rate: 0.4,
  },
]);

const csaSwap = Trade.ois("CSA-EUR-5Y", "USD.SOFR.OIS", "5Y", {
  notional: 10_000_000,
  fixedRate: 0.038,
}).withPolicy({
  curve_framework: "multi_curve_csa",
  collateral_currency: "EUR",
});
const reloadedSwap = Trade.fromJson(csaSwap.toJson());
const pvOrig = csaSwap.valuation(market).pv;
const pvLoad = reloadedSwap.valuation(market).pv;

const csvRows = [
  "id,type,instrument,term,notional,strike_or_rate,side,desk,strategy",
  "OIS-USD-5Y,ois,USD.SOFR.OIS,5Y,10000000,0.0380,pay,Rates,Macro",
  "FWD-EUR-1Y,fx_forward,EURUSD,1Y,5000000,1.0800,buy,FX,G10Carry",
  "CDS-ACME-5Y,cds,ACME.SNRFOR.USD.XR14,5Y,10000000,0.0100,buy,Credit,Flow",
];
const book = Book.fromCsv(csvRows.join("\n"));
const reloadedBook = Book.fromJson(book.toJson());
const bval = reloadedBook.valuation(market, "USD");
const fmt = (x) => `${x >= 0 ? "+" : ""}${x.toFixed(2)}`;

console.log(
  `Trade JSON roundtrip : orig=${fmt(pvOrig)} | reloaded=${fmt(pvLoad)} USD`,
);
console.log(
  `Book JSON (${reloadedBook.len()} trades) :` +
    ` Total PV ${fmt(bval.totalPv)} ${bval.currency}`,
);
console.log(`${bval}`);
bval.show();
