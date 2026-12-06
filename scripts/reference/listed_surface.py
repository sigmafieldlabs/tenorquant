#!/usr/bin/env python3
"""Generate synthetic listed-index option references with QuantLib BlackCalculator."""

import json
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-equity/tests/data/listed_surface.json"


def main() -> None:
    cases = []
    for name, multiplier, values in [
        (
            "HSI",
            50.0,
            [[0.18, 0.20, 0.24], [0.19, 0.21, 0.25], [0.20, 0.22, 0.26]],
        ),
        (
            "SPX",
            100.0,
            [[0.22, 0.25, 0.30], [0.23, 0.26, 0.31], [0.24, 0.27, 0.32]],
        ),
    ]:
        expiries = [0.5, 1.0, 2.0]
        strikes = [80.0, 100.0, 120.0]
        forward = 100.0
        discount = 0.97
        prices = []
        for expiry, row in zip(expiries, values):
            price_row = []
            for strike, volatility in zip(strikes, row):
                option_prices = {}
                for label, option_type in [("call", ql.Option.Call), ("put", ql.Option.Put)]:
                    calculator = ql.BlackCalculator(
                        ql.PlainVanillaPayoff(option_type, strike),
                        forward,
                        volatility * expiry**0.5,
                        discount,
                    )
                    option_prices[label] = calculator.value() * multiplier
                price_row.append(option_prices)
            prices.append(price_row)
        cases.append(
            {
                "contract": name,
                "multiplier": multiplier,
                "forward": forward,
                "discount_factor": discount,
                "expiries": expiries,
                "strikes": strikes,
                "volatilities": values,
                "prices": prices,
            }
        )
    result = {
        "source": f"QuantLib-Python {ql.__version__} BlackCalculator; synthetic listed-surface inputs, not live market observations",
        "cases": cases,
    }
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
