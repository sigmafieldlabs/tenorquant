#!/usr/bin/env python3
"""Generate multi-period MTM XCS references using QuantLib-Python 1.44.

QuantLib's reset-timing approximation is documented at
https://github.com/lballabio/QuantLib/issues/2399. The fixture therefore records
its own exact dates and is supplemented by independent TenorQuant T-2 date tests.
"""

import json
import os
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
FIXING_DAYS = int(os.environ.get("FX_RESET_FIXING_DAYS", "2"))
OUTPUT = ROOT / os.environ.get(
    "MTM_XCS_OUTPUT",
    f"crates/tenorquant-fx/tests/data/mtm_cross_currency_resets_t{FIXING_DAYS}.json",
)


def flow_data(flow):
    try:
        amount = flow.amount()
    except RuntimeError:
        amount = None
    return {"date": str(flow.date()), "amount": amount}


def schedule(start, end, calendar):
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


def main() -> None:
    start = ql.Date(1, 1, 2026)
    end = ql.Date(1, 1, 2028)
    ql.Settings.instance().evaluationDate = start
    day_count = ql.Actual365Fixed()

    def curve(rate: float) -> ql.YieldTermStructureHandle:
        return ql.YieldTermStructureHandle(
            ql.FlatForward(start, ql.QuoteHandle(ql.SimpleQuote(rate)), day_count)
        )

    usd_curve = curve(0.05)
    eur_projection = curve(0.02)
    eur_collateral = curve(0.025)
    usd_index = ql.Sofr(usd_curve)
    eur_index = ql.Estr(eur_projection)
    us_calendar = ql.UnitedStates(ql.UnitedStates.Settlement)
    eu_calendar = ql.TARGET()
    swap = ql.MtMCrossCurrencyBasisSwap(
        ql.MtMCrossCurrencyBasisSwap.PayFxBaseCurrency,
        1_200_000.0,
        ql.USDCurrency(),
        schedule(start, end, us_calendar),
        usd_index,
        0.001,
        1.0,
        1_000_000.0,
        ql.EURCurrency(),
        schedule(start, end, eu_calendar),
        eur_index,
        0.0,
        1.0,
        True,
        FIXING_DAYS,
        us_calendar,
        0,
        0,
        ql.Following,
        ql.Following,
    )
    spot = ql.QuoteHandle(ql.SimpleQuote(1.2))
    # Required for initial/historical currency conversion when the initial T-2
    # fixing precedes the trade date. This is an explicit synthetic FX input.
    ql.ExchangeRateManager.instance().add(
        ql.ExchangeRate(ql.EURCurrency(), ql.USDCurrency(), 1.2)
    )
    swap.setPricingEngine(
        ql.DiscountingMtMCrossCurrencyBasisSwapEngine(
            ql.USDCurrency(), usd_curve, ql.EURCurrency(), eur_collateral, spot, True
        )
    )
    reset_leg = list(swap.leg(0))
    constant_leg = list(swap.leg(1))
    reset_notionals = list(swap.fxResetNotionals())
    if len(reset_leg) != 9 or len(reset_notionals) != 4:
        raise RuntimeError("unexpected multi-period MTM reference shape")
    result = {
        "source": (
            f"QuantLib-Python {ql.__version__} MtMCrossCurrencyBasisSwap "
            "and DiscountingMtMCrossCurrencyBasisSwapEngine"
        ),
        "timing_reference_limit": (
            "QuantLib reset timing is an approximation; see QuantLib issue 2399. "
            "TenorQuant fixing/payment separation is tested independently."
        ),
        "valuation_date": "2026-01-01",
        "maturity": "2028-01-01",
        "frequency": "Semiannual",
        "spot_eurusd": 1.2,
        "initial_eur_notional": 1_000_000.0,
        "initial_usd_notional": 1_200_000.0,
        "usd_projection_continuous_rate": 0.05,
        "eur_projection_continuous_rate": 0.02,
        "eur_collateral_continuous_rate": 0.025,
        "curve_day_count": "Act/365F",
        "coupon_day_count": "Act/360",
        "usd_spread": 0.001,
        "eur_spread": 0.0,
        "reset_leg": "USD",
        "pay_leg": "USD",
        "reset_fixing_days": FIXING_DAYS,
        "reset_fixing_calendar": "US settlement",
        "exchange_rate_manager_eurusd": 1.2,
        "npv_usd": swap.NPV(),
        "usd_leg_npv": swap.legNPV(0),
        "eur_leg_npv": swap.legNPV(1),
        "usd_leg_in_ccy_npv": swap.inCcyLegNPV(0),
        "eur_leg_in_ccy_npv": swap.inCcyLegNPV(1),
        "usd_leg_bps": swap.legBPS(0),
        "eur_leg_bps": swap.legBPS(1),
        "fair_usd_spread": swap.fairFxBaseSpread(),
        "fair_eur_spread": swap.fairFxQuoteSpread(),
        "reset_notionals": reset_notionals,
        "reset_rates": list(swap.fxResetRates()),
        "initial_exchange_date": str(reset_leg[0].date()),
        "reset_cashflow_dates": [str(reset_leg[index].date()) for index in (2, 4, 6)],
        "final_exchange_date": str(reset_leg[-1].date()),
        "usd_schedule": [str(date) for date in schedule(start, end, us_calendar)],
        "eur_schedule": [str(date) for date in schedule(start, end, eu_calendar)],
        "usd_leg_flows": [flow_data(flow) for flow in reset_leg],
        "eur_leg_flows": [flow_data(flow) for flow in constant_leg],
        "start_discounts": [swap.startDiscounts(0), swap.startDiscounts(1)],
        "end_discounts": [swap.endDiscounts(0), swap.endDiscounts(1)],
        "npv_date_discount": swap.npvDateDiscount(),
    }
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
