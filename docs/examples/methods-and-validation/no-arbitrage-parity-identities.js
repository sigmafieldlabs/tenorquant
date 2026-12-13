import { Trade, datasets } from "tenorquant";

const cleanZero = (x) => (Math.abs(x) < 1e-5 ? 0 : Math.abs(x));

const quotes = datasets.deskQuotes();
const market = datasets.calibrateDeskMarket(quotes);

const oisPar = Trade.ois("PAR-OIS-5Y", "USD.SOFR.OIS", "5Y", {
  notional: 10_000_000,
  fixedRate: 0.0388,
  payFixed: true,
});
const oisErr = cleanZero(oisPar.valuation(market).pv);

const fxC = Trade.fxOption("FX-C", "EURUSD", "1Y", {
  strike: 1.095,
  baseNotional: 10_000_000,
  call: true,
});
const fxP = Trade.fxOption("FX-P", "EURUSD", "1Y", {
  strike: 1.095,
  baseNotional: 10_000_000,
  call: false,
});
const fxF = Trade.fxForward("FX-F", "EURUSD", "1Y", {
  baseNotional: 10_000_000,
  fixedForward: 1.095,
});
const fxPcpErr = cleanZero(
  fxC.valuation(market).pv -
    fxP.valuation(market).pv -
    fxF.valuation(market).pv,
);

const eqC = Trade.indexOption("SPX-C", "CBOE.SPX.OPT", "M27", {
  strike: 5900.0,
  call: true,
  contracts: 10.0,
});
const eqP = Trade.indexOption("SPX-P", "CBOE.SPX.OPT", "M27", {
  strike: 5900.0,
  call: false,
  contracts: 10.0,
});
const eqF = Trade.fromPayload("SPX-F", {
  type: "index_forward",
  index: "SPX",
  expiry_or_tenor: "2027-06-17",
  strike: 5900.0,
  multiplier: 1000.0,
  long: true,
});
const eqPcpErr = cleanZero(
  eqC.valuation(market).pv -
    eqP.valuation(market).pv -
    eqF.valuation(market).pv,
);

const cdsB = Trade.cds("CDS-BUY", "ACME.SNRFOR.USD.XR14", "2031-12-20", {
  notional: 10_000_000,
  coupon: 0.01,
  protectionBuyer: true,
});
const cdsS = Trade.cds("CDS-SELL", "ACME.SNRFOR.USD.XR14", "2031-12-20", {
  notional: 10_000_000,
  coupon: 0.01,
  protectionBuyer: false,
});
const cdsSymErr = cleanZero(
  cdsB.valuation(market).pv + cdsS.valuation(market).pv,
);

console.log(
  `5Y OIS par-quote calibration residual : ${oisErr.toFixed(4)} USD`,
);
console.log(
  `1Y EURUSD FX put-call parity residual : ${fxPcpErr.toFixed(4)} USD`,
);
console.log(
  `M27 SPX equity put-call parity error  : ${eqPcpErr.toFixed(4)} USD`,
);
console.log(
  `5Y ACME CDS buyer+seller zero-sum err : ${cdsSymErr.toFixed(4)} USD`,
);
