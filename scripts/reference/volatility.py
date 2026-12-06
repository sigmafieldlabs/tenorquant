#!/usr/bin/env python3
"""Generate independent Black, SABR, and natural-SSVI reference values."""

import json
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-market/tests/data/volatility.json"


def ssvi(theta: float, rho: float, phi: float, log_moneyness: float) -> float:
    scaled = phi * log_moneyness
    return theta / 2.0 * (
        1.0 + rho * scaled + ((scaled + rho) ** 2 + 1.0 - rho**2) ** 0.5
    )


def main() -> None:
    sabr_cases = []
    for forward, strike, time, alpha, beta, rho, nu in [
        (1.1, 0.8, 2.0, 0.2, 0.5, -0.2, 0.4),
        (1.1, 1.0, 2.0, 0.2, 0.5, -0.2, 0.4),
        (1.1, 1.1, 2.0, 0.2, 0.5, -0.2, 0.4),
        (1.1, 1.3, 2.0, 0.2, 0.5, -0.2, 0.4),
        (0.04, 0.04, 5.0, 0.03, 0.7, 0.1, 0.2),
    ]:
        sabr_cases.append(
            {
                "forward": forward,
                "strike": strike,
                "time": time,
                "alpha": alpha,
                "beta": beta,
                "rho": rho,
                "nu": nu,
                "volatility": ql.sabrVolatility(strike, forward, time, alpha, beta, nu, rho),
            }
        )
    black_cases = []
    for option_type, ql_type in [("call", ql.Option.Call), ("put", ql.Option.Put)]:
        black_cases.append(
            {
                "type": option_type,
                "forward": 1.1,
                "strike": 1.0,
                "discount_factor": 0.95,
                "volatility": 0.2,
                "time": 2.0,
                "price": ql.blackFormula(ql_type, 1.0, 1.1, 0.2 * 2.0**0.5, 0.95),
            }
        )
    ssvi_cases = []
    for theta, rho, phi, log_moneyness in [
        (0.04, -0.3, 0.5, -0.2),
        (0.04, -0.3, 0.5, 0.0),
        (0.04, -0.3, 0.5, 0.3),
        (0.09, 0.2, 0.8, 0.4),
    ]:
        ssvi_cases.append(
            {
                "theta": theta,
                "rho": rho,
                "phi": phi,
                "log_moneyness": log_moneyness,
                "total_variance": ssvi(theta, rho, phi, log_moneyness),
            }
        )
    result = {
        "source": f"QuantLib-Python {ql.__version__} for Black/SABR; direct natural-SSVI formula for SSVI",
        "sabr": sabr_cases,
        "black": black_cases,
        "ssvi": ssvi_cases,
    }
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
