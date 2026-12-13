import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0450,
        "USD.SOFR.OIS:2Y": 0.0440,
        "EUR.ESTR.OIS:1Y": 0.0280,
        "EUR.ESTR.OIS:2Y": 0.0270,
        "FX.SPOT:EURUSD": 1.0800,
        "EQ.SPOT:SX5E": 4900.0,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y"],
        },
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["1Y", "2Y"],
        },
        {"type": "fx_spot", "pair": "EURUSD"},
        {"type": "equity_spot", "index": "SX5E"},
    ],
    allow_provisional=True,
)
setup = {
    "schema_version": 1,
    "name": "hyb-cf",
    "category_assignments": {
        "quanto": {
            "model_id": "HYB.CF",
            "engine": {"engine": "closed_form"},
        }
    },
}


def make_quanto(rho: float) -> tq.Trade:
    return tq.Trade.structured(
        {
            "schema_version": 1,
            "trade_id": "SX5E-QUANTO-CALL",
            "product_category": "quanto",
            "setup": setup,
            "spec": {
                "type": "quanto_option",
                "underlying": "SX5E",
                "fx_pair": "EURUSD",
                "option_type": "call",
                "strike_foreign": 4900.0,
                "quanto_multiplier": 100.0,
                "expiry_date": "2027-11-22",
                "sigma_asset": 0.18,
                "sigma_fx": 0.10,
                "rho_asset_fx": rho,
                "dividend_yield": 0.025,
                "long": True,
            },
        },
        [],
    )


for rho in [-0.40, 0.00, 0.40]:
    pv = make_quanto(rho).valuation(market).pv
    print(f"Quanto SX5E Call (USD 100x, rho={rho:+.2f}) : {pv:,.2f} USD")

composite = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "SX5E-COMP-CALL",
        "product_category": "quanto",
        "setup": setup,
        "spec": {
            "type": "composite_option",
            "underlying": "SX5E",
            "fx_pair": "EURUSD",
            "option_type": "call",
            "strike_domestic": 5292.0,
            "notional_units": 100.0,
            "expiry_date": "2027-11-22",
            "sigma_asset": 0.18,
            "sigma_fx": 0.10,
            "rho_asset_fx": 0.40,
            "dividend_yield": 0.025,
            "long": True,
        },
    },
    [],
)
print(
    f"Composite SX5E Call (K=$5,292, rho=+0.40) : "
    f"{composite.valuation(market).pv:,.2f} USD"
)
risk = composite.risk(market)
print(risk)
risk.show()
