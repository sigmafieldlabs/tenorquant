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

std_swap = tq.Trade.ois(
    "SOFR-STD-ACT360", "USD.SOFR.OIS", "5Y", notional=10_000_000.0
)
corp_swap = tq.Trade.from_payload(
    "SOFR-CORP-30E360",
    {
        "type": "ois",
        "convention": "USD.SOFR.OIS",
        "tenor": "5Y",
        "notional": 10_000_000.0,
        "pay_fixed": True,
    },
    convention_overrides={
        "fixed_frequency": "semi_annual",
        "fixed_day_count": "thirty_e360",
    },
)

par_std = (std_swap.valuation(market).par_rate_or_spread or 0.0) * 100.0
par_corp = (corp_swap.valuation(market).par_rate_or_spread or 0.0) * 100.0
diff_bps = (par_corp - par_std) * 100.0

print(f"Standard Annual ACT/360 Par : {par_std:.4f}%")
print(f"Custom Semi 30E/360 Par     : {par_corp:.4f}%")
print(f"Day-count & freq basis      : {diff_bps:+.2f} bp")
