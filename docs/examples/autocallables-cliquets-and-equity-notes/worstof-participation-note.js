import { Market, Trade, datasets } from "tenorquant";

const fmtUsd = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const quotes = datasets.equityAndSingleStockQuotes();
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["6M", "1Y", "2Y"],
  },
  { type: "equity_spot", index: "SPX" },
  { type: "equity_spot", index: "AAPL" },
]);

function worstOfPv(corr) {
  const note = Trade.fromPayload("WORST-OF-NOTE", {
    type: "cross_asset_worst_of",
    currency: "USD",
    notional: 10_000_000,
    maturity_date: "2028-11-20",
    redemption_floor_pct: 1.0,
    upside_participation: 1.25,
    strike_ratio: 1.0,
    legs: [
      ["SPX", 5900.0, 0.18, 0.0, 0.0],
      ["AAPL", 225.0, 0.28, 0.0, 0.0],
    ],
    correlation: corr,
    mc_paths: 1024,
    mc_seed: 42,
  });
  return note.valuation(market).pv;
}

for (const rho of [0.1, 0.5, 0.85]) {
  const pv = worstOfPv(rho);
  console.log(
    `2Y Worst-Of Protected Call Note @ rho=${rho.toFixed(2)} : ` +
      `${fmtUsd(pv)} USD`,
  );
}
