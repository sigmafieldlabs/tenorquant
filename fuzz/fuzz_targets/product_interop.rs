#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    tenorquant_fuzz::fuzz_product_interop(text);
});
