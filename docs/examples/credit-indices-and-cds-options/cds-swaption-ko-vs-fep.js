import { Book, Market, Quotes, Trade } from "tenorquant";

const fmtUsd = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};
const fmtSigned = (x) => `${x >= 0 ? "+" : "-"}${fmtUsd(Math.abs(x))}`;

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.042,
  "USD.SOFR.OIS:3Y": 0.0402,
  "USD.SOFR.OIS:5Y": 0.0392,
  "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.012,
  "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.015,
  "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0175,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "3Y", "5Y"],
  },
  {
    type: "cds_curve",
    credit_id: "ACME.SNRFOR.USD.XR14",
    terms: ["1Y", "3Y", "5Y"],
    running_coupon: 0.01,
    recovery_rate: 0.4,
  },
]);

function makeSwaption(tid, payer, fep) {
  return Trade.fromPayload(tid, {
    type: "cds_option",
    credit_id: "ACME.SNRFOR.USD.XR14",
    expiry_or_tenor: "6M",
    cds_maturity_or_tenor: "2031-12-20",
    notional: 10_000_000,
    strike_spread: 0.0175,
    running_coupon: 0.01,
    recovery_rate: 0.4,
    spread_volatility: 0.48,
    payer,
    front_end_protection: fep,
    long: true,
  });
}

const payerKo = makeSwaption("PAYER-KO", true, false);
const recvKo = makeSwaption("RECV-KO", false, false);
const payerFep = makeSwaption("PAYER-FEP", true, true);

const valP = payerKo.valuation(market);
const valR = recvKo.valuation(market);
const fwdSpBp = (valP.parRateOrSpread ?? 0) * 10_000;
const jtdKo =
  Book.fromTrades([payerKo]).risk(market).totalJumpToDefault ?? 0;
const jtdFep =
  Book.fromTrades([payerFep]).risk(market).totalJumpToDefault ?? 0;

console.log(
  `Forward 6Mx5Y CDS Spread : ${fwdSpBp.toFixed(2)} bps (Strike 175.00 bps)`,
);
console.log(
  `Payer Option PV : ${fmtUsd(valP.pv)} | ` +
    `Receiver Option PV : ${fmtUsd(valR.pv)} USD`,
);
console.log(
  `Immediate JTD   : Single-Name KO ${fmtSigned(jtdKo)} vs ` +
    `Index FEP ${fmtSigned(jtdFep)} USD`,
);
