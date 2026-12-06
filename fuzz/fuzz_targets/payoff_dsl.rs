#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|text: &str| {
    tenorquant_fuzz::fuzz_payoff_dsl(text);
});
