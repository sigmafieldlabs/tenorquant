import tenorquant as tq

quotes = tq.datasets.hybrid_cross_asset_quotes()
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        },
        {"type": "equity_spot", "index": "AAPL"},
        {
            "type": "cds_curve",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "terms": ["1Y", "3Y", "5Y"],
            "running_coupon": 0.01,
            "recovery_rate": 0.40,
        },
    ],
)
setup = {
    "schema_version": 1,
    "name": "cb-tf",
    "category_assignments": {
        "cb": {"model_id": "CB.TF", "engine": {"engine": "closed_form"}}
    },
}


def make_cb(conv_ratio: float) -> tq.Trade:
    return tq.Trade.structured(
        {
            "schema_version": 1,
            "trade_id": "ACME-AAPL-CB-3Y",
            "product_category": "cb",
            "setup": setup,
            "spec": {
                "type": "convertible_bond",
                "underlying": "AAPL",
                "currency": "USD",
                "issuer_credit": [
                    {
                        "entity": "ACME",
                        "tier": "SNRFOR",
                        "doc_clause": "XR14",
                        "currency": "USD",
                    },
                    0.40,
                ],
                "credit_spread": 0.0,
                "face_amount": 10_000_000.0,
                "conversion_ratio": conv_ratio,
                "maturity_date": "2029-11-20",
                "coupon_schedule": [
                    ["2027-11-20", 250_000.0],
                    ["2028-11-20", 250_000.0],
                    ["2029-11-20", 250_000.0],
                ],
                "call_put_events": [
                    {
                        "time": 2.0,
                        "clean_call_price": 11_200_000.0,
                        "soft_call_trigger": None,
                        "clean_put_price": 9_500_000.0,
                    }
                ],
                "american_conversion": True,
                "volatility": 0.28,
                "dividend_yield": 0.005,
                "lattice_steps": 80,
            },
        },
        [],
    )


bond_floor = make_cb(1.0).valuation(market).pv
cb_trd = make_cb(44_000.0)
cb_pv = cb_trd.valuation(market).pv
parity = 44_000.0 * 225.0

print(f"Conversion Parity (44,000 x $225) : {parity:,.2f} USD")
print(f"Risky Straight Bond Floor         : {bond_floor:,.2f} USD")
print(f"Callable/Putable Convertible PV   : {cb_pv:,.2f} USD")
risk = cb_trd.risk(market)
print(risk)
risk.show()
