import { Market, Quotes, Trade } from "tenorquant";

const fmtNum = (x) => {
  const [i, d] = Math.abs(x).toFixed(2).split(".");
  const s = x < 0 ? "-" : "";
  return `${s}${i.replace(/\B(?=(\d{3})+(?!\d))/g, ",")}.${d}`;
};

const quotes = Quotes.fromPairs("2026-11-20", {
  "USD.SOFR.OIS:3M": 0.0435,
  "USD.SOFR.OIS:6M": 0.0425,
  "USD.SOFR.OIS:1Y": 0.041,
  "USD.SOFR.OIS:2Y": 0.0395,
  "EQ.SPOT:SPX": 5900.0,
  "EQ.FWD:SPX:3M": 5942.0,
  "EQ.FWD:SPX:6M": 5982.0,
  "EQ.FWD:SPX:1Y": 6060.0,
  "EQOPT:CBOE.SPX.OPT:H27:5500": 0.224,
  "EQOPT:CBOE.SPX.OPT:H27:5900": 0.172,
  "EQOPT:CBOE.SPX.OPT:H27:6300": 0.146,
  "EQOPT:CBOE.SPX.OPT:M27:5500": 0.228,
  "EQOPT:CBOE.SPX.OPT:M27:5900": 0.179,
  "EQOPT:CBOE.SPX.OPT:M27:6300": 0.154,
  "EQOPT:CBOE.SPX.OPT:Z27:5500": 0.232,
  "EQOPT:CBOE.SPX.OPT:Z27:5900": 0.186,
  "EQOPT:CBOE.SPX.OPT:Z27:6300": 0.163,
});
const market = Market.calibrate(quotes, [
  {
    type: "rate_curve",
    convention: "USD.SOFR.OIS",
    tenors: ["3M", "6M", "1Y", "2Y"],
  },
  { type: "equity_spot", index: "SPX" },
  {
    type: "equity_dividend_curve",
    index: "SPX",
    tenors: ["3M", "6M", "1Y"],
  },
  {
    type: "equity_ssvi_surface",
    contract_id: "CBOE.SPX.OPT",
    expiries: ["H27", "M27", "Z27"],
    strikes: [5500.0, 5900.0, 6300.0],
  },
]);

const m27Date = "2027-06-18";
const m27Fwd = market.equityForward("SPX", m27Date);
console.log(`M27 (2027-06-18) SPX forward : ${fmtNum(m27Fwd)}`);
for (const k of [5300.0, 5500.0, 5700.0, 5900.0, 6100.0, 6300.0]) {
  const iv = market.equityVol("CBOE.SPX.OPT", m27Date, k) * 100.0;
  console.log(
    `  Strike ${k.toFixed(1).padStart(6)} -> ` +
      `SSVI implied vol ${iv.toFixed(2).padStart(5)}%`,
  );
}

const put5500 = Trade.indexOption("SPX-M27-5500P", "CBOE.SPX.OPT", "M27", {
  strike: 5500.0,
  call: false,
  contracts: 10.0,
  long: true,
});
const call6300 = Trade.indexOption("SPX-M27-6300C", "CBOE.SPX.OPT", "M27", {
  strike: 6300.0,
  call: true,
  contracts: 10.0,
  long: true,
});

const pvPut = put5500.valuation(market).pv;
const pvCall = call6300.valuation(market).pv;
console.log(`10x SPX M27 5500 Put  ($100x) : ${fmtNum(pvPut)} USD`);
console.log(`10x SPX M27 6300 Call ($100x) : ${fmtNum(pvCall)} USD`);

const risk = put5500.risk(market);
console.log(`${risk}`);
risk.show();
