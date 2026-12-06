#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    let _ = tenorquant_data::ReferenceData::from_json(text);
});
