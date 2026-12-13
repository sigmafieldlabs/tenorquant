import { Market, Quotes, Trade } from "tenorquant";

const fmtNum = (x, signed = false) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  const s = v < 0 ? "-" : signed ? "+" : "";
  const [i, d] = Math.abs(v).toFixed(2).split(".");
  return `${s}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:3M": 0.0435,
  "USD.SOFR.OIS:6M": 0.0425,
  "USD.SOFR.OIS:1Y": 0.041,
  "USD.SOFR.OIS:2Y": 0.0395,
  "EQ.SPOT:SPX": 5900.0,
  "EQ.FWD:SPX:3M": 5943.0,
  "EQ.FWD:SPX:6M": 5985.0,
  "EQ.FWD:SPX:1Y": 6065.0,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["3M", "6M", "1Y", "2Y"],
  },
  { type: "equity_spot", index: "SPX" },
  {
    type: "equity_dividend_curve",
    index: "SPX",
    tenors: ["3M", "6M", "1Y"],
  },
]);

const fwdPayload = {
  type: "index_forward",
  index: "SPX",
  expiry_or_tenor: "1Y",
  strike: 6000.0,
  multiplier: 100.0,
  long: true,
};
const fwdClean = Trade.fromPayload("SPX-FWD-1Y-CLEAN", fwdPayload);
const fwdEscrow = Trade.fromPayload("SPX-FWD-1Y-DIV", fwdPayload, {
  conventionOverrides: {
    equity_repo_spread: 0.005,
    discrete_dividends: [
      { ex_date: "2027-03-19", amount: 25.0 },
      { ex_date: "2027-06-18", amount: 25.0 },
    ],
  },
});
const esFut = Trade.fromPayload("ES-Z27-2X", {
  type: "index_future",
  contract_id: "CME.ES.FUT",
  expiry_or_month: "Z27",
  quoted_price: 6000.0,
  contracts: 2.0,
  long: true,
});

const vClean = fwdClean.valuation(market);
const vEscrow = fwdEscrow.valuation(market);
const vFut = esFut.valuation(market);

const fClean = vClean.parRateOrSpread ?? 0;
const fEscrow = vEscrow.parRateOrSpread ?? 0;
const fFut = vFut.parRateOrSpread ?? 0;

console.log(
  `OTC 1Y SPX Fwd (continuous)  : Fair ${fmtNum(fClean)} | ` +
    `PV ${fmtNum(vClean.pv, true)} USD`,
);
console.log(
  `OTC 1Y SPX Fwd (divs + repo) : Fair ${fmtNum(fEscrow)} | ` +
    `PV ${fmtNum(vEscrow.pv, true)} USD`,
);
console.log(
  `CME E-mini ES Z27 (2x $50)   : Fair ${fmtNum(fFut)} | ` +
    `VM ${fmtNum(vFut.pv, true)} USD`,
);
const risk = fwdClean.risk(market);
console.log(`${risk}`);
risk.show();
