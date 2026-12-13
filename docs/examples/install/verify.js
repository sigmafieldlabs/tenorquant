import { covered_interest_forward, datasets, version } from "tenorquant";

const quotes = datasets.g10CrossCurrencyQuotes();
const market = datasets.calibrateG10Market(quotes);

const spot = market.fxSpot("EURUSD");
const dfEur = market.discountFactor("EUR", "2027-11-22");
const dfUsd = market.discountFactor("USD", "2027-11-22");
const fwdParity = covered_interest_forward(spot, dfEur, dfUsd);
const dfUsd5y = market.discountFactor("USD", "2031-11-20");

console.log(`TenorQuant ${version()} | as_of ${market.asOfDate()}`);
const digest = quotes.hash().slice(0, 12);
console.log(`Quotes loaded : ${quotes.len()} (sha256 ${digest})`);
console.log(`USD 5Y DF     : ${dfUsd5y.toFixed(6)}`);
const s = spot.toFixed(4);
const f = fwdParity.toFixed(4);
console.log(`EURUSD spot   : ${s} -> 1Y CIP forward : ${f}`);
