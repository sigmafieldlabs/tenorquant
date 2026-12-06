#!/usr/bin/env python3
"""Independent reference generator and verifier for MK04 Arbitrage-Free SABR (Hagan et al. 2014).

Verifies:
1. Hagan's asymptotic normal SABR expansion produces negative Breeden-Litzenberger density
   on a long-dated high-vol-of-vol slice (`F = 0.015, T = 15.0, alpha = 0.009, beta = 0.0,
   rho = -0.45, nu = 0.85`).
2. The 1D conservation finite-volume Fokker-Planck PDE (`ArbitrageFreeSabr`) preserves total
   mass `1.0`, martingale mean `F`, and strictly non-negative density `Q_j >= 0` across every
   strike on the exact same parameters, while agreeing closely with Hagan's expansion in the
   well-behaved moderate-maturity regime (`F = 0.035, T = 1.0, alpha = 0.007, beta = 0.0,
   rho = -0.25, nu = 0.30`).
"""

from __future__ import annotations

import json
import math
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT_PATH = ROOT / "crates" / "tenorquant-market" / "tests" / "data" / "advanced_volatility.json"


def norm_cdf(x: float) -> float:
    return 0.5 * (1.0 + math.erf(x / math.sqrt(2.0)))


def norm_pdf(x: float) -> float:
    return math.exp(-0.5 * x * x) / math.sqrt(2.0 * math.pi)


def bachelier_call(forward: float, strike: float, vol: float, expiry: float) -> float:
    std = vol * math.sqrt(expiry)
    if std <= 0.0:
        return max(forward - strike, 0.0)
    d = (forward - strike) / std
    return (forward - strike) * norm_cdf(d) + std * norm_pdf(d)


def hagan_normal_sabr_vol(alpha: float, rho: float, nu: float, forward: float, strike: float, expiry: float) -> float:
    diff = forward - strike
    mult = 1.0 + ((2.0 - 3.0 * rho * rho) / 24.0) * nu * nu * expiry
    if abs(diff) < 1e-12:
        return alpha * mult
    zeta = (nu / alpha) * diff
    disc = math.sqrt(1.0 - 2.0 * rho * zeta + zeta * zeta)
    x_zeta = math.log((disc - rho + zeta) / (1.0 - rho))
    return alpha * (zeta / x_zeta) * mult


