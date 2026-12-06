#!/usr/bin/env python3
"""Generate independent 30E/360 ISDA termination and Eurobond references."""

import json
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-core/tests/data/day_count_termination.json"


def case(name, start, end):
    return {
        "name": name,
        "start": f"{start.year():04d}-{start.month():02d}-{start.dayOfMonth():02d}",
        "end": f"{end.year():04d}-{end.month():02d}-{end.dayOfMonth():02d}",
        "isda_default": ql.Thirty360(ql.Thirty360.ISDA).yearFraction(start, end),
        "isda_termination": ql.Thirty360(ql.Thirty360.ISDA, end).yearFraction(
            start, end
        ),
        "eurobond": ql.Thirty360(ql.Thirty360.EurobondBasis).yearFraction(start, end),
    }


def main() -> None:
    cases = [
        case("non_leap_february", ql.Date(28, 2, 2026), ql.Date(28, 2, 2027)),
        case("leap_february", ql.Date(29, 2, 2024), ql.Date(28, 2, 2025)),
        case("day_31", ql.Date(31, 1, 2026), ql.Date(31, 3, 2026)),
    ]
    start = ql.Date(28, 2, 2026)
    end = ql.Date(28, 2, 2027)
    notional = 1_000_000.0
    rate = 0.036

    def coupon(day_count):
        return ql.FixedRateCoupon(end, notional, rate, day_count, start, end).amount()

    result = {
        "source": f"QuantLib-Python {ql.__version__} Thirty360 and FixedRateCoupon",
        "cases": cases,
        "bond": {
            "start": "2026-02-28",
            "end": "2027-02-28",
            "notional": notional,
            "coupon_rate": rate,
            "isda_default": coupon(ql.Thirty360(ql.Thirty360.ISDA)),
            "isda_termination": coupon(ql.Thirty360(ql.Thirty360.ISDA, end)),
            "eurobond": coupon(ql.Thirty360(ql.Thirty360.EurobondBasis)),
        },
    }
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
