import { Market, Quotes, Trade } from "tenorquant";

const quotes = Quotes.fromPairs("2026-12-15", {
  "USD.SOFR.OIS:1Y": 0.042,
  "USD.SOFR.OIS:2Y": 0.041,
  "USD.SOFR.OIS:5Y": 0.0405,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y"],
  },
]);

const bullet = Trade.ois("CORP-5Y", "USD.SOFR.OIS", "5Y", {
  notional: 10_000_000,
  fixedRate: 0.035,
  payFixed: true,
});
const amort = bullet.withPolicy(
  {},
  {
    fixed_frequency: "quarterly",
    fixed_day_count: "thirty360_bond_basis",
    rfr_method: "averaging",
    lookback_days: 2,
    lockout_days: 2,
    notional_profile: {
      mode: "linear_amortizing",
      final_notional: 2_000_000,
    },
  },
);

const bRisk = bullet.risk(market);
const aRisk = amort.risk(market);
const bDv01 = bRisk.delta.reduce((acc, v) => acc + v, 0);
const aDv01 = aRisk.delta.reduce((acc, v) => acc + v, 0);
const fmt = (x) => `${x >= 0 ? "+" : ""}${x.toFixed(2)}`;

console.log(
  `Bullet 10M     : PV ${fmt(bRisk.pv)} USD | DV01 ${fmt(bDv01)} USD/bp`,
);
console.log(
  `Amort 10M->2M  : PV ${fmt(aRisk.pv)} USD | DV01 ${fmt(aDv01)} USD/bp`,
);
console.log(`${aRisk}`);
aRisk.show();
