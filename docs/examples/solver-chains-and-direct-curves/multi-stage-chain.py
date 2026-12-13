import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-12-12",
    {
        "USD.SOFR.OIS:1Y": 0.0430,
        "USD.SOFR.OIS:2Y": 0.0415,
        "USD.SOFR.OIS:5Y": 0.0405,
        "EUR.ESTR.OIS:1Y": 0.0220,
        "EUR.ESTR.OIS:2Y": 0.0215,
        "EUR.ESTR.OIS:5Y": 0.0225,
        "EUR.EURIBOR.6M.IRS:1Y": 0.0248,
        "EUR.EURIBOR.6M.IRS:2Y": 0.0246,
        "EUR.EURIBOR.6M.IRS:5Y": 0.0260,
        "FX.SPOT:EURUSD": 1.0650,
        "EURUSD.XCS:1Y": -0.0018,
        "EURUSD.XCS:2Y": -0.0020,
        "EURUSD.XCS:5Y": -0.0024,
        "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0065,
        "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0082,
        "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0098,
        "SWAPTION:USD.SOFR.OIS:1Yx2Y": 0.0092,
        "SWAPTION:USD.SOFR.OIS:1Yx5Y": 0.0085,
    },
)

tenors = ["1Y", "2Y", "5Y"]
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "cds_curve",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "terms": ["1Y", "3Y", "5Y"],
            "running_coupon": 0.01,
            "recovery_rate": 0.40,
        },
        {
            "type": "xcs_curve",
            "base_ois_convention": "EUR.ESTR.OIS",
            "quote_ois_convention": "USD.SOFR.OIS",
            "tenors": tenors,
        },
        {
            "type": "swaption_atm_cube",
            "convention": "USD.SOFR.OIS",
            "expiries": ["1Y"],
            "swap_tenors": ["2Y", "5Y"],
            "model": {"type": "normal"},
        },
        {
            "type": "ibor_curve",
            "convention": "EUR.EURIBOR.6M.IRS",
            "tenors": tenors,
        },
        {"type": "fx_spot", "pair": "EURUSD"},
        {"type": "rate_curve", "convention": "USD.SOFR.OIS", "tenors": tenors},
        {"type": "rate_curve", "convention": "EUR.ESTR.OIS", "tenors": tenors},
    ],
)

rep = market.report()
print(rep)
rep.show()
