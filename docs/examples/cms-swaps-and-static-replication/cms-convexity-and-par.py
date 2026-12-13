import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0420,
        "USD.SOFR.OIS:2Y": 0.0405,
        "USD.SOFR.OIS:5Y": 0.0392,
        "USD.SOFR.OIS:10Y": 0.0400,
        "USD.SOFR.OIS:15Y": 0.0410,
        "SWAPTION:USD.SOFR.OIS:1Yx10Y": 0.0085,
        "SWAPTION:USD.SOFR.OIS:2Yx10Y": 0.0088,
        "SWAPTION:USD.SOFR.OIS:5Yx10Y": 0.0090,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y", "10Y", "15Y"],
        },
        {
            "type": "swaption_atm_cube",
            "convention": "USD.SOFR.OIS",
            "expiries": ["1Y", "2Y", "5Y"],
            "swap_tenors": ["10Y"],
            "model": {"type": "normal"},
        },
    ],
)

ois_5y = tq.Trade.ois("SOFR-5Y", "USD.SOFR.OIS", "5Y", notional=10_000_000.0)
ois_par = (ois_5y.valuation(market).par_rate_or_spread or 0.0) * 100.0

cms_par_trade = tq.Trade.from_payload(
    "CMS-5Y-10Y-PAR",
    {
        "type": "cms_swap",
        "convention": "USD.SOFR.OIS",
        "swap_tenor": "5Y",
        "cms_swap_tenor": "10Y",
        "notional": 10_000_000.0,
        "pay_cms": False,
    },
)
cms_par = (cms_par_trade.valuation(market).par_rate_or_spread or 0.0) * 100.0

cms_itm = tq.Trade.from_payload(
    "CMS-5Y-10Y-REC",
    {
        "type": "cms_swap",
        "convention": "USD.SOFR.OIS",
        "swap_tenor": "5Y",
        "cms_swap_tenor": "10Y",
        "notional": 10_000_000.0,
        "fixed_rate": 0.0392,
        "pay_cms": False,
    },
)
risk = cms_itm.risk(market)
wedge_bp = (cms_par - ois_par) * 100.0

print(f"5Y SOFR OIS par rate         : {ois_par:.4f}%")
print(f"5Y Swap receiving 10Y CMS    : {cms_par:.4f}% (par fixed rate)")
print(f"10Y CMS vs 5Y OIS pickup     : {wedge_bp:+.2f} bp")
print(risk)
risk.show()
