import { Market, Quotes, Trade } from "tenorquant";

const fmtSigned = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x >= 0 ? "+" : "-"}${g}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:3M": 0.044,
  "USD.SOFR.OIS:6M": 0.043,
  "USD.SOFR.OIS:1Y": 0.0418,
  "ZERO:BRL.NDF.IMPL:3M": 0.112,
  "ZERO:BRL.NDF.IMPL:6M": 0.1145,
  "ZERO:BRL.NDF.IMPL:1Y": 0.117,
  "FX.SPOT:USDBRL": 5.8,
});
const market = Market.calibrate(quotes, {
  allowProvisional: true,
  stages: [
    {
      type: "rate_curve",
      convention: "USD.SOFR.OIS",
      tenors: ["3M", "6M", "1Y"],
    },
    {
      type: "direct_rate_curve",
      curve_id: "BRL.NDF.IMPL",
      currency: "BRL",
      is_discount_default: true,
      input_kind: "zero_rate",
      compounding: "continuous",
      pillars: ["3M", "6M", "1Y"],
    },
    { type: "fx_spot", pair: "USDBRL" },
  ],
});

const ndf6m = Trade.fromPayload("USDBRL-NDF-6M", {
  type: "fx_ndf",
  pair: "USDBRL",
  settlement_or_tenor: "6M",
  base_notional: 10_000_000,
  fixed_forward: 5.95,
  long_base: true,
});
const val = ndf6m.valuation(market);
const parNdf = val.parRateOrSpread ?? 0;

console.log(
  `6M USDBRL NDF (K=5.9500) : PV ${fmtSigned(val.pv)} ${val.currency} | ` +
    `Par NDF ${parNdf.toFixed(4)}`,
);
const risk = ndf6m.risk(market);
console.log(`${risk}`);
risk.show();
