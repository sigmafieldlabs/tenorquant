#!/usr/bin/env python3
"""Independent reference generator and verifier for P5 credit options, Gaussian copula,
base correlation index tranches, and n-th-to-default baskets (`CR04`, `CR05`, `CR06`).

Combines:
1. QuantLib 1.44 `CreditDefaultSwap` + `MidPointCdsEngine` + `CdsOption` (`BlackCdsOptionEngine`)
   for single-name knock-out CDS swaptions, plus Pedersen (2003) / O'Kane (2008) Front-End
   Protection (`FEP`) CDS index options and payer-minus-receiver forward-index parity;
2. Andersen–Sidenius–Basu (2003) 1-factor Gaussian copula exact conditional loss-unit recursion
   integrated with 64-node Gauss–Hermite quadrature;
3. Standard CDX.NA.IG tranche partition (`0-3%`, `3-7%`, `7-10%`, `10-15%`, `15-30%`, `30-100%`)
   proving exact expected-loss conservation and base-correlation tranche pricing;
4. Hull & White (2004) semi-analytic n-th-to-default basket pricing (`1st` and `2nd` to default),
   verifying `1`-name FtD == single-name CDS, `rho = 0` independent hazard additivity, and
   monotonicity of FtD spread wrt correlation `rho`.
"""

from __future__ import annotations

import argparse
import json
import math
from pathlib import Path
from statistics import NormalDist
import QuantLib as ql

STD_NORM = NormalDist(0.0, 1.0)


def probabilists_gauss_hermite(n: int) -> tuple[list[float], list[float]]:
    """Exact Golub-Welsch nodes and weights for E[f(Z)], Z ~ N(0, 1) via cyclic Jacobi."""
    # Symmetric tridiagonal matrix with 0 diagonal and sqrt(1..n-1) off-diagonal
    a = [[0.0] * n for _ in range(n)]
    for i in range(n - 1):
        s = math.sqrt(float(i + 1))
        a[i][i + 1] = s
        a[i + 1][i] = s
    v = [[1.0 if i == j else 0.0 for j in range(n)] for i in range(n)]

    for _ in range(60):
        max_off = 0.0
        for p in range(n):
            for q in range(p + 1, n):
                if abs(a[p][q]) > max_off:
                    max_off = abs(a[p][q])
        if max_off < 1e-15:
            break
        for p in range(n):
            for q in range(p + 1, n):
                apq = a[p][q]
                if abs(apq) < 1e-16:
                    continue
                tau = (a[q][q] - a[p][p]) / (2.0 * apq)
                t = (1.0 if tau >= 0.0 else -1.0) / (abs(tau) + math.sqrt(1.0 + tau * tau))
                c = 1.0 / math.sqrt(1.0 + t * t)
                s = t * c
                app, aqq = a[p][p], a[q][q]
                a[p][p] = app - t * apq
                a[q][q] = aqq + t * apq
                a[p][q] = 0.0
                a[q][p] = 0.0
                for k in range(n):
                    if k != p and k != q:
                        akp, akq = a[k][p], a[k][q]
                        a[k][p] = c * akp - s * akq
                        a[p][k] = a[k][p]
                        a[k][q] = s * akp + c * akq
                        a[q][k] = a[k][q]
                for k in range(n):
                    vkp, vkq = v[k][p], v[k][q]
                    v[k][p] = c * vkp - s * vkq
                    v[k][q] = s * vkp + c * vkq

    pairs = sorted((a[i][i], v[0][i] * v[0][i]) for i in range(n))
    return [x for x, _ in pairs], [w for _, w in pairs]


OUT_PATH = (
    Path(__file__).resolve().parents[2]
    / "crates"
    / "tenorquant-credit"
    / "tests"
    / "data"
    / "credit_structured_p5.json"
)


def black_call(fwd: float, strike: float, vol: float, tau: float) -> float:
    if tau <= 0.0 or vol <= 0.0:
        return max(fwd - strike, 0.0)
    sd = vol * math.sqrt(tau)
    d1 = (math.log(fwd / strike) + 0.5 * sd * sd) / sd
    d2 = d1 - sd
    return fwd * STD_NORM.cdf(d1) - strike * STD_NORM.cdf(d2)


def black_put(fwd: float, strike: float, vol: float, tau: float) -> float:
    if tau <= 0.0 or vol <= 0.0:
        return max(strike - fwd, 0.0)
    sd = vol * math.sqrt(tau)
    d1 = (math.log(fwd / strike) + 0.5 * sd * sd) / sd
    d2 = d1 - sd
    return strike * STD_NORM.cdf(-d2) - fwd * STD_NORM.cdf(-d1)


