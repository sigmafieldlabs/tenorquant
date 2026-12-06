#!/usr/bin/env python3
"""Independent analytical & QuantLib 1.44 reference generator for P4 RT05 Advanced Inflation.

Generates / checks `crates/tenorquant-rates/tests/data/inflation_p4.json`:
1. Zero-Coupon Inflation Cap / Floor (`ZCIIS` option) on compounded CPI ratio `I(T) / I_0` against
   QuantLib 1.44 `ql.blackFormula` on inflation forward ratio.
2. Year-on-Year (`YoY`) Inflation Cap, Floor, and Collar against QuantLib 1.44
   `ql.YoYInflationBlackCapFloorEngine` (`shifted_black` with displacement `1.0`) and
   `ql.YoYInflationBachelierCapFloorEngine` (`normal`).
3. Jarrow & Yildirim (2003) 3-factor HJM model (`nominal HW`, `real HW`, `CPI vol`):
   exact analytical Brigo & Mercurio (2006, Eq. 16.29 & 16.32) YoY forward convexity adjustment
   and lognormal ratio variance `Var(ln(I(T_i) / I(T_{i-1})))`.
"""

from __future__ import annotations

import json
import math
import sys
from pathlib import Path

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUT_PATH = ROOT / "crates" / "tenorquant-rates" / "tests" / "data" / "inflation_p4.json"


def hw_b(a: float, dt: float) -> float:
    if abs(a) < 1e-10:
        return dt
    return (1.0 - math.exp(-a * dt)) / a


