#!/usr/bin/env python3
"""Generate and verify RT04 complete bonds and futures reference fixtures against QuantLib 1.44
and official CME Group US Treasury conversion-factor specifications.
"""

import argparse
import json
import math
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-rates/tests/data/bonds_futures.json"


def cme_conversion_factor(coupon: float, first_delivery: tuple[int, int, int], maturity: tuple[int, int, int]) -> float:
    dy, dm, _ = first_delivery
    my, mm, _ = maturity
    total_months = (my - dy) * 12 + (mm - dm)
    n = total_months // 12
    z = ((total_months % 12) // 3) * 3
    v = z if z < 7 else z - 6
    a = 1.0 / ((1.03) ** (v / 6.0))
    b = (coupon / 2.0) * (6.0 - v) / 6.0
    d = 1.0 / ((1.03) ** (2 * n if z < 7 else 2 * n + 1))
    factor = a * ((coupon / 2.0) + (coupon / 0.06) * (1.0 - d) + d) - b
    return round(factor, 4)


def build() -> dict:
    val_date = ql.Date(20, 11, 2026)
    ql.Settings.instance().evaluationDate = val_date
    dc_curve = ql.Actual365Fixed()
    flat_rate = 0.0425
    ts = ql.YieldTermStructureHandle(ql.FlatForward(val_date, flat_rate, dc_curve))
    engine = ql.DiscountingBondEngine(ts)

    # 1. Zero-coupon Treasury bill (91-day T-bill settling 2026-11-23, maturing 2027-02-22)
    settle_bill = ql.Date(23, 11, 2026)
    mat_bill = ql.Date(22, 2, 2027)
    zcb = ql.ZeroCouponBond(0, ql.NullCalendar(), 100.0, mat_bill, ql.Unadjusted, 100.0, settle_bill)
    # Price per 100 at settlement on flat curve:
    df_settle = math.exp(-flat_rate * dc_curve.yearFraction(val_date, settle_bill))
    df_mat = math.exp(-flat_rate * dc_curve.yearFraction(val_date, mat_bill))
    bill_clean_price = 100.0 * df_mat / df_settle
    tau_360 = (mat_bill - settle_bill) / 360.0
    bill_discount_rate = (100.0 - bill_clean_price) / (100.0 * tau_360)
    bill_mm_yield = (100.0 - bill_clean_price) / (bill_clean_price * tau_360)
    bill_bey = ((100.0 - bill_clean_price) / bill_clean_price) * (365.0 / (mat_bill - settle_bill))

    # 2. Semi-annual US Treasury Note: effective 2025-05-15, maturity 2035-05-15, 4.50% Act/Act ICMA
    # Unadjusted schedule so QuantLib and TenorQuant share identical semi-annual dates
    sched = ql.Schedule(
        ql.Date(15, 5, 2025),
        ql.Date(15, 5, 2035),
        ql.Period(ql.Semiannual),
        ql.NullCalendar(),
        ql.Unadjusted,
        ql.Unadjusted,
        ql.DateGeneration.Backward,
        False,
    )
    ust = ql.FixedRateBond(
        0,
        100.0,
        sched,
        [0.045],
        ql.ActualActual(ql.ActualActual.ISMA),
        ql.Following,
        100.0,
        ql.Date(15, 5, 2025),
        ql.UnitedStates(ql.UnitedStates.Settlement),
    )
    ust.setPricingEngine(engine)
    ust_clean = ust.cleanPrice()
    ust_dirty = ust.dirtyPrice()
    ust_accrued = ust.accruedAmount()
    ust_street_yield = ust.bondYield(
        ql.BondPrice(ust_clean, ql.BondPrice.Clean),
        ql.Actual365Fixed(),
        ql.Compounded,
        ql.Semiannual,
        val_date,
    )
    # Exact ICMA Rule 251.1 semi-annual yield (stub = 176 / 181 remaining days in Nov 15 - May 15 period)
    stub_v = 176.0 / 181.0
    ust_icma_yield = 0.043
    for _ in range(25):
        f_val = (
            sum(
                (2.25 if idx < 16 else 102.25) * ((1.0 + ust_icma_yield / 2.0) ** (-(stub_v + idx)))
                for idx in range(17)
            )
            - ust_dirty
        )
        df_val = sum(
            -((stub_v + idx) / 2.0)
            * (2.25 if idx < 16 else 102.25)
            * ((1.0 + ust_icma_yield / 2.0) ** (-(stub_v + idx + 1.0)))
            for idx in range(17)
        )
        ust_icma_yield -= f_val / df_val
    # Z-spread for clean price shifted -1.50 points below curve price
    target_clean = ust_clean - 1.50
    z_spread = ql.BondFunctions.zSpread(
        ust,
        ql.BondPrice(target_clean, ql.BondPrice.Clean),
        ts.currentLink(),
        dc_curve,
        ql.Continuous,
        ql.Annual,
        val_date,
    )

    # 3. UK Gilt 7-business-day ex-dividend window check:
    # Coupon dates 2026-06-07 and 2026-12-07; on 2026-12-01 (within 7 London business days of Dec 7),
    # accrued interest is negative!
    gilt_sched = ql.Schedule(
        ql.Date(7, 6, 2026),
        ql.Date(7, 6, 2031),
        ql.Period(ql.Semiannual),
        ql.NullCalendar(),
        ql.Unadjusted,
        ql.Unadjusted,
        ql.DateGeneration.Backward,
        False,
    )
    gilt = ql.FixedRateBond(
        0,
        100.0,
        gilt_sched,
        [0.04],
        ql.ActualActual(ql.ActualActual.ISMA),
        ql.Unadjusted,
        100.0,
        ql.Date(7, 6, 2026),
        ql.UnitedKingdom(),
        ql.Period(7, ql.Days),
        ql.UnitedKingdom(),
        ql.Preceding,
        False,
    )
    ex_div_accrued = gilt.accruedAmount(ql.Date(1, 12, 2026))

    # 4. Official CME 10-Year US Treasury Future conversion factors (first delivery 2027-03-01)
    cf_cases = [
        {
            "coupon": 0.040,
            "first_delivery": "2027-03-01",
            "maturity": "2034-02-15",
            "conversion_factor": cme_conversion_factor(0.040, (2027, 3, 1), (2034, 2, 15)),
        },
        {
            "coupon": 0.045,
            "first_delivery": "2027-03-01",
            "maturity": "2035-05-15",
            "conversion_factor": cme_conversion_factor(0.045, (2027, 3, 1), (2035, 5, 15)),
        },
        {
            "coupon": 0.060,
            "first_delivery": "2027-03-01",
            "maturity": "2036-03-15",
            "conversion_factor": cme_conversion_factor(0.060, (2027, 3, 1), (2036, 3, 15)),
        },
    ]

    return {
        "generator": f"scripts/reference/bonds_futures.py (QuantLib {ql.__version__} + CME Treasury CF)",
        "valuation_date": "2026-11-20",
        "flat_continuous_rate": flat_rate,
        "bill": {
            "settlement": "2026-11-23",
            "maturity": "2027-02-22",
            "clean_price": bill_clean_price,
            "discount_rate": bill_discount_rate,
            "money_market_yield": bill_mm_yield,
            "bond_equivalent_yield": bill_bey,
            "npv_per_100": zcb.NPV() if False else 100.0 * df_mat,
        },
        "ust_note": {
            "effective": "2025-05-15",
            "maturity": "2035-05-15",
            "coupon": 0.045,
            "clean_price": ust_clean,
            "dirty_price": ust_dirty,
            "accrued_per_100": ust_accrued,
            "street_yield": ust_street_yield,
            "icma_yield": ust_icma_yield,
            "target_clean_for_z": target_clean,
            "z_spread": z_spread,
        },
        "uk_gilt_ex_div": {
            "settlement": "2026-12-01",
            "accrued_per_100": ex_div_accrued,
        },
        "cme_conversion_factors": cf_cases,
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    arguments = parser.parse_args()
    document = build()
    if arguments.check:
        existing = json.loads(OUTPUT.read_text(encoding="utf-8"))
        if existing != document:
            raise SystemExit(f"bonds/futures fixture differs from generator: {OUTPUT}")
        print(f"bonds/futures fixture matches QuantLib {ql.__version__} & CME rules")
        return
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")
    print(f"generated bonds/futures fixture at {OUTPUT}")


if __name__ == "__main__":
    main()
