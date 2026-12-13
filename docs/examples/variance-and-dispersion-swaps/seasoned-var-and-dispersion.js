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

const seasonedVar = Trade.fromPayload("SPX-VAR-SEASONED", {
  type: "variance_swap",
  underlying: "SPX",
  surface_contract_id: "CBOE.SPX.OPT",
  expiry_or_month: "Z27",
  strike_vol: 0.195,
  vega_notional: 100_000,
  realised_variance: 0.0625,
  elapsed_days: 126,
  total_days: 252,
  long_variance: true,
});
const dispersion = Trade.fromPayload("SPX-DISPERSION-Z27", {
  type: "dispersion_swap",
  index_underlying: "SPX",
  index_surface_id: "CBOE.SPX.OPT",
  expiry_or_month: "Z27",
  index_strike_vol: 0.205,
  constituents: [
    ["AAPL", 0.35, 0.275, 0.285],
    ["MSFT", 0.35, 0.255, 0.265],
    ["NVDA", 0.3, 0.42, 0.435],
  ],
  vega_notional: 100_000,
  long_dispersion: true,
});

const pvSeas = seasonedVar.valuation(market).pv;
const valDisp = dispersion.valuation(market);
const implCorr = (valDisp.parRateOrSpread ?? 0) * 100;

console.log(
  `Mid-Life Seasoned Var Swap (25% real) : ${fmtSigned(pvSeas)} USD`,
);
console.log(
  `Long Dispersion Package PV            : ${fmtSigned(valDisp.pv)} USD | ` +
    `Implied Corr ${implCorr.toFixed(1)}%`,
);
