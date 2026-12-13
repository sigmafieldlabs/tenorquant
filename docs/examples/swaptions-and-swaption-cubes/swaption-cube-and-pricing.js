import { Market, Quotes, Trade } from "tenorquant";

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

const phys = { type: "physical" };
const atmPay = Trade.swaption("SWPT-1Yx5Y-ATM-P", "USD.SOFR.OIS", "1Y", "5Y", {
  notional: 10_000_000,
  payer: true,
  settlement: phys,
});
const atmRec = Trade.swaption("SWPT-1Yx5Y-ATM-R", "USD.SOFR.OIS", "1Y", "5Y", {
  notional: 10_000_000,
  payer: false,
  settlement: phys,
});
const otmPay = Trade.swaption("SWPT-1Yx5Y-410-P", "USD.SOFR.OIS", "1Y", "5Y", {
  notional: 10_000_000,
  strike: 0.041,
  payer: true,
  settlement: phys,
});
const interp = Trade.swaption("SWPT-18Mx7Y-ATM", "USD.SOFR.OIS", "18M", "7Y", {
  notional: 10_000_000,
  payer: true,
  settlement: phys,
});

const vPay = atmPay.valuation(market);
const vRec = atmRec.valuation(market);
const vOtm = otmPay.valuation(market);
const vInt = interp.valuation(market);
const f1x5 = ((vPay.parRateOrSpread ?? 0) * 100).toFixed(4);
const fInt = vInt.parRateOrSpread ?? 0;
const volInt = (
  market.swaptionVol("USD.SOFR.OIS", 1.5, 7.0, fInt, fInt) * 1e4
).toFixed(2);

console.log(
  `1Yx5Y fwd par : ${f1x5}% | ATM Payer : $${vPay.pv.toFixed(2)}` +
    ` | ATM Rec : $${vRec.pv.toFixed(2)}`,
);
console.log(
  `1Yx5Y 4.10% P : $${vOtm.pv.toFixed(2)} | 18Mx7Y ATM :` +
    ` $${vInt.pv.toFixed(2)} (${volInt} bp)`,
);
const risk = otmPay.risk(market);
console.log(`${risk}`);
risk.show();
