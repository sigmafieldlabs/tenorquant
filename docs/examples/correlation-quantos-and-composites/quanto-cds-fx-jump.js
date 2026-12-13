import { Market, Quotes, Trade } from "tenorquant";

const fmtSigned = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x >= 0 ? "+" : "-"}${g}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.045,
  "USD.SOFR.OIS:3Y": 0.043,
  "USD.SOFR.OIS:5Y": 0.042,
  "EUR.ESTR.OIS:1Y": 0.028,
  "EUR.ESTR.OIS:3Y": 0.0268,
  "EUR.ESTR.OIS:5Y": 0.026,
  "FX.SPOT:EURUSD": 1.08,
  "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.012,
  "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0145,
  "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0165,
});
const market = Market.calibrate(quotes, {
  stages: [
    {
      type: "rate_curve",
      convention: "USD.SOFR.OIS",
      tenors: ["1Y", "3Y", "5Y"],
    },
    {
      type: "rate_curve",
      convention: "EUR.ESTR.OIS",
      tenors: ["1Y", "3Y", "5Y"],
    },
    { type: "fx_spot", pair: "EURUSD" },
    {
      type: "cds_curve",
      credit_id: "ACME.SNRFOR.USD.XR14",
      terms: ["1Y", "3Y", "5Y"],
      running_coupon: 0.01,
      recovery_rate: 0.4,
    },
  ],
});

for (const fxJump of [-0.2, 0.0, 0.15]) {
  const qcds = Trade.fromPayload("ACME-QCDS-EUR", {
    type: "quanto_cds",
    credit_id: "ACME.SNRFOR.USD.XR14",
    settlement_currency: "EUR",
    maturity_or_tenor: "2031-12-20",
    notional_settle_ccy: 10_000_000,
    running_coupon: 0.01,
    recovery_rate: 0.4,
    fx_jump_on_default: fxJump,
    protection_buyer: true,
  });
  const val = qcds.valuation(market);
  const parBp = (val.parRateOrSpread ?? 0) * 10_000;
  const jStr = `${fxJump >= 0 ? "+" : "-"}${Math.abs(fxJump).toFixed(2)}`;
  console.log(
    `EUR Quanto CDS (fx_jump=${jStr}) : ` +
      `PV ${fmtSigned(val.pv)} EUR | Par ${parBp.toFixed(2)} bp`,
  );
}
