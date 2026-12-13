import tenorquant as tq

bsm_rep = tq.compare_pricing_engines_report(
    {
        "model": "black_scholes",
        "spot": 5900.0,
        "strike": 5300.0,
        "maturity": 1.0,
        "rate": 0.0410,
        "dividend_yield": 0.0150,
        "volatility": 0.20,
        "call": False,
    }
)
print(bsm_rep)
bsm_rep.show()

heston_rep = tq.compare_pricing_engines_report(
    {
        "model": "heston",
        "spot": 5900.0,
        "strike": 5300.0,
        "maturity": 1.0,
        "rate": 0.0410,
        "dividend_yield": 0.0150,
        "volatility": 0.20,
        "call": False,
        "kappa": 2.0,
        "theta": 0.04,
        "xi": 0.35,
        "rho": -0.75,
    }
)
print(heston_rep)

merton_rep = tq.compare_pricing_engines_report(
    {
        "model": "merton_jump",
        "spot": 5900.0,
        "strike": 5300.0,
        "maturity": 0.25,
        "rate": 0.0435,
        "dividend_yield": 0.0150,
        "volatility": 0.16,
        "call": False,
        "jump_intensity": 0.80,
        "jump_mean": -0.08,
        "jump_std": 0.12,
    }
)
print(merton_rep)
