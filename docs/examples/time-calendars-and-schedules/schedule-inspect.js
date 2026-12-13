import { inspectScheduleReport } from "tenorquant";

const report = inspectScheduleReport({
  effective_date: "2026-11-24",
  termination_date: "2029-11-24",
  frequency: "semi_annual",
  calendar: "US.SETTLEMENT",
  business_day_convention: "modified_following",
  notional: 10_000_000,
  coupon_rate: 0.04,
});
console.log(`${report}`);
report.show();
