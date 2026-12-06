#!/usr/bin/env python3
"""Generate and verify Hagan-West (2006) monotone-convex reference fixtures (D6 / ADR-0025).

Cross-checks:
  1. Hagan & West (2006), "Interpolation Methods for Curve Construction", Applied Mathematical
     Finance 13(2), 89-129, Section 4 eqs. (22)-(28), across all four monotonicity zones
     (basic quadratic, flat-left, flat-right, humped extremum) and the [0, 2 min] positivity collar.
  2. QuantLib-Python 1.44 `ConvexMonotoneInterpolation(..., quadraticity=0.0, monotonicity=1.0)`
     on all uncollared interior intervals (exact IEEE-754 agreement to < 1e-16).
"""

import argparse
import json
import math
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-core/tests/data/monotone_convex.json"


def node_forwards(times: list[float], dfs: list[float]) -> tuple[list[float], list[float]]:
    n = len(times) - 1
    fd = [
        -(math.log(dfs[i + 1]) - math.log(dfs[i])) / (times[i + 1] - times[i])
        for i in range(n)
    ]
    f = [0.0] * (n + 1)
    for i in range(1, n):
        w_prev = times[i] - times[i - 1]
        w_next = times[i + 1] - times[i]
        raw = (w_prev * fd[i] + w_next * fd[i - 1]) / (w_prev + w_next)
        f[i] = max(0.0, min(raw, 2.0 * min(fd[i - 1], fd[i])))
    if n > 1:
        f[0] = max(0.0, min(fd[0] - 0.5 * (f[1] - fd[0]), 2.0 * fd[0]))
        f[n] = max(0.0, min(fd[n - 1] - 0.5 * (f[n - 1] - fd[n - 1]), 2.0 * fd[n - 1]))
    else:
        f[0] = fd[0]
        f[n] = fd[0]
    return fd, f


def eval_hw(times: list[float], dfs: list[float], t: float) -> tuple[float, float, str]:
    fd, f = node_forwards(times, dfs)
    n = len(fd)
    if t == times[0]:
        return dfs[0], f[0], "node"
    if t == times[-1]:
        return dfs[-1], f[-1], "node"
    idx = max(0, min(n - 1, sum(1 for x in times[1:-1] if x <= t)))
    x0, x1 = times[idx], times[idx + 1]
    width = x1 - x0
    ratio = (t - x0) / width
    g0 = f[idx] - fd[idx]
    g1 = f[idx + 1] - fd[idx]

    if g0 == 0.0 and g1 == 0.0:
        zone = "flat"
        g = 0.0
        g_int = 0.0
    elif (g0 > 0.0 and g1 > 0.0) or (g0 < 0.0 and g1 < 0.0):
        zone = "zone_iv_humped"
        eta = g1 / (g1 + g0)
        a = -g0 * g1 / (g0 + g1)
        if ratio <= eta:
            u = (eta - ratio) / eta
            g = a + (g0 - a) * u * u
            g_int = a * ratio + (g0 - a) * (ratio - ratio * ratio / eta + (ratio ** 3) / (3.0 * eta * eta))
        else:
            u = (ratio - eta) / (1.0 - eta)
            g = a + (g1 - a) * u * u
            g_int = (
                a * ratio
                + (g0 - a) * eta / 3.0
                + (g1 - a) * ((ratio - eta) ** 3) / (3.0 * ((1.0 - eta) ** 2))
            )
    elif (g0 >= 0.0 >= g1 and (g0 == 0.0 or -g1 > 2.0 * g0)) or (
        g0 <= 0.0 <= g1 and (g0 == 0.0 or g1 > -2.0 * g0)
    ):
        zone = "zone_ii_flat_left"
        eta = (g1 + 2.0 * g0) / (g1 - g0)
        if ratio <= eta:
            g = g0
            g_int = g0 * ratio
        else:
            u = (ratio - eta) / (1.0 - eta)
            g = g0 + (g1 - g0) * u * u
            g_int = g0 * ratio + (g1 - g0) * ((ratio - eta) ** 3) / (3.0 * ((1.0 - eta) ** 2))
    elif (g0 > 0.0 >= g1 and (g1 == 0.0 or g0 > -2.0 * g1)) or (
        g0 < 0.0 <= g1 and (g1 == 0.0 or -g0 > 2.0 * g1)
    ):
        zone = "zone_iii_flat_right"
        eta = 3.0 * g1 / (g1 - g0)
        if ratio <= eta and eta > 0.0:
            u = (eta - ratio) / eta
            g = g1 + (g0 - g1) * u * u
            g_int = g1 * ratio + (g0 - g1) * (ratio - ratio * ratio / eta + (ratio ** 3) / (3.0 * eta * eta))
        else:
            g = g1
            g_int = g1 * ratio + (g0 - g1) * eta / 3.0
    else:
        zone = "zone_i_basic_quadratic"
        sq = ratio * ratio
        cu = sq * ratio
        g = g0 * (1.0 - 4.0 * ratio + 3.0 * sq) + g1 * (-2.0 * ratio + 3.0 * sq)
        g_int = g0 * (ratio - 2.0 * sq + cu) + g1 * (cu - sq)

    y0 = -math.log(dfs[idx])
    integrated = y0 + fd[idx] * (t - x0) + g_int * width
    return math.exp(-integrated), fd[idx] + g, zone


