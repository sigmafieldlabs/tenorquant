import tenorquant as tq

quotes = tq.datasets.usd_rates_quotes()
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y", "10Y"],
        }
    ],
)

par_swap = tq.Trade.ois(
    "SOFR-5Y-PAR", "USD.SOFR.OIS", "5Y", notional=25_000_000.0, pay_fixed=True
)
par_val = par_swap.valuation(market)

off_mkt = tq.Trade.ois(
    "SOFR-5Y-365",
    "USD.SOFR.OIS",
    "5Y",
    notional=25_000_000.0,
    fixed_rate=0.0365,
    pay_fixed=True,
)
risk = off_mkt.risk(market)

par_pct = (par_val.par_rate_or_spread or 0.0) * 100.0
print(f"Par-struck 5Y OIS : PV {par_val.pv:+.2f} USD | Par {par_pct:.4f}%")
print(risk)
