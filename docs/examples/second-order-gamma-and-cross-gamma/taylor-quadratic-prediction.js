import { Book, Market, Quotes, Trade } from "tenorquant";

const fmtUsd = (x) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  const s = v < 0 ? "-" : "+";
  const [i, d] = Math.abs(v).toFixed(2).split(".");
  return `${s}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const basePairs = {
  "USD.SOFR.OIS:1Y": 0.0418,
  "USD.SOFR.OIS:2Y": 0.0402,
  "USD.SOFR.OIS:5Y": 0.0388,
  "USD.SOFR.OIS:10Y": 0.0398,
  "EUR.ESTR.OIS:1Y": 0.0238,
  "EUR.ESTR.OIS:2Y": 0.0228,
  "FX.SPOT:EURUSD": 1.085,
  "FXOPT:EURUSD:1Y:ATM": 0.0845,
  "FXOPT:EURUSD:1Y:25RR": -0.0095,
  "FXOPT:EURUSD:1Y:25BF": 0.0032,
};
const stages = [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
  {
    type: "rate_curve",
    convention: "EUR.ESTR.OIS",
    tenors: ["1Y", "2Y"],
  },
  { type: "fx_spot", pair: "EURUSD" },
  { type: "fx_vol_surface", pair: "EURUSD", expiries: ["1Y"] },
];

const mBase = Market.calibrate(
  Quotes.fromPairs("2026-11-20", basePairs),
  stages,
);
const book = Book.fromTrades([
  Trade.fxOption("EURUSD-CALL-1Y", "EURUSD", "1Y", {
    strike: 1.13,
    baseNotional: 25_000_000,
    call: true,
  }),
  Trade.ois("USD-OIS-10Y", "USD.SOFR.OIS", "10Y", {
    notional: 25_000_000,
    fixedRate: 0.0398,
    payFixed: false,
  }),
]);

const risk = book.risk(mBase, { reportingCurrency: "USD", gamma: true });

const shocked = { ...basePairs };
for (const k of Object.keys(shocked)) {
  if (k.startsWith("USD.SOFR.OIS:")) {
    shocked[k] += 0.005;
  }
}
shocked["FX.SPOT:EURUSD"] += 0.03;

const mShock = Market.calibrate(
  Quotes.fromPairs("2026-11-20", shocked),
  stages,
);
const exactPnl = book.valuation(mShock, "USD").totalPv - risk.pv;

const keys = risk.quoteKeys;
const n = keys.length;
const dqBp = keys.map((k) => (shocked[k] - basePairs[k]) * 1e4);

let deltaPnl = 0;
let diagGamma = 0;
let fullGamma = 0;
for (let i = 0; i < n; i += 1) {
  deltaPnl += risk.delta[i] * dqBp[i];
  diagGamma += 0.5 * risk.gamma[i * n + i] * dqBp[i] * dqBp[i];
  for (let j = 0; j < n; j += 1) {
    fullGamma += 0.5 * risk.gamma[i * n + j] * dqBp[i] * dqBp[j];
  }
}
const taylorDiag = deltaPnl + diagGamma;
const taylorFull = deltaPnl + fullGamma;

console.log(`Exact Full-Reval P&L            : ${fmtUsd(exactPnl)} USD`);
console.log(
  `1st-Order Delta Only            : ${fmtUsd(deltaPnl)} USD ` +
    `(Err ${fmtUsd(exactPnl - deltaPnl)} USD)`,
);
console.log(
  `2nd-Order (Delta + Diag Gamma)  : ${fmtUsd(taylorDiag)} USD ` +
    `(Err ${fmtUsd(exactPnl - taylorDiag)} USD)`,
);
console.log(
  `2nd-Order (Full Cross-Gamma)    : ${fmtUsd(taylorFull)} USD ` +
    `(Err ${fmtUsd(exactPnl - taylorFull)} USD)`,
);
