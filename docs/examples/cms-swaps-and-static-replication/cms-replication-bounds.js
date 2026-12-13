import { Market, Quotes, Trade } from "tenorquant";

function buildMarket(volBp) {
  const v = volBp / 10_000;
  const q = Quotes.fromPairs("2026-11-20", {
    "USD.SOFR.OIS:1Y": 0.04,
    "USD.SOFR.OIS:2Y": 0.04,
    "USD.SOFR.OIS:5Y": 0.04,
    "USD.SOFR.OIS:10Y": 0.04,
    "USD.SOFR.OIS:15Y": 0.04,
    "SWAPTION:USD.SOFR.OIS:1Yx10Y": v,
    "SWAPTION:USD.SOFR.OIS:2Yx10Y": v,
    "SWAPTION:USD.SOFR.OIS:5Yx10Y": v,
  });
  return Market.calibrate(q, [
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
}

const mktLow = buildMarket(45);
const mktHigh = buildMarket(110);

const cmsStd = Trade.fromPayload("CMS-STD", {
  type: "cms_swap",
  convention: "USD.SOFR.OIS",
  swap_tenor: "5Y",
  cms_swap_tenor: "10Y",
  notional: 10_000_000,
  pay_cms: false,
  replication: {
    lower_strike: -0.02,
    upper_strike: 0.2,
    quadrature_intervals: 120,
  },
});
const cmsTight = Trade.fromPayload("CMS-TIGHT", {
  type: "cms_swap",
  convention: "USD.SOFR.OIS",
  swap_tenor: "5Y",
  cms_swap_tenor: "10Y",
  notional: 10_000_000,
  pay_cms: false,
  replication: {
    lower_strike: 0.02,
    upper_strike: 0.06,
    quadrature_intervals: 40,
  },
});

const parLow = (cmsStd.valuation(mktLow).parRateOrSpread ?? 0) * 100;
const parHigh = (cmsStd.valuation(mktHigh).parRateOrSpread ?? 0) * 100;
const parTight = (cmsTight.valuation(mktHigh).parRateOrSpread ?? 0) * 100;
const truncBp = (parTight - parHigh) * 100;
const tSign = truncBp >= 0 ? "+" : "";

console.log(`Flat 4.00% curve | CMS par @  45bp vol : ${parLow.toFixed(4)}%`);
console.log(`Flat 4.00% curve | CMS par @ 110bp vol : ${parHigh.toFixed(4)}%`);
console.log(
  `Truncated [2%, 6%] wing par @ 110bp    : ${parTight.toFixed(4)}% ` +
    `(${tSign}${truncBp.toFixed(2)} bp)`,
);
