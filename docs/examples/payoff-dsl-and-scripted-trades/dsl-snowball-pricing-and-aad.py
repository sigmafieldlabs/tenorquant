import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0435,
        "USD.SOFR.OIS:1Y": 0.0420,
        "EUR.ESTR.OIS:6M": 0.0240,
        "EUR.ESTR.OIS:1Y": 0.0230,
        "FX.SPOT:EURUSD": 1.0850,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["6M", "1Y"],
        },
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["6M", "1Y"],
        },
        {"type": "fx_spot", "pair": "EURUSD"},
    ],
)
models = [
    {
        "schema_version": 1,
        "id": "EURUSD.GK",
        "spec": {
            "type": "garman_kohlhagen",
            "pair": "EURUSD",
            "volatility": 0.085,
        },
    }
]
setup = {
    "schema_version": 1,
    "name": "dsl-mc",
    "category_assignments": {
        "scripted": {
            "model_id": "EURUSD.GK",
            "engine": {
                "engine": "monte_carlo",
                "paths": 1024,
                "seed": 42,
                "quasi_random": True,
                "antithetic": True,
                "brownian_bridge": True,
                "lsmc_basis": None,
                "smoothing_half_width": 0.005,
            },
        }
    },
}


def build_dsl_trade(init_paid: float) -> tq.Trade:
    script = f"""
    payoff "EURUSD_SNOWBALL_TARF" currency USD collateral USD {{
      state paid = {init_paid:.1f};
      event 2027-05-20 {{
        let s = observe("FX.EURUSD", 2027-05-20);
        let raw = select(s > 1.07, 1000000.0 * (s - 1.07), 0.0);
        let cpn = min(raw, max(0.0, 40000.0 - paid));
        set paid = (paid + cpn);
        pay cpn USD on 2027-05-24;
        if paid >= 40000.0 {{
          terminate;
        }}
      }}
      event 2027-11-22 {{
        let s = observe("FX.EURUSD", 2027-11-22);
        if between(s, 1.05, 1.18) {{
          let cpn = min(25000.0, max(0.0, 40000.0 - paid));
          set paid = (paid + cpn);
          pay cpn USD on 2027-11-24;
        }}
      }}
    }}
    """
    return tq.Trade.structured(
        {
            "schema_version": 1,
            "trade_id": "DSL-EURUSD-TARF",
            "product_category": "scripted",
            "setup": setup,
            "spec": {"type": "payoff_dsl", "script": script},
        },
        models,
    )


fresh = build_dsl_trade(0.0)
seasoned = build_dsl_trade(25000.0)
print(
    f"Fresh DSL TARF (paid=$0)        PV : "
    f"{fresh.valuation(market).pv:,.2f} USD"
)
print(
    f"Seasoned DSL TARF (paid=$25,000) PV : "
    f"{seasoned.valuation(market).pv:,.2f} USD"
)
risk = fresh.risk(market)
print(risk)
risk.show()
