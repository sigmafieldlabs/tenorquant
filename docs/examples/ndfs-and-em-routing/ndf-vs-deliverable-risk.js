import { Market, Quotes, Trade } from "tenorquant";

const fmtSigned = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x >= 0 ? "+" : "-"}${g}.${d}`;
};

const csvQuotes = [
  "instrument,value",
  "USD.SOFR.OIS:1M,0.0445",
  "USD.SOFR.OIS:3M,0.0440",
  "ZERO:BRL.NDF.IMPL:1M,0.1110",
  "ZERO:BRL.NDF.IMPL:3M,0.1120",
  "FX.SPOT:USDBRL,5.8000",
  "FIXING:PTAX.USDBRL:2026-11-20,6.0500",
].join("\n");
const quotes = Quotes.fromCsv("2026-11-20", csvQuotes);
const market = Market.calibrate(quotes, {
  allowProvisional: true,
  stages: [
    {
      type: "rate_curve",
      convention: "USD.SOFR.OIS",
      tenors: ["1M", "3M"],
    },
    {
      type: "direct_rate_curve",
      curve_id: "BRL.NDF.IMPL",
      currency: "BRL",
      is_discount_default: true,
      input_kind: "zero_rate",
      compounding: "continuous",
      pillars: ["1M", "3M"],
    },
    { type: "fx_spot", pair: "USDBRL" },
  ],
});

const fixedToday = Trade.fromPayload("NDF-FIXED-TODAY", {
  type: "fx_ndf",
  pair: "USDBRL",
  fixing_index: "PTAX.USDBRL",
  settlement_or_tenor: "2026-11-24",
  base_notional: 10_000_000,
  fixed_forward: 5.8,
  long_base: true,
});
const valFix = fixedToday.valuation(market);
const riskFix = fixedToday.risk(market);
const idx = riskFix.quoteKeys.indexOf("FX.SPOT:USDBRL");
const spotD = idx >= 0 ? riskFix.delta[idx] : 0;
const dStr = `${spotD >= 0 ? "+" : ""}${spotD.toFixed(2)}`;

console.log(
  `Fixed PTAX=6.0500 NDF (K=5.8000) : PV ${fmtSigned(valFix.pv)} ` +
    `${valFix.currency}`,
);
console.log(`Post-fixing USDBRL spot delta    : ${dStr} USD/bp`);
