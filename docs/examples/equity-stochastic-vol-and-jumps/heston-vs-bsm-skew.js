import { Market, Quotes, Trade } from "tenorquant";

const fmtUsd = (x) => {
  const [i, d] = Math.abs(x).toFixed(2).split(".");
  const s = x < 0 ? "-" : "";
  return `${s}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:6M": 0.0425,
  "USD.SOFR.OIS:1Y": 0.041,
  "USD.SOFR.OIS:2Y": 0.0395,
  "EQ.SPOT:SPX": 5900.0,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["6M", "1Y", "2Y"],
  },
  { type: "equity_spot", index: "SPX" },
]);

const obsDates = [
  "2026-12-21",
  "2027-01-20",
  "2027-02-19",
  "2027-03-19",
  "2027-04-20",
  "2027-05-20",
  "2027-06-18",
  "2027-07-20",
  "2027-08-20",
  "2027-09-20",
  "2027-10-20",
];
const stepsDsl = obsDates
  .map((d) => `    event ${d} { let w = observe("EQUITY.SPX", ${d}); }`)
  .join("\n");

const putScript =
  'payoff "SPX_10X_PUT_5200" currency USD collateral USD {\n' +
  `${stepsDsl}\n` +
  "    event 2027-11-19 {\n" +
  '        let s = observe("EQUITY.SPX", 2027-11-19);\n' +
  "        pay max(5200.0 - s, 0.0) * 1000.0 USD on 2027-11-22;\n" +
  "    }\n" +
  "}";
const callScript =
  'payoff "SPX_10X_CALL_6800" currency USD collateral USD {\n' +
  `${stepsDsl}\n` +
  "    event 2027-11-19 {\n" +
  '        let s = observe("EQUITY.SPX", 2027-11-19);\n' +
  "        pay max(s - 6800.0, 0.0) * 1000.0 USD on 2027-11-22;\n" +
  "    }\n" +
  "}";

const buildOpt = (tradeId, script, modelId, modelSpec) => {
  const tpl = {
    schema_version: 1,
    trade_id: tradeId,
    product_category: "eq_opt",
    setup: {
      schema_version: 1,
      name: "sobol_mc",
      category_assignments: {
        eq_opt: {
          model_id: modelId,
          engine: {
            engine: "monte_carlo",
            paths: 4096,
            seed: 42,
            quasi_random: true,
            antithetic: true,
            brownian_bridge: false,
          },
        },
      },
    },
    spec: { type: "payoff_dsl", script },
  };
  const mdl = { schema_version: 1, id: modelId, spec: modelSpec };
  return Trade.structured(tpl, [mdl]);
};

const bsm = {
  type: "equity_black_scholes",
  underlying: "SPX",
  currency: "USD",
  volatility: 0.2,
  dividend_plus_borrow_rate: 0.015,
};
const hes0 = {
  type: "equity_heston",
  underlying: "SPX",
  currency: "USD",
  dividend_plus_borrow_rate: 0.015,
  v0: 0.04,
  kappa: 2.0,
  theta: 0.04,
  xi: 0.4,
  rho: 0.0,
};
const hesNeg = {
  type: "equity_heston",
  underlying: "SPX",
  currency: "USD",
  dividend_plus_borrow_rate: 0.015,
  v0: 0.04,
  kappa: 2.0,
  theta: 0.04,
  xi: 0.4,
  rho: -0.75,
};

const pBsm = buildOpt("SPX-5200P-BSM", putScript, "EQ.BSM", bsm);
const pH0 = buildOpt("SPX-5200P-H0", putScript, "EQ.H0", hes0);
const pH75 = buildOpt("SPX-5200P-H75", putScript, "EQ.H75", hesNeg);
const cBsm = buildOpt("SPX-6800C-BSM", callScript, "EQ.BSM", bsm);
const cH75 = buildOpt("SPX-6800C-H75", callScript, "EQ.H75", hesNeg);

const pvPbsm = pBsm.valuation(market).pv;
const pvPh0 = pH0.valuation(market).pv;
const pvPh75 = pH75.valuation(market).pv;
const pvCbsm = cBsm.valuation(market).pv;
const pvCh75 = cH75.valuation(market).pv;

console.log(`10x 5200 Put  | BSM (20% vol)    : ${fmtUsd(pvPbsm)} USD`);
console.log(`10x 5200 Put  | Heston (rho=0)   : ${fmtUsd(pvPh0)} USD`);
console.log(`10x 5200 Put  | Heston (rho=-.75): ${fmtUsd(pvPh75)} USD`);
console.log(`10x 6800 Call | BSM (20% vol)    : ${fmtUsd(pvCbsm)} USD`);
console.log(`10x 6800 Call | Heston (rho=-.75): ${fmtUsd(pvCh75)} USD`);

const risk = pH75.risk(market);
console.log(`${risk}`);