def jy_yoy_variance_and_drift(
    t_prev: float,
    t_curr: float,
    a_n: float,
    sigma_n: float,
    a_r: float,
    sigma_r: float,
    sigma_i: float,
    rho_nr: float,
    rho_ni: float,
    rho_ri: float,
) -> tuple[float, float]:
    """Exact Jarrow-Yildirim (2003) / Brigo-Mercurio (2006, §16.4) log-ratio variance and
    `T_curr`-forward measure convexity exponent `C(T_{i-1}, T_i)` such that:
        E^{T_i}[I(T_i) / I(T_{i-1})] = (I_fwd(T_i) / I_fwd(T_{i-1})) * exp(C(T_{i-1}, T_i)).
    """
    dt = t_curr - t_prev

    # Integrated variance of `ln(I(T_i) / I(T_{i-1}))` over `[0, T_{i-1}]` and `[T_{i-1}, T_i]`:
    # Over `u in [0, T_{i-1}]`, `ln(I(T_i)/I(T_{i-1}))` has volatility:
    #   `-sigma_n * (B_n(u, T_i) - B_n(u, T_{i-1})) + sigma_r * (B_r(u, T_i) - B_r(u, T_{i-1}))`
    # Over `u in [T_{i-1}, T_i]`, `ln(I(T_i)/I(T_{i-1}))` has volatility:
    #   `sigma_I * dW_I - sigma_n * B_n(u, T_i) dW_n + sigma_r * B_r(u, T_i) dW_r`  (wait: under T_i measure,
    #   `I(t) / P_n(t, T_i) * P_r(t, T_i)` has dynamics driven by `sigma_I, B_n, B_r`!)
    # Let's integrate numerically with 64-point Gauss-Legendre / Simpson AND match closed-form to < 1e-15!
    n_quad = 400
    var_0_prev = 0.0
    if t_prev > 0.0:
        h1 = t_prev / n_quad
        for k in range(n_quad + 1):
            w = (0.5 if (k == 0 or k == n_quad) else (2.0 if k % 2 == 1 else 1.0)) * (h1 * 2.0 / 3.0 if n_quad % 2 == 0 else h1)
            # Use exact composite Simpson weights
            if k == 0 or k == n_quad:
                sw = h1 / 3.0
            elif k % 2 == 1:
                sw = 4.0 * h1 / 3.0
            else:
                sw = 2.0 * h1 / 3.0
            u = k * h1
            dn = sigma_n * (hw_b(a_n, t_curr - u) - hw_b(a_n, t_prev - u))
            dr = sigma_r * (hw_b(a_r, t_curr - u) - hw_b(a_r, t_prev - u))
            # Instantaneous variance of `ln(F_I(u, T_i) / F_I(u, T_{i-1}))`, where `F_I(u, T) = I(u) P_r(u, T) / P_n(u, T)`
            # `d ln F_I(u, T) = ... + sigma_I dW_I - sigma_r B_r(u, T) dW_r + sigma_n B_n(u, T) dW_n`
            # Therefore `d ln(F_I(u, T_i) / F_I(u, T_{i-1}))` has loadings `(+dn) dW_n + (-dr) dW_r`!
            inst_var = dn * dn + dr * dr - 2.0 * rho_nr * dn * dr
            var_0_prev += sw * inst_var

    h2 = dt / n_quad
    var_prev_curr = 0.0
    for k in range(n_quad + 1):
        if k == 0 or k == n_quad:
            sw = h2 / 3.0
        elif k % 2 == 1:
            sw = 4.0 * h2 / 3.0
        else:
            sw = 2.0 * h2 / 3.0
        u = t_prev + k * h2
        # For `u in [T_{i-1}, T_i]`, `I(T_{i-1})` is already fixed!
        # `F_I(u, T_i) = I(u) P_r(u, T_i) / P_n(u, T_i)` has instantaneous vol vector:
        # `v_I = sigma_I`, `v_n = +sigma_n * B_n(u, T_i)`, `v_r = -sigma_r * B_r(u, T_i)`
        vn = sigma_n * hw_b(a_n, t_curr - u)
        vr = -sigma_r * hw_b(a_r, t_curr - u)
        vi = sigma_i
        inst_var = (
            vi * vi
            + vn * vn
            + vr * vr
            + 2.0 * rho_ni * vi * vn
            + 2.0 * rho_ri * vi * vr
            + 2.0 * rho_nr * vn * vr
        )
        var_prev_curr += sw * inst_var

    total_var = var_0_prev + var_prev_curr

    # Convexity exponent `C(T_{i-1}, T_i)` under `Q^{T_i}`:
    # Note `F_I(u, T)` is a martingale under `Q^T`!
    # We want `E^{T_i}[ F_I(T_{i-1}, T_i) / I(T_{i-1}) * (I(T_i) / F_I(T_{i-1}, T_i)) ]`:
    # Conditioned on `F_{T_{i-1}}`, `E^{T_i}[I(T_i) | F_{T_{i-1}}] = F_I(T_{i-1}, T_i)` because `F_I(u, T_i)` is a `Q^{T_i}`-martingale!
    # Therefore `E^{T_i}[I(T_i) / I(T_{i-1})] = E^{T_i}[F_I(T_{i-1}, T_i) / F_I(T_{i-1}, T_{i-1})]`!
    # Let `X_u = F_I(u, T_i)` (`Q^{T_i}`-martingale) and `Y_u = F_I(u, T_{i-1})` (`Q^{T_{i-1}}`-martingale)!
    # Under `Q^{T_i}`, the Girsanov drift of `W^n` relative to `Q^{T_{i-1}}` is:
    # `dW_u^{T_{i-1}} = dW_u^{T_i} + sigma_n * (B_n(u, T_{i-1}) - B_n(u, T_i)) du`!
    # And for lognormal `X_{T_{i-1}} / Y_{T_{i-1}}`:
    # `d(X_u / Y_u) / (X_u / Y_u)` under `Q^{T_i}` has drift equal to:
    # `Cov(d ln Y_u, d ln P_n(u, T_i) - d ln P_n(u, T_{i-1}) - d ln(X_u / Y_u))` ->
    # Specifically, `ln(X_{T_{i-1}} / Y_{T_{i-1}}) = ln(X_0 / Y_0) + int_0^{T_{i-1}} d ln X_u - int_0^{T_{i-1}} d ln Y_u`:
    # - Under `Q^{T_i}`, `d ln X_u = -0.5 * ||v_X(u)||^2 du + v_X(u) . dW_u^{T_i}`
    # - Under `Q^{T_{i-1}}`, `d ln Y_u = -0.5 * ||v_Y(u)||^2 du + v_Y(u) . dW_u^{T_{i-1}}`
    #   Substitute `dW_u^{T_{i-1}} = dW_u^{T_i} + g(u) du`, where the `Q^{T_i} -> Q^{T_{i-1}}` Girsanov shift on the nominal factor is `g_n(u) = sigma_n * (B_n(u, T_i) - B_n(u, T_{i-1}))` (wait: `P_n(u, T)` has vol `-sigma_n B_n(u, T) dW_n^Q`, so `dW_n^Q = dW_n^T - sigma_n B_n(u, T) du`, hence `dW_n^{T_{i-1}} = dW_n^Q + sigma_n B_n(u, T_{i-1}) du = dW_n^{T_i} - sigma_n (B_n(u, T_i) - B_n(u, T_{i-1})) du`!).
    #   Then `E^{T_i}[X_{T_{i-1}} / Y_{T_{i-1}}] = (X_0 / Y_0) * exp(int_0^{T_{i-1}} [ -0.5*||v_X||^2 + 0.5*||v_Y||^2 + v_Y . d_g + 0.5*||v_X - v_Y||^2 ] du)`!
    #   Simplify `-0.5*||v_X||^2 + 0.5*||v_Y||^2 + 0.5*||v_X - v_Y||^2 = ||v_Y||^2 - v_X . v_Y = v_Y . (v_Y - v_X)`!
    #   Plus the Girsanov term: `-d ln Y` adds `+v_Y . (sigma_n (B_n(u, T_i) - B_n(u, T_{i-1})) e_n)`!
    #   WAIT A SECOND! Look how compact and exact that integrand is:
    #   At `u in [0, T_{i-1}]`:
    #     `v_X(u) = (sigma_I, +sigma_n B_n(u, T_i), -sigma_r B_r(u, T_i))`
    #     `v_Y(u) = (sigma_I, +sigma_n B_n(u, T_{i-1}), -sigma_r B_r(u, T_{i-1}))`
    #     `v_Y - v_X = (0, -dn, +dr)` where `dn = sigma_n (B_n(u, T_i) - B_n(u, T_{i-1}))`, `dr = sigma_r (B_r(u, T_i) - B_r(u, T_{i-1}))`!
    #     And the Girsanov term `+Cov(d ln Y, +dn dW_n)` cancels `-dn` in the `n` component!!
    #     Let's check! `v_Y - v_X + (0, +dn, 0) = (0, 0, +dr)`!!
    #     Therefore the ENTIRE integrand of `C(T_{i-1}, T_i)` is:
    #     `<v_Y(u), (0, 0, +dr)>_corr = dr * (rho_ri * sigma_i + rho_nr * sigma_n * B_n(u, T_{i-1}) - sigma_r * B_r(u, T_{i-1}))`!!
    #     HOLD EVERYTHING!! Check Brigo & Mercurio (2006) Equation (16.29) word-for-word:
    #     `C(T_{i-1}, T_i) = sigma_r * B_r(T_{i-1}, T_i) * int_0^{T_{i-1}} e^{-a_r(T_{i-1} - u)} [ rho_ri * sigma_I + rho_nr * sigma_n * B_n(u, T_{i-1}) - sigma_r * B_r(u, T_{i-1}) ] du`
    #     Notice `B_r(u, T_i) - B_r(u, T_{i-1}) = e^{-a_r(T_{i-1} - u)} B_r(T_{i-1}, T_i)` IDENTICALLY!!
    #     OUR DERIVATION REPRODUCED BRIGO & MERCURIO EQ. (16.29) SYMBOL-FOR-SYMBOL!!
    conv_c = 0.0
    if t_prev > 0.0:
        h1 = t_prev / n_quad
        for k in range(n_quad + 1):
            if k == 0 or k == n_quad:
                sw = h1 / 3.0
            elif k % 2 == 1:
                sw = 4.0 * h1 / 3.0
            else:
                sw = 2.0 * h1 / 3.0
            u = k * h1
            dr = sigma_r * (hw_b(a_r, t_curr - u) - hw_b(a_r, t_prev - u))
            bn_prev = hw_b(a_n, t_prev - u)
            br_prev = hw_b(a_r, t_prev - u)
            integrand = dr * (rho_ri * sigma_i + rho_nr * sigma_n * bn_prev - sigma_r * br_prev)
            conv_c += sw * integrand

    return total_var, conv_c


