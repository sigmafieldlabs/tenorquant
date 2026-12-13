import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0425,
        "USD.SOFR.OIS:1Y": 0.0410,
        "USD.SOFR.OIS:2Y": 0.0395,
        "EQ.SPOT:SPX": 5900.00,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["6M", "1Y", "2Y"],
        },
        {"type": "equity_spot", "index": "SPX"},
    ],
)

obs_dates = [
    "2026-12-21",
    "2027-01-20",
    "2027-02-19",
    "2027-03-19",
    "2027-04-20",
    "2027-05-20",
    "2027-06-18",
    "2027-07-20",
    "2027-08-20",
    "2027-09-20",
    "2027-10-20",
]
steps_dsl = "\n".join(
    f'    event {d} {{ let w = observe("EQUITY.SPX", {d}); }}'
    for d in obs_dates
)
put_script = (
    'payoff "SPX_10X_PUT_5200" currency USD collateral USD {\n'
    f"{steps_dsl}\n"
    "    event 2027-11-19 {\n"
    '        let s = observe("EQUITY.SPX", 2027-11-19);\n'
    "        pay max(5200.0 - s, 0.0) * 1000.0 USD on 2027-11-22;\n"
    "    }\n"
    "}"
)
call_script = (
    'payoff "SPX_10X_CALL_6800" currency USD collateral USD {\n'
    f"{steps_dsl}\n"
    "    event 2027-11-19 {\n"
    '        let s = observe("EQUITY.SPX", 2027-11-19);\n'
    "        pay max(s - 6800.0, 0.0) * 1000.0 USD on 2027-11-22;\n"
    "    }\n"
    "}"
)


def build_opt(
    trade_id: str, script: str, model_id: str, model_spec: dict
) -> tq.Trade:
    tpl = {
        "schema_version": 1,
        "trade_id": trade_id,
        "product_category": "eq_opt",
        "setup": {
            "schema_version": 1,
            "name": "sobol_mc",
            "category_assignments": {
                "eq_opt": {
                    "model_id": model_id,
                    "engine": {
                        "engine": "monte_carlo",
                        "paths": 4096,
                        "seed": 42,
                        "quasi_random": True,
                        "antithetic": True,
                        "brownian_bridge": False,
                    },
                }
            },
        },
        "spec": {"type": "payoff_dsl", "script": script},
    }
    mdl = {"schema_version": 1, "id": model_id, "spec": model_spec}
    return tq.Trade.structured(tpl, [mdl])


bsm = {
    "type": "equity_black_scholes",
    "underlying": "SPX",
    "currency": "USD",
    "volatility": 0.20,
    "dividend_plus_borrow_rate": 0.015,
}
hes_0 = {
    "type": "equity_heston",
    "underlying": "SPX",
    "currency": "USD",
    "dividend_plus_borrow_rate": 0.015,
    "v0": 0.04,
    "kappa": 2.0,
    "theta": 0.04,
    "xi": 0.40,
    "rho": 0.0,
}
hes_neg = {
    "type": "equity_heston",
    "underlying": "SPX",
    "currency": "USD",
    "dividend_plus_borrow_rate": 0.015,
    "v0": 0.04,
    "kappa": 2.0,
    "theta": 0.04,
    "xi": 0.40,
    "rho": -0.75,
}

p_bsm = build_opt("SPX-5200P-BSM", put_script, "EQ.BSM", bsm)
p_h0 = build_opt("SPX-5200P-H0", put_script, "EQ.H0", hes_0)
p_h75 = build_opt("SPX-5200P-H75", put_script, "EQ.H75", hes_neg)
c_bsm = build_opt("SPX-6800C-BSM", call_script, "EQ.BSM", bsm)
c_h75 = build_opt("SPX-6800C-H75", call_script, "EQ.H75", hes_neg)

pv_pbsm = p_bsm.valuation(market).pv
pv_ph0 = p_h0.valuation(market).pv
pv_ph75 = p_h75.valuation(market).pv
pv_cbsm = c_bsm.valuation(market).pv
pv_ch75 = c_h75.valuation(market).pv

print(f"10x 5200 Put  | BSM (20% vol)    : {pv_pbsm:,.2f} USD")
print(f"10x 5200 Put  | Heston (rho=0)   : {pv_ph0:,.2f} USD")
print(f"10x 5200 Put  | Heston (rho=-.75): {pv_ph75:,.2f} USD")
print(f"10x 6800 Call | BSM (20% vol)    : {pv_cbsm:,.2f} USD")
print(f"10x 6800 Call | Heston (rho=-.75): {pv_ch75:,.2f} USD")

risk = p_h75.risk(market)
print(risk)
