import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:3M": 0.0435,
        "USD.SOFR.OIS:6M": 0.0425,
        "USD.SOFR.OIS:1Y": 0.0410,
        "USD.SOFR.OIS:2Y": 0.0395,
        "EQ.SPOT:SPX": 5900.00,
        "EQ.FWD:SPX:3M": 5943.00,
        "EQ.FWD:SPX:6M": 5985.00,
        "EQ.FWD:SPX:1Y": 6065.00,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["3M", "6M", "1Y", "2Y"],
        },
        {"type": "equity_spot", "index": "SPX"},
        {
            "type": "equity_dividend_curve",
            "index": "SPX",
            "tenors": ["3M", "6M", "1Y"],
        },
    ],
)

fwd_payload = {
    "type": "index_forward",
    "index": "SPX",
    "expiry_or_tenor": "1Y",
    "strike": 6000.00,
    "multiplier": 100.0,
    "long": True,
}
fwd_clean = tq.Trade.from_payload("SPX-FWD-1Y-CLEAN", fwd_payload)
fwd_escrow = tq.Trade.from_payload(
    "SPX-FWD-1Y-DIV",
    fwd_payload,
    convention_overrides={
        "equity_repo_spread": 0.0050,
        "discrete_dividends": [
            {"ex_date": "2027-03-19", "amount": 25.0},
            {"ex_date": "2027-06-18", "amount": 25.0},
        ],
    },
)
es_fut = tq.Trade.from_payload(
    "ES-Z27-2X",
    {
        "type": "index_future",
        "contract_id": "CME.ES.FUT",
        "expiry_or_month": "Z27",
        "quoted_price": 6000.00,
        "contracts": 2.0,
        "long": True,
    },
)

v_clean = fwd_clean.valuation(market)
v_escrow = fwd_escrow.valuation(market)
v_fut = es_fut.valuation(market)

f_clean = v_clean.par_rate_or_spread or 0.0
f_escrow = v_escrow.par_rate_or_spread or 0.0
f_fut = v_fut.par_rate_or_spread or 0.0

print(
    f"OTC 1Y SPX Fwd (continuous)  : Fair {f_clean:,.2f} | "
    f"PV {v_clean.pv:+,.2f} USD"
)
print(
    f"OTC 1Y SPX Fwd (divs + repo) : Fair {f_escrow:,.2f} | "
    f"PV {v_escrow.pv:+,.2f} USD"
)
print(
    f"CME E-mini ES Z27 (2x $50)   : Fair {f_fut:,.2f} | "
    f"VM {v_fut.pv:+,.2f} USD"
)
risk = fwd_clean.risk(market)
print(risk)
risk.show()
