import json
import tenorquant as tq

valid_script = """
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
"""

ast = json.loads(tq.validate_payoff_dsl(valid_script))
print(
    f"Validated AST : {ast['name']} | Ccy {ast['reporting_currency']} | "
    f"Events {len(ast['events'])} | States {len(ast['initial_state'])}"
)

lookahead_script = """
payoff "ILLEGAL_LOOKAHEAD" currency USD collateral USD {
  event 2027-05-20 {
    let future_fx = observe("FX.EURUSD", 2027-11-22);
    pay future_fx USD on 2027-05-24;
  }
}
"""
for label, bad in [
    ("Causal lookahead check", lookahead_script),
    (
        "Observable registry check",
        valid_script.replace("FX.EURUSD", "UNREGISTERED.FX.PAIR"),
    ),
]:
    try:
        tq.validate_payoff_dsl(bad)
    except Exception:
        print(f"{label:26s} : REJECTED before simulation")
