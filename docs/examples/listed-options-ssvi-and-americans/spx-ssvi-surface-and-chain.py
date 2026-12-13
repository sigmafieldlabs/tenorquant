import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:3M": 0.0435,
        "USD.SOFR.OIS:6M": 0.0425,
        "USD.SOFR.OIS:1Y": 0.0410,
        "USD.SOFR.OIS:2Y": 0.0395,
        "EQ.SPOT:SPX": 5900.0,
        "EQ.FWD:SPX:3M": 5942.0,
        "EQ.FWD:SPX:6M": 5982.0,
        "EQ.FWD:SPX:1Y": 6060.0,
        "EQOPT:CBOE.SPX.OPT:H27:5500": 0.2240,
        "EQOPT:CBOE.SPX.OPT:H27:5900": 0.1720,
        "EQOPT:CBOE.SPX.OPT:H27:6300": 0.1460,
        "EQOPT:CBOE.SPX.OPT:M27:5500": 0.2280,
        "EQOPT:CBOE.SPX.OPT:M27:5900": 0.1790,
        "EQOPT:CBOE.SPX.OPT:M27:6300": 0.1540,
        "EQOPT:CBOE.SPX.OPT:Z27:5500": 0.2320,
        "EQOPT:CBOE.SPX.OPT:Z27:5900": 0.1860,
        "EQOPT:CBOE.SPX.OPT:Z27:6300": 0.1630,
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
        {
            "type": "equity_ssvi_surface",
            "contract_id": "CBOE.SPX.OPT",
            "expiries": ["H27", "M27", "Z27"],
            "strikes": [5500.0, 5900.0, 6300.0],
        },
    ],
)

m27_date = "2027-06-18"
m27_fwd = market.equity_forward("SPX", m27_date)
print(f"M27 (2027-06-18) SPX forward : {m27_fwd:,.2f}")
for k in [5300.0, 5500.0, 5700.0, 5900.0, 6100.0, 6300.0]:
    iv = market.equity_vol("CBOE.SPX.OPT", m27_date, k) * 100.0
    print(f"  Strike {k:6.1f} -> SSVI implied vol {iv:5.2f}%")

put_5500 = tq.Trade.index_option(
    "SPX-M27-5500P",
    "CBOE.SPX.OPT",
    "M27",
    strike=5500.0,
    call=False,
    contracts=10.0,
    long=True,
)
call_6300 = tq.Trade.index_option(
    "SPX-M27-6300C",
    "CBOE.SPX.OPT",
    "M27",
    strike=6300.0,
    call=True,
    contracts=10.0,
    long=True,
)

pv_put = put_5500.valuation(market).pv
pv_call = call_6300.valuation(market).pv
print(f"10x SPX M27 5500 Put  ($100x) : {pv_put:,.2f} USD")
print(f"10x SPX M27 6300 Call ($100x) : {pv_call:,.2f} USD")

risk = put_5500.risk(market)
print(risk)
risk.show()
