import { analyzeRegulatoryCapitalReport, datasets } from "tenorquant";

const quotes = datasets.g10CrossCurrencyQuotes();
const market = datasets.calibrateG10Market(quotes);
const book = datasets.sampleBook();

const regReport = analyzeRegulatoryCapitalReport(
  book,
  market,
  {
    netting_set_id: "NS-G10-MACRO-01",
    collateral_held: 25_000.0,
  },
  "USD",
);
console.log(`${regReport}`);
regReport.show();
