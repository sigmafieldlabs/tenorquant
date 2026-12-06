#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    let _ = tenorquant_data::MarketSnapshot::from_json(text);
});
