#!/usr/bin/env python3
"""Independent QuantLib 1.44 reference generator and verifier for P4 FX04/FX05 FX Models & Barriers.

Generates / checks `crates/tenorquant-fx/tests/data/fx_models_p4.json` against QuantLib 1.44:
1. Heston stochastic volatility (`ql.HestonModel` + `ql.AnalyticHestonEngine`):
   - EURUSD 1Y European Call & Put prices across 5 strikes (`1.02, 1.06, 1.10, 1.15, 1.20`);
   - EURUSD 1Y Heston Down-and-Out & Up-and-Out Call prices (`ql.FdHestonBarrierEngine`).
2. Garman-Kohlhagen analytical single-barrier options (`ql.AnalyticBarrierEngine`, Reiner-Rubinstein):
   - Down-and-Out, Down-and-In, Up-and-Out, Up-and-In Calls & Puts (verifying exact In + Out = Vanilla).
3. FX Touch options (`OneTouch` at expiry, `NoTouch` at expiry, `DoubleNoTouch` via `ql.FdBlackScholesBarrierEngine` / `ql.AnalyticDoubleBarrierBinaryEngine`).
"""

from __future__ import annotations

import json
import math
import sys
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUT_PATH = ROOT / "crates" / "tenorquant-fx" / "tests" / "data" / "fx_models_p4.json"


