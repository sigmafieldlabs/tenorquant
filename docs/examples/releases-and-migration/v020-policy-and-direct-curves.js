import { Market, Quotes, Trade } from "tenorquant";

const fmtUsd = (x) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  const s = v < 0 ? "-" : "+";
  const [i, d] = Math.abs(v).toFixed(2).split(".");
  return `${s}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "ZERO:USD.DIRECT:1Y": 0.042,
  "ZERO:USD.DIRECT:2Y": 0.041,
  "ZERO:USD.DIRECT:5Y": 0.04,
  "HAZARD:ACME.SNRFOR.USD.XR14:1Y": 0.011,
  "HAZARD:ACME.SNRFOR.USD.XR14:3Y": 0.0135,
  "HAZARD:ACME.SNRFOR.USD.XR14:5Y": 0.016,
});
const market = Market.calibrate(quotes, [
  {
    type: "direct_rate_curve",
    curve_id: "USD.DIRECT",
    currency: "USD",
    is_discount_default: true,
    input_kind: "zero_rate",
    compounding: "continuous",
    interpolation: "linear_zero_rate",
    pillars: ["1Y", "2Y", "5Y"],
  },
  {
    type: "direct_credit_curve",
    credit_id: "ACME.SNRFOR.USD.XR14",
    input_kind: "hazard_rate",
    recovery_rate: 0.4,
    pillars: ["1Y", "3Y", "5Y"],
  },
]);

const oisCsa = Trade.ois("USD-OIS-5Y", "USD.SOFR.OIS", "5Y", {
  notional: 10_000_000,
  fixedRate: 0.0365,
  payFixed: true,
});
const oisFunded = oisCsa.withPolicy({
  curve_framework: "default",
  funding_mode: "discount_on_funding",
  funding_spread: 0.008,
});

const pvCsa = oisCsa.valuation(market).pv;
const pvFnd = oisFunded.valuation(market).pv;
console.log(`CSA-discounted 5Y OIS PV     : ${fmtUsd(pvCsa)} USD`);
console.log(`Treasury-funded (+80bp) PV   : ${fmtUsd(pvFnd)} USD`);
console.log(`Implied +80bp funding cost   : ${fmtUsd(pvCsa - pvFnd)} USD`);

const risk = oisFunded.risk(market);
console.log(`${risk}`);
risk.show();
