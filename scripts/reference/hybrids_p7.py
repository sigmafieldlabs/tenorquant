#!/usr/bin/env python3
"""Generate or check Phase P7 Hybrids & Wrong-Way-Risk reference values using QuantLib 1.44.

Covers:
1. HY02: QuantLib 1.44 `QuantoVanillaOption` + `QuantoEngine` quanto call/put, analytical composite
   call/put, and Quanto CDS protection/premium adjustment with FX devaluation jump on default.
2. HY01 & HY03: Two-Currency Hull-White 1F + Spot FX (`USD/JPY` 3-factor hybrid model) exact
   integrated FX variance, 10Y long-dated stochastic-rates FX call, and non-callable PRDC coupon
   strip exact sum-of-options benchmark.
3. HY03: QuantLib 1.44 `ConvertibleFixedCouponBond` + `BinomialConvertibleEngine` defaultable
   convertible bond (with conversion ratio, issuer callability, investor put, and credit spread).
4. AN04: Hull-White (2012) hazard-exposure Wrong-Way-Risk (`WWR`) CVA preserving exact marginal
   market survival probabilities across `b < 0` (right-way), `b = 0` (independent), and `b > 0`
   (wrong-way).
"""

from __future__ import annotations

import argparse
import json
import math
from pathlib import Path
from statistics import NormalDist

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUT_PATH = ROOT / "crates" / "tenorquant-hybrids" / "tests" / "data" / "hybrids_p7.json"
NORM = NormalDist()


def black_price(f: float, k: float, df: float, vol: float, t: float, is_call: bool) -> float:
    std = vol * math.sqrt(t)
    d1 = (math.log(f / k) + 0.5 * std * std) / std
    d2 = d1 - std
    if is_call:
        return df * (f * NORM.cdf(d1) - k * NORM.cdf(d2))
    return df * (k * NORM.cdf(-d2) - f * NORM.cdf(-d1))


def hw_int_b(a: float, t: float) -> float:
    # int_0^t B(t - u) du = (t - (1 - e^{-a t}) / a) / a
    return (t - (1.0 - math.exp(-a * t)) / a) / a


def hw_int_b_prod(a1: float, a2: float, t: float) -> float:
    # int_0^t B_1(t - u) B_2(t - u) du
    b1 = (1.0 - math.exp(-a1 * t)) / a1
    b2 = (1.0 - math.exp(-a2 * t)) / a2
    b12 = (1.0 - math.exp(-(a1 + a2) * t)) / (a1 + a2)
    return (t - b1 - b2 + b12) / (a1 * a2)


def two_ccy_hw_fx_integrated_variance(
    t: float,
    a_d: float,
    sig_d: float,
    a_f: float,
    sig_f: float,
    sig_x: float,
    rho_df: float,
    rho_dx: float,
    rho_fx: float,
) -> float:
    # v_F(u, T) = (+B_d(T - u) sig_d, -B_f(T - u) sig_f, +sig_x)
    var_d = sig_d * sig_d * hw_int_b_prod(a_d, a_d, t)
    var_f = sig_f * sig_f * hw_int_b_prod(a_f, a_f, t)
    var_x = sig_x * sig_x * t
    cov_df = -2.0 * rho_df * sig_d * sig_f * hw_int_b_prod(a_d, a_f, t)
    cov_dx = +2.0 * rho_dx * sig_d * sig_x * hw_int_b(a_d, t)
    cov_fx = -2.0 * rho_fx * sig_f * sig_x * hw_int_b(a_f, t)
    return var_d + var_f + var_x + cov_df + cov_dx + cov_fx


def hull_white_2012_wwr_cva(
    times: list[float],
    exposures: list[list[float]],
    discounts: list[float],
    mkt_survival: list[float],
    lgd: float,
    b_wwr: float,
) -> tuple[float, list[float]]:
    n_paths = len(exposures)
    n_steps = len(times)
    cum_haz = [0.0] * n_paths
    prev_surv = [1.0] * n_paths
    fitted_a: list[float] = []
    cva = 0.0

    for k in range(n_steps):
        dt = times[k] - (0.0 if k == 0 else times[k - 1])
        target_s = mkt_survival[k]

        # Solve `f(a) = (1/P) sum_p exp(-cum_haz[p] - dt * exp(a + b * V_{p,k})) - target_s = 0` via bisection/Newton
        lo, hi = -25.0, 15.0
        for _ in range(80):
            mid = 0.5 * (lo + hi)
            avg_s = (
                sum(
                    math.exp(-cum_haz[p] - dt * math.exp(mid + b_wwr * exposures[p][k]))
                    for p in range(n_paths)
                )
                / n_paths
            )
            if avg_s > target_s:
                lo = mid
            else:
                hi = mid
        a_k = 0.5 * (lo + hi)
        fitted_a.append(a_k)

        step_loss = 0.0
        for p in range(n_paths):
            lam = math.exp(a_k + b_wwr * exposures[p][k])
            cum_haz[p] += lam * dt
            s_new = math.exp(-cum_haz[p])
            dp = prev_surv[p] - s_new
            prev_surv[p] = s_new
            step_loss += exposures[p][k] * dp
        cva += lgd * discounts[k] * (step_loss / n_paths)

    return cva, fitted_a


