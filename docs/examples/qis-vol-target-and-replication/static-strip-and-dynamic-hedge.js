import { analyzeQisAndHedgingReport } from "tenorquant";

const staticRep = analyzeQisAndHedgingReport({
  mode: "static_replication",
  spot: 100.0,
});
console.log(`${staticRep}`);

const dynHedge = analyzeQisAndHedgingReport({
  mode: "dynamic_hedge",
  spot: 100.0,
  world_vol: 0.24,
  hedger_vol: 0.2,
  rebalance_steps: 52,
  half_spread_bps: 5.0,
});
console.log(`${dynHedge}`);
dynHedge.show();
