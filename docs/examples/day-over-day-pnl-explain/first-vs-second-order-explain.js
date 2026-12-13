import { datasets } from "tenorquant";

const fmtSigned = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x >= 0 ? "+" : "-"}${g}.${d}`;
};

const mkt0 = datasets.calibrateDeskMarket(datasets.deskQuotes());
const mkt1 = datasets.calibrateDeskMarket(datasets.deskNextQuotes());
const book = datasets.deskBook();

const ex1 = book.explain(mkt0, mkt1, {
  reportingCurrency: "USD",
  secondOrder: false,
});
const ex2 = book.explain(mkt0, mkt1, {
  reportingCurrency: "USD",
  secondOrder: true,
});

console.log(
  `Total EOD P&L : ${fmtSigned(ex2.totalPnl)} | ` +
    `Carry & Roll : ${fmtSigned(ex2.carry)} USD`,
);
console.log(
  `1st-Order Unexplained Residual : ${fmtSigned(ex1.unexplained)} USD`,
);
console.log(
  `2nd-Order Unexplained Residual : ${fmtSigned(ex2.unexplained)} USD`,
);
console.log(`${ex2}`);
ex2.show();
