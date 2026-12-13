#!/usr/bin/env python3
"""Verify D2 rates conventions/clearing profiles and generate QuantLib 1.44 OIS schedule references."""

import argparse
import json
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
RATES_PATH = ROOT / "data/reference/rates.json"
FIXTURE_PATH = ROOT / "crates/tenorquant-rates/tests/data/clearing_schedules.json"

VERIFIED_OIS = {
    "USD.SOFR.OIS": ("USD.SOFR", "US.SETTLEMENT", 2, 2, "act_360"),
    "EUR.ESTR.OIS": ("EUR.ESTR", "EUR.TARGET", 2, 1, "act_360"),
    "GBP.SONIA.OIS": ("GBP.SONIA", "GB.LONDON", 0, 0, "act_365_f"),
    "JPY.TONA.OIS": ("JPY.TONA", "JP.TOKYO", 2, 2, "act_365_f"),
    "CHF.SARON.OIS": ("CHF.SARON", "CH.ZURICH", 2, 2, "act_360"),
    "CAD.CORRA.OIS": ("CAD.CORRA", "CANADA.SETTLEMENT", 1, 1, "act_365_f"),
    "AUD.AONIA.OIS": ("AUD.AONIA", "AUSTRALIA.SETTLEMENT", 1, 1, "act_365_f"),
    "SGD.SORA.OIS": ("SGD.SORA", "SG.SINGAPORE", 2, 2, "act_365_f"),
    "HKD.HONIA.OIS": ("HKD.HONIA", "HK.HONGKONG", 2, 2, "act_365_f"),
    "CNY.FR007.OIS": ("CNY.FR007", "CN.CHINA", 1, 0, "act_365_f"),
    "KRW.KOFR.OIS": ("KRW.KOFR", "KR.KOREA", 1, 1, "act_365_f"),
}

VERIFIED_IRS = {
    "USD.SOFR.TERM.3M.IRS": ("USD.SOFR.TERM.3M", "US.SETTLEMENT", 2, 0, "thirty360_bond_basis", "act_360"),
    "EUR.EURIBOR.3M.IRS": ("EUR.EURIBOR.3M", "EUR.TARGET", 2, 0, "thirty_e360", "act_360"),
    "EUR.EURIBOR.6M.IRS": ("EUR.EURIBOR.6M", "EUR.TARGET", 2, 0, "thirty_e360", "act_360"),
}

CLEARING_PROFILES = {
    "LCH.USD.SOFR.OIS": ("LCH SwapClear", 2, 2),
    "LCH.EUR.ESTR.OIS": ("LCH SwapClear", 2, 1),
    "EUREX.EUR.ESTR.OIS": ("EurexOTC Clear", 2, 1),
    "LCH.GBP.SONIA.OIS": ("LCH SwapClear", 0, 0),
    "JSCC.JPY.TONA.OIS": ("JSCC", 2, 2),
    "LCH.CHF.SARON.OIS": ("LCH SwapClear", 2, 2),
    "EUREX.CHF.SARON.OIS.0D": ("EurexOTC Clear", 2, 0),
    "LCH.CAD.CORRA.OIS": ("LCH SwapClear", 1, 1),
    "ASX.AUD.AONIA.OIS": ("ASX Clear (Futures)", 1, 1),
    "LCH.SGD.SORA.OIS": ("LCH SwapClear", 2, 2),
    "INTERDEALER.RFR.XCS.2D": ("Interdealer RFR XCS", 2, 2),
}


def iso(value: ql.Date) -> str:
    return f"{value.year():04d}-{value.month():02d}-{value.dayOfMonth():02d}"


