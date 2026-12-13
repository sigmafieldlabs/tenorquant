import { Market, Trade, datasets } from "tenorquant";

const quotes = datasets.usdRatesQuotes();
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["1Y", "2Y", "5Y", "10Y"],
  },
]);

const ois = Trade.ois("USD-OIS-5Y", "USD.SOFR.OIS", "5Y", {
  notional: 10_000_000,
  fixedRate: 0.0375,
  payFixed: true,
});
const risk = ois.risk(market);
console.log(`${risk}`);
risk.show();