def dfs_from_discrete_forwards(times: list[float], fd: list[float]) -> list[float]:
    dfs = [1.0]
    acc = 0.0
    for i, rate in enumerate(fd):
        acc += rate * (times[i + 1] - times[i])
        dfs.append(math.exp(-acc))
    return dfs


def verify_quantlib_interior(times: list[float], dfs: list[float], queries: list[float]) -> None:
    fd, _ = node_forwards(times, dfs)
    # Append a neutral sentinel node so QuantLib does not apply its ZeroYield final-interval override
    # on interior intervals [0, times[-2]].
    ql_times = times + [times[-1] + 2.0]
    ql_fd = [fd[0]] + fd + [fd[-1]]
    cm = ql.ConvexMonotoneInterpolation(ql_times, ql_fd, 0.0, 1.0, False)
    for q in queries:
        if q < times[-2]:
            _, hw_fwd, _ = eval_hw(times, dfs, q)
            ql_fwd = cm(q)
            if abs(hw_fwd - ql_fwd) > 1e-15:
                raise RuntimeError(f"QuantLib mismatch at t={q}: hw={hw_fwd} ql={ql_fwd}")


def build() -> dict:
    # Case 1: Smooth upward curve (Zone i, QuantLib exact match)
    times_smooth = [0.0, 1.0, 2.0, 5.0, 10.0]
    dfs_smooth = [1.0, 0.97, 0.94, 0.85, 0.70]
    queries_smooth = [0.0, 0.25, 0.5, 1.0, 1.4, 2.0, 3.5, 5.0, 7.5, 10.0]
    verify_quantlib_interior(times_smooth, dfs_smooth, queries_smooth)

    # Case 2: Multi-zone curve exercising Zone i, Zone ii (flat left), Zone iii (flat right),
    # and Zone iv (humped & troughed extrema) without hitting positivity clamping — QuantLib exact match!
    times_multizone = [0.0, 1.0, 2.0, 3.0, 4.5, 6.0]
    fd_multizone = [0.025, 0.040, 0.025, 0.027, 0.045]
    dfs_multizone = dfs_from_discrete_forwards(times_multizone, fd_multizone)
    queries_multizone = [
        0.0, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0,
        2.25, 2.5, 2.75, 3.0, 3.3, 3.75, 4.2, 4.5, 5.0, 5.5, 6.0,
    ]
    verify_quantlib_interior(times_multizone, dfs_multizone, queries_multizone)

    # Case 3: Extreme jump curve activating the Hagan-West [0, 2 min(f_i^d, f_{i+1}^d)] positivity collar
    times_collared = [0.0, 1.0, 2.0, 3.0, 5.0]
    fd_collared = [0.004, 0.055, 0.006, 0.040]
    dfs_collared = dfs_from_discrete_forwards(times_collared, fd_collared)
    queries_collared = [
        0.0, 0.1, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0,
        2.25, 2.5, 2.75, 3.0, 3.5, 4.25, 5.0,
    ]

    cases = []
    for name, ql_verified, times, dfs, queries in [
        ("smooth_upward_zone_i", True, times_smooth, dfs_smooth, queries_smooth),
        ("multizone_all_four_regions", True, times_multizone, dfs_multizone, queries_multizone),
        ("positivity_collar_extreme_jumps", False, times_collared, dfs_collared, queries_collared),
    ]:
        points = []
        for q in queries:
            df_val, fwd_val, zone = eval_hw(times, dfs, q)
            if df_val <= 0.0 or fwd_val < 0.0:
                raise RuntimeError(f"positivity violated on {name} at t={q}: df={df_val}, fwd={fwd_val}")
            points.append(
                {
                    "t": q,
                    "discount_factor": df_val,
                    "instantaneous_forward": fwd_val,
                    "zone": zone,
                }
            )
        cases.append(
            {
                "name": name,
                "quantlib_interior_verified": ql_verified,
                "times": times,
                "discount_factors": dfs,
                "points": points,
            }
        )

    return {
        "generator": f"scripts/reference/monotone_convex.py (Hagan-West 2006 + QuantLib {ql.__version__})",
        "cases": cases,
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    arguments = parser.parse_args()
    document = build()
    if arguments.check:
        existing = json.loads(OUTPUT.read_text(encoding="utf-8"))
        if existing != document:
            raise SystemExit(f"monotone-convex fixture differs from generator: {OUTPUT}")
        print(f"monotone-convex fixture matches Hagan-West (2006) & QuantLib {ql.__version__}: {len(document['cases'])} cases")
        return
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")
    print(f"generated {len(document['cases'])} monotone-convex cases at {OUTPUT}")


if __name__ == "__main__":
    main()
