import { Market, Quotes } from "tenorquant";

const qPairs = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:1Y": 0.0405,
  "USD.SOFR.OIS:5Y": 0.0388,
  "FX.SPOT:EURUSD": 1.085,
  "GBPUSD.XCS:5Y": -0.0014,
  "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0095,
  "SWAPTION:USD.SOFR.OIS:1Yx5Y": 0.0082,
  "FXOPT:EURUSD:6M:25RR": -0.0045,
  "EQ.SPOT:SPX": 5950.0,
  "FIXING:USD.SOFR:2026-11-19": 0.0432,
});

const csvText = [
  "instrument,value,unit",
  "USD.SOFR.OIS:1Y,4.05,percent",
  "USD.SOFR.OIS:5Y,3.88,percent",
  "FX.SPOT:EURUSD,1.0850,price",
  "GBPUSD.XCS:5Y,-14.0,bp",
  "CDS.ACME.SNRFOR.USD.XR14:5Y,95.0,bp",
  "SWAPTION:USD.SOFR.OIS:1Yx5Y,82.0,bp",
  "FXOPT:EURUSD:6M:25RR,-0.45,percent",
  "EQ.SPOT:SPX,5950.0,price",
  "FIXING:USD.SOFR:2026-11-19,0.0432,2026-11-20T17:00:00Z",
].join("\n");
const qCsv = Quotes.fromCsv("2026-11-20", csvText);

const stages = [
  { type: "rate_curve", convention: "USD.SOFR.OIS", tenors: ["1Y", "5Y"] },
];
const dfPairs = Market.calibrate(qPairs, stages).discountFactor(
  "USD",
  "2031-11-24",
);
const dfCsv = Market.calibrate(qCsv, stages).discountFactor(
  "USD",
  "2031-11-24",
);

const hp = qPairs.hash().slice(0, 12);
const hc = qCsv.hash().slice(0, 12);
const dp = qPairs.asOfDate();
const dc = qCsv.asOfDate();
console.log(`from_pairs : as_of=${dp} | quotes=${qPairs.len()} | hash=${hp}`);
console.log(`from_csv   : as_of=${dc} | quotes=${qCsv.len()} | hash=${hc}`);
console.log(
  `5Y USD DF  : pairs=${dfPairs.toFixed(6)} | csv=${dfCsv.toFixed(6)}`,
);
