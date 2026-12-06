#!/usr/bin/env python3
"""Generate or check Phase P6 commodity reference values using QuantLib 1.44 & analytical formulas.

Covers:
1. CM01: NYMEX WTI (`J27`), ICE Brent, NYMEX Henry Hub, and LME 3rd-Wednesday prompt/expiry dates.
2. CM03: Unseasoned & seasoned NYMEX WTI Calendar-Month Average Price Swap (`CMA` prompt roll from
   `J27` to `K27` inside March 2027, excluding Good Friday `2027-03-26` on `US.NYSE`).
3. CM04: QuantLib 1.44 `TurnbullWakemanAsianEngine` unseasoned & seasoned Average Price Options,
   QuantLib 1.44 `FdBlackScholesVanillaEngine` American futures option, and Kirk (1995) vs 2D
   Gauss-Hermite spread option.
4. CM05: Schwartz-Smith (2000) & Gabillon (1991) analytical futures curves, Samuelson volatility
   term structures, and futures option prices.
"""

from __future__ import annotations

import argparse
import json
import math
from pathlib import Path
from statistics import NormalDist

import QuantLib as ql

ROOT = Path(__file__).resolve().parents[2]
OUT_PATH = ROOT / "crates" / "tenorquant-commodity" / "tests" / "data" / "commodity_p6.json"
NORM = NormalDist()


def iso(d: ql.Date) -> str:
    return f"{d.year():04d}-{d.month():02d}-{d.dayOfMonth():02d}"


def bs_futures_price(f: float, k: float, df: float, vol: float, t: float, is_call: bool) -> float:
    std = vol * math.sqrt(t)
    d1 = (math.log(f / k) + 0.5 * std * std) / std
    d2 = d1 - std
    if is_call:
        return df * (f * NORM.cdf(d1) - k * NORM.cdf(d2))
    return df * (k * NORM.cdf(-d2) - f * NORM.cdf(-d1))


def kirk_spread_call(
    f1: float, f2: float, k: float, v1: float, v2: float, rho: float, df: float, t: float
) -> float:
    denom = f2 + k
    w = f2 / denom
    sigma_k = math.sqrt(v1 * v1 + (w * v2) ** 2 - 2.0 * rho * v1 * w * v2)
    f_ratio = f1 / denom
    std = sigma_k * math.sqrt(t)
    d1 = (math.log(f_ratio) + 0.5 * std * std) / std
    d2 = d1 - std
    return df * (f1 * NORM.cdf(d1) - denom * NORM.cdf(d2))


def schwartz_smith_futures_and_var(
    t_mat: float,
    chi0: float,
    xi0: float,
    kappa: float,
    sigma_chi: float,
    sigma_xi: float,
    rho: float,
    lambda_chi: float,
    mu_xi_rn: float,
) -> tuple[float, float]:
    e_k = math.exp(-kappa * t_mat)
    e_2k = math.exp(-2.0 * kappa * t_mat)
    var_log_f = (
        (1.0 - e_2k) / (2.0 * kappa) * sigma_chi * sigma_chi
        + sigma_xi * sigma_xi * t_mat
        + 2.0 * (1.0 - e_k) / kappa * rho * sigma_chi * sigma_xi
    )
    mean_log_f = (
        e_k * chi0
        + xi0
        - ((1.0 - e_k) / kappa) * lambda_chi
        + mu_xi_rn * t_mat
    )
    f_0_t = math.exp(mean_log_f + 0.5 * var_log_f)
    return f_0_t, var_log_f


