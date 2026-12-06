#!/usr/bin/env python3
"""Independent reference generator for Phase P5 XVA, SA-CCR (BCBS 279), ISDA SIMM, and FRTB SBM.

Generates / checks `crates/tenorquant-analytics/tests/data/xva_simm_saccr_p5.json` using:
1. Official BCBS 279 (March 2014) SA-CCR formulas & worked netting-set examples (IR, FX, Credit, Margined).
2. ISDA SIMM sensitivity-aggregation equations (intra-bucket, concentration CR, inter-bucket gamma, psi cross-risk-class).
3. BCBS d457 (2019) FRTB Sensitivities-Based Method (Low / Medium / High correlation scenarios).
4. QuantLib 1.44 `JamshidianSwaptionEngine` exact Hull-White 1F European swaption strip proving
   uncollateralized IRS Expected Exposure EE(t_k) == SwaptionPV(t_k) / P(0, t_k) and CVA/DVA/FVA/MVA/KVA integrals.
"""

from __future__ import annotations

import json
import math
import sys
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parent.parent.parent
OUT_PATH = ROOT / "crates/tenorquant-analytics/tests/data/xva_simm_saccr_p5.json"


def saccr_ir_sd(s: float, e: float) -> float:
    return (math.exp(-0.05 * s) - math.exp(-0.05 * e)) / 0.05


def saccr_time_bucket(end_years: float) -> int:
    if end_years < 1.0:
        return 0
    if end_years <= 5.0:
        return 1
    return 2


def compute_saccr_example_ir_unmargined() -> dict:
    # BCBS 279 Annex 4 Example 1 style: 3 unmargined IRS trades
    # Trade 1: USD 10,000,000 pay-fixed (+1), S=0, E=10, MTM = +30,000
    # Trade 2: USD 10,000,000 receive-fixed (-1), S=0, E=4, MTM = -20,000
    # Trade 3: EUR (converted to USD: 5,000,000), receive-fixed (-1), S=0, E=11, MTM = +50,000
    trades = [
        {"ccy": "USD", "notional": 10_000_000.0, "delta": 1.0, "s": 0.0, "e": 10.0, "mtm": 30_000.0},
        {"ccy": "USD", "notional": 10_000_000.0, "delta": -1.0, "s": 0.0, "e": 4.0, "mtm": -20_000.0},
        {"ccy": "EUR", "notional": 5_000_000.0, "delta": -1.0, "s": 0.0, "e": 11.0, "mtm": 50_000.0},
    ]
    v_sum = sum(t["mtm"] for t in trades)
    rc = max(v_sum, 0.0)

    by_ccy: dict[str, list[float]] = {"USD": [0.0, 0.0, 0.0], "EUR": [0.0, 0.0, 0.0]}
    for t in trades:
        sd = saccr_ir_sd(t["s"], t["e"])
        adj_n = t["notional"] * sd
        mf = math.sqrt(min(max(t["e"], 10.0 / 250.0), 1.0))
        eff_n = t["delta"] * adj_n * mf
        b = saccr_time_bucket(t["e"])
        by_ccy[t["ccy"]][b] += eff_n

    corr = [[1.0, 0.7, 0.3], [0.7, 1.0, 0.7], [0.3, 0.7, 1.0]]
    addon_ir = 0.0
    for ccy in ["USD", "EUR"]:
        d = by_ccy[ccy]
        eff_hs = math.sqrt(sum(corr[i][j] * d[i] * d[j] for i in range(3) for j in range(3)))
        addon_ir += 0.005 * eff_hs

    multiplier = min(1.0, 0.05 + 0.95 * math.exp(v_sum / (2.0 * 0.95 * addon_ir)))
    pfe = multiplier * addon_ir
    ead = 1.4 * (rc + pfe)
    return {
        "rc": rc,
        "addon": addon_ir,
        "multiplier": multiplier,
        "pfe": pfe,
        "ead": ead,
    }


