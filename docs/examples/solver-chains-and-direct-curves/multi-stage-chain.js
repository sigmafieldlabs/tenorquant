import { Market, Quotes } from "tenorquant";

const quotes = Quotes.fromPairs("2026-12-12", {
  "USD.SOFR.OIS:1Y": 0.043,
  "USD.SOFR.OIS:2Y": 0.0415,
  "USD.SOFR.OIS:5Y": 0.0405,
  "EUR.ESTR.OIS:1Y": 0.022,
  "EUR.ESTR.OIS:2Y": 0.0215,
  "EUR.ESTR.OIS:5Y": 0.0225,
  "EUR.EURIBOR.6M.IRS:1Y": 0.0248,
  "EUR.EURIBOR.6M.IRS:2Y": 0.0246,
  "EUR.EURIBOR.6M.IRS:5Y": 0.026,
  "FX.SPOT:EURUSD": 1.065,
  "EURUSD.XCS:1Y": -0.0018,
  "EURUSD.XCS:2Y": -0.002,
  "EURUSD.XCS:5Y": -0.0024,
  "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0065,
  "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0082,
  "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0098,
  "SWAPTION:USD.SOFR.OIS:1Yx2Y": 0.0092,
  "SWAPTION:USD.SOFR.OIS:1Yx5Y": 0.0085,
});

const tenors = ["1Y", "2Y", "5Y"];
const market = Market.calibrate(quotes, [
  {
    type: "cds_curve",
    credit_id: "ACME.SNRFOR.USD.XR14",
    terms: ["1Y", "3Y", "5Y"],
    running_coupon: 0.01,
    recovery_rate: 0.4,
  },
  {
    type: "xcs_curve",
    base_ois_convention: "EUR.ESTR.OIS",
    quote_ois_convention: "USD.SOFR.OIS",
    tenors,
  },
  {
    type: "swaption_atm_cube",
    convention: "USD.SOFR.OIS",
    expiries: ["1Y"],
    swap_tenors: ["2Y", "5Y"],
    model: { type: "normal" },
  },
  { type: "ibor_curve", convention: "EUR.EURIBOR.6M.IRS", tenors },
  { type: "fx_spot", pair: "EURUSD" },
  { type: "rate_curve", convention: "USD.SOFR.OIS", tenors },
  { type: "rate_curve", convention: "EUR.ESTR.OIS", tenors },
]);

const rep = market.report();
console.log(`${rep}`);
rep.show();
