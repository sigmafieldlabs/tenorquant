#!/usr/bin/env python3
"""Generate independent P3 market-risk reference values (EWMA, PCA, Component VaR, Kupiec/Christoffersen)."""

from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path
from statistics import NormalDist

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-analytics/tests/data/market_risk_p3.json"


def sample_covariance(rows: list[list[float]]) -> tuple[list[float], list[list[float]]]:
    n = len(rows)
    d = len(rows[0])
    means = [sum(row[j] for row in rows) / n for j in range(d)]
    cov = [[0.0] * d for _ in range(d)]
    for row in rows:
        for i in range(d):
            for j in range(d):
                cov[i][j] += (row[i] - means[i]) * (row[j] - means[j]) / (n - 1)
    return means, cov


def ewma_covariance(rows: list[list[float]], lam: float) -> tuple[list[float], list[list[float]]]:
    n = len(rows)
    d = len(rows[0])
    raw_w = [lam ** (n - 1 - idx) for idx in range(n)]
    w_sum = sum(raw_w)
    weights = [w / w_sum for w in raw_w]
    means = [sum(weights[t] * rows[t][j] for t in range(n)) for j in range(d)]
    cov = [[0.0] * d for _ in range(d)]
    for t in range(n):
        for i in range(d):
            for j in range(d):
                cov[i][j] += weights[t] * (rows[t][i] - means[i]) * (rows[t][j] - means[j])
    return means, cov


def jacobi_pca(cov: list[list[float]]) -> tuple[list[float], list[float], list[list[float]]]:
    n = len(cov)
    a = [[0.5 * (cov[i][j] + cov[j][i]) for j in range(n)] for i in range(n)]
    v = [[1.0 if i == j else 0.0 for j in range(n)] for i in range(n)]
    for _ in range(80):
        max_off = max(abs(a[p][q]) for p in range(n) for q in range(p + 1, n))
        if max_off <= 1e-15:
            break
        for p in range(n):
            for q in range(p + 1, n):
                apq = a[p][q]
                if abs(apq) <= 1e-16:
                    continue
                tau = (a[q][q] - a[p][p]) / (2.0 * apq)
                t = (
                    1.0 / (tau + math.sqrt(1.0 + tau * tau))
                    if tau >= 0.0
                    else -1.0 / (-tau + math.sqrt(1.0 + tau * tau))
                )
                c = 1.0 / math.sqrt(1.0 + t * t)
                s = t * c
                app = a[p][p]
                aqq = a[q][q]
                a[p][p] = app - t * apq
                a[q][q] = aqq + t * apq
                a[p][q] = 0.0
                a[q][p] = 0.0
                for r in range(n):
                    if r != p and r != q:
                        arp = a[r][p]
                        arq = a[r][q]
                        a[r][p] = a[p][r] = c * arp - s * arq
                        a[r][q] = a[q][r] = s * arp + c * arq
                for r in range(n):
                    vrp = v[r][p]
                    vrq = v[r][q]
                    v[r][p] = c * vrp - s * vrq
                    v[r][q] = s * vrp + c * vrq

    pairs = []
    for col in range(n):
        ev = max(0.0, a[col][col])
        vec = [v[row][col] for row in range(n)]
        max_idx = 0
        max_abs = -1.0
        for idx, val in enumerate(vec):
            if abs(val) > max_abs + 1e-14:
                max_abs = abs(val)
                max_idx = idx
        if vec[max_idx] < 0.0:
            vec = [-val for val in vec]
        pairs.append((ev, vec))
    pairs.sort(key=lambda item: item[0], reverse=True)
    eigenvalues = [ev for ev, _ in pairs]
    total = sum(eigenvalues)
    explained = [ev / total for ev in eigenvalues]
    loadings = [[pairs[col][1][row] for col in range(n)] for row in range(n)]
    return eigenvalues, explained, loadings