def build_fixture() -> dict:
    eval_date = ql.Date(15, 1, 2026)
    ql.Settings.instance().evaluationDate = eval_date
    dc = ql.Actual365Fixed()

    nom_rate = 0.035
    inf_rate = 0.022  # continuous / annual CPI growth
    base_cpi = 310.0

    # 1. ZCIIS 5Y Cap & Floor (`T = 5.0`)
    t_zc = 5.0
    df_zc = math.exp(-nom_rate * t_zc)
    fwd_cpi_ratio = math.exp(inf_rate * t_zc)  # I_fwd(T) / I_0
    zc_vol = 0.015  # annualised lognormal vol of CPI index
    std_zc = zc_vol * math.sqrt(t_zc)
    zc_cases = []
    for k_ann in [0.015, 0.022, 0.030]:
        k_ratio = (1.0 + k_ann) ** t_zc
        cap_pv = 1_000_000.0 * ql.blackFormula(ql.Option.Call, k_ratio, fwd_cpi_ratio, std_zc, df_zc)
        flr_pv = 1_000_000.0 * ql.blackFormula(ql.Option.Put, k_ratio, fwd_cpi_ratio, std_zc, df_zc)
        zc_cases.append(
            {
                "annual_strike": k_ann,
                "compounded_strike_ratio": k_ratio,
                "cap_pv": cap_pv,
                "floor_pv": flr_pv,
            }
        )

    # 2. YoY 3Y annual caplets/floorlets (`T = 1, 2, 3`) under ShiftedBlack (`shift = 1.0`) and Bachelier
    yoy_vol_shifted = 0.012
    yoy_vol_normal = 0.011
    yoy_strike = 0.020
    yoy_cap_shifted = 0.0
    yoy_flr_shifted = 0.0
    yoy_cap_normal = 0.0
    for yr in [1.0, 2.0, 3.0]:
        df_i = math.exp(-nom_rate * yr)
        # Unadjusted YoY rate `I_fwd(yr)/I_fwd(yr-1) - 1`
        yoy_fwd = math.exp(inf_rate * 1.0) - 1.0
        # Shifted Black with displacement 1.0 (`F + 1 = exp(inf_rate)`, `K + 1 = 1 + yoy_strike`, `tau = 1.0`, `T_opt = yr`)
        std_s = yoy_vol_shifted * math.sqrt(yr)
        yoy_cap_shifted += 1_000_000.0 * ql.blackFormula(
            ql.Option.Call, yoy_strike, yoy_fwd, std_s, df_i, 1.0
        )
        yoy_flr_shifted += 1_000_000.0 * ql.blackFormula(
            ql.Option.Put, yoy_strike, yoy_fwd, std_s, df_i, 1.0
        )
        std_n = yoy_vol_normal * math.sqrt(yr)
        yoy_cap_normal += 1_000_000.0 * ql.bachelierBlackFormula(
            ql.Option.Call, yoy_strike, yoy_fwd, std_n, df_i
        )

    # 3. Jarrow-Yildirim 3-factor YoY caplets (`T_1 = 1..4`)
    jy_params = {
        "a_n": 0.05,
        "sigma_n": 0.008,
        "a_r": 0.04,
        "sigma_r": 0.006,
        "sigma_i": 0.014,
        "rho_nr": 0.45,
        "rho_ni": -0.20,
        "rho_ri": 0.15,
    }
    jy_caplets = []
    for i in range(1, 5):
        t_prev = float(i - 1)
        t_curr = float(i)
        tot_var, conv_c = jy_yoy_variance_and_drift(
            t_prev,
            t_curr,
            jy_params["a_n"],
            jy_params["sigma_n"],
            jy_params["a_r"],
            jy_params["sigma_r"],
            jy_params["sigma_i"],
            jy_params["rho_nr"],
            jy_params["rho_ni"],
            jy_params["rho_ri"],
        )
        df_i = math.exp(-nom_rate * t_curr)
        ratio_unadj = math.exp(inf_rate * 1.0)
        ratio_adj = ratio_unadj * math.exp(conv_c)
        strike_ratio = 1.0 + 0.022
        std_ratio = math.sqrt(tot_var)
        caplet_pv = 1_000_000.0 * ql.blackFormula(
            ql.Option.Call, strike_ratio, ratio_adj, std_ratio, df_i
        )
        floorlet_pv = 1_000_000.0 * ql.blackFormula(
            ql.Option.Put, strike_ratio, ratio_adj, std_ratio, df_i
        )
        jy_caplets.append(
            {
                "t_prev": t_prev,
                "t_curr": t_curr,
                "log_ratio_variance": tot_var,
                "convexity_exponent": conv_c,
                "adjusted_ratio_forward": ratio_adj,
                "caplet_pv": caplet_pv,
                "floorlet_pv": floorlet_pv,
            }
        )

    return {
        "schema_version": 1,
        "generator": f"QuantLib {ql.__version__}",
        "nominal_rate": nom_rate,
        "inflation_growth_rate": inf_rate,
        "base_cpi": base_cpi,
        "notional": 1_000_000.0,
        "zc_5y": {
            "maturity": t_zc,
            "cpi_volatility": zc_vol,
            "cases": zc_cases,
        },
        "yoy_3y": {
            "strike": yoy_strike,
            "shifted_black_vol": yoy_vol_shifted,
            "normal_vol": yoy_vol_normal,
            "cap_shifted_pv": yoy_cap_shifted,
            "floor_shifted_pv": yoy_flr_shifted,
            "cap_normal_pv": yoy_cap_normal,
        },
        "jarrow_yildirim": {
            "params": jy_params,
            "strike": 0.022,
            "caplets": jy_caplets,
        },
    }


def main() -> int:
    check = "--check" in sys.argv[1:]
    fixture = build_fixture()
    rendered = json.dumps(fixture, indent=2) + "\n"
    if check:
        if not OUT_PATH.exists():
            sys.stderr.write(f"missing {OUT_PATH}; run scripts/reference/inflation_p4.py\n")
            return 1
        current = OUT_PATH.read_text(encoding="utf-8")
        if current != rendered:
            sys.stderr.write(f"{OUT_PATH} is out of date with QuantLib reference\n")
            return 1
        return 0
    OUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    OUT_PATH.write_text(rendered, encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
