import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0422,
        "USD.SOFR.OIS:1Y": 0.0405,
        "USD.SOFR.OIS:2Y": 0.0390,
        "USD.SOFR.OIS:3Y": 0.0386,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["6M", "1Y", "2Y", "3Y"],
        }
    ],
)

raw_stir = tq.Trade.from_payload(
    "SR3-2YX3M-RAW",
    {
        "type": "stir_future",
        "convention": "USD.SOFR.OIS",
        "start_tenor": "2Y",
        "length_tenor": "3M",
        "quoted_price": 96.2000,
        "contracts": 40.0,
        "contract_notional": 1_000_000.0,
        "convexity_adjustment": 0.0,
        "long": True,
    },
)
adj_stir = tq.Trade.from_payload(
    "SR3-2YX3M-CONV",
    {
        "type": "stir_future",
        "convention": "USD.SOFR.OIS",
        "start_tenor": "2Y",
        "length_tenor": "3M",
        "quoted_price": 96.2000,
        "contracts": 40.0,
        "contract_notional": 1_000_000.0,
        "convexity_adjustment": 0.0300,
        "long": True,
    },
)

v_raw = raw_stir.valuation(market)
v_adj = adj_stir.valuation(market)
px_raw = v_raw.par_rate_or_spread or 0.0
px_adj = v_adj.par_rate_or_spread or 0.0

print(
    f"Unadjusted 2Yx3M STIR : Fair IMM {px_raw:.4f} | "
    f"Impl rate {100.0 - px_raw:.4f}% | PV {v_raw.pv:+.2f} USD"
)
print(
    f"Convexity-adj (+3bp)  : Fair IMM {px_adj:.4f} | "
    f"Impl rate {100.0 - px_adj:.4f}% | PV {v_adj.pv:+.2f} USD"
)
print(f"Convexity PV drag     : {v_adj.pv - v_raw.pv:+.2f} USD")
