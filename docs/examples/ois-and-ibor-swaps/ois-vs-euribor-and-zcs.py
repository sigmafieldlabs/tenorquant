import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "EUR.ESTR.OIS:1Y": 0.0245,
        "EUR.ESTR.OIS:2Y": 0.0235,
        "EUR.ESTR.OIS:5Y": 0.0230,
        "EUR.ESTR.OIS:10Y": 0.0242,
        "EUR.EURIBOR.6M.IRS:1Y": 0.0265,
        "EUR.EURIBOR.6M.IRS:2Y": 0.0256,
        "EUR.EURIBOR.6M.IRS:5Y": 0.0254,
        "EUR.EURIBOR.6M.IRS:10Y": 0.0268,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["1Y", "2Y", "5Y", "10Y"],
        },
        {
            "type": "ibor_curve",
            "convention": "EUR.EURIBOR.6M.IRS",
            "tenors": ["1Y", "2Y", "5Y", "10Y"],
        },
    ],
)

ois = tq.Trade.ois(
    "ESTR-5Y",
    "EUR.ESTR.OIS",
    "5Y",
    notional=20_000_000.0,
    fixed_rate=0.0220,
    pay_fixed=True,
)
ois_val = ois.valuation(market)

irs = tq.Trade.from_payload(
    "EURIBOR6M-5Y",
    {
        "type": "ibor_swap",
        "convention": "EUR.EURIBOR.6M.IRS",
        "tenor": "5Y",
        "notional": 20_000_000.0,
        "fixed_or_spread": 0.0244,
        "pay_first": True,
    },
)
irs_val = irs.valuation(market)

basis = tq.Trade.from_payload(
    "EUR-6M-ESTR-BASIS-5Y",
    {
        "type": "ibor_swap",
        "convention": "EUR.EURIBOR.6M.IRS",
        "second_convention": "EUR.ESTR.OIS",
        "tenor": "5Y",
        "notional": 20_000_000.0,
        "pay_first": False,
    },
)
basis_sp = (basis.valuation(market).par_rate_or_spread or 0.0) * 10_000.0

zcs = tq.Trade.from_payload(
    "EUR-ZCS-5Y",
    {
        "type": "zero_coupon_swap",
        "currency": "EUR",
        "tenor_or_maturity": "5Y",
        "notional": 20_000_000.0,
        "day_count": "act_365_f",
        "pay_fixed": True,
    },
)
zcs_par = (zcs.valuation(market).par_rate_or_spread or 0.0) * 100.0

ois_par = (ois_val.par_rate_or_spread or 0.0) * 100.0
irs_par = (irs_val.par_rate_or_spread or 0.0) * 100.0
print(
    f"5Y ESTR OIS (2.20% K)    : PV {ois_val.pv:+.2f} EUR | Par {ois_par:.4f}%"
)
print(
    f"5Y 6M-Euribor (2.44% K)  : PV {irs_val.pv:+.2f} EUR | Par {irs_par:.4f}%"
)
print(f"5Y Euribor/ESTR Basis    : Par spread {basis_sp:+.2f} bps")
print(f"5Y EUR Zero-Coupon Swap  : Par rate   {zcs_par:.4f}%")
print(irs.risk(market))
