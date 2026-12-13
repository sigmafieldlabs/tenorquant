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
  "USD.SOFR.OIS:2Y": 0.0395,
  "CM.FWD:WTI:H27": 74.2,
  "CM.FWD:WTI:M27": 72.6,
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
    contract_months: ["H27", "M27", "Z27"],
  },
]);

const zcc = Trade.fromPayload("WTI-ZCC-Z27", {
  type: "commodity_collar",
  index: "WTI",
  contract_month: "Z27",
  quantity: 100_000,
  put_strike: 64.0,
  vol_put: 0.34,
  vol_call: 0.28,
  producer_hedge: true,
});
const seagull = Trade.fromPayload("WTI-3WAY-Z27", {
  type: "commodity_collar",
  index: "WTI",
  contract_month: "Z27",
  quantity: 100_000,
  put_strike: 64.0,
  call_strike: 80.0,
  sub_put_strike: 52.0,
  vol_put: 0.34,
  vol_call: 0.28,
  vol_sub_put: 0.38,
  producer_hedge: true,
});
const cln = Trade.structured({
  schema_version: 1,
  trade_id: "WTI-CLN-Z27",
  product_category: "commodity_cln",
  setup: {
    schema_version: 1,
    name: "cln_analytic",
    category_assignments: {
      commodity_cln: {
        model_id: "BLACK76",
        engine: { engine: "closed_form" },
      },
    },
  },
  spec: {
    type: "commodity_linked_note",
    index: "WTI",
    currency: "USD",
    contract_month: { year: 2027, month: 12 },
    maturity_date: "2027-11-22",
    notional: 10_000_000,
    redemption_floor_pct: 1.0,
    participation: 1.1,
    reference_price: 70.2,
    call_strike_pct: 1.0,
    cap_strike_pct: 1.25,
    volatility: 0.29,
  },
});

const zccVal = zcc.valuation(market);
const zccCap = (zccVal.parRateOrSpread ?? 0).toFixed(2);
const sgPv = seagull.valuation(market).pv;
const clnPv = cln.valuation(market).pv;

console.log(
  `2-Way Zero-Cost Collar (64P)   : Solved cap ${zccCap} | ` +
    `PV ${fmtUsd(zccVal.pv, true)} USD`,
);
console.log(
  `3-Way Seagull (52P/64P/80C)    : Ceiling 80.00 | ` +
    `PV ${fmtUsd(sgPv, true)} USD`,
);
console.log(
  `100%-Protected WTI Bull CLN    : PV ${fmtUsd(clnPv)} USD ` +
    `(${(clnPv / 100_000).toFixed(2)}% of par)`,
);
const risk = cln.risk(market);
console.log(`${risk}`);
risk.show();
