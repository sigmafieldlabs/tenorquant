import { Market, Quotes, Trade } from "tenorquant";

const basePairs = {
  "ZERO:USD.SCRATCH:1Y": 0.042,
  "ZERO:USD.SCRATCH:2Y": 0.041,
  "ZERO:USD.SCRATCH:5Y": 0.04,
  "ZERO:USD.SCRATCH:10Y": 0.0415,
  "HAZARD:ACME.SNRFOR.USD.XR14:1Y": 0.012,
  "HAZARD:ACME.SNRFOR.USD.XR14:3Y": 0.014,
  "HAZARD:ACME.SNRFOR.USD.XR14:5Y": 0.0165,
};
const stages = [
  {
    type: "direct_rate_curve",
    curve_id: "USD.SCRATCH",
    currency: "USD",
    is_discount_default: true,
    input_kind: "zero_rate",
    compounding: "continuous",
    day_count: "act_365_f",
    interpolation: "linear_zero_rate",
    pillars: ["1Y", "2Y", "5Y", "10Y"],
  },
  {
    type: "direct_credit_curve",
    credit_id: "ACME.SNRFOR.USD.XR14",
    input_kind: "hazard_rate",
    recovery_rate: 0.4,
    interpolation: "log_linear",
    pillars: ["1Y", "3Y", "5Y"],
  },
];
const market = Market.calibrate(
  Quotes.fromPairs("2026-12-15", basePairs),
  stages,
);

const swap = Trade.ois("SCRATCH-OIS-5Y", "USD.SOFR.OIS", "5Y", {
  notional: 10_000_000,
  fixedRate: 0.039,
  payFixed: true,
});
const sRisk = swap.risk(market);
const iZ5 = sRisk.quoteKeys.indexOf("ZERO:USD.SCRATCH:5Y");
const aad5y = sRisk.delta[iZ5];

const bumped = { ...basePairs };
bumped["ZERO:USD.SCRATCH:5Y"] += 1e-4;
const mBump = Market.calibrate(Quotes.fromPairs("2026-12-15", bumped), stages);
const fd5y = swap.valuation(mBump).pv - sRisk.pv;

const cds = Trade.cds("SCRATCH-CDS-5Y", "ACME.SNRFOR.USD.XR14", "5Y", {
  notional: 10_000_000,
  coupon: 0.01,
});
const cRisk = cds.risk(market);
const iH5 = cRisk.quoteKeys.indexOf("HAZARD:ACME.SNRFOR.USD.XR14:5Y");
const haz5y = cRisk.delta[iH5];
const fmt = (x) => `${x >= 0 ? "+" : ""}${x.toFixed(2)}`;

console.log(
  `Direct OIS 5Y : PV ${fmt(sRisk.pv)} USD` +
    ` | AAD 5Y=${fmt(aad5y)} vs FD=${fmt(fd5y)}`,
);
console.log(
  `Direct CDS 5Y : PV ${fmt(cRisk.pv)} USD` +
    ` | 5Y Hazard Delta=${fmt(haz5y)} USD/bp`,
);