def check_rates_metadata() -> None:
    document = json.loads(RATES_PATH.read_text(encoding="utf-8"))
    assert len(document["indices"]) == 27
    instruments = {entry["id"]: entry for entry in document["instruments"]}
    assert len(instruments) == 27
    for code, entry in instruments.items():
        assert entry["provenance"]["source"]
        if code in VERIFIED_OIS:
            expected_index, expected_cal, expected_spot, expected_pay, expected_dc = VERIFIED_OIS[code]
            assert entry["status"] == "verified", (code, entry["status"])
            assert entry["index"] == expected_index
            assert entry["accrual_calendar"] == expected_cal
            assert entry["payment_calendar"] == expected_cal
            assert entry["spot_lag"] == expected_spot, (code, entry["spot_lag"])
            assert entry["payment_lag"] == expected_pay, (code, entry["payment_lag"])
            assert entry["fixed_day_count"] == expected_dc
            assert entry["floating_day_count"] == expected_dc
            assert entry["rfr_fixing"]["payment_delay_days"] == expected_pay
        elif code in VERIFIED_IRS:
            expected_index, expected_cal, expected_spot, expected_pay, expected_fixed_dc, expected_float_dc = VERIFIED_IRS[code]
            assert entry["status"] == "verified", (code, entry["status"])
            assert entry["index"] == expected_index
            assert entry["accrual_calendar"] == expected_cal
            assert entry["payment_calendar"] == expected_cal
            assert entry["spot_lag"] == expected_spot, (code, entry["spot_lag"])
            assert entry["payment_lag"] == expected_pay, (code, entry["payment_lag"])
            assert entry["fixed_day_count"] == expected_fixed_dc
            assert entry["floating_day_count"] == expected_float_dc
            assert entry["rfr_fixing"] is None
        else:
            assert entry["status"] == "provisional", (code, entry["status"])

    futures = {entry["id"]: entry for entry in document["futures"]}
    assert len(futures) == 1
    assert futures["CME.SR3"]["status"] == "verified"

    profiles = {entry["id"]: entry for entry in document["clearing_profiles"]}
    assert set(profiles) == set(CLEARING_PROFILES)
    for code, (venue, spot_lag, payment_lag) in CLEARING_PROFILES.items():
        entry = profiles[code]
        assert entry["status"] == "verified"
        assert entry["venue"] == venue
        assert entry["spot_lag"] == spot_lag
        assert entry["payment_lag"] == payment_lag
        assert entry["provenance"]["source"]


