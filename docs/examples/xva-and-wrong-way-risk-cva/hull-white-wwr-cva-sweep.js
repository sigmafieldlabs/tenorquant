import { computeWwrCva } from "tenorquant";

const exposures = [
  [1.8, 2.6, 3.2],
  [0.2, 0.4, 0.5],
  [2.9, 3.8, 4.5],
  [0.1, 0.1, 0.2],
];

const cases = [
  ["Right-Way Risk (b = -0.30)", -0.3],
  ["Independent CVA (b = +0.00)", 0.0],
  ["Moderate WWR    (b = +0.35)", 0.35],
  ["Severe WWR      (b = +0.70)", 0.7],
];

for (const [label, bSlope] of cases) {
  const res = computeWwrCva({
    times: [1.0, 2.0, 3.0],
    exposures,
    discount_factors: [0.96, 0.92, 0.88],
    market_survival_probabilities: [0.98, 0.96, 0.94],
    lgd: 0.6,
    wwr_slope_b: bSlope,
  });
  const q3 = res.model_survival_probabilities[2] * 100.0;
  console.log(
    `${label} -> CVA ${res.cva.toFixed(4)}M USD | 3Y Surv ${q3.toFixed(2)}%`,
  );
}
