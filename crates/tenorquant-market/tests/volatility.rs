//! Black, SABR, SSVI, surface, and calibration reference tests.

use tenorquant_core::StrongId;
use tenorquant_core::{Date, Dual, Dual2, Real, VariableId};
use tenorquant_market::{
    Error, NormalSabrSlice, OptionType, Result, SabrCalibrationOptions, SabrParameters,
    SsviParameters, VolatilityCube, VolatilityModel, VolatilitySurface,
    bachelier_implied_volatility, bachelier_price, black_implied_volatility, black_price,
    calibrate_normal_sabr, calibrate_sabr, calibrate_sabr_with_options, calibrate_ssvi,
    forward_implied_volatility, forward_option_price, sabr_normal_volatility, sabr_volatility,
    shifted_black_implied_volatility, shifted_black_price, shifted_sabr_volatility,
    ssvi_total_variance,
};

fn fixture() -> Result<serde_json::Value> {
    serde_json::from_str(include_str!("data/volatility.json"))
        .map_err(|error| Error::InvalidSpecification(error.to_string()))
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "actual {actual}, expected {expected}"
    );
}

#[test]
fn black_prices_match_quantlib_and_put_call_parity() -> Result<()> {
    let fixture = fixture()?;
    let cases = fixture.get("black").and_then(serde_json::Value::as_array);
    assert!(cases.is_some());
    if let Some(cases) = cases {
        for case in cases {
            let kind = if case.get("type").and_then(serde_json::Value::as_str) == Some("call") {
                OptionType::Call
            } else {
                OptionType::Put
            };
            let price = black_price(1.1, 1.0, 0.95, 0.2, 2.0, kind)?;
            let expected = case
                .get("price")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            close(price, expected, 1e-12);
        }
        let call = black_price(1.1, 1.0, 0.95, 0.2, 2.0, OptionType::Call)?;
        let put = black_price(1.1, 1.0, 0.95, 0.2, 2.0, OptionType::Put)?;
        close(call - put, 0.95 * 0.1, 1e-12);
    }
    Ok(())
}

#[test]
fn sabr_matches_quantlib_reference_values() -> Result<()> {
    let fixture = fixture()?;
    let cases = fixture.get("sabr").and_then(serde_json::Value::as_array);
    assert!(cases.is_some());
    if let Some(cases) = cases {
        for case in cases {
            let parameters = SabrParameters {
                alpha: case
                    .get("alpha")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
                beta: case
                    .get("beta")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
                rho: case
                    .get("rho")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
                nu: case
                    .get("nu")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
            };
            let forward = case
                .get("forward")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            let strike = case
                .get("strike")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            let time = case
                .get("time")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            let expected = case
                .get("volatility")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            close(
                sabr_volatility(parameters, forward, strike, time)?,
                expected,
                1e-10,
            );
        }
    }
    Ok(())
}

#[test]
fn ssvi_matches_independent_formula_values() -> Result<()> {
    let fixture = fixture()?;
    let cases = fixture.get("ssvi").and_then(serde_json::Value::as_array);
    assert!(cases.is_some());
    if let Some(cases) = cases {
        for case in cases {
            let parameters = SsviParameters {
                theta: case
                    .get("theta")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
                rho: case
                    .get("rho")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
                phi: case
                    .get("phi")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
            };
            let log_moneyness = case
                .get("log_moneyness")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            let expected = case
                .get("total_variance")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            close(
                ssvi_total_variance(parameters, log_moneyness)?,
                expected,
                1e-12,
            );
        }
    }
    Ok(())
}

#[test]
fn sabr_calibration_recovers_synthetic_parameters() -> Result<()> {
    let parameters = SabrParameters {
        alpha: 0.2,
        beta: 0.5,
        rho: -0.2,
        nu: 0.4,
    };
    let strikes = [0.8, 1.0, 1.1, 1.3];
    let volatilities = strikes
        .map(|strike| sabr_volatility(parameters.clone(), 1.1, strike, 2.0).unwrap_or(f64::NAN));
    assert!(volatilities.iter().all(|value| value.is_finite()));
    let initial = SabrParameters {
        alpha: 0.15,
        beta: 0.5,
        rho: 0.1,
        nu: 0.3,
    };
    let result = calibrate_sabr(0.5, 1.1, &strikes, 2.0, &volatilities, initial)?;
    assert!(result.objective < 1e-16, "{result:?}");
    close(result.parameters.alpha, parameters.alpha, 1e-5);
    close(result.parameters.rho, parameters.rho, 1e-5);
    close(result.parameters.nu, parameters.nu, 1e-5);
    assert!(result.objective < 1e-16);
    Ok(())
}

