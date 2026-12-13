import { Market, Quotes, Trade } from "tenorquant";

const fmt = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.045,
  "USD.SOFR.OIS:2Y": 0.044,
  "EUR.ESTR.OIS:1Y": 0.028,
  "EUR.ESTR.OIS:2Y": 0.027,
  "FX.SPOT:EURUSD": 1.08,
  "EQ.SPOT:SX5E": 4900.0,
});
const market = Market.calibrate(quotes, {
  allowProvisional: true,
  stages: [
    { type: "rate_curve", convention: "USD.SOFR.OIS", tenors: ["1Y", "2Y"] },
    { type: "rate_curve", convention: "EUR.ESTR.OIS", tenors: ["1Y", "2Y"] },
    { type: "fx_spot", pair: "EURUSD" },
    { type: "equity_spot", index: "SX5E" },
  ],
});
const setup = {
  schema_version: 1,
  name: "hyb-cf",
  category_assignments: {
    quanto: { model_id: "HYB.CF", engine: { engine: "closed_form" } },
  },
};

const makeQuanto = (rho) =>
  Trade.structured(
    {
      schema_version: 1,
      trade_id: "SX5E-QUANTO-CALL",
      product_category: "quanto",
      setup,
      spec: {
        type: "quanto_option",
        underlying: "SX5E",
        fx_pair: "EURUSD",
        option_type: "call",
        strike_foreign: 4900.0,
        quanto_multiplier: 100.0,
        expiry_date: "2027-11-22",
        sigma_asset: 0.18,
        sigma_fx: 0.1,
        rho_asset_fx: rho,
        dividend_yield: 0.025,
        long: true,
      },
    },
    [],
  );

for (const rho of [-0.4, 0.0, 0.4]) {
  const pv = makeQuanto(rho).valuation(market).pv;
  const sign = rho >= 0 ? "+" : "-";
  const rStr = `${sign}${Math.abs(rho).toFixed(2)}`;
  console.log(`Quanto SX5E Call (USD 100x, rho=${rStr}) : ${fmt(pv)} USD`);
}

const composite = Trade.structured(
  {
    schema_version: 1,
    trade_id: "SX5E-COMP-CALL",
    product_category: "quanto",
    setup,
    spec: {
      type: "composite_option",
      underlying: "SX5E",
      fx_pair: "EURUSD",
      option_type: "call",
      strike_domestic: 5292.0,
      notional_units: 100.0,
      expiry_date: "2027-11-22",
      sigma_asset: 0.18,
      sigma_fx: 0.1,
      rho_asset_fx: 0.4,
      dividend_yield: 0.025,
      long: true,
    },
  },
  [],
);
console.log(
  `Composite SX5E Call (K=$5,292, rho=+0.40) : ` +
    `${fmt(composite.valuation(market).pv)} USD`,
);
const risk = composite.risk(market);
console.log(`${risk}`);
risk.show();
