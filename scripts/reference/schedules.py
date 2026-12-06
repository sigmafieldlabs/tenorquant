#!/usr/bin/env python3
"""Generate independent quarterly EOM schedule fixtures with a recorded seed."""

import json
import random
from datetime import date, timedelta
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-core/tests/data/schedules.json"
SEED = 20_261_115
CASES = 500


def ql_date(value: date) -> ql.Date:
    return ql.Date(value.day, value.month, value.year)


def iso(value: ql.Date) -> str:
    return f"{value.year():04d}-{value.month():02d}-{value.dayOfMonth():02d}"


def month_end(value: date) -> date:
    if value.month == 12:
        following = date(value.year + 1, 1, 1)
    else:
        following = date(value.year, value.month + 1, 1)
    return following - timedelta(days=1)


def main() -> None:
    rng = random.Random(SEED)
    calendar = ql.WeekendsOnly()
    cases = []
    for _ in range(CASES):
        effective = date(2020, 1, 1) + timedelta(days=rng.randrange(0, 2_000))
        termination = month_end(effective + timedelta(days=rng.randrange(400, 2_500)))
        schedule = ql.Schedule(
            ql_date(effective),
            ql_date(termination),
            ql.Period(ql.Quarterly),
            calendar,
            ql.ModifiedFollowing,
            ql.ModifiedFollowing,
            ql.DateGeneration.Backward,
            True,
        )
        cases.append(
            {
                "effective": effective.isoformat(),
                "termination": termination.isoformat(),
                "dates": [iso(value) for value in schedule.dates()],
            }
        )
    document = {
        "provenance": {
            "generator": "QuantLib-Python",
            "version": ql.__version__,
            "seed": SEED,
            "cases": CASES,
            "frequency": "quarterly",
            "roll": "end_of_month",
            "generation": "backward_short_front_stub",
            "adjustment": "modified_following",
            "calendar": "weekends_only",
            "licence": "generated synthetic data; no market data",
        },
        "cases": cases,
    }
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")
    print(f"generated {len(cases)} schedules with QuantLib {ql.__version__} at {OUTPUT}")


if __name__ == "__main__":
    main()
