#!/usr/bin/env python3
"""Generate an independent standard-CDS reference using QuantLib-Python 1.44."""

import json
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-credit/tests/data/standard_cds.json"


def iso(date: ql.Date) -> str:
    return f"{date.year():04d}-{date.month():02d}-{date.dayOfMonth():02d}"


def cashflow_data(flow):
    return {"date": iso(flow.date()), "amount": flow.amount()}


def main() -> None:
    trade = ql.Date(10, 2, 2026)
    maturity = ql.Date(20, 6, 2029)
    ql.Settings.instance().evaluationDate = trade
    day_count = ql.Actual365Fixed()
    calendar = ql.WeekendsOnly()
    discount = ql.YieldTermStructureHandle(ql.FlatForward(trade, 0.03, day_count))
    probability = ql.FlatHazardRate(
        trade, ql.QuoteHandle(ql.SimpleQuote(0.02)), day_count
    )
    schedule = ql.Schedule(
        ql.Date(20, 12, 2025),
        maturity,
        ql.Period(ql.Quarterly),
        calendar,
        ql.Following,
        ql.Unadjusted,
        ql.DateGeneration.TwentiethIMM,
        False,
    )
    cds = ql.CreditDefaultSwap(
        ql.Protection.Buyer,
        1_000_000.0,
        0.01,
        schedule,
        ql.Following,
        ql.Actual360(),
        True,
        True,
        ql.Date(),
        ql.FaceValueClaim(),
        ql.Actual360(),
        True,
        trade,
        3,
    )
    cds.setPricingEngine(
        ql.IsdaCdsEngine(
            ql.DefaultProbabilityTermStructureHandle(probability), 0.4, discount
        )
    )
    base_npv = cds.NPV()
    base_coupon_leg = cds.couponLegNPV()
    base_default_leg = cds.defaultLegNPV()
    base_coupon_bps = cds.couponLegBPS()
    base_rebate_npv = cds.accrualRebateNPV()
    base_fair_upfront = cds.fairUpfront()
    base_fair_spread = cds.fairSpread()

    def revalue(hazard: float, recovery: float) -> float:
        curve = ql.FlatHazardRate(
            trade, ql.QuoteHandle(ql.SimpleQuote(hazard)), day_count
        )
        cds.setPricingEngine(
            ql.IsdaCdsEngine(
                ql.DefaultProbabilityTermStructureHandle(curve), recovery, discount
            )
        )
        return cds.NPV()

    npv_up = revalue(0.0201, 0.4)
    npv_down = revalue(0.0199, 0.4)
    recovery_up = revalue(0.02, 0.41)
    recovery_down = revalue(0.02, 0.39)
    rebate = cds.accrualRebate()
    upfront = cds.upfrontPayment()
    result = {
        "source": f"QuantLib-Python {ql.__version__} IsdaCdsEngine",
        "trade_date": iso(trade),
        "maturity": iso(maturity),
        "notional": 1_000_000.0,
        "coupon": 0.01,
        "recovery_rate": 0.4,
        "hazard_rate": 0.02,
        "discount_continuous_rate": 0.03,
        "discount_day_count": "Act/365F",
        "premium_day_count": "Act/360",
        "payment_convention": "Following",
        "protection_start": iso(cds.protectionStartDate()),
        "cash_settlement_days": 3,
        "schedule": [iso(date) for date in schedule],
        "npv": base_npv,
        "cs01": (npv_up - npv_down) / 2.0,
        "recovery_risk": (recovery_up - recovery_down) / (2.0 * 0.01),
        "jump_to_default_pnl": 0.6 * 1_000_000.0 - base_npv,
        "coupon_leg_npv": base_coupon_leg,
        "default_leg_npv": base_default_leg,
        "coupon_leg_bps": base_coupon_bps,
        "accrual_rebate_npv": base_rebate_npv,
        "accrual_rebate": cashflow_data(rebate) if rebate else None,
        "upfront_npv": cds.upfrontNPV(),
        "upfront_payment": cashflow_data(upfront) if upfront else None,
        "fair_upfront": base_fair_upfront,
        "fair_spread": base_fair_spread,
    }
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