#[test]
fn sabr_calibration_honours_rho_limit_and_rejects_invalid_initial() -> Result<()> {
    let parameters = SabrParameters {
        alpha: 0.2,
        beta: 0.5,
        rho: -0.2,
        nu: 0.4,
    };
    let strikes = [0.8, 1.0, 1.1, 1.3];
    let volatilities = strikes
        .map(|strike| sabr_volatility(parameters.clone(), 1.1, strike, 2.0).unwrap_or(f64::NAN));
    let initial = SabrParameters {
        alpha: 0.15,
        beta: 0.5,
        rho: 0.1,
        nu: 0.3,
    };
    let result = calibrate_sabr_with_options(
        0.5,
        1.1,
        &strikes,
        2.0,
        &volatilities,
        initial.clone(),
        SabrCalibrationOptions { rho_limit: 0.95 },
    )?;
    assert!(result.objective < 1e-16, "{result:?}");
    assert!(result.parameters.rho.abs() < 0.95);
    close(result.parameters.rho, parameters.rho, 1e-5);
    let rejected = calibrate_sabr_with_options(
        0.5,
        1.1,
        &strikes,
        2.0,
        &volatilities,
        SabrParameters {
            rho: 0.95,
            ..initial.clone()
        },
        SabrCalibrationOptions { rho_limit: 0.95 },
    );
    assert!(rejected.is_err());
    assert!(
        calibrate_sabr_with_options(
            0.5,
            1.1,
            &strikes,
            2.0,
            &volatilities,
            initial,
            SabrCalibrationOptions { rho_limit: 1.0 },
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn ssvi_calibration_recovers_synthetic_parameters() -> Result<()> {
    let parameters = SsviParameters {
        theta: 0.04,
        rho: -0.3,
        phi: 0.5,
    };
    let strikes: [f64; 4] = [0.8, 1.0, 1.1, 1.3];
    let volatilities = strikes.map(|strike| {
        let log_moneyness: f64 = (strike / 1.1).log(std::f64::consts::E);
        let total = ssvi_total_variance(parameters.clone(), log_moneyness).unwrap_or(f64::NAN);
        (total / 2.0).sqrt()
    });
    assert!(volatilities.iter().all(|value| value.is_finite()));
    let result = calibrate_ssvi(
        1.1,
        &strikes,
        2.0,
        &volatilities,
        SsviParameters {
            theta: 0.04,
            rho: 0.1,
            phi: 0.4,
        },
    )?;
    assert!(result.objective < 1e-16, "{result:?}");
    close(result.parameters.rho, parameters.rho, 1e-6);
    close(result.parameters.phi, parameters.phi, 1e-6);
    Ok(())
}

#[test]
fn sabr_jacobian_matches_finite_differences() -> Result<()> {
    let variables = [
        VariableId::new("alpha")?,
        VariableId::new("rho")?,
        VariableId::new("nu")?,
    ];
    let initial = [0.15, 0.1, 0.3];
    for strike in [0.8, 1.0, 1.1, 1.3] {
        let parameters = SabrParameters {
            alpha: Dual::variable(variables[0].clone(), initial[0]),
            beta: 0.5,
            rho: Dual::variable(variables[1].clone(), initial[1]),
            nu: Dual::variable(variables[2].clone(), initial[2]),
        };
        let model = sabr_volatility(
            parameters,
            Dual::from_f64(1.1),
            Dual::from_f64(strike),
            Dual::from_f64(2.0),
        )?;
        for (index, variable) in variables.iter().enumerate() {
            let bump = 1e-6;
            let mut up = initial;
            let mut down = initial;
            up[index] += bump;
            down[index] -= bump;
            let evaluate = |values: [f64; 3]| {
                sabr_volatility(
                    SabrParameters {
                        alpha: values[0],
                        beta: 0.5,
                        rho: values[1],
                        nu: values[2],
                    },
                    1.1,
                    strike,
                    2.0,
                )
            };
            let expected = (evaluate(up)? - evaluate(down)?) / (2.0 * bump);
            assert!(
                (model.derivative(variable) - expected).abs() <= 1e-7,
                "strike {strike}, parameter {index}, AD {}, finite difference {expected}",
                model.derivative(variable)
            );
        }
    }
    Ok(())
}

#[test]
fn black_vega_matches_central_finite_difference() -> Result<()> {
    let id = VariableId::new("volatility")?;
    let price = black_price(
        Dual::from_f64(1.1),
        Dual::from_f64(1.0),
        Dual::from_f64(0.95),
        Dual::variable(id.clone(), 0.2),
        Dual::from_f64(2.0),
        OptionType::Call,
    )?;
    let bump = 1e-5;
    let up = black_price(1.1, 1.0, 0.95, 0.2 + bump, 2.0, OptionType::Call)?;
    let down = black_price(1.1, 1.0, 0.95, 0.2 - bump, 2.0, OptionType::Call)?;
    let expected = (up - down) / (2.0 * bump);
    close(price.derivative(&id), expected, 1e-7);
    Ok(())
}

#[test]
fn surface_interpolates_and_checks_calendar_arbitrage() -> Result<()> {
    let surface = VolatilitySurface::new(
        Date::EPOCH,
        vec![1.0, 2.0],
        vec![0.9, 1.1],
        vec![vec![0.2, 0.22], vec![0.24, 0.26]],
    )?;
    close(surface.value(1.5, 1.0)?, 0.23, 1e-12);
    surface.validate_calendar_arbitrage()?;
    let mut cube = VolatilityCube::new();
    let id = StrongId::new("EURUSD")?;
    cube.insert(id.clone(), surface);
    close(cube.value(&id, 1.5, 1.0)?, 0.23, 1e-12);
    Ok(())
}

#[test]
fn surface_rejects_calendar_arbitrage_and_bad_inputs() -> Result<()> {
    let invalid = VolatilitySurface::new(
        Date::EPOCH,
        vec![1.0, 2.0],
        vec![0.9, 1.1],
        vec![vec![0.4, 0.4], vec![0.1, 0.1]],
    )?;
    assert!(invalid.validate_calendar_arbitrage().is_err());
    let negative = VolatilitySurface::new(
        Date::EPOCH,
        vec![1.0, 2.0],
        vec![0.9, 1.1],
        vec![vec![-0.1, 0.2], vec![0.2, 0.2]],
    );
    assert!(negative.is_err());
    Ok(())
}

#[test]
fn bachelier_and_shifted_black_round_trip_and_parity() -> Result<()> {
    for (fwd, strike, df, vol, time) in [
        (0.0385, 0.0400, 0.9620, 0.0085, 1.5),
        (-0.0045, -0.0020, 1.0030, 0.0065, 2.0),
        (0.0250, 0.0250, 0.9200, 0.0095, 5.0),
    ] {
        let call = bachelier_price(fwd, strike, df, vol, time, OptionType::Call)?;
        let put = bachelier_price(fwd, strike, df, vol, time, OptionType::Put)?;
        close(call - put, df * (fwd - strike), 1e-14);
        close(
            bachelier_implied_volatility(call, fwd, strike, df, time, OptionType::Call)?,
            vol,
            1e-12,
        );
        close(
            bachelier_implied_volatility(put, fwd, strike, df, time, OptionType::Put)?,
            vol,
            1e-12,
        );
    }

    let shift = 0.03;
    let sc = shifted_black_price(-0.004, -0.001, shift, 0.995, 0.24, 1.5, OptionType::Call)?;
    let sp = shifted_black_price(-0.004, -0.001, shift, 0.995, 0.24, 1.5, OptionType::Put)?;
    close(sc - sp, 0.995 * (-0.004 - (-0.001)), 1e-14);
    close(
        shifted_black_implied_volatility(sc, -0.004, -0.001, shift, 0.995, 1.5, OptionType::Call)?,
        0.24,
        1e-12,
    );
    close(
        black_implied_volatility(
            black_price(1.1, 1.0, 0.95, 0.22, 2.0, OptionType::Call)?,
            1.1,
            1.0,
            0.95,
            2.0,
            OptionType::Call,
        )?,
        0.22,
        1e-12,
    );
    Ok(())
}

#[test]
fn forward_implied_volatility_ad_matches_first_and_second_derivatives() -> Result<()> {
    let p_var = VariableId::new("px")?;
    let f_var = VariableId::new("fwd")?;
    let model = VolatilityModel::Normal;
    let base_p = bachelier_price(0.038, 0.040, 0.96, 0.0085, 2.0, OptionType::Call)?;

    let imp_d2 = forward_implied_volatility(
        model,
        Dual2::variable(p_var.clone(), base_p),
        Dual2::variable(f_var.clone(), 0.038),
        Dual2::from_f64(0.040),
        Dual2::from_f64(0.96),
        Dual2::from_f64(2.0),
        OptionType::Call,
    )?;
    close(imp_d2.value(), 0.0085, 1e-13);

    let eps = 1e-5;
    let p_up =
        bachelier_implied_volatility(base_p + eps, 0.038, 0.040, 0.96, 2.0, OptionType::Call)?;
    let p_dn =
        bachelier_implied_volatility(base_p - eps, 0.038, 0.040, 0.96, 2.0, OptionType::Call)?;
    close(imp_d2.derivative(&p_var), (p_up - p_dn) / (2.0 * eps), 1e-6);
    close(
        imp_d2.second_derivative(&p_var, &p_var),
        (p_up - 2.0 * 0.0085 + p_dn) / (eps * eps),
        1e-4,
    );

    // Also verify Dual forward sensitivity.
    let imp_d1 = forward_implied_volatility(
        model,
        Dual::from_f64(base_p),
        Dual::variable(f_var.clone(), 0.038),
        Dual::from_f64(0.040),
        Dual::from_f64(0.96),
        Dual::from_f64(2.0),
        OptionType::Call,
    )?;
    let eps_f = 1e-6;
    let f_up =
        bachelier_implied_volatility(base_p, 0.038 + eps_f, 0.040, 0.96, 2.0, OptionType::Call)?;
    let f_dn =
        bachelier_implied_volatility(base_p, 0.038 - eps_f, 0.040, 0.96, 2.0, OptionType::Call)?;
    close(
        imp_d1.derivative(&f_var),
        (f_up - f_dn) / (2.0 * eps_f),
        1e-7,
    );
    let _ = forward_option_price(model, 0.038, 0.040, 0.96, 0.0085, 2.0, OptionType::Call)?;
    Ok(())
}

#[test]
fn normal_and_shifted_sabr_calibration_recover_parameters() -> Result<()> {
    let target_b0 = SabrParameters {
        alpha: 0.0075,
        beta: 0.0,
        rho: -0.25,
        nu: 0.45,
    };
    let strikes_neg = [-0.012, -0.007, -0.002, 0.003, 0.008];
    let vols_neg = strikes_neg.map(|k| {
        sabr_normal_volatility(target_b0.clone(), -0.002, k, 0.0, 2.0).unwrap_or(f64::NAN)
    });
    let fit_b0 = calibrate_normal_sabr(
        NormalSabrSlice {
            beta: 0.0,
            shift: 0.0,
            forward: -0.002,
            strikes: &strikes_neg,
            time: 2.0,
            volatilities: &vols_neg,
        },
        SabrParameters {
            alpha: 0.006,
            beta: 0.0,
            rho: 0.05,
            nu: 0.30,
        },
    )?;
    assert!(fit_b0.objective < 1e-18);
    close(fit_b0.parameters.alpha, target_b0.alpha, 1e-7);
    close(fit_b0.parameters.rho, target_b0.rho, 1e-6);
    close(fit_b0.parameters.nu, target_b0.nu, 1e-6);

    let target_b05 = SabrParameters {
        alpha: 0.032,
        beta: 0.5,
        rho: -0.30,
        nu: 0.40,
    };
    let strikes_pos = [0.020, 0.030, 0.038, 0.045, 0.055];
    let vols_pos = strikes_pos.map(|k| {
        sabr_normal_volatility(target_b05.clone(), 0.038, k, 0.03, 2.5).unwrap_or(f64::NAN)
    });
    let fit_b05 = calibrate_normal_sabr(
        NormalSabrSlice {
            beta: 0.5,
            shift: 0.03,
            forward: 0.038,
            strikes: &strikes_pos,
            time: 2.5,
            volatilities: &vols_pos,
        },
        SabrParameters {
            alpha: 0.025,
            beta: 0.5,
            rho: 0.0,
            nu: 0.25,
        },
    )?;
    assert!(fit_b05.objective < 1e-18);
    close(fit_b05.parameters.alpha, target_b05.alpha, 1e-7);
    close(fit_b05.parameters.rho, target_b05.rho, 1e-6);
    close(fit_b05.parameters.nu, target_b05.nu, 1e-6);

    let sv = shifted_sabr_volatility(
        SabrParameters {
            alpha: 0.06,
            beta: 0.5,
            rho: -0.20,
            nu: 0.35,
        },
        -0.002,
        -0.008,
        0.03,
        2.0,
    )?;
    assert!(sv > 0.30 && sv < 0.50);
    Ok(())
}
