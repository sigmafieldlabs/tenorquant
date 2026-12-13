import { Market, Quotes, Trade } from "tenorquant";

const fmtUsdSigned = (x) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  const s = v < 0 ? "-" : "+";
  const [i, d] = Math.abs(v).toFixed(2).split(".");
  return `${s}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:6M": 0.0425,
  "USD.SOFR.OIS:1Y": 0.041,
  "USD.SOFR.OIS:2Y": 0.0395,
  "CM.FWD:WTI:H27": 74.2,
  "CM.FWD:WTI:M27": 72.6,
  "CM.FWD:WTI:U27": 71.3,
  "CM.FWD:WTI:Z27": 70.2,
});
const market = Market.calibrate(quotes, [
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
]);

const otcFwd = Trade.fromPayload("WTI-OTC-Z27", {
  type: "commodity_forward",
  index: "WTI",
  contract_month: "Z27",
  quantity: 50_000,
  strike: 68.5,
  long: true,
});
const nymexFut = Trade.fromPayload("NYMEX-CL-Z27", {
  type: "commodity_forward",
  index: "WTI",
  contract_month: "Z27",
  contract_id: "NYMEX.CL.FUT",
  quantity: 50,
  strike: 68.5,
  long: true,
});

const vOtc = otcFwd.valuation(market);
const vFut = nymexFut.valuation(market);
const fairZ27 = (vOtc.parRateOrSpread ?? 0).toFixed(2);

console.log(
  `OTC WTI Z27 (50k bbl)      : Fair ${fairZ27} | ` +
    `Discounted PV ${fmtUsdSigned(vOtc.pv)} USD`,
);
console.log(
  `NYMEX CL Z27 (50x1k bbl)   : Fair ${fairZ27} | ` +
    `Margined MTM  ${fmtUsdSigned(vFut.pv)} USD`,
);
const risk = otcFwd.risk(market);
console.log(`${risk}`);
risk.show();
