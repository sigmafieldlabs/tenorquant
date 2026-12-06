#!/usr/bin/env python3
"""Generate an independent risky-bond reference with QuantLib-Python 1.44."""

import json
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-credit/tests/data/risky_bond.json"


def iso(date: ql.Date) -> str:
    return f"{date.year():04d}-{date.month():02d}-{date.dayOfMonth():02d}"


def main() -> None:
    valuation = ql.Date(2, 1, 2026)
    maturity = ql.Date(2, 1, 2029)
    ql.Settings.instance().evaluationDate = valuation
    calendar = ql.WeekendsOnly()
    day_count = ql.Actual365Fixed()
    schedule = ql.Schedule(
        valuation,
        maturity,
        ql.Period(ql.Annual),
        calendar,
        ql.Following,
        ql.Following,
        ql.DateGeneration.Forward,
        False,
    )
    bond = ql.FixedRateBond(
        0,
        1_000_000.0,
        schedule,
        [0.05],
        ql.Actual360(),
        ql.Following,
        100.0,
    )
    discount = ql.YieldTermStructureHandle(ql.FlatForward(valuation, 0.03, day_count))
    probability = ql.HazardRateCurve(
        [valuation, ql.Date(2, 1, 2027), ql.Date(2, 1, 2028), maturity],
        [0.02, 0.02, 0.02, 0.02],
        day_count,
    )
    bond.setPricingEngine(
        ql.RiskyBondEngine(
            ql.DefaultProbabilityTermStructureHandle(probability), 0.4, discount
        )
    )
    base_npv = bond.NPV()
    base_clean = bond.cleanPrice()
    base_dirty = bond.dirtyPrice()
    base_accrued = bond.accruedAmount()

    def revalue(hazard: float, recovery: float) -> float:
        curve = ql.HazardRateCurve(
            [valuation, ql.Date(2, 1, 2027), ql.Date(2, 1, 2028), maturity],
            [hazard] * 4,
            day_count,
        )
        bond.setPricingEngine(
            ql.RiskyBondEngine(
                ql.DefaultProbabilityTermStructureHandle(curve), recovery, discount
            )
        )
        return bond.NPV()

    npv_up = revalue(0.0201, 0.4)
    npv_down = revalue(0.0199, 0.4)
    recovery_up = revalue(0.02, 0.41)
    recovery_down = revalue(0.02, 0.39)
    result = {
        "source": f"QuantLib-Python {ql.__version__} RiskyBondEngine",
        "valuation_date": iso(valuation),
        "maturity": iso(maturity),
        "notional": 1_000_000.0,
        "coupon": 0.05,
        "recovery_rate": 0.4,
        "hazard_rate": 0.02,
        "discount_continuous_rate": 0.03,
        "discount_day_count": "Act/365F",
        "premium_day_count": "Act/360",
        "npv": base_npv,
        "npv_hazard_up": npv_up,
        "npv_hazard_down": npv_down,
        "cs01": (npv_up - npv_down) / 2.0,
        "npv_recovery_up": recovery_up,
        "npv_recovery_down": recovery_down,
        "recovery_risk": (recovery_up - recovery_down) / (2.0 * 0.01),
        "jump_to_default_pnl": 0.4 * 1_000_000.0 - base_npv,
        "clean_price": base_clean,
        "dirty_price": base_dirty,
        "accrued_amount": base_accrued,
        "cashflows": [
            {"date": iso(flow.date()), "amount": flow.amount()}
            for flow in bond.cashflows()
        ],
        "survival": [
            {"date": iso(date), "value": probability.survivalProbability(date)}
            for date in schedule
        ],
    }
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
