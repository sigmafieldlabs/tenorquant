import { Market, Trade, datasets } from "tenorquant";

const fmtSigned = (x) => {
  const v = Math.abs(x) < 1e-9 ? 0 : x;
  return `${v >= 0 ? "+" : ""}${v.toFixed(2)}`;
};

const quotes = datasets.usdRatesQuotes();
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
]);

const cand7y = Trade.fromPayload("TYH7-CTD-7Y", {
  type: "bond_future",
  currency: "USD",
  delivery_date: "2027-03-31",
  futures_price: 110.25,
  contracts: 50,
  contract_notional: 100_000,
  bond_issue_date: "2026-05-15",
  bond_maturity_date: "2033-11-15",
  bond_coupon_rate: 0.0375,
  conversion_factor: 0.8732,
  long: true,
});
const cand10y = Trade.fromPayload("TYH7-ALT-10Y", {
  type: "bond_future",
  currency: "USD",
  delivery_date: "2027-03-31",
  futures_price: 110.25,
  contracts: 50,
  contract_notional: 100_000,
  bond_issue_date: "2026-05-15",
  bond_maturity_date: "2036-05-15",
  bond_coupon_rate: 0.045,
  conversion_factor: 0.8965,
  long: true,
});

const v7y = cand7y.valuation(market);
const v10y = cand10y.valuation(market);
const imp7y = (v7y.parRateOrSpread ?? 0).toFixed(4);
const imp10y = (v10y.parRateOrSpread ?? 0).toFixed(4);

console.log(
  `7Y 3.75% (CF 0.8732)  : Converted clean ${imp7y} | ` +
    `Fut PV ${fmtSigned(v7y.pv)} USD`,
);
console.log(
  `10Y 4.50% (CF 0.8965) : Converted clean ${imp10y} | ` +
    `Fut PV ${fmtSigned(v10y.pv)} USD`,
);
const risk = cand7y.risk(market);
console.log(`${risk}`);
risk.show();
