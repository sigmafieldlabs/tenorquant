import tenorquant as tq


def build_market(vol_bp: float) -> tq.Market:
    v = vol_bp / 10_000.0
    q = tq.Quotes.from_pairs(
        "2026-11-20",
        {
            "USD.SOFR.OIS:1Y": 0.0400,
            "USD.SOFR.OIS:2Y": 0.0400,
            "USD.SOFR.OIS:5Y": 0.0400,
            "USD.SOFR.OIS:10Y": 0.0400,
            "USD.SOFR.OIS:15Y": 0.0400,
            "SWAPTION:USD.SOFR.OIS:1Yx10Y": v,
            "SWAPTION:USD.SOFR.OIS:2Yx10Y": v,
            "SWAPTION:USD.SOFR.OIS:5Yx10Y": v,
        },
    )
    return tq.Market.calibrate(
        q,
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


mkt_low = build_market(45.0)
mkt_high = build_market(110.0)

cms_std = tq.Trade.from_payload(
    "CMS-STD",
    {
        "type": "cms_swap",
        "convention": "USD.SOFR.OIS",
        "swap_tenor": "5Y",
        "cms_swap_tenor": "10Y",
        "notional": 10_000_000.0,
        "pay_cms": False,
        "replication": {
            "lower_strike": -0.02,
            "upper_strike": 0.20,
            "quadrature_intervals": 120,
        },
    },
)
cms_tight = tq.Trade.from_payload(
    "CMS-TIGHT",
    {
        "type": "cms_swap",
        "convention": "USD.SOFR.OIS",
        "swap_tenor": "5Y",
        "cms_swap_tenor": "10Y",
        "notional": 10_000_000.0,
        "pay_cms": False,
        "replication": {
            "lower_strike": 0.02,
            "upper_strike": 0.06,
            "quadrature_intervals": 40,
        },
    },
)

par_low = (cms_std.valuation(mkt_low).par_rate_or_spread or 0.0) * 100.0
par_high = (cms_std.valuation(mkt_high).par_rate_or_spread or 0.0) * 100.0
par_tight = (cms_tight.valuation(mkt_high).par_rate_or_spread or 0.0) * 100.0
trunc_bp = (par_tight - par_high) * 100.0

print(f"Flat 4.00% curve | CMS par @  45bp vol : {par_low:.4f}%")
print(f"Flat 4.00% curve | CMS par @ 110bp vol : {par_high:.4f}%")
print(
    f"Truncated [2%, 6%] wing par @ 110bp    : {par_tight:.4f}% "
    f"({trunc_bp:+.2f} bp)"
)
