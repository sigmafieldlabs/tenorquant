//! Numerical volatility checks inside the WebAssembly runtime.
#![cfg(target_arch = "wasm32")]

use tenorquant::market::{OptionType, SabrParameters, black_price, sabr_volatility};
use wasm_bindgen_test::wasm_bindgen_test;

#[wasm_bindgen_test]
fn black_and_sabr_match_reference_values() {
    let call = black_price(1.1, 1.0, 0.95, 0.2, 2.0, OptionType::Call);
    assert!(call.is_ok());
    if let Ok(call) = call {
        assert!((call - 0.1659434384771411).abs() < 1e-12);
    }
    let volatility = sabr_volatility(
        SabrParameters {
            alpha: 0.2,
            beta: 0.5,
            rho: -0.2,
            nu: 0.4,
        },
        1.1,
        0.8,
        2.0,
    );
    assert!(volatility.is_ok());
    if let Ok(volatility) = volatility {
        assert!((volatility - 0.23383542894812204).abs() < 1e-10);
    }
}
