import { Book, Market, Quotes, Trade, validateTradeImport } from "tenorquant";

const tenors = ["1Y", "2Y", "5Y"];
const quotes = Quotes.fromPairs("2026-12-12", {
  "USD.SOFR.OIS:1Y": 0.043,
  "USD.SOFR.OIS:2Y": 0.0415,
  "USD.SOFR.OIS:5Y": 0.0405,
  "EUR.ESTR.OIS:1Y": 0.022,
  "EUR.ESTR.OIS:2Y": 0.0215,
  "EUR.ESTR.OIS:5Y": 0.0225,
  "FX.SPOT:EURUSD": 1.065,
  "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0065,
  "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0082,
  "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0098,
});
const market = Market.calibrate(quotes, [
  { type: "rate_curve", convention: "USD.SOFR.OIS", tenors },
  { type: "rate_curve", convention: "EUR.ESTR.OIS", tenors },
  { type: "fx_spot", pair: "EURUSD" },
  {
    type: "cds_curve",
    credit_id: "ACME.SNRFOR.USD.XR14",
    terms: ["1Y", "3Y", "5Y"],
    running_coupon: 0.01,
    recovery_rate: 0.4,
  },
]);

const cdmIrs = {
  tradeId: "CDM-IRS-5Y",
  tradeDate: "2026-12-12",
  counterparty: "ALPHA_BANK",
  payout: {
    payoutType: "interestRateSwap",
    convention: "USD.SOFR.OIS",
    tenor: "5Y",
    notional: 15_000_000,
    fixedRate: 0.0385,
    payFixed: true,
  },
};
const fpmlFx = [
  "<FpML><trade>",
  "  <tradeId>FPML-FX-2027</tradeId><tradeDate>2026-12-12</tradeDate>",
  "  <fxSingleLeg>",
  "    <currencyPair>EURUSD</currencyPair>",
  "    <valueDate>2027-12-16</valueDate>",
  "    <baseNotional>8000000</baseNotional>",
  "    <exchangeRate>1.0820</exchangeRate>",
  "  </fxSingleLeg>",
  "</trade></FpML>",
].join("\n");
const fpmlCds = [
  "<FpML><trade>",
  "  <tradeId>FPML-CDS-5Y</tradeId><tradeDate>2026-12-12</tradeDate>",
  "  <creditDefaultSwap>",
  "    <referenceEntity>ACME.SNRFOR.USD.XR14</referenceEntity>",
  "    <scheduledTerminationDate>5Y</scheduledTerminationDate>",
  "    <notional>10000000</notional><fixedRate>0.0100</fixedRate>",
  "    <protectionBuyer>true</protectionBuyer>",
  "</creditDefaultSwap>",
  "</trade></FpML>",
].join("\n");

const tIrs = Trade.fromJson(validateTradeImport("cdm", cdmIrs));
const tFx = Trade.fromJson(validateTradeImport("fpml", fpmlFx));
const tCds = Trade.fromJson(validateTradeImport("fpml", fpmlCds));
const trades = [tIrs, tFx, tCds];
const fmt = (x) => `${x >= 0 ? "+" : ""}${x.toFixed(2)}`;

for (const t of trades) {
  const v = t.valuation(market);
  const id = t.id().padEnd(13);
  const sum = t.summary().padEnd(21);
  console.log(`${id} | ${sum} | PV ${fmt(v.pv)} ${v.currency}`);
}
const ibook = Book.fromTrades(trades);
const tot = ibook.valuation(market).totalPv;
console.log(`Imported Book : ${ibook.len()} trades | Total PV ${fmt(tot)} USD`);
