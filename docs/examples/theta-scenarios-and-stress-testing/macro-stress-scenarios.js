import { Book, Trade, datasets } from "tenorquant";

const quotes = datasets.deskQuotes();
const market = datasets.calibrateDeskMarket(quotes);

const book = Book.fromTrades([
  Trade.ois("USD-OIS-10Y", "USD.SOFR.OIS", "10Y", {
    notional: 20_000_000,
    fixedRate: 0.0398,
    payFixed: false,
    desk: "Rates",
  }),
  Trade.fxOption("EURUSD-CALL-1Y", "EURUSD", "1Y", {
    strike: 1.09,
    baseNotional: 15_000_000,
    call: true,
    desk: "FX Vol",
  }),
  Trade.indexOption("SPX-M27-5500P", "CBOE.SPX.OPT", "M27", {
    strike: 5500.0,
    call: false,
    contracts: 15.0,
    long: true,
    desk: "Equity Vol",
  }),
  Trade.cds("ACME-CDS-5Y", "ACME.SNRFOR.USD.XR14", "2031-12-20", {
    notional: 15_000_000,
    coupon: 0.01,
    protectionBuyer: false,
    desk: "Credit",
  }),
]);

const scenarios = [
  {
    name: "Rates +100bp Parallel",
    mode: "additive",
    shocks: {
      "USD.SOFR.OIS:*": 0.01,
      "EUR.ESTR.OIS:*": 0.01,
    },
  },
  {
    name: "2s10s Bear Steepener",
    mode: "additive",
    shocks: {
      "USD.SOFR.OIS:2Y": -0.0025,
      "USD.SOFR.OIS:5Y": 0.0025,
      "USD.SOFR.OIS:10Y": 0.006,
    },
  },
  {
    name: "Risk-Off Tail Hedge Test",
    mode: "additive",
    shocks: {
      "EQ.SPOT:SPX": -600.0,
      "EQ.FWD:SPX:*": -600.0,
      "EQOPT:CBOE.SPX.OPT:*": 0.06,
      "CDS.ACME.SNRFOR.USD.XR14:*": 0.0075,
      "USD.SOFR.OIS:*": -0.005,
    },
  },
  {
    name: "USD Rally (-5% EURUSD)",
    mode: "relative",
    shocks: {
      "FX.SPOT:EURUSD": -0.05,
    },
  },
];

const report = book.scenarios(market, scenarios, "USD");
console.log(`${report}`);
report.show();
