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
  "EQ.SPOT:AAPL": 225.0,
  "EQ.FWD:AAPL:6M": 229.2,
  "EQ.FWD:AAPL:1Y": 233.5,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["6M", "1Y", "2Y"],
  },
  { type: "equity_spot", index: "AAPL" },
  {
    type: "equity_dividend_curve",
    index: "AAPL",
    tenors: ["6M", "1Y"],
  },
]);

const divOverrides = {
  discrete_dividends: [
    { ex_date: "2027-02-12", amount: 2.5 },
    { ex_date: "2027-05-14", amount: 2.5 },
    { ex_date: "2027-08-13", amount: 2.5 },
    { ex_date: "2027-11-12", amount: 2.5 },
  ],
};

const buildAmerican = (tradeId, strike, isCall, useTree) =>
  Trade.fromPayload(
    tradeId,
    {
      type: "american_stock_option",
      underlying: "AAPL",
      expiry_or_tenor: "2027-11-19",
      strike,
      call: isCall,
      contracts: 10.0,
      multiplier: 100.0,
      flat_volatility: 0.28,
      use_tree: useTree,
      tree_steps: 200,
      pde_grid: [220, 160],
      long: true,
    },
    { conventionOverrides: divOverrides },
  );

const putTree = buildAmerican("AAPL-260P-TREE", 260.0, false, true);
const putPde = buildAmerican("AAPL-260P-PDE", 260.0, false, false);
const callTree = buildAmerican("AAPL-200C-TREE", 200.0, true, true);
const callPde = buildAmerican("AAPL-200C-PDE", 200.0, true, false);

const pvPt = putTree.valuation(market).pv;
const pvPp = putPde.valuation(market).pv;
const pvCt = callTree.valuation(market).pv;
const pvCp = callPde.valuation(market).pv;

console.log(`10x AAPL 260 Amer Put  (Tree) : ${fmtUsd(pvPt)} USD`);
console.log(
  `10x AAPL 260 Amer Put  (PDE)  : ${fmtUsd(pvPp)} USD ` +
    `(Diff ${fmtUsd(pvPt - pvPp, true)} USD)`,
);
console.log(`10x AAPL 200 Amer Call (Tree) : ${fmtUsd(pvCt)} USD`);
console.log(
  `10x AAPL 200 Amer Call (PDE)  : ${fmtUsd(pvCp)} USD ` +
    `(Diff ${fmtUsd(pvCt - pvCp, true)} USD)`,
);
