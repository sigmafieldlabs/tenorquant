import { Market, Quotes, Trade } from "tenorquant";

const fmtUsd = (x, signed = false) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  const s = v < 0 ? "-" : signed ? "+" : "";
  const [i, d] = Math.abs(v).toFixed(2).split(".");
  return `${s}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:6M": 0.0425,
  "USD.SOFR.OIS:1Y": 0.041,
  "CM.FWD:WTI:F27": 75.1,
  "CM.FWD:WTI:G27": 74.6,
  "CM.FWD:WTI:N27": 72.2,
  "CM.FWD:WTI:Q27": 71.7,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["6M", "1Y"],
  },
  {
    type: "commodity_forward_curve",
    index: "WTI",
    contract_months: ["F27", "G27", "N27", "Q27"],
  },
]);

const cmaJun = Trade.fromPayload("WTI-CMA-JUN27", {
  type: "average_price_swap",
  index: "WTI",
  start_date: "2027-06-01",
  end_date: "2027-06-30",
  payment_date: "2027-07-06",
  quantity: 60_000,
  fixed_price: 71.0,
  pay_fixed: true,
});
const cmaVal = cmaJun.valuation(market);
const cmaPar = (cmaVal.parRateOrSpread ?? 0).toFixed(4);

const apoFresh = Trade.fromPayload("APO-DEC26-FRESH", {
  type: "average_price_option",
  index: "WTI",
  start_date: "2026-12-01",
  end_date: "2026-12-31",
  payment_date: "2027-01-06",
  quantity: 50_000,
  strike: 75.0,
  call: true,
  volatility: 0.32,
  past_fixing_count: 0,
  past_running_sum: 0.0,
  long: true,
});
const apoSeasHi = Trade.fromPayload("APO-NOV26-SEAS-HI", {
  type: "average_price_option",
  index: "WTI",
  start_date: "2026-11-02",
  end_date: "2026-11-30",
  payment_date: "2026-12-04",
  quantity: 50_000,
  strike: 75.0,
  call: true,
  volatility: 0.32,
  past_fixing_count: 14,
  past_running_sum: 1071.0,
  long: true,
});
const apoSeasLo = Trade.fromPayload("APO-NOV26-SEAS-LO", {
  type: "average_price_option",
  index: "WTI",
  start_date: "2026-11-02",
  end_date: "2026-11-30",
  payment_date: "2026-12-04",
  quantity: 50_000,
  strike: 75.0,
  call: true,
  volatility: 0.32,
  past_fixing_count: 14,
  past_running_sum: 1029.0,
  long: true,
});

const pvFresh = apoFresh.valuation(market).pv;
const pvHi = apoSeasHi.valuation(market).pv;
const pvLo = apoSeasLo.valuation(market).pv;

console.log(
  `Jun-27 WTI CMA Swap : Fair avg ${cmaPar} | ` +
    `PV ${fmtUsd(cmaVal.pv, true)} USD`,
);
console.log(
  `Unseasoned Dec APO  : PV ${fmtUsd(pvFresh)} USD (0 fixings in)`,
);
console.log(
  `Seasoned Nov APO    : High avg (76.50) ${fmtUsd(pvHi)} vs ` +
    `Low avg (73.50) ${fmtUsd(pvLo)} USD`,
);
const risk = cmaJun.risk(market);
console.log(`${risk}`);
risk.show();
