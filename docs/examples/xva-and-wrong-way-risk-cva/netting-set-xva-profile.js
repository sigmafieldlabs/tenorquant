import { Book, Market, Trade, analyzeXvaReport, datasets } from "tenorquant";

const quotes = datasets.usdRatesQuotes();
const market = Market.calibrate(quotes, {
  stages: [
    {
      type: "rate_curve",
      convention: "USD.SOFR.OIS",
      tenors: ["1Y", "2Y", "5Y", "10Y"],
    },
  ],
});
const long5y = Trade.fromPayload("FIXED-LEG-5Y", {
  type: "fixed_bond",
  currency: "USD",
  issue_date: "2026-11-20",
  maturity_date: "2031-11-20",
  coupon_rate: 0.0435,
  notional: 10_000_000.0,
  frequency: "semi_annual",
  day_count: "act_act_icma",
});
const short2y = Trade.fromPayload(
  "OFFSET-LEG-2Y",
  {
    type: "fixed_bond",
    currency: "USD",
    issue_date: "2026-11-20",
    maturity_date: "2028-11-20",
    coupon_rate: 0.041,
    notional: 10_000_000.0,
    frequency: "semi_annual",
    day_count: "act_act_icma",
  },
  { quantity: -1.0 },
);
const book = Book.fromTrades([long5y, short2y]);

const xvaReport = analyzeXvaReport(
  book,
  market,
  {
    cpty_hazard_rate: 0.018,
    cpty_recovery: 0.4,
    own_hazard_rate: 0.0085,
    own_recovery: 0.4,
    borrowing_spread: 0.0065,
    lending_spread: 0.003,
    wwr_sensitivity_b: 0.0000001,
    paths: 256,
  },
  "USD",
);
console.log(`${xvaReport}`);
xvaReport.show();
