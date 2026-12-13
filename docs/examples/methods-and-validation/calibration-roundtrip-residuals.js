import { datasets } from "tenorquant";

const quotes = datasets.deskQuotes();
const market = datasets.calibrateDeskMarket(quotes);
const rep = market.report();
console.log(`${rep}`);
rep.show();
