use tenorquant::data::IndexId;
use tenorquant::market::OptionType;
use tenorquant::prelude::*;
use tenorquant::pricing::{EngineSpec, ModelId, PricingSetup};

fn fmt(x: f64) -> String {
    let s = format!("{:.2}", x.abs());
    let (i, d) = s.split_once('.').unwrap_or((&s, "00"));
    let mut rev = String::new();
    for (idx, ch) in i.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev.push(',');
        }
        rev.push(ch);
    }
    let grouped: String = rev.chars().rev().collect();
    let sign = if x < 0.0 { "-" } else { "" };
    format!("{sign}{grouped}.{d}")
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0450),
            ("USD.SOFR.OIS:2Y", 0.0440),
            ("EUR.ESTR.OIS:1Y", 0.0280),
            ("EUR.ESTR.OIS:2Y", 0.0270),
            ("FX.SPOT:EURUSD", 1.0800),
            ("EQ.SPOT:SX5E", 4900.0),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .allow_provisional(true)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y"])
        .rate_curve("EUR.ESTR.OIS", ["1Y", "2Y"])
        .fx_spot("EURUSD")
        .equity_spot("SX5E")
        .build()?;

    let setup = PricingSetup::new("hyb-cf").with_category(
        "quanto",
        ModelId::new("HYB.CF")?,
        EngineSpec::ClosedForm,
    );
    let exp = Date::from_ymd(2027, 11, 22)?;

    for rho in [-0.40, 0.00, 0.40] {
        let tpl = StructuredTemplate::new(
            "SX5E-QUANTO-CALL",
            "quanto",
            setup.clone(),
            StructuredTemplateSpec::QuantoOption {
                underlying: IndexId::new("SX5E")?,
                fx_pair: "EURUSD".into(),
                option_type: OptionType::Call,
                strike_foreign: 4900.0,
                quanto_multiplier: 100.0,
                expiry_date: exp,
                sigma_asset: 0.18,
                sigma_fx: 0.10,
                rho_asset_fx: rho,
                dividend_yield: 0.025,
                long: true,
            },
        );
        let trd = Trade::structured(tpl, Vec::new())?.build()?;
        let pv = *trd.valuation(&market)?.pv.amount();
        println!(
            "Quanto SX5E Call (USD 100x, rho={rho:+.2}) : {} USD",
            fmt(pv)
        );
    }

    let comp_tpl = StructuredTemplate::new(
        "SX5E-COMP-CALL",
        "quanto",
        setup,
        StructuredTemplateSpec::CompositeOption {
            underlying: IndexId::new("SX5E")?,
            fx_pair: "EURUSD".into(),
            option_type: OptionType::Call,
            strike_domestic: 5292.0,
            notional_units: 100.0,
            expiry_date: exp,
            sigma_asset: 0.18,
            sigma_fx: 0.10,
            rho_asset_fx: 0.40,
            dividend_yield: 0.025,
            long: true,
        },
    );
    let comp = Trade::structured(comp_tpl, Vec::new())?.build()?;
    println!(
        "Composite SX5E Call (K=$5,292, rho=+0.40) : {} USD",
        fmt(*comp.valuation(&market)?.pv.amount())
    );
    let risk = comp.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