def compute_saccr_example_margined_fx_credit() -> dict:
    # Margined netting set with negative net MTM - C so multiplier < 1!
    # V = -120,000, C = 50,000 => V - C = -170,000; TH = 100,000, MTA = 10,000, NICA = 0, MPOR = 10 days
    v_sum = -120_000.0
    collateral = 50_000.0
    th = 100_000.0
    mta = 10_000.0
    nica = 0.0
    mpor_days = 10
    mf_margined = 1.5 * math.sqrt(mpor_days / 250.0)
    rc = max(v_sum - collateral, th + mta - nica, 0.0)

    # FX trade: EURUSD 20,000,000 long (+1), SF_FX = 0.04
    addon_fx = 0.04 * abs(20_000_000.0 * 1.0 * mf_margined)

    # Credit single-name trades (BCBS 279 Table 2):
    # Entity A (BBB, SF=0.0054, rho=0.50): 5Y protection buyer (+1), N=10,000,000
    # Entity B (AA, SF=0.0038, rho=0.50): 5Y protection seller (-1), N=8,000,000
    sd_5y = saccr_ir_sd(0.0, 5.0)
    addon_a = 0.0054 * (10_000_000.0 * sd_5y * mf_margined)
    addon_b = 0.0038 * (-8_000_000.0 * sd_5y * mf_margined)
    rho_sn = 0.50
    sys_part = (rho_sn * addon_a + rho_sn * addon_b) ** 2
    idio_part = (1.0 - rho_sn**2) * (addon_a**2 + addon_b**2)
    addon_credit = math.sqrt(sys_part + idio_part)

    addon_total = addon_fx + addon_credit
    multiplier = min(1.0, 0.05 + 0.95 * math.exp((v_sum - collateral) / (2.0 * 0.95 * addon_total)))
    pfe = multiplier * addon_total
    ead = 1.4 * (rc + pfe)
    return {
        "mf_margined": mf_margined,
        "rc": rc,
        "addon_fx": addon_fx,
        "addon_credit": addon_credit,
        "addon_total": addon_total,
        "multiplier": multiplier,
        "ead": ead,
    }


def compute_simm_reference() -> dict:
    # Small deterministic CRIF portfolio across IR (USD & EUR) and FX (EUR):
    # IR USD bucket: 2Y delta = +12,000 (RW=55, T_conc=250_000), 5Y delta = -8,000 (RW=50, T_conc=250_000), rho_2y_5y = 0.80
    # IR EUR bucket: 5Y delta = +6,000 (RW=50, T_conc=250_000), gamma_USD_EUR = 0.27
    # FX bucket: EUR delta = +150,000 (RW=0.08, T_conc=500_000)
    # Cross-risk-class psi(IR, FX) = 0.27
    ws_usd_2y = 55.0 * 12_000.0 * 1.0  # CR = max(1, sqrt(|sum s| / T_conc)) = 1.0
    ws_usd_5y = 50.0 * (-8_000.0) * 1.0
    k_usd = math.sqrt(ws_usd_2y**2 + ws_usd_5y**2 + 2.0 * 0.80 * ws_usd_2y * ws_usd_5y)
    s_usd = max(min(ws_usd_2y + ws_usd_5y, k_usd), -k_usd)

    ws_eur_5y = 50.0 * 6_000.0 * 1.0
    k_eur = abs(ws_eur_5y)
    s_eur = max(min(ws_eur_5y, k_eur), -k_eur)

    im_ir = math.sqrt(k_usd**2 + k_eur**2 + 2.0 * 0.27 * s_usd * s_eur)
    im_fx = abs(0.08 * 150_000.0 * 1.0)
    im_total = math.sqrt(im_ir**2 + im_fx**2 + 2.0 * 0.27 * im_ir * im_fx)
    return {
        "k_usd": k_usd,
        "k_eur": k_eur,
        "im_ir": im_ir,
        "im_fx": im_fx,
        "im_total": im_total,
    }


def compute_frtb_sbm_reference() -> dict:
    # Two GIRR buckets (USD, EUR) with 2 tenors in USD (rho_base=0.80) and cross-bucket gamma_base=0.50
    ws_u1 = 100_000.0
    ws_u2 = -60_000.0
    ws_e1 = 80_000.0

    def scenario_charge(scale: float) -> float:
        rho = min(1.0, scale * 0.80)
        gamma = min(1.0, scale * 0.50)
        k_u = math.sqrt(max(0.0, ws_u1**2 + ws_u2**2 + 2.0 * rho * ws_u1 * ws_u2))
        k_e = abs(ws_e1)
        s_u = ws_u1 + ws_u2
        s_e = ws_e1
        val2 = k_u**2 + k_e**2 + 2.0 * gamma * s_u * s_e
        if val2 < 0.0:
            s_u_alt = max(min(ws_u1 + ws_u2, k_u), -k_u)
            s_e_alt = max(min(ws_e1, k_e), -k_e)
            val2 = k_u**2 + k_e**2 + 2.0 * gamma * s_u_alt * s_e_alt
        return math.sqrt(max(0.0, val2))

    low = scenario_charge(0.75)
    med = scenario_charge(1.00)
    high = scenario_charge(1.25)
    return {
        "low": low,
        "medium": med,
        "high": high,
        "binding": max(low, med, high),
    }


