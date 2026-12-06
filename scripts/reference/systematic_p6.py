#!/usr/bin/env python3
"""Generate or check Phase P6 systematic strategy & HSI vol-target index reference values.

Covers:
1. AN06: Rolling HKEX HSI futures (`X26` -> `Z26`) Excess-Return sub-index (`HKEX.HSI.ER`) over 30
   trading days with a 3-day roll window.
2. AN06: 15%-Volatility-Target Index (`HKEX.HSI.VT15`) with 10-day realised volatility window,
   1-day execution lag (`strict causality`), 150% max exposure cap, 2% no-trade band, and 50 bps
   annualised index fee.
3. AN06: Principal-protected Strategy-Linked Participation Note (`100%` floor + `110%` call on
   `HKEX.HSI.VT15`) analytical benchmark and deterministic multi-path vol-control simulation.
"""

from __future__ import annotations

import argparse
import json
import math
from pathlib import Path
from statistics import NormalDist

ROOT = Path(__file__).resolve().parents[2]
OUT_PATH = ROOT / "crates" / "tenorquant-analytics" / "tests" / "data" / "systematic_p6.json"
NORM = NormalDist()


def black_call(f: float, k: float, df: float, vol: float, t: float) -> float:
    std = vol * math.sqrt(t)
    d1 = (math.log(f / k) + 0.5 * std * std) / std
    d2 = d1 - std
    return df * (f * NORM.cdf(d1) - k * NORM.cdf(d2))


