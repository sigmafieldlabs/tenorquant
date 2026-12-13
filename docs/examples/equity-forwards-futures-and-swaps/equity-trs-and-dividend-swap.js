import { Market, Quotes, Trade } from "tenorquant";

const fmtUsd = (x, signed = false) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  const s = v < 0 ? "-" : signed ? "+" : "";
  const [i, d] = Math.abs(v).toFixed(2).split(".");
  return `${s}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:6M": 0.0425,
  "USD.SOFR.OIS:1Y": 0.041,
  "USD.SOFR.OIS:2Y": 0.0395,
  "EQ.SPOT:SPX": 5900.0,
  "EQ.FWD:SPX:6M": 5985.0,
  "EQ.FWD:SPX:1Y": 6065.0,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["6M", "1Y", "2Y"],
  },
  { type: "equity_spot", index: "SPX" },
  {
    type: "equity_dividend_curve",
    index: "SPX",
    tenors: ["6M", "1Y"],
  },
]);

const trsTr = Trade.fromPayload("SPX-TRS-TOTAL", {
  type: "equity_trs",
  underlying: "SPX",
  funding_convention: "USD.SOFR.OIS",
  tenor: "1Y",
  shares: 1000.0,
  dividend_pass_through: 1.0,
  receive_equity: true,
});
const trsPr = Trade.fromPayload("SPX-TRS-PRICE", {
  type: "equity_trs",
  underlying: "SPX",
  funding_convention: "USD.SOFR.OIS",
  tenor: "1Y",
  shares: 1000.0,
  dividend_pass_through: 0.0,
  receive_equity: true,
});
const trsSeasoned = Trade.fromPayload("SPX-TRS-MTM", {
  type: "equity_trs",
  underlying: "SPX",
  funding_convention: "USD.SOFR.OIS",
  tenor: "1Y",
  shares: 1000.0,
  initial_price: 5800.0,
  funding_spread: 0.0035,
  dividend_pass_through: 1.0,
  receive_equity: true,
});
const divPar = Trade.fromPayload("SPX-DIVSWAP-PAR", {
  type: "dividend_swap",
  underlying: "SPX",
  start_date: "2026-11-20",
  maturity_date: "2027-11-22",
  multiplier: 1000.0,
  realised_dividends: 0.0,
  long_dividends: true,
});
const divSeas = Trade.fromPayload("SPX-DIVSWAP-SEAS", {
  type: "dividend_swap",
  underlying: "SPX",
  start_date: "2026-11-20",
  maturity_date: "2027-11-22",
  multiplier: 1000.0,
  dividend_strike: 82.0,
  realised_dividends: 20.0,
  long_dividends: true,
});

const rawTr = (trsTr.valuation(market).parRateOrSpread ?? 0) * 1e4;
const trSpBps = Math.abs(rawTr) < 1e-9 ? 0 : rawTr;
const prSpBps = (trsPr.valuation(market).parRateOrSpread ?? 0) * 1e4;
const trsPv = trsSeasoned.valuation(market).pv;
const divK = divPar.valuation(market).parRateOrSpread ?? 0;
const divPv = divSeas.valuation(market).pv;

const fmtBps = (b) => `${b < 0 ? "" : "+"}${b.toFixed(2)}`;
console.log(
  `1Y Total-Return TRS par spread : ${fmtBps(trSpBps)} bps over SOFR`,
);
console.log(
  `1Y Price-Return TRS par spread : ${fmtBps(prSpBps)} bps over SOFR`,
);
console.log(`Seasoned Total-Return TRS PV   : ${fmtUsd(trsPv, true)} USD`);
console.log(`1Y SPX Dividend Swap par level : ${divK.toFixed(2)} index pts`);
console.log(`Seasoned Dividend Swap PV      : ${fmtUsd(divPv, true)} USD`);
