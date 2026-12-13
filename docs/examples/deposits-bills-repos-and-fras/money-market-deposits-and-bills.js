import { Market, Quotes, Trade } from "tenorquant";

const fmtUsd = (x, signed = false) => {
  const s = x < 0 ? "-" : signed ? "+" : "";
  const [i, d] = Math.abs(x).toFixed(2).split(".");
  return `${s}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:3M": 0.0435,
  "USD.SOFR.OIS:6M": 0.0422,
  "USD.SOFR.OIS:1Y": 0.0405,
  "USD.SOFR.OIS:2Y": 0.039,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["3M", "6M", "1Y", "2Y"],
  },
]);

const dep = Trade.fromPayload("DEP-3M", {
  type: "deposit",
  convention: "USD.SOFR.OIS",
  tenor: "3M",
  notional: 10_000_000,
  rate: 0.045,
});
const depVal = dep.valuation(market);
const depPar = ((depVal.parRateOrSpread ?? 0) * 100).toFixed(4);

const bill = Trade.fromPayload("TBILL-91D", {
  type: "bill",
  currency: "USD",
  settlement_date: "2026-11-20",
  maturity_date: "2027-02-19",
  notional: 10_000_000,
  day_count: "act_360",
});
const billVal = bill.valuation(market);
const cleanPx = billVal.pv / 100_000;
const tau = 91 / 360;
const discYld = (((100 - cleanPx) / (100 * tau)) * 100).toFixed(4);
const mmYld = (((100 - cleanPx) / (cleanPx * tau)) * 100).toFixed(4);
const bey = ((billVal.parRateOrSpread ?? 0) * 100).toFixed(4);

const repo = Trade.fromPayload("REPO-3M-SPEC", {
  type: "bond_repo",
  currency: "USD",
  bond_issue_date: "2025-11-15",
  bond_maturity_date: "2030-11-15",
  bond_coupon_rate: 0.04,
  bond_frequency: "semi_annual",
  bond_day_count: "act_act_icma",
  notional: 10_000_000,
  start_date: "2026-11-20",
  end_date: "2027-02-19",
  repo_rate: 0.0395,
  haircut: 0.02,
  repo_day_count: "act_360",
  reverse_repo: true,
});
const repoVal = repo.valuation(market);
const gcPar = ((repoVal.parRateOrSpread ?? 0) * 100).toFixed(4);

console.log(
  `3M Deposit   : PV ${fmtUsd(depVal.pv)} USD | Par ${depPar}%`,
);
console.log(
  `91D T-Bill   : Price ${cleanPx.toFixed(4)} | Disc ${discYld}% | ` +
    `MM ${mmYld}% | BEY ${bey}%`,
);
console.log(
  `Special Repo : PV ${fmtUsd(repoVal.pv, true)} USD | ` +
    `GC break-even ${gcPar}%`,
);
