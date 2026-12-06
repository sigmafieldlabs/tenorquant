#!/usr/bin/env python3
"""Generate independent inflation-convention and bounded-coupon references."""

import json
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-rates/tests/data/inflation_conventions.json"


def main() -> None:
    valuation = ql.Date(1, 1, 2026)
    maturity = ql.Date(1, 1, 2027)
    ql.Settings.instance().evaluationDate = valuation
    curve = ql.YoYInflationCurve(
        valuation, [valuation, maturity], [0.048, 0.048], ql.Annual, ql.Actual365Fixed()
    )
    index = ql.YYUSCPI(ql.YoYInflationTermStructureHandle(curve))

    def coupon(cap, floor):
        return ql.CappedFlooredYoYInflationCoupon(
            maturity,
            1_000_000.0,
            valuation,
            maturity,
            0,
            index,
            ql.Period(3, ql.Months),
            ql.CPI.Linear,
            ql.Actual365Fixed(),
            1.0,
            0.0,
            cap,
            floor,
        )

    uncapped = ql.YoYInflationCoupon(
        maturity,
        1_000_000.0,
        valuation,
        maturity,
        0,
        index,
        ql.Period(3, ql.Months),
        ql.CPI.Linear,
        ql.Actual365Fixed(),
        1.0,
        0.0,
    )
    capped = coupon(0.04, 0.0)
    floored = coupon(100.0, 0.05)
    calendar = ql.UnitedStates(ql.UnitedStates.Settlement)
    volatility = ql.ConstantYoYOptionletVolatility(
        0.0,
        0,
        calendar,
        ql.Following,
        ql.Actual365Fixed(),
        ql.Period(3, ql.Months),
        ql.Annual,
        True,
    )
    nominal = ql.YieldTermStructureHandle(
        ql.FlatForward(valuation, 0.03, ql.Actual365Fixed())
    )
    pricer = ql.BlackYoYInflationCouponPricer(
        ql.YoYOptionletVolatilitySurfaceHandle(volatility), nominal
    )
    ql.setCouponPricer([uncapped, capped, floored], pricer)
    tips_unrounded = 154.40 + (154.90 - 154.40) * 14.0 / 30.0
    result = {
        "source": (
            f"QuantLib-Python {ql.__version__} CappedFlooredYoYInflationCoupon; "
            "TreasuryDirect 31 CFR 356 Appendix B; ONS RPI revisions policy; "
            "Bloomberg Inflation Swap Tracker conventions"
        ),
        "references": {
            "treasury_tips": "https://treasurydirect.gov/files/laws-and-regulations/auction-regulations-uoc/31-cfr-part-356.pdf",
            "ons_rpi_revisions": "https://www.ons.gov.uk/economy/inflationandpriceindices/methodologies/howwepublishourconsumerpricesoutputs",
            "swap_conventions": "https://assets.bbhub.io/professional/sites/27/Bloomberg-Inflation-Swap-Tracker-Indices-Methodology.pdf",
        },
        "us_cpi": {
            "observation_lag_months": 3,
            "interpolation": "LinearDaily",
            "january_1996_cpi": 154.40,
            "february_1996_cpi": 154.90,
            "date": "1996-04-15",
            "reference_cpi_unrounded": tips_unrounded,
            "reference_cpi_official_five_decimals": round(tips_unrounded, 5),
        },
        "uk_rpi": {
            "observation_lag_months": 2,
            "interpolation": "ReferenceMonth",
            "payment_date": "2012-05-25",
            "reference_month": "2012-03",
            "reference_rpi": 240.8,
        },
        "yoy": {
            "curve_rate": 0.048,
            "observation_lag_months": 3,
            "uncapped_rate": uncapped.rate(),
            "uncapped_amount": uncapped.amount(),
            "cap": 0.04,
            "capped_rate": capped.rate(),
            "capped_amount": capped.amount(),
            "floor": 0.05,
            "floored_rate": floored.rate(),
            "floored_amount": floored.amount(),
        },
    }
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
