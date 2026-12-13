import { Trade, datasets } from "tenorquant";

const fmtSigned = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x >= 0 ? "+" : "-"}${g}.${d}`;
};

const quotes = datasets.g10CrossCurrencyNextQuotes();
const market = datasets.calibrateG10Market(quotes);

const constXcs = Trade.rfrXcs(
  "GBPUSD-CONST-5Y",
  "GBP.SONIA.OIS",
  "USD.SOFR.OIS",
  "5Y",
  {
    baseNotional: 10_000_000,
    initialFxRate: 1.22,
    baseSpread: -0.0012,
    payBase: false,
    tradeDate: "2026-11-18",
  },
);
const mtmXcs = Trade.fromPayload("GBPUSD-MTM-5Y", {
  type: "mtm_cross_currency_swap",
  base_ois_convention: "GBP.SONIA.OIS",
  quote_ois_convention: "USD.SOFR.OIS",
  tenor: "5Y",
  base_notional: 10_000_000,
  base_spread: -0.0012,
  pay_base: false,
  clearing_profile: "INTERDEALER.RFR.XCS.2D",
  trade_date: "2026-11-18",
});

const pvC = constXcs.valuation(market).pv;
const pvM = mtmXcs.valuation(market).pv;

console.log(
  `Seasoned Const-Notional XCS (FX0=1.2200) PV : ${fmtSigned(pvC)} USD`,
);
console.log(
  `Principal-Resetting MTM XCS              PV : ${fmtSigned(pvM)} USD`,
);
const risk = constXcs.risk(market);
console.log(`${risk}`);
risk.show();
