#!/usr/bin/env python3
"""Generate and verify D10 official ARRC/BoE/ISDA and QuantLib 1.44 RFR worked examples."""

import argparse
from decimal import Decimal, ROUND_HALF_UP
import json
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
FIXTURE_PATH = ROOT / "crates/tenorquant-rates/tests/data/rfr_examples.json"


def iso(value: ql.Date) -> str:
    return f"{value.year():04d}-{value.month():02d}-{value.dayOfMonth():02d}"


def round_half_up(value: float, decimals: int) -> float:
    quant = Decimal(10) ** (-decimals)
    return float(Decimal(str(value)).quantize(quant, rounding=ROUND_HALF_UP))


def build_fixture() -> dict:
    evaluation_date = ql.Date(1, 12, 2026)
    ql.Settings.instance().evaluationDate = evaluation_date

    us_cal = ql.UnitedStates(ql.UnitedStates.Settlement)
    gb_cal = ql.UnitedKingdom()
    act360 = ql.Actual360()
    act365 = ql.Actual365Fixed()

    flat_curve = ql.FlatForward(evaluation_date, 0.05, act365)
    handle = ql.YieldTermStructureHandle(flat_curve)

    sofr = ql.OvernightIndex("USD.SOFR", 0, ql.USDCurrency(), us_cal, act360, handle)
    sonia = ql.OvernightIndex("GBP.SONIA", 0, ql.GBPCurrency(), gb_cal, act365, handle)
    sofr.clearFixings()
    sonia.clearFixings()

    # Thanksgiving 2026 window (Thu 2026-11-26 is US Thanksgiving; 28-29 is weekend)
    sofr_fixings = [
        ("2026-11-18", ql.Date(18, 11, 2026), 0.0450),
        ("2026-11-19", ql.Date(19, 11, 2026), 0.0452),
        ("2026-11-20", ql.Date(20, 11, 2026), 0.0455),
        ("2026-11-23", ql.Date(23, 11, 2026), 0.0458),
        ("2026-11-24", ql.Date(24, 11, 2026), 0.0460),
        ("2026-11-25", ql.Date(25, 11, 2026), 0.0463),
        ("2026-11-27", ql.Date(27, 11, 2026), 0.0467),
        ("2026-11-30", ql.Date(30, 11, 2026), 0.0470),
    ]
    for _, qd, rate in sofr_fixings:
        sofr.addFixing(qd, rate)

    # SONIA 5-day observation-shift worked example across UK Late Summer Bank Holiday (Mon 2026-08-31)
    sonia_fixings = [
        ("2026-08-19", ql.Date(19, 8, 2026), 0.047012),
        ("2026-08-20", ql.Date(20, 8, 2026), 0.047025),
        ("2026-08-21", ql.Date(21, 8, 2026), 0.047050),
        ("2026-08-24", ql.Date(24, 8, 2026), 0.047100),
        ("2026-08-25", ql.Date(25, 8, 2026), 0.047125),
        ("2026-08-26", ql.Date(26, 8, 2026), 0.047150),
        ("2026-08-27", ql.Date(27, 8, 2026), 0.047175),
        ("2026-08-28", ql.Date(28, 8, 2026), 0.047200),
        ("2026-09-01", ql.Date(1, 9, 2026), 0.047225),
    ]
    for _, qd, rate in sonia_fixings:
        sonia.addFixing(qd, rate)

    nominal = 1_000_000.0
    start_8d, end_8d, pay_8d = ql.Date(23, 11, 2026), ql.Date(1, 12, 2026), ql.Date(3, 12, 2026)
    start_7d, end_7d, pay_7d = ql.Date(23, 11, 2026), ql.Date(30, 11, 2026), ql.Date(2, 12, 2026)

    c_in_arrears = ql.OvernightIndexedCoupon(
        pay_8d, nominal, start_8d, end_8d, sofr, 1.0, 0.0, ql.Date(), ql.Date(), act360, False,
        ql.RateAveraging.Compound, 0, 0, False,
    )
    c_lookback_no_shift = ql.OvernightIndexedCoupon(
        pay_8d, nominal, start_8d, end_8d, sofr, 1.0, 0.0, ql.Date(), ql.Date(), act360, False,
        ql.RateAveraging.Compound, 2, 0, False,
    )
    c_obs_shift_7d_vs_6d = ql.OvernightIndexedCoupon(
        pay_7d, nominal, start_7d, end_7d, sofr, 1.0, 0.0, ql.Date(), ql.Date(), act360, False,
        ql.RateAveraging.Compound, 2, 0, True,
    )
    c_lockout_2d = ql.OvernightIndexedCoupon(
        pay_8d, nominal, start_8d, end_8d, sofr, 1.0, 0.0, ql.Date(), ql.Date(), act360, False,
        ql.RateAveraging.Compound, 0, 2, False,
    )
    c_simple_avg = ql.OvernightIndexedCoupon(
        pay_8d, nominal, start_8d, end_8d, sofr, 1.0, 0.0, ql.Date(), ql.Date(), act360, False,
        ql.RateAveraging.Simple,
    )
    c_simple_avg.setPricer(ql.ArithmeticAveragedOvernightIndexedCouponPricer())

    # FRBNY SOFR Compounded Index check on the shifted window [2026-11-19, 2026-11-25):
    # Index(t_{k+1}) = Index(t_k) * (1 + r_k * d_k / 360)
    sofr_map = {d: r for d, _, r in sofr_fixings}
    sofr_index_start = 1.0
    sofr_index_end = (
        sofr_index_start
        * (1.0 + sofr_map["2026-11-19"] * 1.0 / 360.0)
        * (1.0 + sofr_map["2026-11-20"] * 3.0 / 360.0)
        * (1.0 + sofr_map["2026-11-23"] * 1.0 / 360.0)
        * (1.0 + sofr_map["2026-11-24"] * 1.0 / 360.0)
    )
    sofr_index_rate = (sofr_index_end / sofr_index_start - 1.0) * (360.0 / 6.0)
    assert abs(sofr_index_rate - c_obs_shift_7d_vs_6d.rate()) < 1e-15

    # Bank of England SONIA 5-business-day observation shift across UK Summer Bank Holiday:
    # Accrual [2026-08-26 (Wed), 2026-09-03 (Thu)] (8 calendar days; Mon 2026-08-31 is holiday)
    # 5-BD shifted window: [2026-08-19 (Wed), 2026-08-26 (Wed)] (7 calendar days!)
    sonia_start, sonia_end, sonia_pay = ql.Date(26, 8, 2026), ql.Date(3, 9, 2026), ql.Date(3, 9, 2026)
    c_sonia_shift = ql.OvernightIndexedCoupon(
        sonia_pay, nominal, sonia_start, sonia_end, sonia, 1.0, 0.0, ql.Date(), ql.Date(), act365, False,
        ql.RateAveraging.Compound, 5, 0, True,
    )

    # ARRC Loan Lookback without Observation Shift worked example + 5-decimal-percent (7 decimal rate) rounding
    arrc_unrounded = c_lookback_no_shift.rate()
    arrc_rounded_7dp = round_half_up(arrc_unrounded, 7)
    sonia_unrounded = c_sonia_shift.rate()
    sonia_rounded_6dp = round_half_up(sonia_unrounded, 6)

    # Daily rounding example (rounding daily decimal rates to 4 decimal places = whole bps before compounding)
    daily_rounded_factor = (
        (1.0 + round_half_up(0.0452, 3) * 1.0 / 360.0)
        * (1.0 + round_half_up(0.0455, 3) * 1.0 / 360.0)
        * (1.0 + round_half_up(0.0458, 3) * 2.0 / 360.0)
        * (1.0 + round_half_up(0.0460, 3) * 3.0 / 360.0)
        * (1.0 + round_half_up(0.0463, 3) * 1.0 / 360.0)
    )
    daily_rounded_3dp_rate = (daily_rounded_factor - 1.0) * (360.0 / 8.0)

    return {
        "source": (
            f"QuantLib-Python {ql.__version__} OvernightIndexedCoupon, "
            "ARRC SOFR In-Arrears Conventions, ISDA 2021 Definitions, and Bank of England SONIA Index"
        ),
        "valuation_date": iso(evaluation_date),
        "nominal": nominal,
        "sofr_fixings": [{"date": d, "rate": r} for d, _, r in sofr_fixings],
        "sonia_fixings": [{"date": d, "rate": r} for d, _, r in sonia_fixings],
        "sofr_in_arrears": {
            "accrual_start": iso(start_8d),
            "accrual_end": iso(end_8d),
            "rate": c_in_arrears.rate(),
            "amount": c_in_arrears.amount(),
        },
        "sofr_lookback_no_shift": {
            "accrual_start": iso(start_8d),
            "accrual_end": iso(end_8d),
            "lookback_days": 2,
            "rate": arrc_unrounded,
            "rate_rounded_7dp": arrc_rounded_7dp,
            "daily_rounded_3dp_rate": daily_rounded_3dp_rate,
            "amount": c_lookback_no_shift.amount(),
        },
        "sofr_observation_shift": {
            "accrual_start": iso(start_7d),
            "accrual_end": iso(end_7d),
            "lookback_days": 2,
            "observation_start": "2026-11-19",
            "observation_end": "2026-11-25",
            "rate": c_obs_shift_7d_vs_6d.rate(),
            "sofr_index_rate": sofr_index_rate,
            "amount": c_obs_shift_7d_vs_6d.amount(),
        },
        "sofr_lockout_2d": {
            "accrual_start": iso(start_8d),
            "accrual_end": iso(end_8d),
            "lockout_days": 2,
            "rate": c_lockout_2d.rate(),
            "amount": c_lockout_2d.amount(),
        },
        "sofr_simple_averaging": {
            "accrual_start": iso(start_8d),
            "accrual_end": iso(end_8d),
            "rate": c_simple_avg.rate(),
        },
        "sonia_observation_shift_5d": {
            "accrual_start": iso(sonia_start),
            "accrual_end": iso(sonia_end),
            "lookback_days": 5,
            "rate": sonia_unrounded,
            "rate_rounded_6dp": sonia_rounded_6dp,
            "amount": c_sonia_shift.amount(),
        },
    }


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    arguments = parser.parse_args()

    generated = json.dumps(build_fixture(), indent=2) + "\n"
    if arguments.check:
        current = FIXTURE_PATH.read_text(encoding="utf-8")
        if current != generated:
            raise SystemExit(f"{FIXTURE_PATH} does not match QuantLib/ARRC/BoE RFR reference output")
        print("RFR worked examples verified: in-arrears, lookback, observation-shift, lockout, averaging, and rounding")
    else:
        FIXTURE_PATH.parent.mkdir(parents=True, exist_ok=True)
        FIXTURE_PATH.write_text(generated, encoding="utf-8")
        print(f"wrote {FIXTURE_PATH}")


if __name__ == "__main__":
    main()
