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

const parAsw = Trade.fromPayload("ASW-PAR-9650", {
  type: "bond_asset_swap",
  currency: "USD",
  issue_date: "2026-11-20",
  maturity_date: "2031-11-20",
  coupon_rate: 0.035,
  notional: 10_000_000,
  bond_clean_price: 96.5,
  float_convention: "USD.SOFR.OIS",
  market_value_mode: false,
});
const mvAsw = Trade.fromPayload("ASW-MV-9650", {
  type: "bond_asset_swap",
  currency: "USD",
  issue_date: "2026-11-20",
  maturity_date: "2031-11-20",
  coupon_rate: 0.035,
  notional: 10_000_000,
  bond_clean_price: 96.5,
  float_convention: "USD.SOFR.OIS",
  market_value_mode: true,
});
const offAsw = Trade.fromPayload("ASW-PAR-25BP", {
  type: "bond_asset_swap",
  currency: "USD",
  issue_date: "2026-11-20",
  maturity_date: "2031-11-20",
  coupon_rate: 0.035,
  notional: 10_000_000,
  bond_clean_price: 96.5,
  spread: 0.0025,
  float_convention: "USD.SOFR.OIS",
  market_value_mode: false,
});

const sPar = (parAsw.valuation(market).parRateOrSpread ?? 0) * 10_000;
const sMv = (mvAsw.valuation(market).parRateOrSpread ?? 0) * 10_000;
const ratio = sMv / sPar;

console.log(
  `Par-Par ASW (96.50 clean)      : Fair spread ${fmtSigned(sPar)} bps`,
);
console.log(
  `Market-Value ASW (96.50 clean) : Fair spread ${fmtSigned(sMv)} bps`,
);
console.log(
  `Spread ratio (MV / Par-Par)    : ${ratio.toFixed(4)} ` +
    `(100 / 96.50 = ${(100 / 96.5).toFixed(4)})`,
);
const risk = offAsw.risk(market);
console.log(`${risk}`);
risk.show();