def generate_fixture() -> dict:
    # 252 daily 3-pillar curve changes (2Y, 5Y, 10Y) driven by deterministic trigonometric factors
    rows: list[list[float]] = []
    for t in range(252):
        level = 6.0e-4 * math.sin(0.17 * t + 0.3) + 2.5e-4 * math.cos(0.07 * t)
        slope = 2.2e-4 * math.cos(0.29 * t - 0.4)
        curv = 0.8e-4 * math.sin(0.53 * t + 1.1)
        rows.append([
            level - 0.7 * slope + 0.5 * curv,
            level + 0.0 * slope - 1.0 * curv,
            level + 0.7 * slope + 0.5 * curv,
        ])

    s_means, s_cov = sample_covariance(rows)
    e_means, e_cov = ewma_covariance(rows, 0.94)
    evals, explained, loadings = jacobi_pca(s_cov)

    sens = [250_000.0, -500_000.0, 300_000.0]
    pc_exp = [
        sum(loadings[row][col] * sens[row] for row in range(3)) for col in range(3)
    ]
    pc_vars = [pc_exp[k] ** 2 * evals[k] for k in range(3)]
    tot_var = sum(pc_vars)

    # Component & incremental VaR reference
    c_means = [12.0, -8.0, 5.0]
    c_cov = [
        [2500.0, 900.0, 400.0],
        [900.0, 1600.0, 600.0],
        [400.0, 600.0, 900.0],
    ]
    weights = [1.5, -1.0, 2.0]
    conf = 0.99
    z = NormalDist().inv_cdf(conf)
    sigma_w = [sum(c_cov[i][j] * weights[j] for j in range(3)) for i in range(3)]
    port_var = sum(weights[i] * sigma_w[i] for i in range(3))
    port_sd = math.sqrt(port_var)
    port_mean = sum(weights[i] * c_means[i] for i in range(3))
    total_var_99 = -port_mean + z * port_sd
    marginal_var = [-c_means[i] + z * sigma_w[i] / port_sd for i in range(3)]
    component_var = [weights[i] * marginal_var[i] for i in range(3)]
    incremental_var = []
    for i in range(3):
        w_red = [0.0 if j == i else weights[j] for j in range(3)]
        m_red = sum(w_red[j] * c_means[j] for j in range(3))
        v_red = sum(
            w_red[r] * c_cov[r][c] * w_red[c] for r in range(3) for c in range(3)
        )
        var_red = -m_red + z * math.sqrt(v_red)
        incremental_var.append(total_var_99 - var_red)

    # 250-day VaR backtest series with clustered & isolated breaches
    bt_pnl: list[float] = []
    bt_var: list[float] = []
    breach_days = {14, 15, 62, 118, 119, 203}
    for d in range(250):
        bt_var.append(100.0)
        if d in breach_days:
            bt_pnl.append(-125.0)
        else:
            bt_pnl.append(15.0 * math.sin(0.2 * d))

    n = len(bt_pnl)
    x = len(breach_days)
    p = 1.0 - 0.99
    p_hat = x / n
    lr_pof = -2.0 * (
        (n - x) * math.log(1.0 - p)
        + x * math.log(p)
        - ((n - x) * math.log(1.0 - p_hat) + x * math.log(p_hat))
    )
    p_val_pof = math.erfc(math.sqrt(0.5 * lr_pof))

    hits = [-bt_pnl[t] > bt_var[t] for t in range(n)]
    n00 = sum(1 for t in range(n - 1) if not hits[t] and not hits[t + 1])
    n01 = sum(1 for t in range(n - 1) if not hits[t] and hits[t + 1])
    n10 = sum(1 for t in range(n - 1) if hits[t] and not hits[t + 1])
    n11 = sum(1 for t in range(n - 1) if hits[t] and hits[t + 1])
    pi = (n01 + n11) / (n00 + n01 + n10 + n11)
    pi0 = n01 / (n00 + n01)
    pi1 = n11 / (n10 + n11)
    log_l0 = (n00 + n10) * math.log(1.0 - pi) + (n01 + n11) * math.log(pi)
    log_l1 = (
        n00 * math.log(1.0 - pi0)
        + n01 * math.log(pi0)
        + n10 * math.log(1.0 - pi1)
        + n11 * math.log(pi1)
    )
    lr_ind = -2.0 * (log_l0 - log_l1)
    lr_cc = lr_pof + lr_ind
    p_val_cc = math.exp(-0.5 * lr_cc)

    return {
        "source": "Python 3 math + statistics.NormalDist exact EWMA, Jacobi PCA, Euler Component VaR, and Kupiec/Christoffersen backtests",
        "history_rows": rows,
        "sample_means": s_means,
        "sample_covariance": s_cov,
        "ewma_lambda": 0.94,
        "ewma_means": e_means,
        "ewma_covariance": e_cov,
        "pca": {
            "eigenvalues": evals,
            "explained_variance_ratio": explained,
            "loadings": loadings,
            "sensitivities": sens,
            "pc_exposures": pc_exp,
            "variance_shares": [v / tot_var for v in pc_vars],
            "total_std_dev": math.sqrt(tot_var),
        },
        "component_var": {
            "means": c_means,
            "covariance": c_cov,
            "weights": weights,
            "confidence": conf,
            "total_var": total_var_99,
            "marginal_var": marginal_var,
            "component_var": component_var,
            "incremental_var": incremental_var,
        },
        "backtest": {
            "confidence": 0.99,
            "pnl": bt_pnl,
            "var_forecasts": bt_var,
            "exceptions": x,
            "lr_pof": lr_pof,
            "p_value_pof": p_val_pof,
            "transitions": [n00, n01, n10, n11],
            "lr_ind": lr_ind,
            "lr_cc": lr_cc,
            "p_value_cc": p_val_cc,
        },
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Verify fixture is up to date.")
    args = parser.parse_args()

    payload = json.dumps(generate_fixture(), indent=2) + "\n"
    if args.check:
        if not OUTPUT.exists() or OUTPUT.read_text(encoding="utf-8") != payload:
            sys.stderr.write(f"{OUTPUT} is stale; regenerate with scripts/reference/market_risk_p3.py\n")
            return 1
        return 0
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(payload, encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
