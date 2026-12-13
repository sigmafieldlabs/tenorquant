import { Quotes } from "tenorquant";

const badCsv = "instrument,value\n,not_a_number\nUNKNOWN:KEY,NaN\n";
try {
  Quotes.fromCsv("2026-11-20", badCsv);
} catch (err) {
  console.log(`Caught ${err.issues.length} validation issues:`);
  for (const issue of err.issues) {
    console.log(`  ${issue.path} -> ${issue.message}`);
  }
}