def compute_ore_hull_white_irs_xva_reference() -> dict:
    # Analytical ORE benchmark: 4Y annual payer IRS (N = 10,000,000, K = 0.04, payment times 1, 2, 3, 4)
    # under flat continuous r = 0.04, Hull-White 1F (a = 0.03, sigma = 0.0085).
    # At exposure observation dates t_k in {0.5, 1.5, 2.5, 3.5}, the remaining cashflows are at
    # {1, 2, 3, 4} intersect (t_k, 4]. Under Q, Discounted Expected Positive Exposure E^Q[D(0, t_k) max(V(t_k), 0)]
    # equals the t=0 Hull-White Jamshidian payer swaption on the remaining swap coupons plus any stub!
    # Even cleaner: evaluate at exact coupon reset dates t_k in {1.0, 2.0, 3.0} (immediately after coupon at t_k pays):
    # then V(t_k) IS an exact standard spot-starting swap from t_k to 4.0, so:
    #   Discounted EPE(t_k) == JamshidianPayerSwaption(expiry=t_k, payments={t_k+1..4})
    #   Discounted ENE(t_k) == JamshidianReceiverSwaption(expiry=t_k, payments={t_k+1..4})!
    val_date = ql.Date(15, 1, 2026)
    ql.Settings.instance().evaluationDate = val_date
    dc = ql.Actual365Fixed()
    r_flat = 0.04
    a_hw = 0.03
    sig_hw = 0.0085
    notional = 10_000_000.0
    fixed_k = 0.04

    yts = ql.YieldTermStructureHandle(ql.FlatForward(val_date, r_flat, dc))
    hw = ql.HullWhite(yts, a_hw, sig_hw)
    jam_engine = ql.JamshidianSwaptionEngine(hw, yts)
    idx = ql.IborIndex(
        "USD1Y",
        ql.Period(1, ql.Years),
        0,
        ql.USDCurrency(),
        ql.NullCalendar(),
        ql.Unadjusted,
        False,
        dc,
        yts,
    )

    # Build exact co-terminal European swaptions at T_k = 1Y, 2Y, 3Y into 4Y maturity using exact 365-day steps
    obs_years = [1.0, 2.0, 3.0]
    disc_epe = []
    disc_ene = []
    ee = []
    ene = []

    for tk in obs_years:
        start_d = val_date + int(round(365 * tk))
        rem_years = int(round(4.0 - tk))
        pay_dates = [val_date + int(round(365 * (tk + j))) for j in range(1, rem_years + 1)]

        # Construct VanillaSwap via exact unadjusted schedule
        sched_dates = [start_d] + pay_dates
        sched = ql.Schedule(
            sched_dates,
            ql.NullCalendar(),
            ql.Unadjusted,
            ql.Unadjusted,
            ql.Period(1, ql.Years),
            ql.DateGeneration.Forward,
            False,
        )
        payer_swap = ql.VanillaSwap(ql.VanillaSwap.Payer, notional, sched, fixed_k, dc, sched, idx, 0.0, dc)
        recv_swap = ql.VanillaSwap(ql.VanillaSwap.Receiver, notional, sched, fixed_k, dc, sched, idx, 0.0, dc)
        ex = ql.EuropeanExercise(start_d)

        sw_pay = ql.Swaption(payer_swap, ex)
        sw_pay.setPricingEngine(jam_engine)
        pv_pay = float(sw_pay.NPV())

        sw_rec = ql.Swaption(recv_swap, ex)
        sw_rec.setPricingEngine(jam_engine)
        pv_rec = float(sw_rec.NPV())

        df_tk = math.exp(-r_flat * tk)
        disc_epe.append(pv_pay)
        disc_ene.append(pv_rec)
        ee.append(pv_pay / df_tk)
        ene.append(pv_rec / df_tk)

    # Initial MtM at t = 0 from QuantLib DiscountingSwapEngine
    full_sched = ql.Schedule(
        [val_date + 365 * j for j in range(0, 5)],
        ql.NullCalendar(),
        ql.Unadjusted,
        ql.Unadjusted,
        ql.Period(1, ql.Years),
        ql.DateGeneration.Forward,
        False,
    )
    full_swap = ql.VanillaSwap(
        ql.VanillaSwap.Payer, notional, full_sched, fixed_k, dc, full_sched, idx, 0.0, dc
    )
    full_swap.setPricingEngine(ql.DiscountingSwapEngine(yts))
    v0 = float(full_swap.NPV())

    # CVA & DVA with piecewise-flat hazard rates h_cpty = 0.015 (R_cpty = 0.40), h_own = 0.008 (R_own = 0.40)
    # Time grid [0.0, 1.0, 2.0, 3.0, 4.0] where DiscEPE(0) = max(V(0), 0), DiscENE(0) = max(-V(0), 0)
    times = [0.0, 1.0, 2.0, 3.0, 4.0]
    depe = [max(v0, 0.0), disc_epe[0], disc_epe[1], disc_epe[2], 0.0]
    dene = [max(-v0, 0.0), disc_ene[0], disc_ene[1], disc_ene[2], 0.0]

    h_c = 0.015
    lgd_c = 0.60
    h_o = 0.008
    lgd_o = 0.60
    s_fund_borrow = 0.0060
    s_fund_lend = 0.0020

    u_cva = 0.0
    b_cva = 0.0
    b_dva = 0.0
    fca = 0.0
    fba = 0.0

    for k in range(len(times) - 1):
        t0, t1 = times[k], times[k + 1]
        dt = t1 - t0
        avg_depe = 0.5 * (depe[k] + depe[k + 1])
        avg_dene = 0.5 * (dene[k] + dene[k + 1])
        sc0, sc1 = math.exp(-h_c * t0), math.exp(-h_c * t1)
        so0, so1 = math.exp(-h_o * t0), math.exp(-h_o * t1)
        so_mid = 0.5 * (so0 + so1)
        sc_mid = 0.5 * (sc0 + sc1)

        dpd_c = sc0 - sc1
        dpd_o = so0 - so1
        u_cva += lgd_c * avg_depe * dpd_c
        b_cva += lgd_c * avg_depe * so_mid * dpd_c
        b_dva += lgd_o * avg_dene * sc_mid * dpd_o
        fca += s_fund_borrow * avg_depe * sc_mid * so_mid * dt
        fba += s_fund_lend * avg_dene * sc_mid * so_mid * dt

    return {
        "r_flat": r_flat,
        "a": a_hw,
        "sigma": sig_hw,
        "notional": notional,
        "fixed_rate": fixed_k,
        "initial_mtm": v0,
        "obs_times": obs_years,
        "discounted_epe": disc_epe,
        "discounted_ene": disc_ene,
        "ee": ee,
        "ene": ene,
        "h_cpty": h_c,
        "lgd_cpty": lgd_c,
        "h_own": h_o,
        "lgd_own": lgd_o,
        "spread_borrow": s_fund_borrow,
        "spread_lend": s_fund_lend,
        "unilateral_cva": u_cva,
        "bilateral_cva": b_cva,
        "bilateral_dva": b_dva,
        "fca": fca,
        "fba": fba,
        "fva_asymmetric": fca - fba,
    }