def build_quantlib_fixture() -> dict:
    trade_date = ql.Date(20, 11, 2026)  # Friday before JP Labor Thanksgiving & 2027 US Thanksgiving
    ql.Settings.instance().evaluationDate = trade_date

    # Upward-sloping zero curve so payment-lag shifts affect multi-period par rates measurably.
    curve_dates = [
        ql.Date(20, 11, 2026),
        ql.Date(20, 11, 2027),
        ql.Date(20, 11, 2028),
        ql.Date(20, 11, 2029),
    ]
    dfs = [1.0, 0.97, 0.925, 0.875]
    curve = ql.DiscountCurve(curve_dates, dfs, ql.Actual365Fixed())
    curve.enableExtrapolation()
    handle = ql.YieldTermStructureHandle(curve)
    engine = ql.DiscountingSwapEngine(handle)

    specs = [
        (
            "USD.SOFR.OIS",
            None,
            ql.UnitedStates(ql.UnitedStates.Settlement),
            ql.Actual360(),
            ql.USDCurrency(),
            2,
            2,
        ),
        (
            "EUR.ESTR.OIS",
            None,
            ql.TARGET(),
            ql.Actual360(),
            ql.EURCurrency(),
            2,
            1,
        ),
        (
            "GBP.SONIA.OIS",
            None,
            ql.UnitedKingdom(),
            ql.Actual365Fixed(),
            ql.GBPCurrency(),
            0,
            0,
        ),
        (
            "JPY.TONA.OIS",
            None,
            ql.Japan(),
            ql.Actual365Fixed(),
            ql.JPYCurrency(),
            2,
            2,
        ),
        (
            "CHF.SARON.OIS",
            None,
            ql.Switzerland(),
            ql.Actual360(),
            ql.CHFCurrency(),
            2,
            2,
        ),
        (
            "CHF.SARON.OIS",
            "EUREX.CHF.SARON.OIS.0D",
            ql.Switzerland(),
            ql.Actual360(),
            ql.CHFCurrency(),
            2,
            0,
        ),
        (
            "CAD.CORRA.OIS",
            None,
            ql.Canada(),
            ql.Actual365Fixed(),
            ql.CADCurrency(),
            1,
            1,
        ),
        (
            "AUD.AONIA.OIS",
            None,
            ql.Australia(),
            ql.Actual365Fixed(),
            ql.AUDCurrency(),
            1,
            1,
        ),
        (
            "SGD.SORA.OIS",
            None,
            ql.Singapore(),
            ql.Actual365Fixed(),
            ql.SGDCurrency(),
            2,
            2,
        ),
    ]

    cases = []
    for convention_id, profile_id, calendar, day_count, currency, spot_lag, payment_lag in specs:
        overnight = ql.OvernightIndex(convention_id, 0, currency, calendar, day_count, handle)
        effective = calendar.advance(trade_date, spot_lag, ql.Days)
        termination = effective + ql.Period(2, ql.Years)
        schedule = ql.Schedule(
            effective,
            termination,
            ql.Period(ql.Annual),
            calendar,
            ql.ModifiedFollowing,
            ql.ModifiedFollowing,
            ql.DateGeneration.Backward,
            False,
        )
        ois = ql.OvernightIndexedSwap(
            ql.Swap.Payer,
            1_000_000.0,
            schedule,
            0.03,
            day_count,
            overnight,
            0.0,
            payment_lag,
            ql.Following,
            calendar,
        )
        ois.setPricingEngine(engine)
        periods = []
        for cf in ois.fixedLeg():
            coupon = ql.as_fixed_rate_coupon(cf)
            periods.append(
                {
                    "accrual_start": iso(coupon.accrualStartDate()),
                    "accrual_end": iso(coupon.accrualEndDate()),
                    "payment": iso(coupon.date()),
                }
            )
        cases.append(
            {
                "convention": convention_id,
                "profile": profile_id,
                "effective_date": iso(effective),
                "unadjusted_termination": iso(termination),
                "spot_lag": spot_lag,
                "payment_lag": payment_lag,
                "fair_rate": ois.fairRate(),
                "periods": periods,
            }
        )

    joint_gbpusd = ql.JointCalendar(
        ql.UnitedKingdom(),
        ql.UnitedStates(ql.UnitedStates.Settlement),
        ql.JoinHolidays,
    )
    xcs_effective = joint_gbpusd.advance(trade_date, 2, ql.Days)
    xcs_termination = xcs_effective + ql.Period(1, ql.Years)
    xcs_schedule = ql.Schedule(
        xcs_effective,
        xcs_termination,
        ql.Period(ql.Quarterly),
        joint_gbpusd,
        ql.ModifiedFollowing,
        ql.ModifiedFollowing,
        ql.DateGeneration.Backward,
        False,
    )
    xcs_dates = list(xcs_schedule)
    xcs_periods = []
    for start, end in zip(xcs_dates[:-1], xcs_dates[1:]):
        payment = joint_gbpusd.advance(end, 2, ql.Days, ql.Following)
        xcs_periods.append(
            {
                "accrual_start": iso(start),
                "accrual_end": iso(end),
                "payment": iso(payment),
            }
        )

    return {
        "source": f"QuantLib-Python {ql.__version__} OvernightIndexedSwap and JointCalendar",
        "trade_date": iso(trade_date),
        "curve_nodes": [
            {"date": iso(date), "discount_factor": df}
            for date, df in zip(curve_dates, dfs)
        ],
        "ois_cases": cases,
        "gbpusd_xcs": {
            "pair": "GBPUSD",
            "profile": "INTERDEALER.RFR.XCS.2D",
            "effective_date": iso(xcs_effective),
            "unadjusted_termination": iso(xcs_termination),
            "periods": xcs_periods,
        },
    }


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    arguments = parser.parse_args()

    check_rates_metadata()
    fixture = build_quantlib_fixture()
    if arguments.check:
        from _json_check import check_json_file

        check_json_file(FIXTURE_PATH, fixture)
        print(
            f"rates conventions verified: {len(VERIFIED_OIS)} verified OIS conventions, "
            f"{len(CLEARING_PROFILES)} clearing profiles, and QuantLib OIS/XCS schedule fixture"
        )
    else:
        generated = json.dumps(fixture, indent=2) + "\n"
        FIXTURE_PATH.parent.mkdir(parents=True, exist_ok=True)
        FIXTURE_PATH.write_text(generated, encoding="utf-8")
        print(f"wrote {FIXTURE_PATH}")


if __name__ == "__main__":
    main()
