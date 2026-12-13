import { analyzeSabrSmileReport } from "tenorquant";

const report = analyzeSabrSmileReport({
  forward: 0.039,
  expiry: 1.0,
  alpha: 0.043,
  beta: 0.5,
  rho: -0.35,
  nu: 0.4,
  shift: 0.02,
  discount_factor: 0.96,
  notional: 10_000_000,
  strikes: [0.029, 0.034, 0.039, 0.044, 0.049],
});
console.log(`${report}`);
report.show();
