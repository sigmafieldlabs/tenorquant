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

seasoned_var = tq.Trade.from_payload(
    "SPX-VAR-SEASONED",
    {
        "type": "variance_swap",
        "underlying": "SPX",
        "surface_contract_id": "CBOE.SPX.OPT",
        "expiry_or_month": "Z27",
        "strike_vol": 0.1950,
        "vega_notional": 100_000.0,
        "realised_variance": 0.0625,
        "elapsed_days": 126,
        "total_days": 252,
        "long_variance": True,
    },
)
dispersion = tq.Trade.from_payload(
    "SPX-DISPERSION-Z27",
    {
        "type": "dispersion_swap",
        "index_underlying": "SPX",
        "index_surface_id": "CBOE.SPX.OPT",
        "expiry_or_month": "Z27",
        "index_strike_vol": 0.2050,
        "constituents": [
            ["AAPL", 0.35, 0.2750, 0.2850],
            ["MSFT", 0.35, 0.2550, 0.2650],
            ["NVDA", 0.30, 0.4200, 0.4350],
        ],
        "vega_notional": 100_000.0,
        "long_dispersion": True,
    },
)

pv_seas = seasoned_var.valuation(market).pv
val_disp = dispersion.valuation(market)
impl_corr = (val_disp.par_rate_or_spread or 0.0) * 100.0

print(f"Mid-Life Seasoned Var Swap (25% real) : {pv_seas:+,.2f} USD")
print(
    f"Long Dispersion Package PV            : {val_disp.pv:+,.2f} USD | "
    f"Implied Corr {impl_corr:.1f}%"
)
