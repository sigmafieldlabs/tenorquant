use tenorquant::prelude::*;

fn fmt_usd(x: f64) -> String {
    let sign = if x < 0.0 { "-" } else { "" };
    let s = format!("{:.2}", x.abs());
    let (int_part, dec_part) = s.split_once('.').unwrap_or((&s, "00"));
    let mut rev = String::new();
    for (idx, ch) in int_part.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev.push(',');
        }
        rev.push(ch);
    }
    let grouped: String = rev.chars().rev().collect();
    format!("{sign}{grouped}.{dec_part}")
}

fn build_opt(
    trade_id: &str,
    script: &str,
    model_id: &str,
    model_spec_json: &str,
) -> Result<Trade> {
    let escaped = script.replace('"', "\\\"").replace('\n', "\\n");
    let tpl = StructuredTemplate::from_json(&format!(
        r#"{{
          "schema_version": 1,
          "trade_id": "{trade_id}",
          "product_category": "eq_opt",
          "setup": {{
            "schema_version": 1,
            "name": "sobol_mc",
            "category_assignments": {{
              "eq_opt": {{
                "model_id": "{model_id}",
                "engine": {{
                  "engine": "monte_carlo",
                  "paths": 4096,
                  "seed": 42,
                  "quasi_random": true,
                  "antithetic": true,
                  "brownian_bridge": false
                }}
              }}
            }}
          }},
          "spec": {{ "type": "payoff_dsl", "script": "{escaped}" }}
        }}"#
    ))?;
    let mdl = ModelTemplate::from_json(&format!(
        r#"{{
          "schema_version": 1,
          "id": "{model_id}",
          "spec": {model_spec_json}
        }}"#
    ))?;
    Trade::structured(tpl, vec![mdl])?.build()
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:6M", 0.0425),
            ("USD.SOFR.OIS:1Y", 0.0410),
            ("USD.SOFR.OIS:2Y", 0.0395),
            ("EQ.SPOT:SPX", 5900.00),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y"])
        .equity_spot("SPX")
        .build()?;

    let obs_dates = [
        "2026-12-21",
        "2027-01-20",
        "2027-02-19",
        "2027-03-19",
        "2027-04-20",
        "2027-05-20",
        "2027-06-18",
        "2027-07-20",
        "2027-08-20",
        "2027-09-20",
        "2027-10-20",
    ];
    let mut steps = String::new();
    for (idx, d) in obs_dates.iter().enumerate() {
        if idx > 0 {
            steps.push('\n');
        }
        steps.push_str(&format!(
            "    event {d} {{ let w = observe(\"EQUITY.SPX\", {d}); }}"
        ));
    }
    let put_script = format!(
        "payoff \"SPX_10X_PUT_5200\" currency USD collateral USD {{\n\
         {steps}\n\
         \x20   event 2027-11-19 {{\n\
         \x20       let s = observe(\"EQUITY.SPX\", 2027-11-19);\n\
         \x20       pay max(5200.0 - s, 0.0) * 1000.0 USD on 2027-11-22;\n\
         \x20   }}\n\
         }}"
    );
    let call_script = format!(
        "payoff \"SPX_10X_CALL_6800\" currency USD collateral USD {{\n\
         {steps}\n\
         \x20   event 2027-11-19 {{\n\
         \x20       let s = observe(\"EQUITY.SPX\", 2027-11-19);\n\
         \x20       pay max(s - 6800.0, 0.0) * 1000.0 USD on 2027-11-22;\n\
         \x20   }}\n\
         }}"
    );

    let bsm = r#"{
      "type": "equity_black_scholes",
      "underlying": "SPX",
      "currency": "USD",
      "volatility": 0.20,
      "dividend_plus_borrow_rate": 0.015
    }"#;
    let hes_0 = r#"{
      "type": "equity_heston",
      "underlying": "SPX",
      "currency": "USD",
      "dividend_plus_borrow_rate": 0.015,
      "v0": 0.04,
      "kappa": 2.0,
      "theta": 0.04,
      "xi": 0.40,
      "rho": 0.0
    }"#;
    let hes_neg = r#"{
      "type": "equity_heston",
      "underlying": "SPX",
      "currency": "USD",
      "dividend_plus_borrow_rate": 0.015,
      "v0": 0.04,
      "kappa": 2.0,
      "theta": 0.04,
      "xi": 0.40,
      "rho": -0.75
    }"#;

    let p_bsm = build_opt("SPX-5200P-BSM", &put_script, "EQ.BSM", bsm)?;
    let p_h0 = build_opt("SPX-5200P-H0", &put_script, "EQ.H0", hes_0)?;
    let p_h75 = build_opt("SPX-5200P-H75", &put_script, "EQ.H75", hes_neg)?;
    let c_bsm = build_opt("SPX-6800C-BSM", &call_script, "EQ.BSM", bsm)?;
    let c_h75 = build_opt("SPX-6800C-H75", &call_script, "EQ.H75", hes_neg)?;

    let pv_pbsm = *p_bsm.valuation(&market)?.pv.amount();
    let pv_ph0 = *p_h0.valuation(&market)?.pv.amount();
    let pv_ph75 = *p_h75.valuation(&market)?.pv.amount();
    let pv_cbsm = *c_bsm.valuation(&market)?.pv.amount();
    let pv_ch75 = *c_h75.valuation(&market)?.pv.amount();

    println!("10x 5200 Put  | BSM (20% vol)    : {} USD", fmt_usd(pv_pbsm));
    println!("10x 5200 Put  | Heston (rho=0)   : {} USD", fmt_usd(pv_ph0));
    println!("10x 5200 Put  | Heston (rho=-.75): {} USD", fmt_usd(pv_ph75));
    println!("10x 6800 Call | BSM (20% vol)    : {} USD", fmt_usd(pv_cbsm));
    println!("10x 6800 Call | Heston (rho=-.75): {} USD", fmt_usd(pv_ch75));

    let risk = p_h75.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    Ok(())
}
