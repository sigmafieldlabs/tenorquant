import { Market, Quotes, Trade } from "tenorquant";

const fmtUsd = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:6M": 0.0432,
  "EUR.ESTR.OIS:6M": 0.0246,
  "FX.SPOT:EURUSD": 1.085,
  "FXOPT:EURUSD:6M:ATM": 0.0805,
  "FXOPT:EURUSD:6M:25RR": -0.012,
  "FXOPT:EURUSD:6M:25BF": 0.003,
});
const market = Market.calibrate(quotes, [
  { type: "rate_curve", convention: "USD.SOFR.OIS", tenors: ["6M"] },
  { type: "rate_curve", convention: "EUR.ESTR.OIS", tenors: ["6M"] },
  { type: "fx_spot", pair: "EURUSD" },
  { type: "fx_vol_surface", pair: "EURUSD", expiries: ["6M"] },
]);

const digAnalytic = Trade.fromPayload("DIG-ANALYTIC", {
  type: "fx_digital",
  pair: "EURUSD",
  expiry_or_tenor: "6M",
  strike: 1.06,
  payout: 1_000_000,
  call: false,
  cash_or_nothing: true,
});
const digSpread = Trade.fromPayload("DIG-SPREAD-50PIP", {
  type: "fx_digital",
  pair: "EURUSD",
  expiry_or_tenor: "6M",
  strike: 1.06,
  payout: 1_000_000,
  call: false,
  cash_or_nothing: true,
  call_spread_width: 0.005,
});

const pvAn = digAnalytic.valuation(market).pv;
const pvSp = digSpread.valuation(market).pv;
const skewAdj = pvSp - pvAn;
const skSign = skewAdj >= 0 ? "+" : "";

function rrVega(t) {
  const r = t.risk(market);
  const idx = r.quoteKeys.indexOf("FXOPT:EURUSD:6M:25RR");
  const v = idx >= 0 ? r.delta[idx] : 0;
  return `${v >= 0 ? "+" : ""}${v.toFixed(2)}`;
}

console.log(`Flat-Strike Analytic Digital Put : ${fmtUsd(pvAn)} USD`);
console.log(`50-pip Put-Spread Digital Put    : ${fmtUsd(pvSp)} USD`);
console.log(
  `Digital skew adjustment (-dVol/dK): ${skSign}${fmtUsd(skewAdj)} USD`,
);
console.log(
  `25RR Risk-Reversal Vega : Analytic ${rrVega(digAnalytic)} vs ` +
    `Spread ${rrVega(digSpread)} USD/bp`,
);
