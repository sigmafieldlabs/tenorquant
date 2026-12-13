import { Market, Quotes } from "tenorquant";

const fmtSigned2 = (x) => `${x >= 0 ? "+" : ""}${x.toFixed(2)}`;

const season = [
  1.18, 1.14, 1.0, 0.88, 0.86, 0.92,
  0.98, 1.0, 0.93, 0.91, 1.04, 1.16,
];
const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:6M": 0.0425,
  "USD.SOFR.OIS:1Y": 0.041,
  "USD.SOFR.OIS:2Y": 0.0395,
  "CM.FWD:WTI:H27": 74.2,
  "CM.FWD:WTI:M27": 72.6,
  "CM.FWD:WTI:U27": 71.3,
  "CM.FWD:WTI:Z27": 70.2,
  "CM.FWD:HENRY_HUB:H27": 3.45,
  "CM.FWD:HENRY_HUB:M27": 2.95,
  "CM.FWD:HENRY_HUB:U27": 3.05,
  "CM.FWD:HENRY_HUB:Z27": 3.85,
});
const mktSeas = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["6M", "1Y", "2Y"],
  },
  {
    type: "commodity_forward_curve",
    index: "WTI",
    contract_months: ["H27", "M27", "U27", "Z27"],
  },
  {
    type: "commodity_forward_curve",
    index: "HENRY_HUB",
    contract_months: ["H27", "M27", "U27", "Z27"],
    seasonality: season,
  },
]);
const mktFlat = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["6M", "1Y", "2Y"],
  },
  {
    type: "commodity_forward_curve",
    index: "HENRY_HUB",
    contract_months: ["H27", "M27", "U27", "Z27"],
  },
]);

const wtiH27 = mktSeas.commodityForward("WTI", "H27");
const wtiK27 = mktSeas.commodityForward("WTI", "K27");
const wtiZ27 = mktSeas.commodityForward("WTI", "Z27");

const ngJ27S = mktSeas.commodityForward("HENRY_HUB", "J27");
const ngJ27F = mktFlat.commodityForward("HENRY_HUB", "J27");
const ngX27S = mktSeas.commodityForward("HENRY_HUB", "X27");
const ngX27F = mktFlat.commodityForward("HENRY_HUB", "X27");

console.log(
  `WTI Backwardation  : H27 ${wtiH27.toFixed(2)} | ` +
    `K27 ${wtiK27.toFixed(2)} | Z27 ${wtiZ27.toFixed(2)} USD/bbl ` +
    `(H27-Z27 ${fmtSigned2(wtiH27 - wtiZ27)})`,
);
console.log(
  `Henry Hub Apr J27  : Seasonal ${ngJ27S.toFixed(4)} vs ` +
    `Unseasonal ${ngJ27F.toFixed(4)} USD/MMBtu`,
);
console.log(
  `Henry Hub Nov X27  : Seasonal ${ngX27S.toFixed(4)} vs ` +
    `Unseasonal ${ngX27F.toFixed(4)} USD/MMBtu`,
);
