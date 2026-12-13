import { Trade, covered_interest_forward, datasets } from "tenorquant";

const fmtSigned = (x) => {
  const s = Math.abs(x).toFixed(2);
  const [i, d] = s.split(".");
  const g = i.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${x >= 0 ? "+" : "-"}${g}.${d}`;
};

const quotes = datasets.deskQuotes();
const market = datasets.calibrateDeskMarket(quotes);

const spotEu = market.fxSpot("EURUSD");
const d1y = "2027-11-22";
const dfEur = market.discountFactor("EUR", d1y);
const dfUsd = market.discountFactor("USD", d1y);
const cipEu = covered_interest_forward(spotEu, dfEur, dfUsd);
const mktFwdEu = market.fxForward("EURUSD", d1y);
const ptsEu = (mktFwdEu - spotEu) * 10_000;

const spotUj = market.fxSpot("USDJPY");
const mktFwdUj = market.fxForward("USDJPY", d1y);
const ptsUj = (mktFwdUj - spotUj) * 100;

const fwdTrade = Trade.fxForward("EURUSD-FWD-1Y", "EURUSD", "1Y", {
  baseNotional: 10_000_000,
  fixedForward: 1.085,
});
const val = fwdTrade.valuation(market);
const parFwd = val.parRateOrSpread ?? 0;

const pEuStr = `${ptsEu >= 0 ? "+" : ""}${ptsEu.toFixed(1)}`;
const pUjStr = `${ptsUj >= 0 ? "+" : ""}${ptsUj.toFixed(1)}`;

console.log(
  `EURUSD Spot ${spotEu.toFixed(4)} | 1Y CIP ${cipEu.toFixed(4)} | ` +
    `Pts ${pEuStr} pips`,
);
console.log(
  `USDJPY Spot ${spotUj.toFixed(2)} | 1Y Fwd ${mktFwdUj.toFixed(2)} | ` +
    `Pts ${pUjStr} sen`,
);
console.log(
  `EUR 10M Fwd @ 1.0850 : PV ${fmtSigned(val.pv)} USD | ` +
    `Fair Fwd ${parFwd.toFixed(4)}`,
);
