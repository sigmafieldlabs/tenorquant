import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0425,
        "USD.SOFR.OIS:1Y": 0.0410,
        "USD.SOFR.OIS:2Y": 0.0395,
        "EQ.SPOT:SPX": 5900.0,
        "EQ.FWD:SPX:6M": 5982.0,
        "EQ.FWD:SPX:1Y": 6060.0,
        "EQOPT:CBOE.SPX.OPT:Z27:5000": 0.2280,
        "EQOPT:CBOE.SPX.OPT:Z27:5500": 0.2040,
        "EQOPT:CBOE.SPX.OPT:Z27:5900": 0.1860,
        "EQOPT:CBOE.SPX.OPT:Z27:6300": 0.1740,
        "EQOPT:CBOE.SPX.OPT:Z27:6800": 0.1670,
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
        {
            "type": "equity_dividend_curve",
            "index": "SPX",
            "tenors": ["6M", "1Y"],
        },
        {
            "type": "equity_ssvi_surface",
            "contract_id": "CBOE.SPX.OPT",
            "expiries": ["Z27"],
            "strikes": [5000.0, 5500.0, 5900.0, 6300.0, 6800.0],
        },
    ],
)

var_swap = tq.Trade.from_payload(
    "SPX-VAR-Z27",
    {
        "type": "variance_swap",
        "underlying": "SPX",
        "surface_contract_id": "CBOE.SPX.OPT",
        "expiry_or_month": "Z27",
        "strike_vol": 0.1950,
        "vega_notional": 100_000.0,
        "is_volatility_swap": False,
        "total_days": 252,
        "long_variance": True,
    },
)
vol_swap = tq.Trade.from_payload(
    "SPX-VOL-Z27",
    {
        "type": "variance_swap",
        "underlying": "SPX",
        "surface_contract_id": "CBOE.SPX.OPT",
        "expiry_or_month": "Z27",
        "strike_vol": 0.1950,
        "vega_notional": 100_000.0,
        "is_volatility_swap": True,
        "vol_of_vol": 0.35,
        "total_days": 252,
        "long_variance": True,
    },
)

val_var = var_swap.valuation(market)
val_vol = vol_swap.valuation(market)
fair_var_vol = (val_var.par_rate_or_spread or 0.0) * 100.0
fair_vol_strike = (val_vol.par_rate_or_spread or 0.0) * 100.0
atm_vol = market.equity_vol("CBOE.SPX.OPT", "2027-12-17", 5900.0) * 100.0

print(f"SPX Z27 ATM Implied Vol (K=5900)    : {atm_vol:.3f}%")
print(
    f"Fair Variance Swap Strike (K_var)   : {fair_var_vol:.3f}% | "
    f"PV {val_var.pv:+,.2f} USD"
)
print(
    f"Fair Volatility Swap Strike (K_vol) : {fair_vol_strike:.3f}% | "
    f"PV {val_vol.pv:+,.2f} USD"
)
risk = var_swap.risk(market)
print(risk)
risk.show()
