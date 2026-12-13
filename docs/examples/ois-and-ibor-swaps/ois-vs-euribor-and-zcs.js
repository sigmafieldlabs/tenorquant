import { Market, Quotes, Trade } from "tenorquant";

const fmtSigned = (x) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  return `${v >= 0 ? "+" : ""}${v.toFixed(2)}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "EUR.ESTR.OIS:1Y": 0.0245,
  "EUR.ESTR.OIS:2Y": 0.0235,
  "EUR.ESTR.OIS:5Y": 0.023,
  "EUR.ESTR.OIS:10Y": 0.0242,
  "EUR.EURIBOR.6M.IRS:1Y": 0.0265,
  "EUR.EURIBOR.6M.IRS:2Y": 0.0256,
  "EUR.EURIBOR.6M.IRS:5Y": 0.0254,
  "EUR.EURIBOR.6M.IRS:10Y": 0.0268,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "EUR.ESTR.OIS",
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
  {
    type: "ibor_curve",
    convention: "EUR.EURIBOR.6M.IRS",
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
]);

const ois = Trade.ois("ESTR-5Y", "EUR.ESTR.OIS", "5Y", {
  notional: 20_000_000,
  fixedRate: 0.022,
  payFixed: true,
});
const oisVal = ois.valuation(market);

const irs = Trade.fromPayload("EURIBOR6M-5Y", {
  type: "ibor_swap",
  convention: "EUR.EURIBOR.6M.IRS",
  tenor: "5Y",
  notional: 20_000_000,
  fixed_or_spread: 0.0244,
  pay_first: true,
});
const irsVal = irs.valuation(market);

const basis = Trade.fromPayload("EUR-6M-ESTR-BASIS-5Y", {
  type: "ibor_swap",
  convention: "EUR.EURIBOR.6M.IRS",
  second_convention: "EUR.ESTR.OIS",
  tenor: "5Y",
  notional: 20_000_000,
  pay_first: false,
});
const basisSp = (basis.valuation(market).parRateOrSpread ?? 0) * 10_000;

const zcs = Trade.fromPayload("EUR-ZCS-5Y", {
  type: "zero_coupon_swap",
  currency: "EUR",
  tenor_or_maturity: "5Y",
  notional: 20_000_000,
  day_count: "act_365_f",
  pay_fixed: true,
});
const zcsPar = ((zcs.valuation(market).parRateOrSpread ?? 0) * 100).toFixed(4);

const oisPar = ((oisVal.parRateOrSpread ?? 0) * 100).toFixed(4);
const irsPar = ((irsVal.parRateOrSpread ?? 0) * 100).toFixed(4);
console.log(
  `5Y ESTR OIS (2.20% K)    : PV ${fmtSigned(oisVal.pv)} EUR | Par ${oisPar}%`,
);
console.log(
  `5Y 6M-Euribor (2.44% K)  : PV ${fmtSigned(irsVal.pv)} EUR | Par ${irsPar}%`,
);
console.log(`5Y Euribor/ESTR Basis    : Par spread ${fmtSigned(basisSp)} bps`);
console.log(`5Y EUR Zero-Coupon Swap  : Par rate   ${zcsPar}%`);
console.log(`${irs.risk(market)}`);
