import tenorquant as tq


def clean_zero(x: float) -> float:
    return 0.0 if abs(x) < 1e-5 else abs(x)


quotes = tq.datasets.desk_quotes()
market = tq.datasets.calibrate_desk_market(quotes)

ois_par = tq.Trade.ois(
    "PAR-OIS-5Y",
    "USD.SOFR.OIS",
    "5Y",
    notional=10_000_000.0,
    fixed_rate=0.0388,
    pay_fixed=True,
)
ois_err = clean_zero(ois_par.valuation(market).pv)

fx_c = tq.Trade.fx_option(
    "FX-C", "EURUSD", "1Y", strike=1.0950, base_notional=10_000_000.0, call=True
)
fx_p = tq.Trade.fx_option(
    "FX-P",
    "EURUSD",
    "1Y",
    strike=1.0950,
    base_notional=10_000_000.0,
    call=False,
)
fx_f = tq.Trade.fx_forward(
    "FX-F",
    "EURUSD",
    "1Y",
    base_notional=10_000_000.0,
    fixed_forward=1.0950,
)
fx_pcp_err = clean_zero(
    (fx_c.valuation(market).pv - fx_p.valuation(market).pv)
    - fx_f.valuation(market).pv
)

eq_c = tq.Trade.index_option(
    "SPX-C", "CBOE.SPX.OPT", "M27", strike=5900.0, call=True, contracts=10.0
)
eq_p = tq.Trade.index_option(
    "SPX-P", "CBOE.SPX.OPT", "M27", strike=5900.0, call=False, contracts=10.0
)
eq_f = tq.Trade.from_payload(
    "SPX-F",
    {
        "type": "index_forward",
        "index": "SPX",
        "expiry_or_tenor": "2027-06-17",
        "strike": 5900.0,
        "multiplier": 1000.0,
        "long": True,
    },
)
eq_pcp_err = clean_zero(
    (eq_c.valuation(market).pv - eq_p.valuation(market).pv)
    - eq_f.valuation(market).pv
)

cds_b = tq.Trade.cds(
    "CDS-BUY",
    "ACME.SNRFOR.USD.XR14",
    "2031-12-20",
    notional=10_000_000.0,
    coupon=0.0100,
    protection_buyer=True,
)
cds_s = tq.Trade.cds(
    "CDS-SELL",
    "ACME.SNRFOR.USD.XR14",
    "2031-12-20",
    notional=10_000_000.0,
    coupon=0.0100,
    protection_buyer=False,
)
cds_sym_err = clean_zero(
    cds_b.valuation(market).pv + cds_s.valuation(market).pv
)

print(f"5Y OIS par-quote calibration residual : {ois_err:.4f} USD")
print(f"1Y EURUSD FX put-call parity residual : {fx_pcp_err:.4f} USD")
print(f"M27 SPX equity put-call parity error  : {eq_pcp_err:.4f} USD")
print(f"5Y ACME CDS buyer+seller zero-sum err : {cds_sym_err:.4f} USD")
