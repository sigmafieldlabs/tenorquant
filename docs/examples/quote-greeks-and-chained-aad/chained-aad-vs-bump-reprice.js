import { Market, Quotes, Trade } from "tenorquant";

const fmtSigned = (x, width) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  const s = `${v < 0 ? "-" : "+"}${Math.abs(v).toFixed(2)}`;
  return s.padStart(width);
};

const basePairs = {
  "USD.SOFR.OIS:1Y": 0.0418,
  "USD.SOFR.OIS:2Y": 0.0402,
  "USD.SOFR.OIS:5Y": 0.0388,
  "EUR.ESTR.OIS:1Y": 0.0238,
  "EUR.ESTR.OIS:2Y": 0.0228,
  "EUR.ESTR.OIS:5Y": 0.0224,
  "FX.SPOT:EURUSD": 1.085,
  "EURUSD.XCS:1Y": -0.0012,
  "EURUSD.XCS:2Y": -0.0015,
  "EURUSD.XCS:5Y": -0.0018,
};
const stages = [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y"],
  },
  {
    type: "rate_curve",
    convention: "EUR.ESTR.OIS",
    tenors: ["1Y", "2Y", "5Y"],
  },
  { type: "fx_spot", pair: "EURUSD" },
  {
    type: "xcs_curve",
    base_ois_convention: "EUR.ESTR.OIS",
    quote_ois_convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y"],
  },
];

const market = Market.calibrate(
  Quotes.fromPairs("2026-11-20", basePairs),
  stages,
);
const xcs = Trade.rfrXcs(
  "EURUSD-XCS-3Y",
  "EUR.ESTR.OIS",
  "USD.SOFR.OIS",
  "3Y",
  {
    baseNotional: 25_000_000,
    baseSpread: 0.001,
    initialFxRate: 1.085,
    payBase: true,
  },
);
const risk = xcs.risk(market);
const aadMap = Object.fromEntries(
  risk.quoteKeys.map((k, idx) => [k, risk.delta[idx]]),
);

const checkKeys = [
  "USD.SOFR.OIS:2Y",
  "USD.SOFR.OIS:5Y",
  "EUR.ESTR.OIS:2Y",
  "EUR.ESTR.OIS:5Y",
  "EURUSD.XCS:2Y",
  "EURUSD.XCS:5Y",
];
const h = 0.5e-4;
for (const key of checkKeys) {
  const up = { ...basePairs, [key]: basePairs[key] + h };
  const dn = { ...basePairs, [key]: basePairs[key] - h };
  const mUp = Market.calibrate(Quotes.fromPairs("2026-11-20", up), stages);
  const mDn = Market.calibrate(Quotes.fromPairs("2026-11-20", dn), stages);
  const fd1bp =
    ((xcs.valuation(mUp).pv - xcs.valuation(mDn).pv) / (2.0 * h)) * 1e-4;
  const aad1bp = aadMap[key];
  const diff = Math.abs(aad1bp - fd1bp).toFixed(4);
  console.log(
    `${key.padEnd(16)} | AAD ${fmtSigned(aad1bp, 8)} | ` +
      `Central FD ${fmtSigned(fd1bp, 8)} | Diff ${diff} USD`,
  );
}

console.log(`${risk}`);
risk.show();
