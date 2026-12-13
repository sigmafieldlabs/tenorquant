import { Market, Quotes, Trade } from "tenorquant";

const fmtSign = (x) => `${x >= 0 ? "+" : ""}${x.toFixed(2)}`;
const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.0418,
  "USD.SOFR.OIS:2Y": 0.0402,
  "USD.SOFR.OIS:5Y": 0.0388,
  "USD.SOFR.OIS:10Y": 0.0398,
  "USD.SOFR.OIS:15Y": 0.0406,
  "SWAPTION:USD.SOFR.OIS:1Yx5Y": 0.0086,
  "SWAPTION:USD.SOFR.OIS:1Yx10Y": 0.0082,
  "SWAPTION:USD.SOFR.OIS:2Yx5Y": 0.0089,
  "SWAPTION:USD.SOFR.OIS:2Yx10Y": 0.0085,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y", "10Y", "15Y"],
  },
  {
    type: "swaption_atm_cube",
    convention: "USD.SOFR.OIS",
    expiries: ["1Y", "2Y"],
    swap_tenors: ["5Y", "10Y"],
    model: { type: "normal" },
  },
]);

const modes = [
  ["Physical                 ", { type: "physical" }],
  [
    "Collateralized cash (T+2)",
    { type: "collateralized_cash_price", settlement_lag_days: 2 },
  ],
  [
    "Par-yield curve     (T+2)",
    { type: "par_yield_curve", settlement_lag_days: 2 },
  ],
];
const hdr =
  "Settlement convention     |      PV (USD) | Rate DV01/bp |  Vol Vega/bp";
console.log(hdr);
console.log("-".repeat(hdr.length));

for (const [label, settlement] of modes) {
  const sw = Trade.swaption("SWPT-2Yx10Y", "USD.SOFR.OIS", "2Y", "10Y", {
    notional: 25_000_000,
    strike: 0.038,
    payer: true,
    settlement,
  });
  const rsk = sw.risk(market);
  let dv01 = 0;
  let vega = 0;
  rsk.quoteKeys.forEach((k, i) => {
    if (k.startsWith("USD.")) dv01 += rsk.delta[i];
    if (k.startsWith("SWAPTION:")) vega += rsk.delta[i];
  });
  const pvS = rsk.pv.toFixed(2).padStart(12);
  const dvS = fmtSign(dv01).padStart(11);
  const vgS = fmtSign(vega).padStart(11);
  console.log(`${label} | $${pvS} | $${dvS} | $${vgS}`);
}
