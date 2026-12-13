import tenorquant as tq

exposures = [
    [1.8, 2.6, 3.2],
    [0.2, 0.4, 0.5],
    [2.9, 3.8, 4.5],
    [0.1, 0.1, 0.2],
]

for label, b_slope in [
    ("Right-Way Risk (b = -0.30)", -0.30),
    ("Independent CVA (b = +0.00)", 0.00),
    ("Moderate WWR    (b = +0.35)", 0.35),
    ("Severe WWR      (b = +0.70)", 0.70),
]:
    res = tq.compute_wwr_cva(
        {
            "times": [1.0, 2.0, 3.0],
            "exposures": exposures,
            "discount_factors": [0.96, 0.92, 0.88],
            "market_survival_probabilities": [0.98, 0.96, 0.94],
            "lgd": 0.60,
            "wwr_slope_b": b_slope,
        }
    )
    q3 = res["model_survival_probabilities"][2] * 100.0
    print(f"{label} -> CVA {res['cva']:.4f}M USD | 3Y Surv {q3:.2f}%")