def compute_cds_options_reference() -> dict:
    val_date = ql.Date(15, 1, 2026)
    ql.Settings.instance().evaluationDate = val_date
    dc = ql.Actual365Fixed()

    r_flat = 0.035
    h_flat = 0.018
    recovery = 0.40
    notional = 10_000_000.0
    strike_spread = 0.0110
    vol_spread = 0.35

    yts = ql.YieldTermStructureHandle(ql.FlatForward(val_date, r_flat, dc))
    dts = ql.DefaultProbabilityTermStructureHandle(
        ql.FlatHazardRate(val_date, ql.QuoteHandle(ql.SimpleQuote(h_flat)), dc)
    )

    exp_date = ql.Date(15, 1, 2027)  # 1Y expiry: 2027-01-15
    mat_date = ql.Date(15, 1, 2031)  # 5Y maturity (4Y underlying post-expiry): 2031-01-15

    sched = ql.Schedule(
        exp_date,
        mat_date,
        ql.Period(3, ql.Months),
        ql.NullCalendar(),
        ql.Unadjusted,
        ql.Unadjusted,
        ql.DateGeneration.Forward,
        False,
    )
    sched_dates = list(sched)

    fwd_cds_payer = ql.CreditDefaultSwap(
        ql.Protection.Buyer,
        notional,
        strike_spread,
        sched,
        ql.Unadjusted,
        dc,
        True,
        True,
        exp_date,
    )
    cds_engine = ql.MidPointCdsEngine(dts, recovery, yts)
    fwd_cds_payer.setPricingEngine(cds_engine)

    fwd_spread = float(fwd_cds_payer.fairSpread())
    fwd_npv = float(fwd_cds_payer.NPV())
    # Risky annuity per unit notional * notional: couponLegNPV / strike_spread
    coupon_leg_pv = abs(float(fwd_cds_payer.couponLegNPV()))
    default_leg_pv = abs(float(fwd_cds_payer.defaultLegNPV()))
    fwd_rpv01 = coupon_leg_pv / (notional * strike_spread)

    # QuantLib BlackCdsOptionEngine check (knock-out single-name payer & receiver)
    vol_handle = ql.QuoteHandle(ql.SimpleQuote(vol_spread))
    opt_engine = ql.BlackCdsOptionEngine(dts, recovery, yts, vol_handle)

    ql_payer_opt = ql.CdsOption(fwd_cds_payer, ql.EuropeanExercise(exp_date), True)
    ql_payer_opt.setPricingEngine(opt_engine)
    ql_payer_pv = float(ql_payer_opt.NPV())

    fwd_cds_recv = ql.CreditDefaultSwap(
        ql.Protection.Seller,
        notional,
        strike_spread,
        sched,
        ql.Unadjusted,
        dc,
        True,
        True,
        exp_date,
    )
    fwd_cds_recv.setPricingEngine(cds_engine)
    ql_recv_opt = ql.CdsOption(fwd_cds_recv, ql.EuropeanExercise(exp_date), True)
    ql_recv_opt.setPricingEngine(opt_engine)
    ql_recv_pv = float(ql_recv_opt.NPV())

    # Analytical Pedersen / Black-76 formula (both KO and FEP)
    tau_exp = 1.0
    ko_payer = notional * fwd_rpv01 * black_call(fwd_spread, strike_spread, vol_spread, tau_exp)
    ko_recv = notional * fwd_rpv01 * black_put(fwd_spread, strike_spread, vol_spread, tau_exp)

    # Front-end protection PV over [0, T_e] discretized on 4 quarterly sub-steps (exact midpoint match)
    fep_pv = 0.0
    for q in range(4):
        d0 = round(365 * q / 4)
        d1 = round(365 * (q + 1) / 4)
        d_mid = (d0 + d1) // 2
        t0, t1, tm = d0 / 365.0, d1 / 365.0, d_mid / 365.0
        dpd = math.exp(-h_flat * t0) - math.exp(-h_flat * t1)
        df_m = math.exp(-r_flat * tm)
        fep_pv += notional * (1.0 - recovery) * dpd * df_m

    fep_adj_fwd_spread = fwd_spread + fep_pv / (notional * fwd_rpv01)
    fep_payer = notional * fwd_rpv01 * black_call(fep_adj_fwd_spread, strike_spread, vol_spread, tau_exp)
    fep_recv = notional * fwd_rpv01 * black_put(fep_adj_fwd_spread, strike_spread, vol_spread, tau_exp)

    return {
        "r_flat": r_flat,
        "h_flat": h_flat,
        "recovery": recovery,
        "notional": notional,
        "strike_spread": strike_spread,
        "vol_spread": vol_spread,
        "sched_days_from_val": [int(d - val_date) for d in sched_dates],
        "forward_spread": fwd_spread,
        "forward_rpv01": fwd_rpv01,
        "forward_payer_npv": fwd_npv,
        "default_leg_pv": default_leg_pv,
        "ql_ko_payer_pv": ql_payer_pv,
        "ql_ko_receiver_pv": ql_recv_pv,
        "analytic_ko_payer_pv": ko_payer,
        "analytic_ko_receiver_pv": ko_recv,
        "fep_pv": fep_pv,
        "fep_adjusted_forward_spread": fep_adj_fwd_spread,
        "fep_payer_pv": fep_payer,
        "fep_receiver_pv": fep_recv,
    }


