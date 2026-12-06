#!/usr/bin/env python3
"""Generate and verify CR01/CR03 regional ISDA standard-model CDS fixtures against QuantLib 1.44.

Covers:
  - North America Corporate IG (`CDS.NA.CORP`, `US.SETTLEMENT`, 100bp, R=40%)
  - North America Corporate HY (`CDS.NA.CORP`, `US.SETTLEMENT`, 500bp, R=30%, upfront quote)
  - European Corporate STEC (`CDS.EU.CORP`, `EUR.TARGET`, 100bp, R=40%)
  - Japan Corporate (`CDS.JP.CORP`, `JP.TOKYO`, 100M JPY, 100bp, R=35%)
"""

import argparse
import json
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-credit/tests/data/credit_regional.json"


def iso(date: ql.Date) -> str:
    return f"{date.year():04d}-{date.month():02d}-{date.dayOfMonth():02d}"


def build_case(
    name: str,
    legal_id: str,
    currency: str,
    ql_cal: ql.Calendar,
    trade: ql.Date,
    accrual_start_unadj: ql.Date,
    maturity: ql.Date,
    notional: float,
    coupon: float,
    recovery: float,
    hazard: float,
    disc_rate: float,
) -> dict:
    ql.Settings.instance().evaluationDate = trade
    dc = ql.Actual365Fixed()
    discount = ql.YieldTermStructureHandle(ql.FlatForward(trade, disc_rate, dc))
    prob = ql.FlatHazardRate(trade, ql.QuoteHandle(ql.SimpleQuote(hazard)), dc)
    schedule = ql.Schedule(
        accrual_start_unadj,
        maturity,
        ql.Period(ql.Quarterly),
        ql_cal,
        ql.Following,
        ql.Unadjusted,
        ql.DateGeneration.TwentiethIMM,
        False,
    )
    cash_settle_date = ql_cal.advance(trade, 3, ql.Days, ql.Following)
    cds = ql.CreditDefaultSwap(
        ql.Protection.Buyer,
        notional,
        coupon,
        schedule,
        ql.Following,
        ql.Actual360(),
        True,
        True,
        ql.Date(),
        ql.FaceValueClaim(),
        ql.Actual360(),
        True,
        trade,
        3,
    )
    cds.setPricingEngine(
        ql.IsdaCdsEngine(ql.DefaultProbabilityTermStructureHandle(prob), recovery, discount)
    )
    return {
        "name": name,
        "legal_convention": legal_id,
        "currency": currency,
        "trade_date": iso(trade),
        "maturity": iso(maturity),
        "cash_settlement_date": iso(cash_settle_date),
        "notional": notional,
        "coupon": coupon,
        "recovery_rate": recovery,
        "hazard_rate": hazard,
        "discount_rate": disc_rate,
        "npv": cds.NPV(),
        "coupon_leg_npv": cds.couponLegNPV(),
        "default_leg_npv": cds.defaultLegNPV(),
        "accrual_rebate_npv": cds.accrualRebateNPV(),
        "clean_upfront_fraction": cds.fairUpfront(),
        "fair_spread": cds.fairSpread(),
    }


def build() -> dict:
    cases = [
        build_case(
            "NA_IG_100BP",
            "CDS.NA.CORP",
            "USD",
            ql.UnitedStates(ql.UnitedStates.Settlement),
            ql.Date(20, 11, 2026),
            ql.Date(20, 9, 2026),
            ql.Date(20, 12, 2031),
            10_000_000.0,
            0.01,
            0.40,
            0.0125,
            0.0410,
        ),
        build_case(
            "NA_HY_500BP",
            "CDS.NA.CORP",
            "USD",
            ql.UnitedStates(ql.UnitedStates.Settlement),
            ql.Date(20, 11, 2026),
            ql.Date(20, 9, 2026),
            ql.Date(20, 12, 2031),
            10_000_000.0,
            0.05,
            0.30,
            0.0850,
            0.0410,
        ),
        build_case(
            "EU_STEC_100BP",
            "CDS.EU.CORP",
            "EUR",
            ql.TARGET(),
            ql.Date(20, 11, 2026),
            ql.Date(20, 9, 2026),
            ql.Date(20, 12, 2031),
            10_000_000.0,
            0.01,
            0.40,
            0.0085,
            0.0250,
        ),
        build_case(
            "JP_CORP_100BP",
            "CDS.JP.CORP",
            "JPY",
            ql.Japan(),
            ql.Date(20, 11, 2026),
            ql.Date(20, 9, 2026),
            ql.Date(20, 12, 2031),
            100_000_000.0,
            0.01,
            0.35,
            0.0065,
            0.0090,
        ),
    ]
    return {
        "generator": f"scripts/reference/credit_regional.py (QuantLib {ql.__version__} IsdaCdsEngine)",
        "cases": cases,
    }


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    arguments = parser.parse_args()
    document = build()
    if arguments.check:
        existing = json.loads(OUTPUT.read_text(encoding="utf-8"))
        if existing != document:
            raise SystemExit(f"regional credit fixture differs from generator: {OUTPUT}")
        print(f"regional credit fixture matches QuantLib {ql.__version__}: {len(document['cases'])} cases")
        return
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")
    print(f"generated regional credit fixture at {OUTPUT}")


if __name__ == "__main__":
    main()
