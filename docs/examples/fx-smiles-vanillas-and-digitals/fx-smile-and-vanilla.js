import { Market, Quotes, Trade } from "tenorquant";

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:6M": 0.0432,
  "USD.SOFR.OIS:1Y": 0.0418,
  "EUR.ESTR.OIS:6M": 0.0246,
  "EUR.ESTR.OIS:1Y": 0.0238,
  "FX.SPOT:EURUSD": 1.085,
  "FXOPT:EURUSD:6M:ATM": 0.0805,
  "FXOPT:EURUSD:6M:25RR": -0.008,
  "FXOPT:EURUSD:6M:25BF": 0.0026,
  "FXOPT:EURUSD:1Y:ATM": 0.0845,
  "FXOPT:EURUSD:1Y:25RR": -0.0095,
  "FXOPT:EURUSD:1Y:25BF": 0.0032,
});
const market = Market.calibrate(quotes, [
  { type: "rate_curve", convention: "USD.SOFR.OIS", tenors: ["6M", "1Y"] },
  { type: "rate_curve", convention: "EUR.ESTR.OIS", tenors: ["6M", "1Y"] },
  { type: "fx_spot", pair: "EURUSD" },
  { type: "fx_vol_surface", pair: "EURUSD", expiries: ["6M", "1Y"] },
]);

for (const k of [1.04, 1.085, 1.14]) {
  const vol = market.fxVol("EURUSD", "2027-05-20", k) * 100;
  console.log(
    `6M EURUSD Implied Vol @ K=${k.toFixed(4)} : ${vol.toFixed(3)}%`,
  );
}

const call6m = Trade.fxOption("EURUSD-CALL-6M", "EURUSD", "6M", {
  strike: 1.1,
  baseNotional: 10_000_000,
  call: true,
});
const risk = call6m.risk(market);
console.log(`${risk}`);
risk.show();
