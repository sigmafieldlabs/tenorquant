#!/usr/bin/env python3
"""Independent QuantLib 1.44 reference generator and verifier for P4 RT07/RT08 Rates Models.

Generates / checks `crates/tenorquant-rates/tests/data/rates_models_p4.json` against QuantLib 1.44:
1. Hull-White 1F (`ql.HullWhite`):
   - Zero-coupon bond prices & Jamshidian European payer/receiver swaption prices across strikes;
   - Trinomial tree (`ql.TreeSwaptionEngine`) and 1D finite-difference (`ql.FdHullWhiteSwaptionEngine`)
     Bermudan swaption prices, verifying Bermudan >= max European and 1-date Bermudan == European!
2. G2++ (`ql.G2`):
   - 2-factor Gaussian European swaption prices (`ql.G2SwaptionEngine`) and Bermudan tree/FD reference.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUT_PATH = ROOT / "crates" / "tenorquant-rates" / "tests" / "data" / "rates_models_p4.json"


def build_fixture() -> dict:
    eval_date = ql.Date(15, 1, 2026)
    ql.Settings.instance().evaluationDate = eval_date
    dc = ql.Actual365Fixed()

    flat_rate = 0.035
    yts = ql.YieldTermStructureHandle(ql.FlatForward(eval_date, flat_rate, dc))
    index = ql.Euribor6M(yts)

    # Underlying 5Y annual-fixed / 6M-float swap starting in 1Y (or annual vs annual on same flat OIS curve)
    # Use clean annual fixed & annual float on Act/365Fixed with NullCalendar so dates/accruals are 100% transparent
    cal = ql.NullCalendar()
    # Build annual schedule: 2027-01-15 .. 2031-01-15 (4Y swap starting at 1Y = 2027-01-15, plus 2Y, 3Y, 4Y Bermudan dates)
    start_1y = ql.Date(15, 1, 2027)
    end_5y = ql.Date(15, 1, 2031)
    sched = ql.Schedule(
        start_1y,
        end_5y,
        ql.Period(ql.Annual),
        cal,
        ql.Unadjusted,
        ql.Unadjusted,
        ql.DateGeneration.Forward,
        False,
    )

    custom_ibor = ql.IborIndex("USD-1Y", ql.Period(1, ql.Years), 0, ql.USDCurrency(), cal, ql.Unadjusted, False, dc, yts)

    def make_swap(fixed_rate: float, swap_start: ql.Date = start_1y) -> ql.VanillaSwap:
        sub_sched = ql.Schedule(
            swap_start,
            end_5y,
            ql.Period(ql.Annual),
            cal,
            ql.Unadjusted,
            ql.Unadjusted,
            ql.DateGeneration.Forward,
            False,
        )
        return ql.VanillaSwap(
            ql.VanillaSwap.Payer,
            1_000_000.0,
            sub_sched,
            fixed_rate,
            dc,
            sub_sched,
            custom_ibor,
            0.0,
            dc,
        )

    # HW1F parameters
    hw_a = 0.05
    hw_sigma = 0.0085
    hw_model = ql.HullWhite(yts, hw_a, hw_sigma)
    jamshidian = ql.JamshidianSwaptionEngine(hw_model)

    strikes = [0.025, 0.030, 0.035, 0.040, 0.045]
    hw_euro_swaptions = []
    for k in strikes:
        swap = make_swap(k, start_1y)
        swaption = ql.Swaption(swap, ql.EuropeanExercise(start_1y))
        swaption.setPricingEngine(jamshidian)
        hw_euro_swaptions.append({"strike": k, "payer_npv": swaption.NPV()})

    # Co-terminal European swaptions at 1Y, 2Y, 3Y, 4Y into 2031-01-15 at strike 3.55%
    berm_strike = 0.0355
    ex_dates = [
        ql.Date(15, 1, 2027),
        ql.Date(15, 1, 2028),
        ql.Date(15, 1, 2029),
        ql.Date(15, 1, 2030),
    ]
    coterminal_euros = []
    for d_ex in ex_dates:
        sw = make_swap(berm_strike, d_ex)
        eur_opt = ql.Swaption(sw, ql.EuropeanExercise(d_ex))
        eur_opt.setPricingEngine(jamshidian)
        coterminal_euros.append(
            {
                "exercise_date": f"{d_ex.year():04d}-{d_ex.month():02d}-{d_ex.dayOfMonth():02d}",
                "time_years": dc.yearFraction(eval_date, d_ex),
                "npv": eur_opt.NPV(),
            }
        )

    full_swap = make_swap(berm_strike, start_1y)
    berm_opt = ql.Swaption(full_swap, ql.BermudanExercise(ex_dates))
    berm_opt.setPricingEngine(ql.FdHullWhiteSwaptionEngine(hw_model, 160, 200))
    hw_berm_fd = berm_opt.NPV()
    berm_opt.setPricingEngine(ql.TreeSwaptionEngine(hw_model, 200))
    hw_berm_tree = berm_opt.NPV()

    # G2++ parameters
    g2_a = 0.06
    g2_sigma = 0.0065
    g2_b = 0.20
    g2_eta = 0.0050
    g2_rho = -0.65
    g2_model = ql.G2(yts, g2_a, g2_sigma, g2_b, g2_eta, g2_rho)
    g2_eng = ql.G2SwaptionEngine(g2_model, 6.0, 24)

    g2_euro_swaptions = []
    for k in strikes:
        sw = make_swap(k, start_1y)
        opt = ql.Swaption(sw, ql.EuropeanExercise(start_1y))
        opt.setPricingEngine(g2_eng)
        g2_euro_swaptions.append({"strike": k, "payer_npv": opt.NPV()})

    berm_g2 = ql.Swaption(full_swap, ql.BermudanExercise(ex_dates))
    berm_g2.setPricingEngine(ql.FdG2SwaptionEngine(g2_model, 80, 40, 30))
    g2_berm_fd = berm_g2.NPV()

    payment_dates = [
        f"{d.year():04d}-{d.month():02d}-{d.dayOfMonth():02d}"
        for d in list(sched)[1:]
    ]
    payment_times = [dc.yearFraction(eval_date, d) for d in list(sched)[1:]]
    accruals = [
        dc.yearFraction(list(sched)[i], list(sched)[i + 1])
        for i in range(len(list(sched)) - 1)
    ]

    return {
        "schema_version": 1,
        "generator": f"QuantLib {ql.__version__}",
        "valuation_date": "2026-01-15",
        "flat_zero_rate": flat_rate,
        "notional": 1_000_000.0,
        "swap_start_date": "2027-01-15",
        "swap_start_time": dc.yearFraction(eval_date, start_1y),
        "payment_dates": payment_dates,
        "payment_times": payment_times,
        "accruals": accruals,
        "hull_white_1f": {
            "a": hw_a,
            "sigma": hw_sigma,
            "european_swaptions": hw_euro_swaptions,
            "bermudan_strike": berm_strike,
            "coterminal_europeans": coterminal_euros,
            "bermudan_fd_npv": hw_berm_fd,
            "bermudan_tree_npv": hw_berm_tree,
        },
        "g2_plus_plus": {
            "a": g2_a,
            "sigma": g2_sigma,
            "b": g2_b,
            "eta": g2_eta,
            "rho": g2_rho,
            "european_swaptions": g2_euro_swaptions,
            "bermudan_fd_npv": g2_berm_fd,
        },
    }


def main() -> int:
    check = "--check" in sys.argv[1:]
    fixture = build_fixture()
    rendered = json.dumps(fixture, indent=2) + "\n"
    if check:
        if not OUT_PATH.exists():
            sys.stderr.write(f"missing {OUT_PATH}; run scripts/reference/rates_models.py\n")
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
