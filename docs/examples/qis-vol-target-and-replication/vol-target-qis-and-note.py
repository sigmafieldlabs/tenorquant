import tenorquant as tq

qis_report = tq.analyze_qis_and_hedging_report(
    {
        "mode": "vol_target",
        "target_volatility": 0.15,
        "max_leverage": 1.50,
    }
)
print(qis_report)
qis_report.show()

quotes = tq.datasets.usd_rates_quotes()
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        }
    ],
)
setup = {
    "schema_version": 1,
    "name": "qis-cf",
    "category_assignments": {
        "qis": {"model_id": "QIS.CF", "engine": {"engine": "closed_form"}}
    },
}
note = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "QIS-VT15-NOTE-3Y",
        "product_category": "qis",
        "setup": setup,
        "spec": {
            "type": "strategy_linked_note",
            "currency": "USD",
            "notional": 10_000_000.0,
            "redemption_floor_pct": 1.00,
            "participation": 1.15,
            "strike_ratio": 1.00,
            "maturity_date": "2029-11-20",
            "target_volatility": 0.15,
            "annual_fee_rate": 0.0050,
        },
    },
    [],
)
print(
    f"3Y 100%-Protected 115%-Part Vol-Target Note PV : "
    f"{note.valuation(market).pv:,.2f} USD"
)
