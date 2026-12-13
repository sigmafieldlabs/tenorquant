import { datasets } from "tenorquant";

const fmt = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const book = datasets.sampleBook();
const pnlDays = Array.from({ length: 60 }, (_, i) =>
  i % 15 !== 0 ? i * 310.0 - 3800.0 : -18500.0 - i * 120.0,
);
const n = pnlDays.length;
const meanPnl = pnlDays.reduce((a, b) => a + b, 0) / n;
const varPnl =
  pnlDays.reduce((acc, x) => acc + (x - meanPnl) ** 2, 0) / (n - 1);

const hist95 = book.historicalVar(new Float64Array(pnlDays), 0.95);
const hist99 = book.historicalVar(new Float64Array(pnlDays), 0.99);
const para99 = book.parametricVar(meanPnl, varPnl, 0.99);

console.log(
  `Empirical 95% Historical VaR : ${fmt(hist95.var)} | ` +
    `ES ${fmt(hist95.expectedShortfall)} USD`,
);
console.log(
  `Empirical 99% Historical VaR : ${fmt(hist99.var)} | ` +
    `ES ${fmt(hist99.expectedShortfall)} USD`,
);
console.log(
  `Gaussian  99% Parametric VaR : ${fmt(para99.var)} | ` +
    `ES ${fmt(para99.expectedShortfall)} USD`,
);