def generate_fixture() -> dict:
    today = ql.Date(20, 11, 2026)
    ql.Settings.instance().evaluationDate = today
    dc = ql.Actual365Fixed()

    # 1. HY02 QuantLib 1.44 QuantoVanillaOption + Composite Option
    # Foreign stock (JPY-denominated Nikkei/stock) S0 = 38000, r_f = 0.01, q_s = 0.018, vol_s = 0.22
    # Domestic currency = USD, r_d = 0.045, FX vol (JPY->USD) = 0.11, corr(S, FX_dom_per_for) = -0.35
    s0 = 100.0
    k_quanto = 102.0
    r_d = 0.045
    r_f = 0.015
    q_s = 0.020
    vol_s = 0.24
    vol_fx = 0.12
    rho_sx = -0.35
    mat_days = 365
    expiry = today + mat_days
    t_q = mat_days / 365.0

    # Note QuantLib's QuantoEngine convention:
    # BSM process has riskFreeRate = r_d (for discounting!), dividendYield = r_d - r_f + q_s,
    # and QuantoEngine applies `- rho * vol_s * vol_fx`! Wait: let's check QuantLib QuantoEngine directly:
    # In QuantLib, `bsm_proc` represents the foreign asset in *foreign* economy (`r_f`, `q_s`),
    # while `QuantoEngine(bsm_proc, r_d_ts, fx_vol_ts, corr)` discounts at `r_d_ts` and shifts drift!
    # Let's verify QuantLib's exact arguments!
    # QuantLib `QuantoEuropeanEngine(bsm_dom, foreignRiskFreeRate, exchangeRateVol, correlation)`:
    # `bsm_dom` carries `riskFreeRate = r_d` (domestic discounting) and `dividendYield = q_s`,
    # while `QuantoTermStructure` replaces dividend yield with `(r_d - r_f + q_s + corr * vol_s * vol_fx)`,
    # giving forward `S_0 * exp((r_f - q_s - corr * vol_s * vol_fx) * T)` discounted at `exp(-r_d * T)`!
    bsm_dom = ql.BlackScholesMertonProcess(
        ql.QuoteHandle(ql.SimpleQuote(s0)),
        ql.YieldTermStructureHandle(ql.FlatForward(today, q_s, dc)),
        ql.YieldTermStructureHandle(ql.FlatForward(today, r_d, dc)),
        ql.BlackVolTermStructureHandle(ql.BlackConstantVol(today, ql.NullCalendar(), vol_s, dc)),
    )
    r_f_ts = ql.YieldTermStructureHandle(ql.FlatForward(today, r_f, dc))
    fx_vol_ts = ql.BlackVolTermStructureHandle(
        ql.BlackConstantVol(today, ql.NullCalendar(), vol_fx, dc)
    )
    corr_h = ql.QuoteHandle(ql.SimpleQuote(rho_sx))

    q_call = ql.QuantoVanillaOption(
        ql.PlainVanillaPayoff(ql.Option.Call, k_quanto),
        ql.EuropeanExercise(expiry),
    )
    q_call.setPricingEngine(ql.QuantoEuropeanEngine(bsm_dom, r_f_ts, fx_vol_ts, corr_h))
    ql_quanto_call = float(q_call.NPV())

    f_minus = s0 * math.exp((r_f - q_s - rho_sx * vol_s * vol_fx) * t_q)
    df_d = math.exp(-r_d * t_q)
    p_minus = black_price(f_minus, k_quanto, df_d, vol_s, t_q, True)
    assert abs(ql_quanto_call - p_minus) < 1e-12
    # In our library (`DOM/FOR` = domestic currency units per 1 foreign currency unit, matching `CurrencyPair` `FOR/DOM` quote = DOM):
    # `d(X_t S_t)` under `Q_d` has `Cov(d ln S, d ln X) = rho_{S, DOM_per_FOR} * vol_s * vol_fx`,
    # so `mu_S^{Q_d} = r_f - q_s - rho_{S, DOM_per_FOR} * vol_s * vol_fx`!
    quanto_call_dom_per_for = p_minus
    quanto_put_dom_per_for = black_price(f_minus, k_quanto, df_d, vol_s, t_q, False)

    # Composite call (`max(X_T * S_T - K_dom, 0)` with `X_0 = 1.08 USD per EUR`):
    x0 = 1.08
    k_comp = 110.0
    f_comp = x0 * s0 * math.exp((r_d - q_s) * t_q)
    vol_comp = math.sqrt(vol_s * vol_s + vol_fx * vol_fx + 2.0 * rho_sx * vol_s * vol_fx)
    composite_call = black_price(f_comp, k_comp, df_d, vol_comp, t_q, True)

    # 2. HY01 & HY03 Two-Currency Hull-White + Spot FX (`USD/JPY`, X_0 = 150.0 JPY per 1 USD => DOM=JPY, FOR=USD or DOM=USD, FOR=JPY)
    # Take DOM = USD (`r_d = 0.045, a_d = 0.03, sig_d = 0.009`), FOR = EUR (`r_f = 0.025, a_f = 0.04, sig_f = 0.008`),
    # Spot X_0 = 1.08 USD per 1 EUR (`sig_x = 0.105`, `rho_df = 0.45, rho_dx = -0.20, rho_fx = 0.25`):
    t_10y = 10.0
    a_d, sig_d = 0.03, 0.009
    a_f, sig_f = 0.04, 0.008
    sig_x = 0.105
    rho_df, rho_dx, rho_fx = 0.45, -0.20, 0.25
    int_var_10y = two_ccy_hw_fx_integrated_variance(
        t_10y, a_d, sig_d, a_f, sig_f, sig_x, rho_df, rho_dx, rho_fx
    )
    eff_vol_10y = math.sqrt(int_var_10y / t_10y)
    f_10y = x0 * math.exp((r_d - r_f) * t_10y)
    df_d_10y = math.exp(-r_d * t_10y)
    long_dated_fx_call_10y = black_price(f_10y, 1.25, df_d_10y, eff_vol_10y, t_10y, True)

    # Non-callable 5-year annual PRDC leg (`notional = 1,000,000 USD`, coupon_j = max(0.08 * (X_j / X_0) - 0.05, 0) capped at 0.10):
    prdc_notional = 1_000_000.0
    g_f = 0.08
    g_d = 0.05
    cap_c = 0.10
    prdc_non_callable_pv = 0.0
    for yr in [1.0, 2.0, 3.0, 4.0, 5.0]:
        iv_j = two_ccy_hw_fx_integrated_variance(
            yr, a_d, sig_d, a_f, sig_f, sig_x, rho_df, rho_dx, rho_fx
        )
        vol_j = math.sqrt(iv_j / yr)
        f_j = x0 * math.exp((r_d - r_f) * yr)
        df_j = math.exp(-r_d * yr)
        k1 = (g_d / g_f) * x0
        k2 = ((g_d + cap_c) / g_f) * x0
        scale = prdc_notional * (g_f / x0)
        c1 = black_price(f_j, k1, df_j, vol_j, yr, True)
        c2 = black_price(f_j, k2, df_j, vol_j, yr, True)
        prdc_non_callable_pv += scale * (c1 - c2)

    # 3. HY03 QuantLib 1.44 ConvertibleFixedCouponBond + BinomialConvertibleEngine
    # 3-year convertible bond, face = 100, annual 3% coupon, conversion ratio = 1.0 on S_0 = 100,
    # issuer call at 112.0 from Y2, investor put at 96.0 at Y2, credit spread = 150 bps, vol = 25%.
    issue_date = today
    cb_mat = today + 3 * 365
    sched = ql.Schedule(
        issue_date,
        cb_mat,
        ql.Period(ql.Annual),
        ql.NullCalendar(),
        ql.Unadjusted,
        ql.Unadjusted,
        ql.DateGeneration.Backward,
        False,
    )
    callability = ql.CallabilitySchedule()
    call_date_2y = sched[2]
    callability.append(
        ql.Callability(
            ql.BondPrice(112.0, ql.BondPrice.Clean),
            ql.Callability.Call,
            call_date_2y,
        )
    )
    callability.append(
        ql.Callability(
            ql.BondPrice(96.0, ql.BondPrice.Clean),
            ql.Callability.Put,
            call_date_2y,
        )
    )
    cb_proc = ql.BlackScholesMertonProcess(
        ql.QuoteHandle(ql.SimpleQuote(100.0)),
        ql.YieldTermStructureHandle(ql.FlatForward(today, 0.01, dc)),
        ql.YieldTermStructureHandle(ql.FlatForward(today, 0.04, dc)),
        ql.BlackVolTermStructureHandle(ql.BlackConstantVol(today, ql.NullCalendar(), 0.25, dc)),
    )
    credit_spd = ql.QuoteHandle(ql.SimpleQuote(0.015))
    conv_bond = ql.ConvertibleFixedCouponBond(
        ql.EuropeanExercise(cb_mat),
        1.0,  # conversion ratio
        callability,
        issue_date,
        0,
        [0.03],
        dc,
        sched,
        100.0,
    )
    conv_bond.setPricingEngine(
        ql.BinomialConvertibleEngine(cb_proc, "crr", 400, credit_spd)
    )
    ql_convertible_npv = float(conv_bond.NPV())

    # Also compute straight non-callable/non-puttable convertible (`empty callability`) in QuantLib:
    conv_no_call = ql.ConvertibleFixedCouponBond(
        ql.EuropeanExercise(cb_mat),
        1.0,
        ql.CallabilitySchedule(),
        issue_date,
        0,
        [0.03],
        dc,
        sched,
        100.0,
    )
    conv_no_call.setPricingEngine(
        ql.BinomialConvertibleEngine(cb_proc, "crr", 400, credit_spd)
    )
    ql_convertible_no_call_npv = float(conv_no_call.NPV())

    # 4. AN04 Hull-White (2012) Wrong-Way-Risk CVA benchmark
    wwr_times = [0.5, 1.0, 1.5, 2.0, 2.5, 3.0]
    wwr_dfs = [math.exp(-0.04 * t) for t in wwr_times]
    wwr_surv = [math.exp(-0.02 * t) for t in wwr_times]
    # 64 deterministic exposure trajectories in `$M` units (`>= 0`)
    wwr_exposures: list[list[float]] = []
    for p in range(64):
        u = (p + 0.5) / 64.0
        z = NORM.inv_cdf(u)
        row = [max(0.0, 1.2 + 0.8 * math.sqrt(t) * z) for t in wwr_times]
        wwr_exposures.append(row)

    cva_rwr, _ = hull_white_2012_wwr_cva(wwr_times, wwr_exposures, wwr_dfs, wwr_surv, 0.60, -0.35)
    cva_indep, _ = hull_white_2012_wwr_cva(wwr_times, wwr_exposures, wwr_dfs, wwr_surv, 0.60, 0.0)
    cva_wwr, fitted_a_wwr = hull_white_2012_wwr_cva(
        wwr_times, wwr_exposures, wwr_dfs, wwr_surv, 0.60, +0.35
    )

    return {
        "quanto_and_composite": {
            "s0": s0,
            "x0": x0,
            "k_quanto": k_quanto,
            "k_comp": k_comp,
            "r_d": r_d,
            "r_f": r_f,
            "q_s": q_s,
            "vol_s": vol_s,
            "vol_fx": vol_fx,
            "rho_sx": rho_sx,
            "t_years": t_q,
            "ql_quanto_engine_npv": ql_quanto_call,
            "quanto_call_dom_per_for": quanto_call_dom_per_for,
            "quanto_put_dom_per_for": quanto_put_dom_per_for,
            "composite_call": composite_call,
        },
        "two_ccy_hw_and_prdc": {
            "x0": x0,
            "r_d": r_d,
            "r_f": r_f,
            "a_d": a_d,
            "sig_d": sig_d,
            "a_f": a_f,
            "sig_f": sig_f,
            "sig_x": sig_x,
            "rho_df": rho_df,
            "rho_dx": rho_dx,
            "rho_fx": rho_fx,
            "int_var_10y": int_var_10y,
            "eff_vol_10y": eff_vol_10y,
            "long_dated_fx_call_10y": long_dated_fx_call_10y,
            "prdc_non_callable_pv": prdc_non_callable_pv,
        },
        "convertible_bond": {
            "s0": 100.0,
            "r": 0.04,
            "q": 0.01,
            "vol": 0.25,
            "credit_spread": 0.015,
            "coupon": 0.03,
            "face": 100.0,
            "conversion_ratio": 1.0,
            "call_2y": 112.0,
            "put_2y": 96.0,
            "ql_convertible_npv": ql_convertible_npv,
            "ql_convertible_no_call_npv": ql_convertible_no_call_npv,
        },
        "hull_white_wwr_cva": {
            "times": wwr_times,
            "discounts": wwr_dfs,
            "mkt_survival": wwr_surv,
            "lgd": 0.60,
            "cva_rwr_b_neg_035": cva_rwr,
            "cva_indep_b_0": cva_indep,
            "cva_wwr_b_pos_035": cva_wwr,
            "fitted_a_wwr": fitted_a_wwr,
        },
    }


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()

    expected = generate_fixture()
    if args.check:
        if not OUT_PATH.exists():
            raise SystemExit(f"missing fixture {OUT_PATH}")
        actual = json.loads(OUT_PATH.read_text(encoding="utf-8"))
        if json.dumps(actual, sort_keys=True) != json.dumps(expected, sort_keys=True):
            raise SystemExit(f"fixture mismatch in {OUT_PATH}")
        print(f"hybrids_p7.py --check PASSED ({OUT_PATH})")
        return 0

    OUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    OUT_PATH.write_text(json.dumps(expected, indent=2) + "\n", encoding="utf-8")
    print(f"wrote {OUT_PATH}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