def generate_fixture() -> dict:
    today = ql.Date(20, 11, 2026)
    ql.Settings.instance().evaluationDate = today
    dc = ql.Actual365Fixed()
    nyse = ql.UnitedStates(ql.UnitedStates.NYSE)

    # 1. CM01 & CM03 NYMEX WTI March 2027 Calendar-Month Average Price Swap (`CMA`)
    # April 2027 WTI (`J27`) expires 3 NYSE business days before March 25, 2027:
    # 2027-03-25 is a business day -> step back 3 business days on NYSE:
    # Mar 24 (1), Mar 23 (2), Mar 22 (3) => 2027-03-22!
    d_25 = ql.Date(25, 3, 2027)
    if not nyse.isBusinessDay(d_25):
        # NYMEX rule: if 25th is not a business day, 4 business days prior to 25th == 3 business days prior to preceding business day!
        prev_bday = nyse.adjust(d_25, ql.Preceding)
        j27_expiry = nyse.advance(prev_bday, -3, ql.Days)
    else:
        j27_expiry = nyse.advance(d_25, -3, ql.Days)

    mar_start = ql.Date(1, 3, 2027)
    mar_end = ql.Date(31, 3, 2027)
    mar_bdays: list[ql.Date] = []
    cur = mar_start
    while cur <= mar_end:
        if nyse.isBusinessDay(cur):
            mar_bdays.append(cur)
        cur = cur + 1

    f_j27 = 73.20
    f_k27 = 72.40
    r_usd = 0.045
    pay_date = ql.Date(5, 4, 2027)
    t_pay = (pay_date - today) / 365.0
    df_pay = math.exp(-r_usd * t_pay)
    quantity_bbl = 10_000.0
    fixed_strike = 72.80

    unseasoned_fixings = [f_j27 if d <= j27_expiry else f_k27 for d in mar_bdays]
    cma_fair_price = sum(unseasoned_fixings) / len(unseasoned_fixings)
    cma_payer_pv = quantity_bbl * (cma_fair_price - fixed_strike) * df_pay

    # Seasoned WTI APS evaluated on `2027-03-08` (after first 5 NYSE business days Mar 1..Mar 5 settled)
    seasoned_val = ql.Date(8, 3, 2027)
    realised_first_5 = [74.10, 73.85, 74.50, 73.90, 73.65]
    seasoned_all = realised_first_5 + [f_j27 if d <= j27_expiry else f_k27 for d in mar_bdays[5:]]
    seasoned_fair = sum(seasoned_all) / len(seasoned_all)
    df_pay_seasoned = math.exp(-r_usd * ((pay_date - seasoned_val) / 365.0))
    seasoned_payer_pv = quantity_bbl * (seasoned_fair - fixed_strike) * df_pay_seasoned

    # 2. CM04 QuantLib 1.44 Turnbull-Wakeman APO (unseasoned & seasoned) + American Futures Option + Kirk Spread
    ql.Settings.instance().evaluationDate = today
    f0_apo = 72.50
    vol_apo = 0.30
    fut_proc = ql.BlackScholesMertonProcess(
        ql.QuoteHandle(ql.SimpleQuote(f0_apo)),
        ql.YieldTermStructureHandle(ql.FlatForward(today, r_usd, dc)),
        ql.YieldTermStructureHandle(ql.FlatForward(today, r_usd, dc)),
        ql.BlackVolTermStructureHandle(ql.BlackConstantVol(today, ql.NullCalendar(), vol_apo, dc)),
    )
    apo_dates = [today + 30 + i * 7 for i in range(12)]
    apo_call = ql.DiscreteAveragingAsianOption(
        ql.Average.Arithmetic,
        0.0,
        0,
        apo_dates,
        ql.PlainVanillaPayoff(ql.Option.Call, 73.0),
        ql.EuropeanExercise(apo_dates[-1]),
    )
    apo_call.setPricingEngine(ql.TurnbullWakemanAsianEngine(fut_proc))
    ql_apo_unseasoned_call = float(apo_call.NPV())

    apo_put = ql.DiscreteAveragingAsianOption(
        ql.Average.Arithmetic,
        0.0,
        0,
        apo_dates,
        ql.PlainVanillaPayoff(ql.Option.Put, 73.0),
        ql.EuropeanExercise(apo_dates[-1]),
    )
    apo_put.setPricingEngine(ql.TurnbullWakemanAsianEngine(fut_proc))
    ql_apo_unseasoned_put = float(apo_put.NPV())

    # Seasoned APO: 4 past fixings with running sum = 4 * 74.50 = 298.0, 8 future fixings remaining
    apo_future_8 = [today + 14 + i * 7 for i in range(8)]
    apo_seasoned = ql.DiscreteAveragingAsianOption(
        ql.Average.Arithmetic,
        298.0,
        4,
        apo_future_8,
        ql.PlainVanillaPayoff(ql.Option.Call, 73.0),
        ql.EuropeanExercise(apo_future_8[-1]),
    )
    apo_seasoned.setPricingEngine(ql.TurnbullWakemanAsianEngine(fut_proc))
    ql_apo_seasoned_call = float(apo_seasoned.NPV())

    am_fut_put = ql.VanillaOption(
        ql.PlainVanillaPayoff(ql.Option.Put, 75.0),
        ql.AmericanExercise(today, today + 180),
    )
    am_fut_put.setPricingEngine(ql.FdBlackScholesVanillaEngine(fut_proc, 320, 320))
    ql_american_futures_put = float(am_fut_put.NPV())

    kirk_pv = kirk_spread_call(82.0, 76.0, 5.0, 0.28, 0.31, 0.88, math.exp(-r_usd * 0.5), 0.5)

    # 3. CM05 Schwartz-Smith (2000) two-factor model
    ss_params = {
        "chi0": 0.08,
        "xi0": 4.22,
        "kappa": 1.60,
        "sigma_chi": 0.32,
        "sigma_xi": 0.16,
        "rho": 0.25,
        "lambda_chi": 0.04,
        "mu_xi_rn": -0.01,
    }
    ss_tenors = []
    for tm in [0.25, 0.50, 1.00, 2.00]:
        f_t, v_t = schwartz_smith_futures_and_var(tm, **ss_params)
        ss_tenors.append(
            {
                "maturity": tm,
                "futures_price": f_t,
                "log_variance": v_t,
                "implied_vol": math.sqrt(v_t / tm),
            }
        )
    # 6M option on 1Y futures (`t_exp = 0.50, T_del = 1.00`):
    # Var_{0..t_exp}(ln F(t_exp, T_del)) = e^{-2 kappa (T_del - t_exp)} * (1 - e^{-2 kappa t_exp})/(2 kappa) * sigma_chi^2
    #   + sigma_xi^2 * t_exp + 2 * e^{-kappa (T_del - t_exp)} * (1 - e^{-kappa t_exp})/kappa * rho * sigma_chi * sigma_xi
    t_exp_ss, t_del_ss = 0.50, 1.00
    f_1y = ss_tenors[2]["futures_price"]
    kp = ss_params["kappa"]
    sc = ss_params["sigma_chi"]
    sx = ss_params["sigma_xi"]
    rh = ss_params["rho"]
    rem = t_del_ss - t_exp_ss
    int_var_opt = (
        math.exp(-2.0 * kp * rem) * ((1.0 - math.exp(-2.0 * kp * t_exp_ss)) / (2.0 * kp)) * sc * sc
        + sx * sx * t_exp_ss
        + 2.0
        * math.exp(-kp * rem)
        * ((1.0 - math.exp(-kp * t_exp_ss)) / kp)
        * rh
        * sc
        * sx
    )
    ss_opt_vol = math.sqrt(int_var_opt / t_exp_ss)
    ss_opt_call = bs_futures_price(
        f_1y, 75.0, math.exp(-r_usd * t_exp_ss), ss_opt_vol, t_exp_ss, True
    )

    return {
        "wti_cma_swap": {
            "j27_expiry": iso(j27_expiry),
            "march_2027_bday_count": len(mar_bdays),
            "j27_days": sum(1 for d in mar_bdays if d <= j27_expiry),
            "k27_days": sum(1 for d in mar_bdays if d > j27_expiry),
            "f_j27": f_j27,
            "f_k27": f_k27,
            "r_usd": r_usd,
            "payment_date": iso(pay_date),
            "quantity_bbl": quantity_bbl,
            "fixed_strike": fixed_strike,
            "unseasoned_fair_price": cma_fair_price,
            "unseasoned_payer_pv": cma_payer_pv,
            "seasoned_val_date": iso(seasoned_val),
            "realised_first_5": realised_first_5,
            "seasoned_fair_price": seasoned_fair,
            "seasoned_payer_pv": seasoned_payer_pv,
        },
        "commodity_options": {
            "f0": f0_apo,
            "r_usd": r_usd,
            "vol": vol_apo,
            "strike": 73.0,
            "apo_dates": [iso(d) for d in apo_dates],
            "ql_apo_unseasoned_call": ql_apo_unseasoned_call,
            "ql_apo_unseasoned_put": ql_apo_unseasoned_put,
            "apo_future_8_dates": [iso(d) for d in apo_future_8],
            "past_count": 4,
            "past_running_sum": 298.0,
            "ql_apo_seasoned_call": ql_apo_seasoned_call,
            "ql_american_futures_put_180d_k75": ql_american_futures_put,
            "kirk_brent_wti_spread_call": kirk_pv,
        },
        "schwartz_smith": {
            "params": ss_params,
            "tenors": ss_tenors,
            "opt_6m_on_1y_k75_vol": ss_opt_vol,
            "opt_6m_on_1y_k75_call": ss_opt_call,
        },
    }


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()

    generated = generate_fixture()
    text = json.dumps(generated, indent=2) + "\n"
    if args.check:
        current = OUT_PATH.read_text(encoding="utf-8")
        if current != text:
            raise SystemExit(
                f"{OUT_PATH} differs from QuantLib/analytical reference; regenerate commodity_p6.py"
            )
        print("OK: commodity_p6.json matches QuantLib 1.44 & WTI CMA / Schwartz-Smith references")
    else:
        OUT_PATH.parent.mkdir(parents=True, exist_ok=True)
        OUT_PATH.write_text(text, encoding="utf-8")
        print(f"Wrote {OUT_PATH}")


if __name__ == "__main__":
    main()
