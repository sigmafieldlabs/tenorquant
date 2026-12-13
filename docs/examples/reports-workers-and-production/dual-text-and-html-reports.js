import { datasets } from "tenorquant";

const quotes = datasets.g10CrossCurrencyQuotes();
const market = datasets.calibrateG10Market(quotes);
const book = datasets.sampleBook();

const report = book.report(market, "USD");
const textLines = `${report}`.split("\n");
if (textLines[textLines.length - 1] === "") {
  textLines.pop();
}
const html = report.toHtml();
const maxW = Math.max(...textLines.map((l) => l.length));

console.log(`Plain-text blotter lines : ${textLines.length}`);
console.log(`Max plain-text width     : ${maxW} cols`);
console.log(`HTML5 contains <svg>     : ${html.includes("<svg")}`);
console.log(
  `HTML5 dark-theme ready   : ${html.includes("prefers-color-scheme")}`,
);
report.show();
