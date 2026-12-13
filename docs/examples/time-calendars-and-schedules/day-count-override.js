import { Market, Trade, datasets } from "tenorquant";

const quotes = datasets.usdRatesQuotes();
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
]);

const stdSwap = Trade.ois("SOFR-STD-ACT360", "USD.SOFR.OIS", "5Y", {
  notional: 10_000_000,
});
const corpSwap = Trade.fromPayload(
  "SOFR-CORP-30E360",
  {
    type: "ois",
    convention: "USD.SOFR.OIS",
    tenor: "5Y",
    notional: 10_000_000,
    pay_fixed: true,
  },
  {
    conventionOverrides: {
      fixed_frequency: "semi_annual",
      fixed_day_count: "thirty_e360",
    },
  },
);

const parStd = (stdSwap.valuation(market).parRateOrSpread ?? 0) * 100;
const parCorp = (corpSwap.valuation(market).parRateOrSpread ?? 0) * 100;
const diffBps = (parCorp - parStd) * 100;
const sign = diffBps >= 0 ? "+" : "";

console.log(`Standard Annual ACT/360 Par : ${parStd.toFixed(4)}%`);
console.log(`Custom Semi 30E/360 Par     : ${parCorp.toFixed(4)}%`);
console.log(`Day-count & freq basis      : ${sign}${diffBps.toFixed(2)} bp`);
