import {
  Market,
  Trade,
  analyzeQisAndHedgingReport,
  datasets,
} from "tenorquant";

const fmt = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x < 0 ? "-" : ""}${g}.${d}`;
};

const qisReport = analyzeQisAndHedgingReport({
  mode: "vol_target",
  target_volatility: 0.15,
  max_leverage: 1.5,
});
console.log(`${qisReport}`);
qisReport.show();

const quotes = datasets.usdRatesQuotes();
const market = Market.calibrate(quotes, {
  stages: [
    {
      type: "rate_curve",
      convention: "USD.SOFR.OIS",
      tenors: ["1Y", "2Y", "5Y"],
    },
  ],
});
const setup = {
  schema_version: 1,
  name: "qis-cf",
  category_assignments: {
    qis: { model_id: "QIS.CF", engine: { engine: "closed_form" } },
  },
};
const note = Trade.structured(
  {
    schema_version: 1,
    trade_id: "QIS-VT15-NOTE-3Y",
    product_category: "qis",
    setup,
    spec: {
      type: "strategy_linked_note",
      currency: "USD",
      notional: 10_000_000.0,
      redemption_floor_pct: 1.0,
      participation: 1.15,
      strike_ratio: 1.0,
      maturity_date: "2029-11-20",
      target_volatility: 0.15,
      annual_fee_rate: 0.005,
    },
  },
  [],
);
console.log(
  `3Y 100%-Protected 115%-Part Vol-Target Note PV : ` +
    `${fmt(note.valuation(market).pv)} USD`,
);
