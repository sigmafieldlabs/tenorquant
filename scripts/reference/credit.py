#!/usr/bin/env python3
"""Generate deterministic CDS midpoint references using QuantLib-Python 1.44."""

import json
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-credit/tests/data/cds.json"


def iso(date: ql.Date) -> str:
    return f"{date.year():04d}-{date.month():02d}-{date.dayOfMonth():02d}"


def price_cds(
    valuation: ql.Date,
    maturity: ql.Date,
    coupon: float,
    probability: ql.DefaultProbabilityTermStructure,
    discount: ql.YieldTermStructureHandle,
) -> dict:
    schedule = ql.Schedule(
        valuation,
        maturity,
        ql.Period(ql.Quarterly),
        ql.WeekendsOnly(),
        ql.Unadjusted,
        ql.Unadjusted,
        ql.DateGeneration.Forward,
        False,
    )
    cds = ql.CreditDefaultSwap(
        ql.Protection.Buyer,
        1_000_000.0,
        coupon,
        schedule,
        ql.Unadjusted,
        ql.Actual360(),
        True,
        False,
        valuation,
        ql.FaceValueClaim(),
        ql.Actual360(),
        False,
        valuation,
        0,
    )
    cds.setPricingEngine(
        ql.MidPointCdsEngine(
            ql.DefaultProbabilityTermStructureHandle(probability), 0.4, discount
        )
    )
    return {
        "maturity": iso(maturity),
        "coupon": coupon,
        "npv": cds.NPV(),
        "coupon_leg_npv": cds.couponLegNPV(),
        "default_leg_npv": cds.defaultLegNPV(),
        "coupon_leg_bps": cds.couponLegBPS(),
        "accrual_rebate_npv": cds.accrualRebateNPV(),
        "accrual_rebate": cds.accrualRebate(),
        "protection_start": iso(cds.protectionStartDate()),
        "protection_end": iso(cds.protectionEndDate()),
        "trade_date": iso(cds.tradeDate()),
        "fair_spread": cds.fairSpread(),
        "payment_dates": [iso(date) for date in schedule],
    }


def main() -> None:
    valuation = ql.Date(2, 1, 2026)
    ql.Settings.instance().evaluationDate = valuation
    day_count = ql.Actual365Fixed()
    discount = ql.YieldTermStructureHandle(
        ql.FlatForward(valuation, 0.03, day_count)
    )
    nodes = [valuation + ql.Period(months, ql.Months) for months in range(0, 37, 3)]
    dates = [valuation, ql.Date(2, 1, 2027), ql.Date(2, 1, 2028), ql.Date(2, 1, 2029)]
    probability = ql.HazardRateCurve(dates, [0.01, 0.02, 0.03, 0.03], day_count)
    flat_probability = ql.HazardRateCurve(dates, [0.02] * 4, day_count)
    result = {
        "source": f"QuantLib-Python {ql.__version__} MidPointCdsEngine",
        "valuation_date": iso(valuation),
        "notional": 1_000_000.0,
        "recovery_rate": 0.4,
        "discount_continuous_rate": 0.03,
        "discount_day_count": "Act/365F",
        "accrual_day_count": "Act/360",
        "payment_convention": "unadjusted",
        "pays_at_default_time": False,
        "cash_settlement_days": 0,
        "piecewise": price_cds(
            valuation, ql.Date(2, 1, 2029), 0.015, probability, discount
        ),
        "flat": price_cds(
            valuation, ql.Date(2, 1, 2029), 0.015, flat_probability, discount
        ),
        "flat_one_year": price_cds(
            valuation, ql.Date(2, 1, 2027), 0.015, flat_probability, discount
        ),
        "piecewise_survival": [
            {"date": iso(date), "value": probability.survivalProbability(date)}
            for date in nodes
        ],
        "flat_survival": [
            {"date": iso(date), "value": flat_probability.survivalProbability(date)}
            for date in nodes
        ],
    }
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
