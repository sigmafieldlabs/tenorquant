import { Market, Quotes, Trade } from "tenorquant";

const quotes = Quotes.fromPairs("2026-12-15", {
  "USD.SOFR.OIS:1Y": 0.04,
  "USD.SOFR.OIS:2Y": 0.04,
  "USD.SOFR.OIS:5Y": 0.04,
  "GBP.SONIA.OIS:1Y": 0.04,
  "GBP.SONIA.OIS:2Y": 0.04,
  "GBP.SONIA.OIS:5Y": 0.04,
  "JPY.TONA.OIS:1Y": 0.0085,
  "JPY.TONA.OIS:2Y": 0.0095,
  "JPY.TONA.OIS:5Y": 0.011,
  "CHF.SARON.OIS:1Y": 0.012,
  "CHF.SARON.OIS:2Y": 0.0125,
  "CHF.SARON.OIS:5Y": 0.0135,
  "SEK.SIOR.OIS:1Y": 0.025,
  "SEK.SIOR.OIS:2Y": 0.0245,
  "SEK.SIOR.OIS:5Y": 0.024,
});

const tenors = ["1Y", "2Y", "5Y"];
const convs = [
  "USD.SOFR.OIS",
  "GBP.SONIA.OIS",
  "JPY.TONA.OIS",
  "CHF.SARON.OIS",
  "SEK.SIOR.OIS",
];
const stages = convs.map((c) => ({
  type: "rate_curve",
  convention: c,
  tenors,
}));
const market = Market.calibrate(quotes, {
  allowProvisional: true,
  stages,
});

const zUsd = (market.zeroRate("USD", "2031-12-15") * 100).toFixed(4);
const zGbp = (market.zeroRate("GBP", "2031-12-15") * 100).toFixed(4);
const zJpy = (market.zeroRate("JPY", "2031-12-15") * 100).toFixed(4);

const chfLch = Trade.ois("CHF-LCH-2D", "CHF.SARON.OIS", "5Y", {
  notional: 10_000_000,
  fixedRate: 0.012,
  clearingProfile: "LCH.CHF.SARON.OIS",
});
const chfEux = Trade.ois("CHF-EUX-0D", "CHF.SARON.OIS", "5Y", {
  notional: 10_000_000,
  fixedRate: 0.012,
  clearingProfile: "EUREX.CHF.SARON.OIS.0D",
});
const pvLch = chfLch.valuation(market).pv;
const pvEux = chfEux.valuation(market).pv;
const sLch = `${pvLch >= 0 ? "+" : ""}${pvLch.toFixed(2)}`;
const sEux = `${pvEux >= 0 ? "+" : ""}${pvEux.toFixed(2)}`;

console.log(`Calibrated curves : ${market.curveIds().join(",")}`);
console.log(`5Y zero @ 4% par  : USD=${zUsd}% | GBP=${zGbp}% | JPY=${zJpy}%`);
console.log(`CHF 5Y CCP lag    : LCH(2D)=${sLch} CHF | Eurex(0D)=${sEux} CHF`);
