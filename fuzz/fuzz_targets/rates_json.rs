#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    let _ = tenorquant_rates::RatesDocument::from_json(text);
});
