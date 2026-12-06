#!/usr/bin/env python3
"""Value explicit MTM XCS cashflows with independent T0/T-2 reset dates."""

import json
import os
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
FIXING_DAYS = int(os.environ.get("FX_RESET_FIXING_DAYS", "2"))
OUTPUT = ROOT / os.environ.get(
    "MTM_XCS_OUTPUT",
    f"crates/tenorquant-fx/tests/data/mtm_cross_currency_cashflows_t{FIXING_DAYS}.json",
)


def make_schedule(start, end, calendar):
    return ql.Schedule(
        start,
        end,
        ql.Period(ql.Semiannual),
        calendar,
        ql.ModifiedFollowing,
        ql.ModifiedFollowing,
        ql.DateGeneration.Backward,
        False,
    )


def iso(date: ql.Date) -> str:
    return f"{date.year():04d}-{date.month():02d}-{date.dayOfMonth():02d}"


def flow_data(flow):
    return {"date": iso(flow.date()), "amount": flow.amount()}


def main() -> None:
    valuation = ql.Date(1, 1, 2026)
    maturity = ql.Date(1, 1, 2028)
    ql.Settings.instance().evaluationDate = valuation
    day_count = ql.Actual365Fixed()

    def curve(rate: float) -> ql.YieldTermStructureHandle:
        return ql.YieldTermStructureHandle(
            ql.FlatForward(valuation, ql.QuoteHandle(ql.SimpleQuote(rate)), day_count)
        )

    usd_curve = curve(0.05)
    eur_projection = curve(0.02)
    eur_collateral = curve(0.025)
    usd_index = ql.Sofr(usd_curve)
    eur_index = ql.Estr(eur_projection)
    us_calendar = ql.UnitedStates(ql.UnitedStates.Settlement)
    eu_calendar = ql.TARGET()
    us_schedule = make_schedule(valuation, maturity, us_calendar)
    eu_schedule = make_schedule(valuation, maturity, eu_calendar)
    initial_exchange = ql.Date(2, 1, 2026)
    final_exchange = ql.Date(3, 1, 2028)
    reset_dates = [ql.Date(1, 7, 2026), ql.Date(4, 1, 2027), ql.Date(1, 7, 2027)]
    fixing_dates = [
        us_calendar.advance(date, -FIXING_DAYS, ql.Days, ql.Preceding)
        for date in reset_dates
    ]
    spot = 1.2
    initial_usd = 1_000_000.0 * spot * eur_collateral.discount(
        initial_exchange
    ) / usd_curve.discount(initial_exchange)
    if FIXING_DAYS != 0:
        initial_usd = 1_200_000.0
    reset_rates = [
        spot * eur_collateral.discount(date) / usd_curve.discount(date)
        for date in fixing_dates
    ]
    reset_notionals = [initial_usd] + [1_000_000.0 * rate for rate in reset_rates]
    usd_coupons = ql.IborLeg(
        reset_notionals,
        us_schedule,
        usd_index,
        ql.Actual360(),
        ql.Following,
        [0],
        [1.0],
        [0.001],
    )
    eur_coupons = ql.IborLeg(
        [1_000_000.0],
        eu_schedule,
        eur_index,
        ql.Actual360(),
        ql.Following,
        [0],
        [1.0],
        [0.0],
    )
    rebalancing = [
        ql.SimpleCashFlow(previous - current, date)
        for previous, current, date in zip(
            reset_notionals, reset_notionals[1:], reset_dates
        )
    ]
    usd_leg = [ql.SimpleCashFlow(-initial_usd, initial_exchange)]
    usd_leg.extend(usd_coupons)
    usd_leg.extend(rebalancing)
    usd_leg.append(ql.SimpleCashFlow(reset_notionals[-1], final_exchange))
    eur_leg = [ql.SimpleCashFlow(-1_000_000.0, initial_exchange)]
    eur_leg.extend(eur_coupons)
    eur_leg.append(ql.SimpleCashFlow(1_000_000.0, final_exchange))
    usd_npv = ql.CashFlows.npv(usd_leg, usd_curve, True, valuation, valuation)
    eur_npv = ql.CashFlows.npv(eur_leg, eur_collateral, True, valuation, valuation)
    result = {
        "source": f"QuantLib-Python {ql.__version__} explicit IborLeg/SimpleCashFlow NPV",
        "convention": (
            "USD notional resets use EUR collateral/USD discount forward FX at "
            "the fixing date; quote-notional differences cash-settle on payment "
            "dates; EUR PV converts at current spot"
        ),
        "valuation_date": "2026-01-01",
        "maturity": "2028-01-01",
        "spot_eurusd": spot,
        "initial_eur_notional": 1_000_000.0,
        "initial_usd_notional": initial_usd,
        "initial_fx_rate": initial_usd / 1_000_000.0,
        "usd_projection_continuous_rate": 0.05,
        "eur_projection_continuous_rate": 0.02,
        "eur_collateral_continuous_rate": 0.025,
        "curve_day_count": "Act/365F",
        "coupon_day_count": "Act/360",
        "usd_spread": 0.001,
        "eur_spread": 0.0,
        "reset_fixing_days": FIXING_DAYS,
        "reset_fixing_calendar": "US settlement",
        "initial_exchange_date": iso(initial_exchange),
        "final_exchange_date": iso(final_exchange),
        "reset_payment_dates": [iso(date) for date in reset_dates],
        "reset_fixing_dates": [iso(date) for date in fixing_dates],
        "reset_rates": reset_rates,
        "reset_notionals": reset_notionals,
        "rebalancing_amounts": [previous - current for previous, current in zip(reset_notionals, reset_notionals[1:])],
        "usd_leg_npv": usd_npv,
        "eur_leg_npv": eur_npv,
        "npv_usd": eur_npv * spot - usd_npv,
        "usd_leg_flows": [flow_data(flow) for flow in usd_leg],
        "eur_leg_flows": [flow_data(flow) for flow in eur_leg],
        "usd_schedule": [iso(date) for date in us_schedule],
        "eur_schedule": [iso(date) for date in eu_schedule],
    }
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
