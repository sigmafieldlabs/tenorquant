import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0425,
        "USD.SOFR.OIS:1Y": 0.0410,
        "CM.FWD:WTI:F27": 75.10,
        "CM.FWD:WTI:G27": 74.60,
        "CM.FWD:WTI:N27": 72.20,
        "CM.FWD:WTI:Q27": 71.70,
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
            "type": "commodity_forward_curve",
            "index": "WTI",
            "contract_months": ["F27", "G27", "N27", "Q27"],
        },
    ],
)

cma_jun = tq.Trade.from_payload(
    "WTI-CMA-JUN27",
    {
        "type": "average_price_swap",
        "index": "WTI",
        "start_date": "2027-06-01",
        "end_date": "2027-06-30",
        "payment_date": "2027-07-06",
        "quantity": 60_000.0,
        "fixed_price": 71.00,
        "pay_fixed": True,
    },
)
cma_val = cma_jun.valuation(market)
cma_par = cma_val.par_rate_or_spread or 0.0

apo_fresh = tq.Trade.from_payload(
    "APO-DEC26-FRESH",
    {
        "type": "average_price_option",
        "index": "WTI",
        "start_date": "2026-12-01",
        "end_date": "2026-12-31",
        "payment_date": "2027-01-06",
        "quantity": 50_000.0,
        "strike": 75.00,
        "call": True,
        "volatility": 0.32,
        "past_fixing_count": 0,
        "past_running_sum": 0.0,
        "long": True,
    },
)
apo_seas_hi = tq.Trade.from_payload(
    "APO-NOV26-SEAS-HI",
    {
        "type": "average_price_option",
        "index": "WTI",
        "start_date": "2026-11-02",
        "end_date": "2026-11-30",
        "payment_date": "2026-12-04",
        "quantity": 50_000.0,
        "strike": 75.00,
        "call": True,
        "volatility": 0.32,
        "past_fixing_count": 14,
        "past_running_sum": 1071.0,
        "long": True,
    },
)
apo_seas_lo = tq.Trade.from_payload(
    "APO-NOV26-SEAS-LO",
    {
        "type": "average_price_option",
        "index": "WTI",
        "start_date": "2026-11-02",
        "end_date": "2026-11-30",
        "payment_date": "2026-12-04",
        "quantity": 50_000.0,
        "strike": 75.00,
        "call": True,
        "volatility": 0.32,
        "past_fixing_count": 14,
        "past_running_sum": 1029.0,
        "long": True,
    },
)

pv_fresh = apo_fresh.valuation(market).pv
pv_hi = apo_seas_hi.valuation(market).pv
pv_lo = apo_seas_lo.valuation(market).pv

print(
    f"Jun-27 WTI CMA Swap : Fair avg {cma_par:.4f} | "
    f"PV {cma_val.pv:+,.2f} USD"
)
print(f"Unseasoned Dec APO  : PV {pv_fresh:,.2f} USD (0 fixings in)")
print(
    f"Seasoned Nov APO    : High avg (76.50) {pv_hi:,.2f} vs "
    f"Low avg (73.50) {pv_lo:,.2f} USD"
)
risk = cma_jun.risk(market)
print(risk)
risk.show()