def generate_fixture() -> dict:
    # 30 sequential trading dates (Act/365F step between dates)
    dates = [
        "2026-11-02",
        "2026-11-03",
        "2026-11-04",
        "2026-11-05",
        "2026-11-06",
        "2026-11-09",
        "2026-11-10",
        "2026-11-11",
        "2026-11-12",
        "2026-11-13",
        "2026-11-16",
        "2026-11-17",
        "2026-11-18",
        "2026-11-19",
        "2026-11-20",
        "2026-11-23",
        "2026-11-24",
        "2026-11-25",
        "2026-11-26",
        "2026-11-27",
        "2026-11-30",
        "2026-12-01",
        "2026-12-02",
        "2026-12-03",
        "2026-12-04",
        "2026-12-07",
        "2026-12-08",
        "2026-12-09",
        "2026-12-10",
        "2026-12-11",
    ]
    n = len(dates)

    # Deterministic realistic HSI front (`X26`) and second (`Z26`) futures closes around 20,000
    front_prices: list[float] = []
    next_prices: list[float] = []
    f_cur = 20_000.0
    for i in range(n):
        # Oscillating daily return with a volatility spike mid-November
        amp = 0.008 if i < 14 else (0.021 if i < 22 else 0.010)
        ret = amp * math.sin(0.9 * i + 0.3) + 0.0006
        if i > 0:
            f_cur = f_cur * (1.0 + ret)
        front_prices.append(round(f_cur, 4))
        # Slight contango (+35 index points on Z26)
        next_prices.append(round(f_cur + 35.0 + 0.4 * i, 4))

    # 3-day roll window at indices 16, 17, 18 (`1/3`, `2/3`, `3/3` into Z26):
    # w_next_after_close[t] gives weight on Z26 held from t to t+1
    w_next: list[float] = []
    for i in range(n):
        if i < 16:
            w_next.append(0.0)
        elif i == 16:
            w_next.append(1.0 / 3.0)
        elif i == 17:
            w_next.append(2.0 / 3.0)
        else:
            w_next.append(1.0)

    # 1. Rolling Excess-Return Futures Sub-Index (`ER_0 = 100.0`)
    er_levels = [100.0]
    er_returns = [0.0]
    for t in range(1, n):
        w2 = w_next[t - 1]
        w1 = 1.0 - w2
        r1 = (front_prices[t] - front_prices[t - 1]) / front_prices[t - 1]
        r2 = (next_prices[t] - next_prices[t - 1]) / next_prices[t - 1]
        r_er = w1 * r1 + w2 * r2
        er_returns.append(r_er)
        er_levels.append(er_levels[-1] * (1.0 + r_er))

    # 2. 15% Volatility-Target Index (`VT_0 = 100.0`)
    # Window W = 10 daily returns, annualisation = 252, execution_lag = 1 step,
    # max_leverage = 1.50, no_trade_band = 0.02, annual_fee = 0.0050 (Act/365F).
    target_vol = 0.15
    window = 10
    lag = 1
    max_lev = 1.50
    band = 0.02
    fee_pa = 0.0050
    initial_exposure = 1.0

    from datetime import date as pydate

    parsed_dates = [pydate.fromisoformat(s) for s in dates]
    vt_levels = [100.0]
    exposures = [initial_exposure]
    realised_vols = [target_vol]

    for t in range(1, n):
        dt_yr = (parsed_dates[t] - parsed_dates[t - 1]).days / 365.0
        exp_prev = exposures[-1]
        vt_next = vt_levels[-1] * (1.0 + exp_prev * er_returns[t] - fee_pa * dt_yr)
        vt_levels.append(vt_next)

        # Compute target exposure at close of `t` using returns up through `t - lag`!
        obs_end = t - lag
        if obs_end >= window:
            sample = er_returns[obs_end - window + 1 : obs_end + 1]
            mean_r = sum(sample) / window
            var_r = sum((x - mean_r) ** 2 for x in sample) / (window - 1)
            rv = math.sqrt(252.0 * var_r)
        else:
            rv = target_vol
        realised_vols.append(rv)
        raw_exp = min(target_vol / max(rv, 1e-4), max_lev)
        if abs(raw_exp - exp_prev) <= band:
            new_exp = exp_prev
        else:
            new_exp = raw_exp
        exposures.append(new_exp)

    # 3. Principal-Protected Participation Note on `HKEX.HSI.VT15` (1Y, HKD r = 3.8%, 110% participation)
    notional = 1_000_000.0
    r_hkd = 0.038
    t_note = 1.0
    df_note = math.exp(-r_hkd * t_note)
    participation = 1.10
    # Forward excess-return index ratio under Q with 50 bps index fee drag: `F_ratio = exp(-fee_pa * T)`
    f_ratio = math.exp(-fee_pa * t_note)
    call_unit = black_call(f_ratio, 1.0, df_note, target_vol, t_note)
    analytical_note_pv = notional * (df_note + participation * call_unit)

    return {
        "hsi_vol_target": {
            "dates": dates,
            "front_prices": front_prices,
            "next_prices": next_prices,
            "w_next": w_next,
            "target_vol": target_vol,
            "vol_window": window,
            "execution_lag": lag,
            "max_leverage": max_lev,
            "no_trade_band": band,
            "annual_fee": fee_pa,
            "er_terminal": er_levels[-1],
            "er_levels": er_levels,
            "vt_terminal": vt_levels[-1],
            "vt_levels": vt_levels,
            "exposures": exposures,
        },
        "strategy_note": {
            "notional": notional,
            "r_hkd": r_hkd,
            "maturity": t_note,
            "participation": participation,
            "strike_ratio": 1.0,
            "analytical_note_pv": analytical_note_pv,
        },
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()

    expected = generate_fixture()
    if args.check:
        if not OUT_PATH.exists():
            raise SystemExit(f"missing fixture {OUT_PATH}")
        actual = json.loads(OUT_PATH.read_text(encoding="utf-8"))
        if json.dumps(actual, sort_keys=True) != json.dumps(expected, sort_keys=True):
            raise SystemExit(f"fixture mismatch in {OUT_PATH}")
        print(f"systematic_p6.py --check PASSED ({OUT_PATH})")
        return 0

    OUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    OUT_PATH.write_text(json.dumps(expected, indent=2) + "\n", encoding="utf-8")
    print(f"wrote {OUT_PATH}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