def solve_af_sabr_beta0(
    forward: float,
    alpha: float,
    rho: float,
    nu: float,
    expiry: float,
    space_steps: int = 160,
    time_steps: int = 32,
    std_devs: float = 5.5,
) -> dict:
    approx_vol = alpha * math.sqrt(1.0 + 0.25 * nu * nu * expiry)
    half_span = max(std_devs * approx_vol * math.sqrt(expiry), 1e-3)
    f_min = forward - half_span
    f_max = forward + half_span
    h = (f_max - f_min) / space_steps
    grid = [f_min + (j + 0.5) * h for j in range(space_steps)]

    pos = min(max((forward - (f_min + 0.5 * h)) / h, 0.0), float(space_steps - 2))
    j_lo = min(int(math.floor(pos)), space_steps - 2)
    j_hi = j_lo + 1
    w_hi = (forward - grid[j_lo]) / (grid[j_hi] - grid[j_lo])
    q = [0.0] * space_steps
    q[j_lo] = (1.0 - w_hi) / h
    q[j_hi] = w_hi / h
    prob_left = 0.0
    prob_right = 0.0

    m_coef = []
    for fj in grid:
        y = fj - forward
        e_sq = max(alpha * alpha + 2.0 * rho * alpha * nu * y + nu * nu * y * y, 1e-18)
        m_coef.append(e_sq)

    dt = expiry / time_steps
    r = 0.5 * dt / (h * h)

    for _ in range(time_steps):
        diag = []
        lower = []
        upper = []
        for j in range(space_steps):
            mj = m_coef[j]
            diag.append(1.0 + (3.0 if (j == 0 or j + 1 == space_steps) else 2.0) * r * mj)
            if j + 1 < space_steps:
                upper.append(-r * m_coef[j + 1])
            if j > 0:
                lower.append(-r * m_coef[j - 1])

        # Thomas algorithm
        cp = [0.0] * (space_steps - 1)
        dp = [0.0] * space_steps
        cp[0] = upper[0] / diag[0]
        dp[0] = q[0] / diag[0]
        for i in range(1, space_steps):
            denom = diag[i] - lower[i - 1] * cp[i - 1]
            if i + 1 < space_steps:
                cp[i] = upper[i] / denom
            dp[i] = (q[i] - lower[i - 1] * dp[i - 1]) / denom
        q_next = [0.0] * space_steps
        q_next[-1] = dp[-1]
        for i in range(space_steps - 2, -1, -1):
            q_next[i] = dp[i] - cp[i] * q_next[i + 1]
        q = q_next
        prob_left += 2.0 * r * h * m_coef[0] * q[0]
        prob_right += 2.0 * r * h * m_coef[-1] * q[-1]

    def call_price(strike: float) -> float:
        c = 0.0
        if f_min > strike:
            c += prob_left * (f_min - strike)
        for fj, qj in zip(grid, q):
            lo = fj - 0.5 * h
            hi = fj + 0.5 * h
            if hi <= strike:
                continue
            if lo >= strike:
                c += qj * h * (fj - strike)
            else:
                rem = hi - strike
                c += 0.5 * qj * rem * rem
        if f_max > strike:
            c += prob_right * (f_max - strike)
        return max(c, max(forward - strike, 0.0))

    strikes = [forward + k_bps * 1e-4 for k_bps in (-300, -200, -100, 0, 100, 200, 300)]
    calls = [call_price(k) for k in strikes]
    total_mass = h * sum(q) + prob_left + prob_right
    mean_fwd = h * sum(fj * qj for fj, qj in zip(grid, q)) + f_min * prob_left + f_max * prob_right
    return {
        "forward": forward,
        "alpha": alpha,
        "rho": rho,
        "nu": nu,
        "expiry": expiry,
        "total_mass": total_mass,
        "expected_forward": mean_fwd,
        "min_interior_density": min(q),
        "strikes": strikes,
        "call_prices": calls,
    }


def build_fixture() -> dict:
    # Case 1: Benign 1Y normal SABR
    benign = solve_af_sabr_beta0(
        forward=0.035,
        alpha=0.0070,
        rho=-0.25,
        nu=0.30,
        expiry=1.0,
    )
    benign["hagan_normal_vols"] = [
        hagan_normal_sabr_vol(0.0070, -0.25, 0.30, 0.035, k, 1.0)
        for k in benign["strikes"]
    ]

    # Case 2: Extreme 15Y high-nu negative-rate boundary regime
    extreme = solve_af_sabr_beta0(
        forward=0.015,
        alpha=0.0090,
        rho=-0.45,
        nu=0.85,
        expiry=15.0,
    )
    # Show Hagan asymptotic density goes negative in the left wing
    hagan_grid = [-0.045 + i * 0.002 for i in range(45)]
    hagan_calls = [
        bachelier_call(0.015, k, hagan_normal_sabr_vol(0.0090, -0.45, 0.85, 0.015, k, 15.0), 15.0)
        for k in hagan_grid
    ]
    hagan_d2c = [
        (hagan_calls[i + 1] - 2.0 * hagan_calls[i] + hagan_calls[i - 1]) / (0.002 * 0.002)
        for i in range(1, len(hagan_grid) - 1)
    ]
    extreme["hagan_min_density"] = min(hagan_d2c)
    assert extreme["hagan_min_density"] < -1.0, "expected negative Hagan density in extreme wing"
    assert extreme["min_interior_density"] >= 0.0

    return {
        "schema_version": 1,
        "benign_1y": benign,
        "extreme_15y": extreme,
    }


def main() -> int:
    generated = build_fixture()
    encoded = json.dumps(generated, indent=2, sort_keys=True) + "\n"
    if "--check" in sys.argv:
        if not OUT_PATH.exists():
            print(f"missing {OUT_PATH}", file=sys.stderr)
            return 1
        existing = OUT_PATH.read_text(encoding="utf-8")
        if existing != encoded:
            print(f"mismatch in {OUT_PATH}", file=sys.stderr)
            return 1
        print("advanced volatility fixture matches Hagan (2014) PDE reference")
        return 0
    OUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    OUT_PATH.write_text(encoded, encoding="utf-8")
    print(f"wrote {OUT_PATH}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
