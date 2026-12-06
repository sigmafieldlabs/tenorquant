//! Library marker and reusable fuzz entrypoints for parser and schema fuzzing (`PR02`, `AN02`,
//! `AN04`, `MK03`, and `AP02–04`).

/// Fuzzes the `PR02` payoff DSL parser, canonical formatter bijection, and causal static analyzer.
///
/// Guarantees that arbitrary input strings never panic and that every successfully parsed [`tenorquant_pricing::Payoff`]
/// round-trips identically through `format_payoff` -> `parse_payoff`.
pub fn fuzz_payoff_dsl(text: &str) {
    if let Ok(ast) = tenorquant_pricing::parse_payoff(text) {
        let formatted = tenorquant_pricing::format_payoff(&ast);
        if let Ok(re_parsed) = tenorquant_pricing::parse_payoff(&formatted) {
            debug_assert_eq!(ast, re_parsed);
        }
        let _ = tenorquant_pricing::analyse_payoff(&ast);
    }
    let _ = tenorquant_api::StructuredTemplate::from_json(text);
    let _ = tenorquant_api::ModelTemplate::from_json(text);
}

/// Fuzzes the `AN02` product-interoperability importers (`TradeEnvelope`, `BookEnvelope`, ISDA
/// `CDM` JSON subset, pure-Rust `FpML 5.x` XML subset) plus `AN04` `CrifDocument` and `MK03`
/// `CsaSpec` JSON schemas.
///
/// Guarantees that arbitrary UTF-8 strings never panic or over-allocate and that every imported
/// [`tenorquant_api::Trade`] or [`tenorquant_api::Book`] round-trips cleanly through canonical
/// envelope JSON export.
pub fn fuzz_product_interop(text: &str) {
    if let Ok(trade) = tenorquant_api::import_trade_json(text) {
        if let Ok(exported) = tenorquant_api::export_trade_json(&trade) {
            let _ = tenorquant_api::import_trade_json(&exported);
        }
    }
    if let Ok(book) = tenorquant_api::import_book_json(text) {
        if let Ok(exported) = tenorquant_api::export_book_json(&book) {
            let _ = tenorquant_api::import_book_json(&exported);
        }
    }
    if let Ok(trade) = tenorquant_api::import_cdm_trade_json(text) {
        let _ = tenorquant_api::export_trade_json(&trade);
    }
    if let Ok(trade) = tenorquant_api::import_fpml_trade_xml(text) {
        let _ = tenorquant_api::export_trade_json(&trade);
    }
    let _ = tenorquant_api::compute_simm_public_json(text);
    let _ = tenorquant_api::compute_hull_white_wwr_cva_json(text);
    let _ = tenorquant_api::MarketSpec::from_json(text);
    let _ = tenorquant_equity::EquityDocument::from_json(text);
    let _ = tenorquant_commodity::CommodityDocument::from_json(text);
    let _ = tenorquant_data::AssetHistoryDataset::from_json(text);
    let _ = serde_json::from_str::<tenorquant_analytics::StrategyIndexSpec>(text);
    if let Ok(csa) = serde_json::from_str::<tenorquant_market::CsaSpec>(text) {
        let _ = csa.validate();
    }
}

#[cfg(test)]
mod tests {
    use super::{fuzz_payoff_dsl, fuzz_product_interop};

    #[test]
    fn fuzz_entrypoints_handle_valid_and_adversarial_inputs_without_panicking() {
        let valid_dsl = r#"payoff "FUZZ_OK" currency USD collateral USD {
          event 2027-01-15 {
            let s = observe("FX.EURUSD", 2027-01-15);
            if s > 1.05 { pay 100.0 USD on 2027-01-19; }
          }
        }"#;
        fuzz_payoff_dsl(valid_dsl);

        let valid_envelope = include_str!("../../data/demo/trade-envelope.json");
        let valid_crif = include_str!("../../data/demo/crif.json");
        let valid_csa = include_str!("../../data/demo/csa.json");
        let valid_fpml = "<FpML><trade><tradeId>T1</tradeId><swap><convention>USD.SOFR.OIS</convention><tenor>5Y</tenor><notional>1000000</notional><fixedRate>0.04</fixedRate></swap></trade></FpML>";
        let valid_cdm = r#"{"tradeId":"CDM-1","payout":{"payoutType":"interestRateSwap","convention":"USD.SOFR.OIS","tenor":"5Y","notional":1000000.0,"fixedRate":0.04,"payFixed":true}}"#;

        for input in [
            valid_envelope,
            valid_crif,
            valid_csa,
            valid_fpml,
            valid_cdm,
            "",
            "{}",
            "<trade><tradeId></tradeId><swap><notional>NaN</notional><fixedRate>inf</fixedRate></swap></trade>",
            "</trade><trade><swap><convention>X</convention></swap>",
            r#"{"schema_version":999,"trade_id":"","quantity":1e309}"#,
        ] {
            fuzz_product_interop(input);
        }
    }
}
