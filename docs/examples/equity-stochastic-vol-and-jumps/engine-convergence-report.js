import { comparePricingEnginesReport } from "tenorquant";

const bsmRep = comparePricingEnginesReport({
  model: "black_scholes",
  spot: 5900.0,
  strike: 5300.0,
  maturity: 1.0,
  rate: 0.041,
  dividend_yield: 0.015,
  volatility: 0.2,
  call: false,
});
console.log(`${bsmRep}`);
bsmRep.show();

const hestonRep = comparePricingEnginesReport({
  model: "heston",
  spot: 5900.0,
  strike: 5300.0,
  maturity: 1.0,
  rate: 0.041,
  dividend_yield: 0.015,
  volatility: 0.2,
  call: false,
  kappa: 2.0,
  theta: 0.04,
  xi: 0.35,
  rho: -0.75,
});
console.log(`${hestonRep}`);

const mertonRep = comparePricingEnginesReport({
  model: "merton_jump",
  spot: 5900.0,
  strike: 5300.0,
  maturity: 0.25,
  rate: 0.0435,
  dividend_yield: 0.015,
  volatility: 0.16,
  call: false,
  jump_intensity: 0.8,
  jump_mean: -0.08,
  jump_std: 0.12,
});
console.log(`${mertonRep}`);
