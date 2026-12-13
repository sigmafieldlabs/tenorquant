import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0432,
        "EUR.ESTR.OIS:6M": 0.0246,
        "FX.SPOT:EURUSD": 1.0850,
        "FXOPT:EURUSD:6M:ATM": 0.0805,
        "FXOPT:EURUSD:6M:25RR": -0.0120,
        "FXOPT:EURUSD:6M:25BF": 0.0030,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {"type": "rate_curve", "convention": "USD.SOFR.OIS", "tenors": ["6M"]},
        {"type": "rate_curve", "convention": "EUR.ESTR.OIS", "tenors": ["6M"]},
        {"type": "fx_spot", "pair": "EURUSD"},
        {"type": "fx_vol_surface", "pair": "EURUSD", "expiries": ["6M"]},
    ],
)

dig_analytic = tq.Trade.from_payload(
    "DIG-ANALYTIC",
    {
        "type": "fx_digital",
        "pair": "EURUSD",
        "expiry_or_tenor": "6M",
        "strike": 1.0600,
        "payout": 1_000_000.0,
        "call": False,
        "cash_or_nothing": True,
    },
)
dig_spread = tq.Trade.from_payload(
    "DIG-SPREAD-50PIP",
    {
        "type": "fx_digital",
        "pair": "EURUSD",
        "expiry_or_tenor": "6M",
        "strike": 1.0600,
        "payout": 1_000_000.0,
        "call": False,
        "cash_or_nothing": True,
        "call_spread_width": 0.0050,
    },
)

pv_an = dig_analytic.valuation(market).pv
pv_sp = dig_spread.valuation(market).pv
skew_adj = pv_sp - pv_an


def rr_vega(t: tq.Trade) -> float:
    r = t.risk(market)
    return sum(
        float(v)
        for k, v in zip(r.quote_keys, r.delta)
        if k == "FXOPT:EURUSD:6M:25RR"
    )


print(f"Flat-Strike Analytic Digital Put : {pv_an:,.2f} USD")
print(f"50-pip Put-Spread Digital Put    : {pv_sp:,.2f} USD")
print(f"Digital skew adjustment (-dVol/dK): {skew_adj:+,.2f} USD")
print(
    f"25RR Risk-Reversal Vega : Analytic {rr_vega(dig_analytic):+.2f} vs "
    f"Spread {rr_vega(dig_spread):+.2f} USD/bp"
)
