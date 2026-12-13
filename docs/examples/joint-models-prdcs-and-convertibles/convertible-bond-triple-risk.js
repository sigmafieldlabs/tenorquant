import { Market, Trade, datasets } from "tenorquant";

const fmt = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const quotes = datasets.hybridCrossAssetQuotes();
const market = Market.calibrate(quotes, {
  stages: [
    {
      type: "rate_curve",
      convention: "USD.SOFR.OIS",
      tenors: ["1Y", "2Y", "5Y"],
    },
    { type: "equity_spot", index: "AAPL" },
    {
      type: "cds_curve",
      credit_id: "ACME.SNRFOR.USD.XR14",
      terms: ["1Y", "3Y", "5Y"],
      running_coupon: 0.01,
      recovery_rate: 0.4,
    },
  ],
});
const setup = {
  schema_version: 1,
  name: "cb-tf",
  category_assignments: {
    cb: { model_id: "CB.TF", engine: { engine: "closed_form" } },
  },
};

const makeCb = (convRatio) =>
  Trade.structured(
    {
      schema_version: 1,
      trade_id: "ACME-AAPL-CB-3Y",
      product_category: "cb",
      setup,
      spec: {
        type: "convertible_bond",
        underlying: "AAPL",
        currency: "USD",
        issuer_credit: [
          {
            entity: "ACME",
            tier: "SNRFOR",
            doc_clause: "XR14",
            currency: "USD",
          },
          0.4,
        ],
        credit_spread: 0.0,
        face_amount: 10_000_000.0,
        conversion_ratio: convRatio,
        maturity_date: "2029-11-20",
        coupon_schedule: [
          ["2027-11-20", 250_000.0],
          ["2028-11-20", 250_000.0],
          ["2029-11-20", 250_000.0],
        ],
        call_put_events: [
          {
            time: 2.0,
            clean_call_price: 11_200_000.0,
            soft_call_trigger: null,
            clean_put_price: 9_500_000.0,
          },
        ],
        american_conversion: true,
        volatility: 0.28,
        dividend_yield: 0.005,
        lattice_steps: 80,
      },
    },
    [],
  );

const bondFloor = makeCb(1.0).valuation(market).pv;
const cbTrd = makeCb(44_000.0);
const cbPv = cbTrd.valuation(market).pv;
const parity = 44_000.0 * 225.0;

console.log(`Conversion Parity (44,000 x $225) : ${fmt(parity)} USD`);
console.log(`Risky Straight Bond Floor         : ${fmt(bondFloor)} USD`);
console.log(`Callable/Putable Convertible PV   : ${fmt(cbPv)} USD`);
const risk = cbTrd.risk(market);
console.log(`${risk}`);
risk.show();
