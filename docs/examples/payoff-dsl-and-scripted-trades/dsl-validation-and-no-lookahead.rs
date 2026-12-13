use tenorquant::pricing::Payoff;
use tenorquant::validate_payoff_dsl_to_json;

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let valid_script = r#"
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
"#;
    let json = validate_payoff_dsl_to_json(valid_script)?;
    let ast: Payoff = serde_json::from_str(&json)?;
    println!(
        "Validated AST : {} | Ccy {} | Events {} | States {}",
        ast.name,
        ast.reporting_currency,
        ast.events.len(),
        ast.initial_state.len()
    );

    let lookahead_script = r#"
payoff "ILLEGAL_LOOKAHEAD" currency USD collateral USD {
  event 2027-05-20 {
    let future_fx = observe("FX.EURUSD", 2027-11-22);
    pay future_fx USD on 2027-05-24;
  }
}
"#;
    let bad_obs = valid_script.replace("FX.EURUSD", "UNREGISTERED.FX.PAIR");
    for (label, bad) in [
        ("Causal lookahead check", lookahead_script),
        ("Observable registry check", bad_obs.as_str()),
    ] {
        if validate_payoff_dsl_to_json(bad).is_err() {
            println!("{label:26} : REJECTED before simulation");
        }
    }
    Ok(())
}
