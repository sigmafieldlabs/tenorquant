import { Market, Quotes, Trade } from "tenorquant";

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.042,
  "USD.SOFR.OIS:2Y": 0.0405,
  "USD.SOFR.OIS:5Y": 0.0392,
  "USD.SOFR.OIS:10Y": 0.04,
  "USD.SOFR.OIS:15Y": 0.041,
  "SWAPTION:USD.SOFR.OIS:1Yx10Y": 0.0085,
  "SWAPTION:USD.SOFR.OIS:2Yx10Y": 0.0088,
  "SWAPTION:USD.SOFR.OIS:5Yx10Y": 0.009,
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
    expiries: ["1Y", "2Y", "5Y"],
    swap_tenors: ["10Y"],
    model: { type: "normal" },
  },
]);

const ois5y = Trade.ois("SOFR-5Y", "USD.SOFR.OIS", "5Y", {
  notional: 10_000_000,
});
const oisPar = (ois5y.valuation(market).parRateOrSpread ?? 0) * 100;

const cmsParTrade = Trade.fromPayload("CMS-5Y-10Y-PAR", {
  type: "cms_swap",
  convention: "USD.SOFR.OIS",
  swap_tenor: "5Y",
  cms_swap_tenor: "10Y",
  notional: 10_000_000,
  pay_cms: false,
});
const cmsPar = (cmsParTrade.valuation(market).parRateOrSpread ?? 0) * 100;

const cmsItm = Trade.fromPayload("CMS-5Y-10Y-REC", {
  type: "cms_swap",
  convention: "USD.SOFR.OIS",
  swap_tenor: "5Y",
  cms_swap_tenor: "10Y",
  notional: 10_000_000,
  fixed_rate: 0.0392,
  pay_cms: false,
});
const risk = cmsItm.risk(market);
const wedgeBp = (cmsPar - oisPar) * 100;
const wSign = wedgeBp >= 0 ? "+" : "";

console.log(`5Y SOFR OIS par rate         : ${oisPar.toFixed(4)}%`);
console.log(
  `5Y Swap receiving 10Y CMS    : ${cmsPar.toFixed(4)}% (par fixed rate)`,
);
console.log(
  `10Y CMS vs 5Y OIS pickup     : ${wSign}${wedgeBp.toFixed(2)} bp`,
);
console.log(`${risk}`);
risk.show();
