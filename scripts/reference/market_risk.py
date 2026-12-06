#!/usr/bin/env python3
"""Generate independent NumPy and standard-library market-risk reference values."""

import json
import math
from pathlib import Path
from statistics import NormalDist

import numpy as np

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-analytics/tests/data/market_risk.json"


def main() -> None:
    pnl = np.roll((np.arange(100, dtype=float) - 49.5) * 10.0, 17)
    losses = np.sort(-pnl)
    confidence = 0.95
    raw_tail_count = (1.0 - confidence) * len(pnl)
    rounded_tail_count = round(raw_tail_count)
    tail_count = max(
        1,
        int(
            rounded_tail_count
            if abs(raw_tail_count - rounded_tail_count)
            <= 1e-12 * max(abs(raw_tail_count), 1.0)
            else math.ceil(raw_tail_count)
        ),
    )
    tail = losses[-tail_count:]
    means = np.array([100.0, -50.0])
    covariance = np.array([[40_000.0, 10_000.0], [10_000.0, 90_000.0]])
    weights = np.array([0.5, 2.0])
    mean = float(weights @ means)
    variance = float(weights @ covariance @ weights)
    z = NormalDist().inv_cdf(confidence)
    sigma = math.sqrt(variance)
    result = {
        "source": f"NumPy {np.__version__} empirical tail and statistics.NormalDist normal model",
        "pnl": pnl.tolist(),
        "historical": {
            "confidence": confidence,
            "tail_count": tail_count,
            "value_at_risk": float(tail[0]),
            "expected_shortfall": float(np.mean(tail)),
        },
        "parametric": {
            "means": means.tolist(),
            "covariance": covariance.tolist(),
            "weights": weights.tolist(),
            "confidence": confidence,
            "mean_pnl": mean,
            "variance_pnl": variance,
            "value_at_risk": -mean + z * sigma,
            "expected_shortfall": -mean
            + sigma * math.exp(-0.5 * z * z) / math.sqrt(2.0 * math.pi) / (1.0 - confidence),
        },
        "scenarios": {
            "base_quote": 0.04,
            "absolute_amount": 0.001,
            "absolute_result": 0.04 + 0.001,
            "relative_amount": 0.10,
            "relative_result": 0.04 * 1.10,
            "shifted_log_shift": 0.01,
            "shifted_log_amount": math.log(1.05),
            "shifted_log_result": (0.04 + 0.01) * 1.05 - 0.01,
        },
    }
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
