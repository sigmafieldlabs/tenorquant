import { comparePricingEnginesReport } from "tenorquant";

const hestonReport = comparePricingEnginesReport({
  model: "heston",
  spot: 100.0,
  strike: 95.0,
  maturity: 1.0,
  rate: 0.042,
  dividend_yield: 0.015,
  volatility: 0.22,
  kappa: 2.0,
  theta: 0.0484,
  xi: 0.42,
  rho: -0.7,
  call: false,
});
console.log(`${hestonReport}`);
hestonReport.show();
