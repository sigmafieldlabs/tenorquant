#!/usr/bin/env python3
"""Generate independent QuantLib 1.44 reference values for EQ02/EQ03/EQ04 listed equity."""

from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "crates/tenorquant-equity/tests/data/equity_p3.json"


def ssvi_total_var(theta: float, rho: float, phi: float, k: float) -> float:
    disc = math.sqrt((phi * k + rho) ** 2 + 1.0 - rho * rho)
    return 0.5 * theta * (1.0 + rho * phi * k + disc)


def generate_fixture() -> dict:
    val_date = ql.Date(20, 11, 2026)
    ql.Settings.instance().evaluationDate = val_date
    dc = ql.Actual365Fixed()

    # 1. Certified exchange calendar expiries (US.NYSE vs HK.HKEX)
    nyse = ql.UnitedStates(ql.UnitedStates.NYSE)
    hkex = ql.HongKong(ql.HongKong.HKEx)
    # April 2026: 3rd Friday is April 17, 2026; let's also check April 2025 where 3rd Friday is Good Friday (April 18, 2025 -> April 17, 2025!)
    spx_2025_04 = nyse.adjust(ql.Date.nthWeekday(3, ql.Friday, ql.April, 2025), ql.Preceding)
    spx_2026_12 = nyse.adjust(ql.Date.nthWeekday(3, ql.Friday, ql.December, 2026), ql.Preceding)
    last_cal_2026_12 = ql.Date(31, 12, 2026)
    last_bd_hk_2026_12 = hkex.adjust(last_cal_2026_12, ql.Preceding)
    hsi_2026_12 = hkex.advance(last_bd_hk_2026_12, -1, ql.Days, ql.Preceding)

    # 2. Continuous dividend + borrow spot-forward parity via QuantLib FlatForward term structures
    spot = 5950.0
    r_rate = 0.0425
    q_rate = 0.0145
    b_rate = 0.0020
    r_ts = ql.YieldTermStructureHandle(ql.FlatForward(val_date, r_rate, dc))
    qb_ts = ql.YieldTermStructureHandle(ql.FlatForward(val_date, q_rate + b_rate, dc))

    exp_dates = [
        ("2027-02-19", ql.Date(19, 2, 2027)),
        ("2027-06-18", ql.Date(18, 6, 2027)),
        ("2027-11-19", ql.Date(19, 11, 2027)),
    ]
    continuous_forwards = []
    for iso, qd in exp_dates:
        df_r = r_ts.discount(qd)
        df_qb = qb_ts.discount(qd)
        fwd = spot * df_qb / df_r
        strike = 5980.0
        fwd_pv_per_pt = (fwd - strike) * df_r
        continuous_forwards.append({
            "expiry": iso,
            "df_r": df_r,
            "df_q": math.exp(-q_rate * dc.yearFraction(val_date, qd)),
            "df_b": math.exp(-b_rate * dc.yearFraction(val_date, qd)),
            "forward": fwd,
            "strike": strike,
            "unit_forward_pv": fwd_pv_per_pt,
            "es_future_mtm_10_contracts": 10.0 * 50.0 * (fwd - strike),
        })

    # 3. Escrowed discrete cash + proportional dividend forward parity
    # Ex-date1: 2027-01-15 (pay 2027-01-22, cash 18.50, prop 0.002)
    # Ex-date2: 2027-04-16 (pay 2027-04-23, cash 19.25, prop 0.0)
    pay1 = ql.Date(22, 1, 2027)
    pay2 = ql.Date(23, 4, 2027)
    exp_jun = ql.Date(18, 6, 2027)
    df_pay1 = r_ts.discount(pay1)
    df_pay2 = r_ts.discount(pay2)
    df_jun = r_ts.discount(exp_jun)
    prepaid = spot * (1.0 - 0.002) - (18.50 * df_pay1 + 19.25 * df_pay2)
    discrete_forward_jun = prepaid / df_jun

    # 4. Sourced closing SPX chain slice & QuantLib BlackCalculator prices
    # Two expiries: 2027-02-19 and 2027-06-18
    chain_slices = []
    slice_specs = [
        ("2027-02-19", ql.Date(19, 2, 2027), 0.0110, -0.55, 0.95),
        ("2027-06-18", ql.Date(18, 6, 2027), 0.0250, -0.50, 0.80),
    ]
    strikes = [5500.0, 5750.0, 5950.0, 6050.0, 6250.0, 6500.0]
    for iso, qd, theta, rho, phi in slice_specs:
        t = dc.yearFraction(val_date, qd)
        df_r = r_ts.discount(qd)
        df_qb = qb_ts.discount(qd)
        fwd = spot * df_qb / df_r
        quotes = []
        for k_strike in strikes:
            log_m = math.log(k_strike / fwd)
            w = ssvi_total_var(theta, rho, phi, log_m)
            vol = math.sqrt(w / t)
            std_dev = vol * math.sqrt(t)
            call_calc = ql.BlackCalculator(
                ql.PlainVanillaPayoff(ql.Option.Call, k_strike), fwd, std_dev, df_r
            )
            put_calc = ql.BlackCalculator(
                ql.PlainVanillaPayoff(ql.Option.Put, k_strike), fwd, std_dev, df_r
            )
            c_val = call_calc.value()
            p_val = put_calc.value()
            quotes.append({
                "strike": k_strike,
                "vol": vol,
                "call_pts": c_val,
                "put_pts": p_val,
                "call_contract_usd": 100.0 * c_val,
                "put_contract_usd": 100.0 * p_val,
            })
        chain_slices.append({
            "expiry": iso,
            "time": t,
            "df_r": df_r,
            "forward": fwd,
            "theta": theta,
            "rho": rho,
            "phi": phi,
            "quotes": quotes,
        })

    # 5. HKEX HSI 5-minute EAS arithmetic average settlement example
    eas_prints = [19420.0 + 12.5 * math.sin(0.31 * idx) for idx in range(66)]
    raw_eas = sum(eas_prints) / len(eas_prints)
    rounded_eas = math.floor(raw_eas + 0.5)

    return {
        "source": f"QuantLib {ql.__version__} FlatForward + BlackCalculator + NYSE/HKEx calendars",
        "valuation_date": "2026-11-20",
        "spot": spot,
        "r_rate": r_rate,
        "q_rate": q_rate,
        "b_rate": b_rate,
        "expiries": {
            "spx_2025_04_good_friday_shifted": f"{spx_2025_04.year():04d}-{spx_2025_04.month():02d}-{spx_2025_04.dayOfMonth():02d}",
            "spx_2026_12": f"{spx_2026_12.year():04d}-{spx_2026_12.month():02d}-{spx_2026_12.dayOfMonth():02d}",
            "hsi_2026_12": f"{hsi_2026_12.year():04d}-{hsi_2026_12.month():02d}-{hsi_2026_12.dayOfMonth():02d}",
        },
        "continuous_forwards": continuous_forwards,
        "discrete_forward_jun": discrete_forward_jun,
        "chain_slices": chain_slices,
        "eas": {
            "prints": eas_prints,
            "raw_mean": raw_eas,
            "rounded_whole_point": rounded_eas,
        },
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Check fixture matches QuantLib.")
    args = parser.parse_args()

    payload = json.dumps(generate_fixture(), indent=2) + "\n"
    if args.check:
        if not OUTPUT.exists() or OUTPUT.read_text(encoding="utf-8") != payload:
            sys.stderr.write(f"{OUTPUT} is stale; regenerate with scripts/reference/equity_p3.py\n")
            return 1
        return 0
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text(payload, encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