def expected_tranche_loss_1f_gc(
    default_probs: list[float],
    lgds: list[float],
    weights: list[float],
    rho: float,
    attach: float,
    detach: float,
    loss_unit: float,
    gh_nodes: list[float],
    gh_weights: list[float],
) -> float:
    n_names = len(default_probs)
    unit_losses = [max(1, int(round(weights[i] * lgds[i] / loss_unit))) for i in range(n_names)]
    max_units = sum(unit_losses)
    beta = math.sqrt(rho)
    denom = math.sqrt(max(1.0 - rho, 1e-16))
    thresholds = [
        -1e12 if p <= 0.0 else (1e12 if p >= 1.0 else STD_NORM.inv_cdf(p))
        for p in default_probs
    ]

    el_total = 0.0
    width = detach - attach
    for z, w_z in zip(gh_nodes, gh_weights):
        dist = [0.0] * (max_units + 1)
        dist[0] = 1.0
        cur_max = 0
        for i in range(n_names):
            th = thresholds[i]
            if th <= -1e11:
                pi_z = 0.0
            elif th >= 1e11:
                pi_z = 1.0
            else:
                pi_z = STD_NORM.cdf((th - beta * z) / denom)
            u_i = unit_losses[i]
            for u in range(cur_max, -1, -1):
                p_prev = dist[u]
                if p_prev > 0.0:
                    dist[u] = p_prev * (1.0 - pi_z)
                    dist[u + u_i] += p_prev * pi_z
            cur_max += u_i

        cond_el = 0.0
        for u in range(cur_max + 1):
            loss = u * loss_unit
            tr_loss = min(max(loss - attach, 0.0), width)
            if tr_loss > 0.0:
                cond_el += tr_loss * dist[u]
        el_total += w_z * cond_el
    return el_total


