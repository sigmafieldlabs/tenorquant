#!/usr/bin/env python3
"""Generate an independent MTM cross-currency benchmark with QuantLib-Python."""

import json
import os
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
INCLUDE_FLOWS = os.environ.get("INCLUDE_FLOWS", "true").lower() == "true"
OUTPUT = ROOT / f"crates/tenorquant-fx/tests/data/mtm_cross_currency_{INCLUDE_FLOWS}.json"


def flow_data(flow):
    try:
        amount = flow.amount()
    except RuntimeError:
        amount = None
    return {
        "date": str(flow.date()),
        "amount": amount,
        "nominal": getattr(flow, "nominal", lambda: None)(),
        "rate": getattr(flow, "rate", lambda: None)(),
        "type": getattr(flow, "type", lambda: None)(),
    }


def main() -> None:
    start = ql.Date(1, 1, 2026)
    end = ql.Date(1, 1, 2027)
    ql.Settings.instance().evaluationDate = start
    day_count = ql.Actual365Fixed()

    def curve(rate: float) -> ql.YieldTermStructureHandle:
        return ql.YieldTermStructureHandle(
            ql.FlatForward(start, ql.QuoteHandle(ql.SimpleQuote(rate)), day_count)
        )

    usd_curve = curve(0.05)
    eur_curve = curve(0.02)
    eur_cross_curve = curve(0.025)
    usd_index = ql.Sofr(usd_curve)
    eur_index = ql.Estr(eur_curve)
    us_calendar = ql.UnitedStates(ql.UnitedStates.Settlement)
    eu_calendar = ql.TARGET()
    us_schedule = ql.Schedule(
        start,
        end,
        ql.Period(ql.Annual),
        us_calendar,
        ql.ModifiedFollowing,
        ql.ModifiedFollowing,
        ql.DateGeneration.Backward,
        False,
    )
    eu_schedule = ql.Schedule(
        start,
        end,
        ql.Period(ql.Annual),
        eu_calendar,
        ql.ModifiedFollowing,
        ql.ModifiedFollowing,
        ql.DateGeneration.Backward,
        False,
    )
    swap = ql.MtMCrossCurrencyBasisSwap(
        ql.MtMCrossCurrencyBasisSwap.PayFxBaseCurrency,
        1_200_000.0,
        ql.USDCurrency(),
        us_schedule,
        usd_index,
        0.001,
        1.0,
        1_000_000.0,
        ql.EURCurrency(),
        eu_schedule,
        eur_index,
        0.0,
        1.0,
        True,
        0,
        us_calendar,
        0,
        0,
        ql.Following,
        ql.Following,
    )
    spot = ql.QuoteHandle(ql.SimpleQuote(1.2))
    engine = ql.DiscountingMtMCrossCurrencyBasisSwapEngine(
        ql.USDCurrency(), usd_curve, ql.EURCurrency(), eur_cross_curve, spot, INCLUDE_FLOWS
    )
    swap.setPricingEngine(engine)
    result = {
        "source": f"QuantLib-Python {ql.__version__} DiscountingMtMCrossCurrencyBasisSwapEngine",
        "include_settlement_date_flows": INCLUDE_FLOWS,
        "valuation_date": "2026-01-01",
        "spot_eurusd": 1.2,
        "usd_reset_leg_rate": 0.001,
        "eur_fixed_leg_rate": 0.0,
        "npv_usd": swap.NPV(),
        "fx_base_leg_npv": swap.inCcyLegNPV(0),
        "fx_quote_leg_npv": swap.inCcyLegNPV(1),
        "leg0_npv": swap.legNPV(0),
        "leg1_npv": swap.legNPV(1),
        "leg0_bps": swap.legBPS(0),
        "leg1_bps": swap.legBPS(1),
        "start_discounts": [swap.startDiscounts(0), swap.startDiscounts(1)],
        "end_discounts": [swap.endDiscounts(0), swap.endDiscounts(1)],
        "npv_date_discount": swap.npvDateDiscount(),
        "fair_fx_base_spread": swap.fairFxBaseSpread(),
        "fair_fx_quote_spread": swap.fairFxQuoteSpread(),
        "fair_pay_spread": swap.fairPaySpread(),
        "fair_rec_spread": swap.fairRecSpread(),
        "reset_notionals": list(swap.fxResetNotionals()),
        "reset_rates": list(swap.fxResetRates()),
        "leg0_flows": [flow_data(flow) for flow in swap.leg(0)],
        "leg1_flows": [flow_data(flow) for flow in swap.leg(1)],
    }
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