def build_payload() -> dict:
    return {
        "schema_version": 1,
        "generator": "QuantLib 1.44 + BCBS 279 / ISDA SIMM / BCBS d457",
        "saccr_ir_unmargined": compute_saccr_example_ir_unmargined(),
        "saccr_margined_fx_credit": compute_saccr_example_margined_fx_credit(),
        "simm_reference": compute_simm_reference(),
        "frtb_sbm_reference": compute_frtb_sbm_reference(),
        "ore_hw_irs_xva": compute_ore_hull_white_irs_xva_reference(),
    }


def main() -> int:
    payload = build_payload()
    rendered = json.dumps(payload, indent=2) + "\n"
    if "--check" in sys.argv:
        if not OUT_PATH.exists():
            print(f"missing {OUT_PATH}", file=sys.stderr)
            return 1
        existing = OUT_PATH.read_text(encoding="utf-8")
        if existing != rendered:
            print(f"{OUT_PATH} is out of date; rerun scripts/reference/xva_simm_saccr_p5.py", file=sys.stderr)
            return 1
        print("OK: xva_simm_saccr_p5.json matches QuantLib 1.44 & BCBS 279 / SIMM / FRTB references")
        return 0
    OUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    OUT_PATH.write_text(rendered, encoding="utf-8")
    print(f"wrote {OUT_PATH}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
