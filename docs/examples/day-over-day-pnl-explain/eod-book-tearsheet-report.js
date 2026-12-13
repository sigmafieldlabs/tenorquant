import { datasets } from "tenorquant";

const mkt0 = datasets.calibrateG10Market(datasets.g10CrossCurrencyQuotes());
const mkt1 = datasets.calibrateG10Market(
  datasets.g10CrossCurrencyNextQuotes(),
);
const book = datasets.sampleBook();

const eodTearsheet = book.report(mkt0, {
  nextMarket: mkt1,
  reportingCurrency: "USD",
});
console.log(`${eodTearsheet}`);
eodTearsheet.show();
