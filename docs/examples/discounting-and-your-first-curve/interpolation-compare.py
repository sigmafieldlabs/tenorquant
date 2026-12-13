import tenorquant as tq

quotes = tq.datasets.usd_rates_quotes()
tenors = ["1Y", "2Y", "5Y", "10Y"]

mkt_loglin = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": tenors,
            "interpolation": "log_linear",
        }
    ],
)
mkt_mc = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": tenors,
            "interpolation": "monotone_convex",
        }
    ],
)

f_ll = mkt_loglin.forward_rate("USD.SOFR", "2029-11-20", "2030-11-20") * 100.0
f_mc = mkt_mc.forward_rate("USD.SOFR", "2029-11-20", "2030-11-20") * 100.0
diff_bp = (f_mc - f_ll) * 100.0

print(f"3Y->4Y Forward (LogLinear DF)    : {f_ll:.4f}%")
print(f"3Y->4Y Forward (MonotoneConvex)  : {f_mc:.4f}%")
print(f"Off-pillar spline difference     : {diff_bp:+.2f} bp")