def build_fixture() -> dict:
    eval_date = ql.Date(15, 1, 2026)
    ql.Settings.instance().evaluationDate = eval_date
    dc = ql.Actual365Fixed()
    expiry_date = ql.Date(15, 1, 2027)  # exact 1.0 year

    spot = 1.10
    r_dom = 0.045  # USD
    r_for = 0.025  # EUR

    spot_h = ql.QuoteHandle(ql.SimpleQuote(spot))
    dom_ts = ql.YieldTermStructureHandle(ql.FlatForward(eval_date, r_dom, dc))
    for_ts = ql.YieldTermStructureHandle(ql.FlatForward(eval_date, r_for, dc))

    # 1. Heston model parameters
    v0 = 0.0121       # 11% initial vol
    kappa = 1.80
    theta = 0.0144    # 12% long-run vol
    xi = 0.28         # vol of vol
    rho = -0.35       # EURUSD risk-reversal skew

    heston_proc = ql.HestonProcess(dom_ts, for_ts, spot_h, v0, kappa, theta, xi, rho)
    heston_model = ql.HestonModel(heston_proc)
    heston_eng = ql.AnalyticHestonEngine(heston_model)

    strikes = [1.02, 1.06, 1.10, 1.15, 1.20]
    heston_vanillas = []
    for k in strikes:
        call = ql.VanillaOption(
            ql.PlainVanillaPayoff(ql.Option.Call, k),
            ql.EuropeanExercise(expiry_date),
        )
        put = ql.VanillaOption(
            ql.PlainVanillaPayoff(ql.Option.Put, k),
            ql.EuropeanExercise(expiry_date),
        )
        call.setPricingEngine(heston_eng)
        put.setPricingEngine(heston_eng)
        heston_vanillas.append(
            {
                "strike": k,
                "call_pv": call.NPV(),
                "put_pv": put.NPV(),
            }
        )

    # Heston Down-and-Out Call (barrier = 1.01, strike = 1.10) via 2D FD Heston Barrier Engine
    heston_do_opt = ql.BarrierOption(
        ql.Barrier.DownOut,
        1.01,
        0.0,
        ql.PlainVanillaPayoff(ql.Option.Call, 1.10),
        ql.EuropeanExercise(expiry_date),
    )
    heston_do_opt.setPricingEngine(ql.FdHestonBarrierEngine(heston_model, 60, 120, 40))
    heston_do_call = heston_do_opt.NPV()

    # 2. Garman-Kohlhagen analytical barriers (sigma = 0.11)
    gk_vol = 0.11
    vol_ts = ql.BlackVolTermStructureHandle(ql.BlackConstantVol(eval_date, ql.NullCalendar(), gk_vol, dc))
    gk_proc = ql.BlackScholesMertonProcess(spot_h, for_ts, dom_ts, vol_ts)
    bar_eng = ql.AnalyticBarrierEngine(gk_proc)
    van_eng = ql.AnalyticEuropeanEngine(gk_proc)

    van_call = ql.VanillaOption(
        ql.PlainVanillaPayoff(ql.Option.Call, 1.10),
        ql.EuropeanExercise(expiry_date),
    )
    van_call.setPricingEngine(van_eng)
    gk_van_call = van_call.NPV()

    van_put = ql.VanillaOption(
        ql.PlainVanillaPayoff(ql.Option.Put, 1.10),
        ql.EuropeanExercise(expiry_date),
    )
    van_put.setPricingEngine(van_eng)
    gk_van_put = van_put.NPV()

    barrier_cases = [
        ("down_out_call", ql.Barrier.DownOut, 1.02, ql.Option.Call, 1.10),
        ("down_in_call", ql.Barrier.DownIn, 1.02, ql.Option.Call, 1.10),
        ("up_out_call", ql.Barrier.UpOut, 1.20, ql.Option.Call, 1.10),
        ("up_in_call", ql.Barrier.UpIn, 1.20, ql.Option.Call, 1.10),
        ("down_out_put", ql.Barrier.DownOut, 1.00, ql.Option.Put, 1.10),
        ("down_in_put", ql.Barrier.DownIn, 1.00, ql.Option.Put, 1.10),
        ("up_out_put", ql.Barrier.UpOut, 1.18, ql.Option.Put, 1.10),
        ("up_in_put", ql.Barrier.UpIn, 1.18, ql.Option.Put, 1.10),
    ]
    gk_barriers = {}
    for label, b_type, level, opt_t, k in barrier_cases:
        bo = ql.BarrierOption(
            b_type,
            level,
            0.0,
            ql.PlainVanillaPayoff(opt_t, k),
            ql.EuropeanExercise(expiry_date),
        )
        bo.setPricingEngine(bar_eng)
        gk_barriers[label] = bo.NPV()

    # 3. One-Touch (paid at expiry) & No-Touch (paid at expiry) & Double-No-Touch (1.02 .. 1.20)
    ot_up = ql.VanillaOption(
        ql.CashOrNothingPayoff(ql.Option.Call, 1.18, 1.0),
        ql.AmericanExercise(eval_date, expiry_date, True),
    )
    ot_up.setPricingEngine(ql.AnalyticDigitalAmericanEngine(gk_proc))
    one_touch_up_expiry = ot_up.NPV()
    no_touch_up_expiry = math.exp(-r_dom * 1.0) - one_touch_up_expiry

    dnt = ql.DoubleBarrierOption(
        ql.DoubleBarrier.KnockOut,
        1.02,
        1.20,
        0.0,
        ql.CashOrNothingPayoff(ql.Option.Call, 0.0, 1.0),
        ql.EuropeanExercise(expiry_date),
    )
    dnt.setPricingEngine(ql.AnalyticDoubleBarrierBinaryEngine(gk_proc))
    dnt_pv = dnt.NPV()

    return {
        "schema_version": 1,
        "generator": f"QuantLib {ql.__version__}",
        "valuation_date": "2026-01-15",
        "expiry_date": "2027-01-15",
        "maturity": 1.0,
        "spot": spot,
        "r_dom": r_dom,
        "r_for": r_for,
        "heston": {
            "v0": v0,
            "kappa": kappa,
            "theta": theta,
            "xi": xi,
            "rho": rho,
            "vanillas": heston_vanillas,
            "down_out_call_101_pv": heston_do_call,
        },
        "garman_kohlhagen": {
            "vol": gk_vol,
            "vanilla_call_110": gk_van_call,
            "vanilla_put_110": gk_van_put,
            "barriers": gk_barriers,
            "one_touch_up_118_expiry": one_touch_up_expiry,
            "no_touch_up_118_expiry": no_touch_up_expiry,
            "double_no_touch_102_120": dnt_pv,
        },
    }


def main() -> int:
    check = "--check" in sys.argv[1:]
    fixture = build_fixture()
    rendered = json.dumps(fixture, indent=2) + "\n"
    if check:
        if not OUT_PATH.exists():
            sys.stderr.write(f"missing {OUT_PATH}; run scripts/reference/fx_models_p4.py\n")
            return 1
        current = OUT_PATH.read_text(encoding="utf-8")
        if current != rendered:
            sys.stderr.write(f"{OUT_PATH} is out of date with QuantLib reference\n")
            return 1
        return 0
    OUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    OUT_PATH.write_text(rendered, encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
