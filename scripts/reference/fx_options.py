#!/usr/bin/env python3
"""Generate and verify FX01/FX03 reference fixtures against QuantLib 1.44.

Cross-checks:
  1. `BlackDeltaCalculator` across all four Reiswich & Wystup (2010) delta conventions (`Spot`,
     `Fwd`, `PaSpot`, `PaFwd`) and ATM conventions (`AtmFwd`, `AtmDeltaNeutral`) for Call and Put.
  2. Garman-Kohlhagen European vanilla FX option prices (both quote-currency and base-currency PV).
  3. Analytic European domestic cash-or-nothing (`CashOrNothingPayoff`) and foreign cash-or-nothing
     (`AssetOrNothingPayoff`) digital option prices.
"""

import argparse
import json
import math
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-fx/tests/data/fx_options.json"

DELTA_MAP = {
    "spot": ql.DeltaVolQuote.Spot,
    "forward": ql.DeltaVolQuote.Fwd,
    "spot_premium_adjusted": ql.DeltaVolQuote.PaSpot,
    "forward_premium_adjusted": ql.DeltaVolQuote.PaFwd,
}

ATM_MAP = {
    "forward": ql.DeltaVolQuote.AtmFwd,
    "delta_neutral_straddle": ql.DeltaVolQuote.AtmDeltaNeutral,
}


def build() -> dict:
    spot = 1.0850
    dom_df = 0.9620
    for_df = 0.9810
    vol = 0.0950
    time = 0.5
    std_dev = vol * math.sqrt(time)

    delta_cases = []
    for dt_name, ql_dt in DELTA_MAP.items():
        for atm_name, ql_atm in ATM_MAP.items():
            calc_call = ql.BlackDeltaCalculator(ql.Option.Call, ql_dt, spot, dom_df, for_df, std_dev)
            atm_strike = calc_call.atmStrike(ql_atm)
            k_25c = calc_call.strikeFromDelta(0.25)
            d_25c = calc_call.deltaFromStrike(k_25c)
            k_10c = calc_call.strikeFromDelta(0.10)

            calc_put = ql.BlackDeltaCalculator(ql.Option.Put, ql_dt, spot, dom_df, for_df, std_dev)
            k_25p = calc_put.strikeFromDelta(-0.25)
            d_25p = calc_put.deltaFromStrike(k_25p)
            k_10p = calc_put.strikeFromDelta(-0.10)

            delta_cases.append(
                {
                    "delta_type": dt_name,
                    "atm_type": atm_name,
                    "spot": spot,
                    "dom_df": dom_df,
                    "for_df": for_df,
                    "vol": vol,
                    "time": time,
                    "atm_strike": atm_strike,
                    "strike_25d_call": k_25c,
                    "delta_at_25d_call": d_25c,
                    "strike_10d_call": k_10c,
                    "strike_25d_put": k_25p,
                    "delta_at_25d_put": d_25p,
                    "strike_10d_put": k_10p,
                }
            )

    # Garman-Kohlhagen vanilla and digital option cases via QuantLib AnalyticEuropeanEngine
    val_date = ql.Date(20, 11, 2026)
    exp_date = ql.Date(20, 5, 2027)
    ql.Settings.instance().evaluationDate = val_date
    dc = ql.Actual365Fixed()
    t_exact = dc.yearFraction(val_date, exp_date)
    r_dom = 0.042
    r_for = 0.025
    dom_ts = ql.YieldTermStructureHandle(ql.FlatForward(val_date, r_dom, dc))
    for_ts = ql.YieldTermStructureHandle(ql.FlatForward(val_date, r_for, dc))
    vol_ts = ql.BlackVolTermStructureHandle(ql.BlackConstantVol(val_date, ql.NullCalendar(), vol, dc))
    spot_h = ql.QuoteHandle(ql.SimpleQuote(spot))
    gk_proc = ql.BlackScholesMertonProcess(spot_h, for_ts, dom_ts, vol_ts)
    engine = ql.AnalyticEuropeanEngine(gk_proc)
    exercise = ql.EuropeanExercise(exp_date)

    option_cases = []
    for strike in [1.04, 1.09, 1.14]:
        for opt_name, ql_opt in [("call", ql.Option.Call), ("put", ql.Option.Put)]:
            vanilla = ql.VanillaOption(ql.PlainVanillaPayoff(ql_opt, strike), exercise)
            vanilla.setPricingEngine(engine)

            dom_dig = ql.VanillaOption(ql.CashOrNothingPayoff(ql_opt, strike, 1.0), exercise)
            dom_dig.setPricingEngine(engine)

            for_dig = ql.VanillaOption(ql.AssetOrNothingPayoff(ql_opt, strike), exercise)
            for_dig.setPricingEngine(engine)

            option_cases.append(
                {
                    "option_type": opt_name,
                    "strike": strike,
                    "spot": spot,
                    "dom_df": math.exp(-r_dom * t_exact),
                    "for_df": math.exp(-r_for * t_exact),
                    "vol": vol,
                    "valuation_date": "2026-11-20",
                    "expiry_date": "2027-05-20",
                    "vanilla_unit_quote_pv": vanilla.NPV(),
                    "vanilla_unit_base_pv": vanilla.NPV() / spot,
                    "domestic_cash_digital_pv": dom_dig.NPV(),
                    "foreign_cash_digital_quote_pv": for_dig.NPV(),
                }
            )

    return {
        "generator": f"scripts/reference/fx_options.py (QuantLib {ql.__version__})",
        "delta_cases": delta_cases,
        "option_cases": option_cases,
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    arguments = parser.parse_args()
    document = build()
    if arguments.check:
        existing = json.loads(OUTPUT.read_text(encoding="utf-8"))
        if existing != document:
            raise SystemExit(f"FX options fixture differs from generator: {OUTPUT}")
        print(
            f"FX options fixture matches QuantLib {ql.__version__}: "
            f"{len(document['delta_cases'])} delta cases, {len(document['option_cases'])} option cases"
        )
        return
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")
    print(f"generated FX options fixture at {OUTPUT}")


if __name__ == "__main__":
    main()
