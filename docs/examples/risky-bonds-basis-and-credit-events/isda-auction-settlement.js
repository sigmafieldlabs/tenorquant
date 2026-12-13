import { analyzeCreditEventReport } from "tenorquant";

const report = analyzeCreditEventReport({
  credit_id: "ACME.SNRFOR.USD.XR14",
  event_id: "ISDA-DC-2027-014",
  effective_date: "2026-11-20",
  maturity_date: "2031-12-20",
  determination_date: "2027-05-05",
  settlement_date: "2027-05-12",
  notional: 10_000_000,
  coupon: 0.01,
  auction_recovery: 0.365,
  protection_buyer: true,
});
console.log(`${report}`);
report.show();
