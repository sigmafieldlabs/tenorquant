import { validatePayoffDsl } from "tenorquant";

const validScript = `
payoff "EURUSD_SNOWBALL_TARF" currency USD collateral USD {
  state paid = 0.0;
  event 2027-05-20 {
    let s = observe("FX.EURUSD", 2027-05-20);
    let raw = select(s > 1.07, 1000000.0 * (s - 1.07), 0.0);
    let cpn = min(raw, max(0.0, 40000.0 - paid));
    set paid = (paid + cpn);
    pay cpn USD on 2027-05-24;
    if paid >= 40000.0 {
      terminate;
    }
  }
  event 2027-11-22 {
    let s = observe("FX.EURUSD", 2027-11-22);
    if between(s, 1.05, 1.18) {
      let cpn = min(25000.0, max(0.0, 40000.0 - paid));
      set paid = (paid + cpn);
      pay cpn USD on 2027-11-24;
    }
  }
}
`;

const ast = validatePayoffDsl(validScript);
console.log(
  `Validated AST : ${ast.name} | Ccy ${ast.reporting_currency} | ` +
    `Events ${ast.events.length} | ` +
    `States ${Object.keys(ast.initial_state).length}`,
);

const lookaheadScript = `
payoff "ILLEGAL_LOOKAHEAD" currency USD collateral USD {
  event 2027-05-20 {
    let future_fx = observe("FX.EURUSD", 2027-11-22);
    pay future_fx USD on 2027-05-24;
  }
}
`;
const badCases = [
  ["Causal lookahead check", lookaheadScript],
  [
    "Observable registry check",
    validScript.replace("FX.EURUSD", "UNREGISTERED.FX.PAIR"),
  ],
];
for (const [label, bad] of badCases) {
  try {
    validatePayoffDsl(bad);
  } catch {
    console.log(`${label.padEnd(26)} : REJECTED before simulation`);
  }
}
