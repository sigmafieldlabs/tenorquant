#!/usr/bin/env python3
"""Generate independent QuantLib reference values for RT06 rates options and MK04 normal/shifted models."""

from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-rates/tests/data/rates_options.json"


def hagan_exact_b0_normal_sabr(
    forward: float, strike: float, time: float, alpha: float, rho: float, nu: float
) -> float:
    """Exact Hagan et al. (2002) beta = 0 normal-backbone SABR volatility."""
    z = (nu / alpha) * (forward - strike)
    if abs(z) <= 1e-8:
        mult = 1.0 - 0.5 * rho * z - (3.0 * rho * rho - 2.0) / 12.0 * z * z
    else:
        xz = math.log((((1.0 - 2.0 * rho * z + z * z) ** 0.5) + z - rho) / (1.0 - rho))
        mult = z / xz
    return alpha * mult * (1.0 + (2.0 - 3.0 * rho * rho) / 24.0 * nu * nu * time)


def build_payload() -> dict:
    # 1. Bachelier & Shifted Black-76 reference formulas.
    bachelier_cases = []
    for opt_name, ql_opt in [("call", ql.Option.Call), ("put", ql.Option.Put)]:
        for fwd, strike, df, vol, t in [
            (0.0385, 0.0400, 0.9620, 0.0085, 1.5),
            (-0.0045, -0.0020, 1.0030, 0.0065, 2.0),
            (0.0250, 0.0250, 0.9200, 0.0095, 5.0),
        ]:
            px = ql.bachelierBlackFormula(ql_opt, strike, fwd, vol * (t**0.5), df)
            imp = ql.bachelierBlackFormulaImpliedVol(ql_opt, strike, fwd, t, px, df)
            bachelier_cases.append(
                {
                    "option_type": opt_name,
                    "forward": fwd,
                    "strike": strike,
                    "discount_factor": df,
                    "normal_vol": vol,
                    "time": t,
                    "price": px,
                    "implied_vol": imp,
                }
            )

    shifted_black_cases = []
    for opt_name, ql_opt in [("call", ql.Option.Call), ("put", ql.Option.Put)]:
        for fwd, strike, shift, df, vol, t in [
            (-0.0040, -0.0010, 0.0300, 0.9950, 0.24, 1.5),
            (0.0385, 0.0420, 0.0200, 0.9500, 0.18, 2.5),
        ]:
            px = ql.blackFormula(ql_opt, strike, fwd, vol * (t**0.5), df, shift)
            imp = ql.blackFormulaImpliedStdDev(ql_opt, strike, fwd, px, df, shift) / (t**0.5)
            shifted_black_cases.append(
                {
                    "option_type": opt_name,
                    "forward": fwd,
                    "strike": strike,
                    "shift": shift,
                    "discount_factor": df,
                    "volatility": vol,
                    "time": t,
                    "price": px,
                    "implied_vol": imp,
                }
            )

    # 2. Normal SABR & Shifted Lognormal SABR smile slices.
    normal_sabr_cases = []
    # beta = 0.0: exact Hagan (2002) normal-backbone formula (independent of shift, valid for negative rates).
    for k in [-0.0120, -0.0070, -0.0020, 0.0030, 0.0080]:
        normal_sabr_cases.append(
            {
                "forward": -0.0020,
                "strike": k,
                "shift": 0.0,
                "time": 2.0,
                "alpha": 0.0075,
                "beta": 0.0,
                "rho": -0.25,
                "nu": 0.45,
                "normal_vol": hagan_exact_b0_normal_sabr(-0.0020, k, 2.0, 0.0075, -0.25, 0.45),
            }
        )
    # beta = 0.5 with shift = 0.03
    sec_b05 = ql.SabrSmileSection(2.5, 0.0380, [0.0320, 0.5, 0.40, -0.30], 0.03, ql.Normal)
    for k in [0.0200, 0.0300, 0.0380, 0.0450, 0.0550]:
        normal_sabr_cases.append(
            {
                "forward": 0.0380,
                "strike": k,
                "shift": 0.03,
                "time": 2.5,
                "alpha": 0.0320,
                "beta": 0.5,
                "rho": -0.30,
                "nu": 0.40,
                "normal_vol": sec_b05.volatility(k),
            }
        )

    shifted_sabr_cases = []
    for k in [-0.0080, -0.0020, 0.0050, 0.0150]:
        v = ql.shiftedSabrVolatility(k, -0.0020, 2.0, 0.06, 0.5, 0.35, -0.20, 0.03)
        shifted_sabr_cases.append(
            {
                "forward": -0.0020,
                "strike": k,
                "shift": 0.03,
                "time": 2.0,
                "alpha": 0.06,
                "beta": 0.5,
                "rho": -0.20,
                "nu": 0.35,
                "volatility": v,
            }
        )

    # 3. European Swaptions across Physical, CollateralizedCashPrice, and ParYieldCurve.
    val_date = ql.Date(20, 11, 2026)
    ql.Settings.instance().evaluationDate = val_date
    flat_rate = 0.0380
    yts = ql.YieldTermStructureHandle(
        ql.FlatForward(val_date, flat_rate, ql.Actual365Fixed())
    )
    cal = ql.NullCalendar()
    sofr = ql.OvernightIndex(
        "SOFR", 0, ql.USDCurrency(), cal, ql.Actual360(), yts
    )

    exercise_date = ql.Date(20, 11, 2027)
    swap_start = ql.Date(20, 11, 2027)
    swap_end = ql.Date(20, 11, 2032)
    sched = ql.Schedule(
        swap_start,
        swap_end,
        ql.Period(ql.Annual),
        cal,
        ql.Unadjusted,
        ql.Unadjusted,
        ql.DateGeneration.Backward,
        False,
    )

    swaption_cases = []
    for payer_flag, swap_type in [("payer", ql.Swap.Payer), ("receiver", ql.Swap.Receiver)]:
        ois_swap = ql.OvernightIndexedSwap(
            swap_type, 1_000_000.0, sched, 0.0400, ql.Actual360(), sofr
        )
        ois_swap.setPricingEngine(ql.DiscountingSwapEngine(yts))
        fair_rate = ois_swap.fairRate()

        for settle_name, s_type, s_method in [
            ("physical", ql.Settlement.Physical, ql.Settlement.PhysicalOTC),
            (
                "collateralized_cash_price",
                ql.Settlement.Cash,
                ql.Settlement.CollateralizedCashPrice,
            ),
            ("par_yield_curve", ql.Settlement.Cash, ql.Settlement.ParYieldCurve),
        ]:
            swpt_n = ql.Swaption(
                ois_swap, ql.EuropeanExercise(exercise_date), s_type, s_method
            )
            swpt_n.setPricingEngine(
                ql.BachelierSwaptionEngine(
                    yts, ql.QuoteHandle(ql.SimpleQuote(0.0085)), ql.Actual365Fixed()
                )
            )
            swaption_cases.append(
                {
                    "direction": payer_flag,
                    "settlement": settle_name,
                    "model": "normal",
                    "vol": 0.0085,
                    "strike": 0.0400,
                    "notional": 1_000_000.0,
                    "fair_rate": fair_rate,
                    "npv": swpt_n.NPV(),
                }
            )
            swpt_b = ql.Swaption(
                ois_swap, ql.EuropeanExercise(exercise_date), s_type, s_method
            )
            swpt_b.setPricingEngine(
                ql.BlackSwaptionEngine(
                    yts, ql.QuoteHandle(ql.SimpleQuote(0.22)), ql.Actual365Fixed()
                )
            )
            swaption_cases.append(
                {
                    "direction": payer_flag,
                    "settlement": settle_name,
                    "model": "black76",
                    "vol": 0.22,
                    "strike": 0.0400,
                    "notional": 1_000_000.0,
                    "fair_rate": fair_rate,
                    "npv": swpt_b.NPV(),
                }
            )

    # 4. Quarterly Cap & Floor under BachelierCapFloorEngine (NullCalendar, fixing_offset = 0).
    ibor_3m = ql.IborIndex(
        "MOCK3M",
        ql.Period(3, ql.Months),
        0,
        ql.USDCurrency(),
        cal,
        ql.Unadjusted,
        False,
        ql.Actual360(),
        yts,
    )
    opt_vol = ql.OptionletVolatilityStructureHandle(
        ql.ConstantOptionletVolatility(
            val_date,
            cal,
            ql.Unadjusted,
            0.0080,
            ql.Actual365Fixed(),
            ql.Normal,
        )
    )
    capfloor_cases = []
    for tenor_years in [2, 3, 5]:
        cf_end = ql.Date(20, 11, 2026 + tenor_years)
        cf_sched = ql.Schedule(
            val_date,
            cf_end,
            ql.Period(ql.Quarterly),
            cal,
            ql.Unadjusted,
            ql.Unadjusted,
            ql.DateGeneration.Backward,
            False,
        )
        leg = ql.IborLeg([1_000_000.0], cf_sched, ibor_3m, ql.Actual360())
        # Exclude period 0 whose fixing is on val_date (skip_first_period = true).
        leg_ex_first = list(leg)[1:]
        for kind_name, cls in [("cap", ql.Cap), ("floor", ql.Floor)]:
            inst = cls(leg_ex_first, [0.0390])
            inst.setPricingEngine(ql.BachelierCapFloorEngine(yts, opt_vol))
            capfloor_cases.append(
                {
                    "kind": kind_name,
                    "tenor_years": tenor_years,
                    "strike": 0.0390,
                    "normal_vol": 0.0080,
                    "notional": 1_000_000.0,
                    "npv": inst.NPV(),
                }
            )

    # 5. CMS Swaplet, Caplet, and Floorlet via QuantLib NumericHaganPricer (GFunctionFactory.Standard).
    swap_idx_10y = ql.OvernightIndexedSwapIndex(
        "SOFR_CMS10Y",
        ql.Period(10, ql.Years),
        0,
        ql.USDCurrency(),
        sofr,
    )
    # Normal SABR swaption volatility cube via SabrSwaptionVolatilityCube / ConstantSwaptionVolatility:
    # Verify flat normal vol AND smile CMS against NumericHaganPricer!
    const_n_vol = ql.SwaptionVolatilityStructureHandle(
        ql.ConstantSwaptionVolatility(
            val_date,
            cal,
            ql.Unadjusted,
            0.0090,
            ql.Actual365Fixed(),
            ql.Normal,
        )
    )
    hagan_pricer = ql.NumericHaganPricer(
        const_n_vol,
        ql.GFunctionFactory.Standard,
        ql.QuoteHandle(ql.SimpleQuote(0.0)),
        -0.02,
        0.20,
        1e-8,
    )
    cms_fix = ql.Date(20, 11, 2028)
    cms_start = ql.Date(20, 11, 2028)
    cms_end = ql.Date(20, 11, 2029)

    cms_cases = []
    for pay_label, pay_date in [
        ("in_arrears", cms_end),
        ("in_advance", cms_start),
    ]:
        swaplet = ql.CmsCoupon(
            pay_date,
            1_000_000.0,
            cms_start,
            cms_end,
            0,
            swap_idx_10y,
            1.0,
            0.0,
            ql.Date(),
            ql.Date(),
            ql.Actual360(),
            False,
        )
        swaplet.setPricer(hagan_pricer)
        cms_cases.append(
            {
                "kind": "swaplet",
                "payment_timing": pay_label,
                "strike": None,
                "normal_vol": 0.0090,
                "adjusted_rate": swaplet.rate(),
                "amount": swaplet.amount(),
                "pv": swaplet.amount() * yts.discount(pay_date),
            }
        )

    # OTM floorlets (K < F ~ 0.0382) and OTM caplets (K > F ~ 0.0382), where Hagan static
    # replication integrates purely OTM swaptions without ITM parity-leakage truncation error.
    for strike in [0.0250, 0.0340]:
        base_sw = ql.CmsCoupon(
            cms_end,
            1_000_000.0,
            cms_start,
            cms_end,
            0,
            swap_idx_10y,
            1.0,
            0.0,
            ql.Date(),
            ql.Date(),
            ql.Actual360(),
            False,
        )
        base_sw.setPricer(hagan_pricer)
        floored = ql.CappedFlooredCmsCoupon(
            cms_end,
            1_000_000.0,
            cms_start,
            cms_end,
            0,
            swap_idx_10y,
            1.0,
            0.0,
            ql.nullDouble(),
            strike,
            ql.Date(),
            ql.Date(),
            ql.Actual360(),
            False,
        )
        floored.setPricer(hagan_pricer)
        floorlet_rate = floored.rate() - base_sw.rate()
        alpha = ql.Actual360().yearFraction(cms_start, cms_end)
        df = yts.discount(cms_end)
        cms_cases.append(
            {
                "kind": "floorlet",
                "payment_timing": "in_arrears",
                "strike": strike,
                "normal_vol": 0.0090,
                "adjusted_rate": floorlet_rate,
                "amount": 1_000_000.0 * alpha * floorlet_rate,
                "pv": 1_000_000.0 * alpha * floorlet_rate * df,
            }
        )

    for strike in [0.0420, 0.0500]:
        base_sw = ql.CmsCoupon(
            cms_end,
            1_000_000.0,
            cms_start,
            cms_end,
            0,
            swap_idx_10y,
            1.0,
            0.0,
            ql.Date(),
            ql.Date(),
            ql.Actual360(),
            False,
        )
        base_sw.setPricer(hagan_pricer)
        capped = ql.CappedFlooredCmsCoupon(
            cms_end,
            1_000_000.0,
            cms_start,
            cms_end,
            0,
            swap_idx_10y,
            1.0,
            0.0,
            strike,
            ql.nullDouble(),
            ql.Date(),
            ql.Date(),
            ql.Actual360(),
            False,
        )
        capped.setPricer(hagan_pricer)
        caplet_rate = base_sw.rate() - capped.rate()
        alpha = ql.Actual360().yearFraction(cms_start, cms_end)
        df = yts.discount(cms_end)
        cms_cases.append(
            {
                "kind": "caplet",
                "payment_timing": "in_arrears",
                "strike": strike,
                "normal_vol": 0.0090,
                "adjusted_rate": caplet_rate,
                "amount": 1_000_000.0 * alpha * caplet_rate,
                "pv": 1_000_000.0 * alpha * caplet_rate * df,
            }
        )

    return {
        "source": f"QuantLib-Python {ql.__version__} independent reference values for RT06 & MK04",
        "valuation_date": "2026-11-20",
        "flat_continuous_rate": flat_rate,
        "bachelier": bachelier_cases,
        "shifted_black": shifted_black_cases,
        "normal_sabr": normal_sabr_cases,
        "shifted_sabr": shifted_sabr_cases,
        "swaptions": swaption_cases,
        "caps_floors": capfloor_cases,
        "cms": cms_cases,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--check",
        action="store_true",
        help="Verify the committed JSON matches QuantLib output without modifying disk.",
    )
    args = parser.parse_args()

    rendered = json.dumps(build_payload(), indent=2) + "\n"
    if args.check:
        if not OUTPUT.exists():
            sys.stderr.write(f"missing reference file {OUTPUT}\n")
            return 1
        current = OUTPUT.read_text(encoding="utf-8")
        if current != rendered:
            sys.stderr.write(f"{OUTPUT} is out of date with QuantLib generator\n")
            return 1
        print(f"OK: {OUTPUT.relative_to(ROOT)} matches QuantLib {ql.__version__}")
        return 0

    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(rendered, encoding="utf-8")
    print(f"Wrote {OUTPUT.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