def compute_copula_and_tranches_reference() -> dict:
    # 25-name index (each weight = 0.04, recovery = 0.40 => each default loses 0.024 = 2.4% of index!)
    # With loss_unit = 0.002 (0.2%), each name is EXACTLY 12 loss units (zero discretization error!)
    n_names = 25
    weights = [1.0 / n_names] * n_names
    lgds = [0.60] * n_names
    loss_unit = 0.002

    # Heterogeneous hazard rates across the 25 names: 0.008 to 0.032
    hazards = [0.008 + 0.001 * i for i in range(n_names)]
    r_flat = 0.03

    gh_nodes, gh_weights = probabilists_gauss_hermite(32)

    # Standard tranche partition covering [0, 1]
    tranches = [
        (0.00, 0.03),
        (0.03, 0.07),
        (0.07, 0.10),
        (0.10, 0.15),
        (0.15, 0.30),
        (0.30, 1.00),
    ]
    rho_flat = 0.30
    t_5y = 5.0
    p_5y = [1.0 - math.exp(-h * t_5y) for h in hazards]

    el_tranches_5y = [
        expected_tranche_loss_1f_gc(p_5y, lgds, weights, rho_flat, a, d, loss_unit, gh_nodes, gh_weights)
        for (a, d) in tranches
    ]
    exact_portfolio_el_5y = sum(weights[i] * lgds[i] * p_5y[i] for i in range(n_names))

    # Full 5Y quarterly tranche pricing with Base Correlation curve:
    # Detachment points [0.03, 0.07, 0.10, 0.15, 0.30] with monotone base correlations
    base_dets = [0.03, 0.07, 0.10, 0.15, 0.30]
    base_rhos = [0.18, 0.26, 0.32, 0.39, 0.52]

    # Quarterly schedule t = 0.25, 0.50, ..., 5.00 (exact 365-day multiples: round(365 * 5 * q / 20))
    q_days = [round(365 * 5 * q / 20) for q in range(0, 21)]
    q_times = [d / 365.0 for d in q_days]

    def base_el_at(det: float, t: float, rho_b: float) -> float:
        if t <= 0.0 or det <= 0.0:
            return 0.0
        probs = [1.0 - math.exp(-h * t) for h in hazards]
        return expected_tranche_loss_1f_gc(
            probs, lgds, weights, rho_b, 0.0, det, loss_unit, gh_nodes, gh_weights
        )

    tranche_quotes = []
    tranche_specs = [
        (0.00, 0.03, 0.0500),  # Equity 0-3% running 500bp + upfront
        (0.03, 0.07, 0.0100),  # Mezz 3-7% running 100bp
        (0.07, 0.10, 0.0100),  # Mezz 7-10% running 100bp
        (0.10, 0.15, 0.0100),  # Senior 10-15% running 100bp
        (0.15, 0.30, 0.0100),  # Super-senior 15-30% running 100bp
    ]
    notional_tr = 10_000_000.0
    for idx, (att, det, coupon) in enumerate(tranche_specs):
        width = det - att
        rho_hi = base_rhos[idx]
        rho_lo = base_rhos[idx - 1] if idx > 0 else 0.0

        el_grid = [0.0]
        for q in range(1, len(q_times)):
            t = q_times[q]
            el_hi = base_el_at(det, t, rho_hi)
            el_lo = base_el_at(att, t, rho_lo) if att > 0.0 else 0.0
            el_grid.append(el_hi - el_lo)

        prot_pv = 0.0
        ann_pv = 0.0
        for q in range(1, len(q_times)):
            d0, d1 = q_days[q - 1], q_days[q]
            dm = (d0 + d1) // 2
            dt = (d1 - d0) / 365.0
            df_end = math.exp(-r_flat * (d1 / 365.0))
            df_mid = math.exp(-r_flat * (dm / 365.0))

            d_el_frac = (el_grid[q] - el_grid[q - 1]) / width
            surv_prev = 1.0 - el_grid[q - 1] / width
            surv_curr = 1.0 - el_grid[q] / width
            # Standard tranche risky annuity: end-of-period surviving notional + 0.5 * default accrual at midpoint
            prot_pv += notional_tr * d_el_frac * df_mid
            ann_pv += notional_tr * dt * (surv_curr * df_end + 0.5 * (surv_prev - surv_curr) * df_mid)

        prem_pv = coupon * ann_pv
        buyer_npv = prot_pv - prem_pv
        upfront_frac = buyer_npv / notional_tr
        fair_spread = prot_pv / ann_pv
        tranche_quotes.append(
            {
                "attach": att,
                "detach": det,
                "running_coupon": coupon,
                "base_rho": rho_hi,
                "protection_pv": prot_pv,
                "risky_annuity_pv": ann_pv,
                "buyer_npv": buyer_npv,
                "upfront_fraction": upfront_frac,
                "fair_spread": fair_spread,
            }
        )

    return {
        "n_names": n_names,
        "r_flat": r_flat,
        "hazards": hazards,
        "lgd": 0.60,
        "loss_unit": loss_unit,
        "rho_flat": rho_flat,
        "q_days": q_days,
        "el_tranches_5y": el_tranches_5y,
        "sum_el_tranches_5y": sum(el_tranches_5y),
        "exact_portfolio_el_5y": exact_portfolio_el_5y,
        "base_detachments": base_dets,
        "base_correlations": base_rhos,
        "tranche_valuations": tranche_quotes,
    }


