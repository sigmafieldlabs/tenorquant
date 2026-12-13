import { Market, Quotes, Trade } from "tenorquant";

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.042,
  "USD.SOFR.OIS:2Y": 0.0405,
  "USD.SOFR.OIS:3Y": 0.0398,
  "USD.SOFR.OIS:5Y": 0.0392,
  "CAP:USD.SOFR.OIS:1Y:0.04": 0.0072,
  "CAP:USD.SOFR.OIS:2Y:0.04": 0.0082,
  "CAP:USD.SOFR.OIS:3Y:0.04": 0.0088,
  "CAP:USD.SOFR.OIS:5Y:0.04": 0.0092,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "3Y", "5Y"],
  },
  {
    type: "caplet_surface",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "3Y", "5Y"],
    strike: 0.04,
    model: { type: "normal" },
  },
]);

for (const yr of [1.0, 2.0, 3.0, 5.0]) {
  const volBp = market.capletVol("USD.SOFR", yr, 0.04) * 10_000;
  console.log(
    `Stripped forward caplet normal vol @ T=${yr.toFixed(1)}Y : ` +
      `${volBp.toFixed(2)} bp/yr`,
  );
}

const cap5y = Trade.fromPayload("SOFR-CAP-5Y", {
  type: "cap_floor",
  convention: "USD.SOFR.OIS",
  tenor: "5Y",
  notional: 25_000_000,
  cap_strike: 0.04,
  long: true,
});
const risk = cap5y.risk(market);
console.log(`${risk}`);
risk.show();
