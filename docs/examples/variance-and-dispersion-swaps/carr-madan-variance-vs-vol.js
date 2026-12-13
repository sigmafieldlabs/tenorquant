import { Market, Quotes, Trade } from "tenorquant";

const fmtSigned = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x >= 0 ? "+" : "-"}${g}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:6M": 0.0425,
  "USD.SOFR.OIS:1Y": 0.041,
  "USD.SOFR.OIS:2Y": 0.0395,
  "EQ.SPOT:SPX": 5900.0,
  "EQ.FWD:SPX:6M": 5982.0,
  "EQ.FWD:SPX:1Y": 6060.0,
  "EQOPT:CBOE.SPX.OPT:Z27:5000": 0.228,
  "EQOPT:CBOE.SPX.OPT:Z27:5500": 0.204,
  "EQOPT:CBOE.SPX.OPT:Z27:5900": 0.186,
  "EQOPT:CBOE.SPX.OPT:Z27:6300": 0.174,
  "EQOPT:CBOE.SPX.OPT:Z27:6800": 0.167,
});
const market = Market.calibrate(quotes, {
  stages: [
    {
      type: "rate_curve",
      convention: "USD.SOFR.OIS",
      tenors: ["6M", "1Y", "2Y"],
    },
    { type: "equity_spot", index: "SPX" },
    { type: "equity_dividend_curve", index: "SPX", tenors: ["6M", "1Y"] },
    {
      type: "equity_ssvi_surface",
      contract_id: "CBOE.SPX.OPT",
      expiries: ["Z27"],
      strikes: [5000.0, 5500.0, 5900.0, 6300.0, 6800.0],
    },
  ],
});

const varSwap = Trade.fromPayload("SPX-VAR-Z27", {
  type: "variance_swap",
  underlying: "SPX",
  surface_contract_id: "CBOE.SPX.OPT",
  expiry_or_month: "Z27",
  strike_vol: 0.195,
  vega_notional: 100_000,
  is_volatility_swap: false,
  total_days: 252,
  long_variance: true,
});
const volSwap = Trade.fromPayload("SPX-VOL-Z27", {
  type: "variance_swap",
  underlying: "SPX",
  surface_contract_id: "CBOE.SPX.OPT",
  expiry_or_month: "Z27",
  strike_vol: 0.195,
  vega_notional: 100_000,
  is_volatility_swap: true,
  vol_of_vol: 0.35,
  total_days: 252,
  long_variance: true,
});

const valVar = varSwap.valuation(market);
const valVol = volSwap.valuation(market);
const fairVarVol = (valVar.parRateOrSpread ?? 0) * 100;
const fairVolStrike = (valVol.parRateOrSpread ?? 0) * 100;
const atmVol = market.equityVol("CBOE.SPX.OPT", "2027-12-17", 5900.0) * 100;

console.log(`SPX Z27 ATM Implied Vol (K=5900)    : ${atmVol.toFixed(3)}%`);
console.log(
  `Fair Variance Swap Strike (K_var)   : ${fairVarVol.toFixed(3)}% | ` +
    `PV ${fmtSigned(valVar.pv)} USD`,
);
console.log(
  `Fair Volatility Swap Strike (K_vol) : ${fairVolStrike.toFixed(3)}% | ` +
    `PV ${fmtSigned(valVol.pv)} USD`,
);
const risk = varSwap.risk(market);
console.log(`${risk}`);
risk.show();
