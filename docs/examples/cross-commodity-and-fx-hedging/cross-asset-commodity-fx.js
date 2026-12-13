import { Market, Quotes, Trade } from "tenorquant";

const fmtEur = (x, signed = false) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  const s = v < 0 ? "-" : signed ? "+" : "";
  const [i, d] = Math.abs(v).toFixed(2).split(".");
  return `${s}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:6M": 0.0425,
  "USD.SOFR.OIS:1Y": 0.041,
  "USD.SOFR.OIS:2Y": 0.0395,
  "EUR.ESTR.OIS:6M": 0.0245,
  "EUR.ESTR.OIS:1Y": 0.0235,
  "EUR.ESTR.OIS:2Y": 0.023,
  "FX.SPOT:EURUSD": 1.085,
  "CM.FWD:WTI:Z27": 70.2,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["6M", "1Y", "2Y"],
  },
  {
    type: "rate_curve",
    convention: "EUR.ESTR.OIS",
    tenors: ["6M", "1Y", "2Y"],
  },
  { type: "fx_spot", pair: "EURUSD" },
  {
    type: "commodity_forward_curve",
    index: "WTI",
    contract_months: ["Z27"],
  },
]);

const buildNote = (tradeId, corr, quantoCorr) =>
  Trade.fromPayload(tradeId, {
    type: "cross_asset_worst_of",
    currency: "EUR",
    notional: 10_000_000,
    maturity_date: "2027-11-22",
    redemption_floor_pct: 1.0,
    upside_participation: 1.5,
    strike_ratio: 1.0,
    legs: [
      ["CM:WTI:Z27", 70.2, 0.3, 0.08, quantoCorr],
      ["FX:EURUSD", 1.085, 0.08, 0.0, 0.0],
    ],
    correlation: corr,
    mc_paths: 1024,
    mc_seed: 42,
  });

const noteNeg = buildNote("WORSTOF-NEG-35", -0.35, 0.0);
const notePosNoQ = buildNote("WORSTOF-POS-NOQ", 0.35, 0.0);
const notePosQuanto = buildNote("WORSTOF-POS-QUANTO", 0.35, -0.35);

const pvNeg = noteNeg.valuation(market).pv;
const pvNoq = notePosNoQ.valuation(market).pv;
const pvQto = notePosQuanto.valuation(market).pv;

console.log(
  `Worst-Of EUR Note (rho = -0.35, no quanto) : ${fmtEur(pvNeg)} EUR`,
);
console.log(
  `Worst-Of EUR Note (rho = +0.35, no quanto) : ${fmtEur(pvNoq)} EUR`,
);
console.log(
  `Worst-Of EUR Note (rho = +0.35, quanto)    : ${fmtEur(pvQto)} EUR ` +
    `(Quanto ${fmtEur(pvQto - pvNoq, true)} EUR)`,
);
const risk = notePosQuanto.risk(market);
console.log(`${risk}`);