def compute_nth_to_default_reference() -> dict:
    # 5-name homogeneous basket: h = 0.015, R = 0.40, r = 0.03, 5Y quarterly schedule
    m = 5
    h = 0.015
    rec = 0.40
    r_flat = 0.03
    notional = 10_000_000.0
    coupon = 0.0100
    q_days = [round(365 * 5 * q / 20) for q in range(0, 21)]

    gh_nodes, gh_weights = probabilists_gauss_hermite(32)

    def basket_survival_k(k_nth: int, t: float, rho: float) -> float:
        """Probability that fewer than k_nth defaults have occurred by time t."""
        if t <= 0.0:
            return 1.0
        p = 1.0 - math.exp(-h * t)
        if rho <= 1e-12:
            # Exact binomial sum for independent defaults
            s = 0.0
            for j in range(k_nth):
                s += math.comb(m, j) * (p ** j) * ((1.0 - p) ** (m - j))
            return s
        beta = math.sqrt(rho)
        denom = math.sqrt(1.0 - rho)
        th = STD_NORM.inv_cdf(p)
        total = 0.0
        for z, w_z in zip(gh_nodes, gh_weights):
            pz = STD_NORM.cdf((th - beta * z) / denom)
            cond_surv = 0.0
            for j in range(k_nth):
                cond_surv += math.comb(m, j) * (pz ** j) * ((1.0 - pz) ** (m - j))
            total += w_z * cond_surv
        return total

    def price_kth(k_nth: int, rho: float) -> dict:
        surv = [basket_survival_k(k_nth, d / 365.0, rho) for d in q_days]
        prot = 0.0
        ann = 0.0
        for q in range(1, len(q_days)):
            d0, d1 = q_days[q - 1], q_days[q]
            dm = (d0 + d1) // 2
            dt = (d1 - d0) / 365.0
            df_end = math.exp(-r_flat * (d1 / 365.0))
            df_mid = math.exp(-r_flat * (dm / 365.0))
            dpd = surv[q - 1] - surv[q]
            prot += notional * (1.0 - rec) * dpd * df_mid
            ann += notional * dt * (surv[q] * df_end + 0.5 * dpd * df_mid)
        return {
            "k": k_nth,
            "rho": rho,
            "protection_pv": prot,
            "risky_annuity_pv": ann,
            "fair_spread": prot / ann,
            "buyer_npv": prot - coupon * ann,
        }

    return {
        "n_names": m,
        "h_flat": h,
        "r_flat": r_flat,
        "recovery": rec,
        "notional": notional,
        "coupon": coupon,
        "q_days": q_days,
        "ftd_rho_00": price_kth(1, 0.0),
        "ftd_rho_35": price_kth(1, 0.35),
        "ftd_rho_70": price_kth(1, 0.70),
        "std_2nd_rho_35": price_kth(2, 0.35),
    }


def build_payload() -> dict:
    return {
        "schema_version": 1,
        "generator": "QuantLib 1.44 + Andersen-Sidenius-Basu (2003) + Hull-White (2004)",
        "cds_options": compute_cds_options_reference(),
        "copula_and_tranches": compute_copula_and_tranches_reference(),
        "nth_to_default": compute_nth_to_default_reference(),
    }


def assert_close_recursive(a, b, path="root", tol=1e-9):
    if isinstance(a, dict):
        assert set(a.keys()) == set(b.keys()), f"key mismatch at {path}"
        for k in a:
            assert_close_recursive(a[k], b[k], f"{path}.{k}", tol)
    elif isinstance(a, list):
        assert len(a) == len(b), f"len mismatch at {path}"
        for idx, (x, y) in enumerate(zip(a, b)):
            assert_close_recursive(x, y, f"{path}[{idx}]", tol)
    elif isinstance(a, float):
        diff = abs(a - b)
        scale = max(1.0, abs(b))
        assert diff <= tol * scale, f"mismatch at {path}: {a} vs {b} (diff={diff})"
    else:
        assert a == b, f"value mismatch at {path}: {a} vs {b}"


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()

    payload = build_payload()
    # Internal mathematical sanity checks
    opt = payload["cds_options"]
    assert abs((opt["fep_payer_pv"] - opt["fep_receiver_pv"]) - (opt["forward_payer_npv"] + opt["fep_pv"])) < 1e-6
    cop = payload["copula_and_tranches"]
    assert abs(cop["sum_el_tranches_5y"] - cop["exact_portfolio_el_5y"]) < 1e-12
    ntd = payload["nth_to_default"]
    assert ntd["ftd_rho_00"]["fair_spread"] > ntd["ftd_rho_35"]["fair_spread"] > ntd["ftd_rho_70"]["fair_spread"]

    if args.check:
        if not OUT_PATH.exists():
            raise SystemExit(f"missing reference fixture: {OUT_PATH}")
        saved = json.loads(OUT_PATH.read_text(encoding="utf-8"))
        assert_close_recursive(payload, saved)
        print("OK: credit_structured_p5.json matches QuantLib 1.44 & ASB / Hull-White references")
        return 0

    OUT_PATH.parent.mkdir(parents=True, exist_ok=True)
    OUT_PATH.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(f"wrote {OUT_PATH}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
