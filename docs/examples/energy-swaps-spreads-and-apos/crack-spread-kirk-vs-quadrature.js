import { Market, Quotes, Trade } from "tenorquant";

const fmtUsd = (x) => {
  const [i, d] = Math.abs(x).toFixed(2).split(".");
  return `${x < 0 ? "-" : ""}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:6M": 0.0425,
  "USD.SOFR.OIS:1Y": 0.041,
  "CM.FWD:RBOB:M27": 90.6,
  "CM.FWD:RBOB:Z27": 84.2,
  "CM.FWD:WTI:M27": 72.6,
  "CM.FWD:WTI:Z27": 70.2,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["6M", "1Y"],
  },
  {
    type: "commodity_forward_curve",
    index: "RBOB",
    contract_months: ["M27", "Z27"],
  },
  {
    type: "commodity_forward_curve",
    index: "WTI",
    contract_months: ["M27", "Z27"],
  },
]);

const makeCrack = (tid, corr, exact) =>
  Trade.fromPayload(tid, {
    type: "commodity_spread_option",
    leg1_index: "RBOB",
    leg1_month: "M27",
    leg1_vol: 0.34,
    leg2_index: "WTI",
    leg2_month: "M27",
    leg2_vol: 0.3,
    expiry_date: "2027-05-25",
    quantity: 100_000,
    strike: 18.0,
    correlation: corr,
    call: true,
    use_exact_quadrature: exact,
    long: true,
  });

const k88 = makeCrack("CRACK-KIRK-88", 0.88, false);
const q88 = makeCrack("CRACK-QUAD-88", 0.88, true);
const k40 = makeCrack("CRACK-KIRK-40", 0.4, false);
const q40 = makeCrack("CRACK-QUAD-40", 0.4, true);

const vk88 = k88.valuation(market);
const vq88 = q88.valuation(market);
const vk40 = k40.valuation(market);
const vq40 = q40.valuation(market);
const fwdSp = (vq88.parRateOrSpread ?? 0).toFixed(2);

console.log(
  `M27 RBOB-WTI Crack (fwd ${fwdSp}, rho=0.88) : ` +
    `Kirk ${fmtUsd(vk88.pv)} | Exact GH ${fmtUsd(vq88.pv)} USD`,
);
console.log(
  `M27 RBOB-WTI Crack (fwd ${fwdSp}, rho=0.40) : ` +
    `Kirk ${fmtUsd(vk40.pv)} | Exact GH ${fmtUsd(vq40.pv)} USD`,
);
console.log(`${q88.risk(market)}`);
