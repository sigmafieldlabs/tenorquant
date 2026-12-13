import { Book, Market, Quotes, Trade } from "tenorquant";

const fmtSigned = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x >= 0 ? "+" : "-"}${g}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.042,
  "USD.SOFR.OIS:3Y": 0.0402,
  "USD.SOFR.OIS:5Y": 0.0392,
  "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.018,
  "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.024,
  "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0285,
});

for (const [rec, tierLbl] of [
  [0.4, "Senior 40% R"],
  [0.2, "Subord 20% R"],
]) {
  const mkt = Market.calibrate(quotes, [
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
      recovery_rate: rec,
    },
  ]);
  const cds = Trade.cds("ACME-5Y", "ACME.SNRFOR.USD.XR14", "2031-12-20", {
    notional: 10_000_000,
    coupon: 0.01,
    recoveryRate: rec,
    protectionBuyer: true,
  });
  const q5 =
    mkt.survivalProbability("ACME.SNRFOR.USD.XR14", "2031-12-20") * 100;
  const bkRisk = Book.fromTrades([cds]).risk(mkt, "USD");
  const jtd = bkRisk.totalJumpToDefault ?? 0;
  console.log(
    `${tierLbl} | 5Y Surv ${q5.toFixed(2)}% | ` +
      `Upfront ${fmtSigned(bkRisk.pv)} | JTD ${fmtSigned(jtd)} USD`,
  );
}
