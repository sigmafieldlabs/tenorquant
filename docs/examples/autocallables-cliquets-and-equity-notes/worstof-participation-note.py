import tenorquant as tq

quotes = tq.datasets.equity_and_single_stock_quotes()
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["6M", "1Y", "2Y"],
        },
        {"type": "equity_spot", "index": "SPX"},
        {"type": "equity_spot", "index": "AAPL"},
    ],
)


def worst_of_pv(corr: float) -> float:
    note = tq.Trade.from_payload(
        "WORST-OF-NOTE",
        {
            "type": "cross_asset_worst_of",
            "currency": "USD",
            "notional": 10_000_000.0,
            "maturity_date": "2028-11-20",
            "redemption_floor_pct": 1.00,
            "upside_participation": 1.25,
            "strike_ratio": 1.00,
            "legs": [
                ["SPX", 5900.0, 0.18, 0.0, 0.0],
                ["AAPL", 225.0, 0.28, 0.0, 0.0],
            ],
            "correlation": corr,
            "mc_paths": 1024,
            "mc_seed": 42,
        },
    )
    return note.valuation(market).pv


for rho in [0.10, 0.50, 0.85]:
    pv = worst_of_pv(rho)
    print(f"2Y Worst-Of Protected Call Note @ rho={rho:.2f} : {pv:,.2f} USD")
