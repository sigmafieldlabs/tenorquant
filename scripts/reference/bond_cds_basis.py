#!/usr/bin/env python3
"""Generate a maturity-matched par-asset-swap/CDS-basis reference with QuantLib 1.44."""

import json
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-credit/tests/data/bond_cds_basis.json"


def iso(date: ql.Date) -> str:
    return f"{date.year():04d}-{date.month():02d}-{date.dayOfMonth():02d}"


def main() -> None:
    trade = ql.Date(10, 2, 2026)
    maturity = ql.Date(20, 6, 2029)
    ql.Settings.instance().evaluationDate = trade
    calendar = ql.WeekendsOnly()
    curve_day_count = ql.Actual365Fixed()
    premium_day_count = ql.Actual360()
    notional = 1_000_000.0
    recovery = 0.4
    discount = ql.YieldTermStructureHandle(
        ql.FlatForward(trade, 0.03, curve_day_count)
    )
    probability = ql.DefaultProbabilityTermStructureHandle(
        ql.FlatHazardRate(
            trade, ql.QuoteHandle(ql.SimpleQuote(0.02)), curve_day_count
        )
    )
    bond_schedule = ql.Schedule(
        trade,
        maturity,
        ql.Period(ql.Quarterly),
        calendar,
        ql.Following,
        ql.Unadjusted,
        ql.DateGeneration.TwentiethIMM,
        False,
    )
    cds_schedule = ql.Schedule(
        ql.Date(20, 12, 2025),
        maturity,
        ql.Period(ql.Quarterly),
        calendar,
        ql.Following,
        ql.Unadjusted,
        ql.DateGeneration.TwentiethIMM,
        False,
    )
    bond = ql.FixedRateBond(
        0,
        notional,
        bond_schedule,
        [0.05],
        premium_day_count,
        ql.Following,
        100.0,
    )
    bond.setPricingEngine(ql.RiskyBondEngine(probability, recovery, discount))
    bond_clean_price = bond.cleanPrice()
    floating_index = ql.IborIndex(
        "SyntheticUSD3M",
        ql.Period(ql.Quarterly),
        0,
        ql.USDCurrency(),
        calendar,
        ql.Following,
        False,
        premium_day_count,
        discount,
    )
    asset_swap = ql.AssetSwap(
        True,
        bond,
        bond_clean_price,
        floating_index,
        0.0,
        bond_schedule,
        premium_day_count,
        True,
    )
    asset_swap.setPricingEngine(ql.DiscountingSwapEngine(discount))
    asset_swap_spread = asset_swap.fairSpread()
    asset_swap.setPricingEngine(ql.DiscountingSwapEngine(discount, True))
    asset_swap_spread_including_upfront = asset_swap.fairSpread()
    included_asset_swap = ql.AssetSwap(
        True,
        bond,
        bond_clean_price,
        floating_index,
        asset_swap_spread_including_upfront,
        bond_schedule,
        premium_day_count,
        True,
    )
    included_asset_swap.setPricingEngine(ql.DiscountingSwapEngine(discount, True))
    asset_swap_npv_including_upfront_at_fair = included_asset_swap.NPV()
    asset_swap.setPricingEngine(ql.DiscountingSwapEngine(discount))
    cds = ql.CreditDefaultSwap(
        ql.Protection.Buyer,
        notional,
        0.01,
        cds_schedule,
        ql.Following,
        premium_day_count,
        True,
        True,
        ql.Date(),
        ql.FaceValueClaim(),
        ql.Actual360(),
        True,
        trade,
        3,
    )
    cds.setPricingEngine(ql.IsdaCdsEngine(probability, recovery, discount))
    cds_spread = cds.fairSpread()
    result = {
        "source": (
            f"QuantLib-Python {ql.__version__} RiskyBondEngine, "
            "AssetSwap, and IsdaCdsEngine"
        ),
        "convention": (
            "New-issue par asset swap with a front stub, using the risky-bond "
            "clean price and a synthetic Act/360 three-month floating index; "
            "basis = CDS fair spread - asset-swap fair spread"
        ),
        "trade_date": iso(trade),
        "maturity": iso(maturity),
        "notional": notional,
        "bond_coupon": 0.05,
        "cds_coupon": 0.01,
        "recovery_rate": recovery,
        "hazard_rate": 0.02,
        "discount_continuous_rate": 0.03,
        "discount_day_count": "Act/365F",
        "premium_day_count": "Act/360",
        "bond_clean_price": bond_clean_price,
        "asset_swap_spread": asset_swap_spread,
        "asset_swap_spread_including_upfront": asset_swap_spread_including_upfront,
        "asset_swap_npv_including_upfront_at_fair": asset_swap_npv_including_upfront_at_fair,
        "cds_fair_spread": cds_spread,
        "basis": cds_spread - asset_swap_spread,
        "basis_including_upfront": cds_spread - asset_swap_spread_including_upfront,
        "bond_schedule": [iso(date) for date in bond_schedule],
        "cds_schedule": [iso(date) for date in cds_schedule],
        "survival": [
            {"date": iso(date), "value": probability.survivalProbability(date)}
            for date in [trade, maturity]
        ],
    }
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
