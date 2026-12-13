import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0450,
        "USD.SOFR.OIS:3Y": 0.0430,
        "USD.SOFR.OIS:5Y": 0.0420,
        "EUR.ESTR.OIS:1Y": 0.0280,
        "EUR.ESTR.OIS:3Y": 0.0268,
        "EUR.ESTR.OIS:5Y": 0.0260,
        "FX.SPOT:EURUSD": 1.0800,
        "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0120,
        "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0145,
        "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0165,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "3Y", "5Y"],
        },
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["1Y", "3Y", "5Y"],
        },
        {"type": "fx_spot", "pair": "EURUSD"},
        {
            "type": "cds_curve",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "terms": ["1Y", "3Y", "5Y"],
            "running_coupon": 0.01,
            "recovery_rate": 0.40,
        },
    ],
)

for fx_jump in [-0.20, 0.00, 0.15]:
    qcds = tq.Trade.from_payload(
        "ACME-QCDS-EUR",
        {
            "type": "quanto_cds",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "settlement_currency": "EUR",
            "maturity_or_tenor": "2031-12-20",
            "notional_settle_ccy": 10_000_000.0,
            "running_coupon": 0.0100,
            "recovery_rate": 0.40,
            "fx_jump_on_default": fx_jump,
            "protection_buyer": True,
        },
    )
    val = qcds.valuation(market)
    par_bp = (val.par_rate_or_spread or 0.0) * 10_000.0
    print(
        f"EUR Quanto CDS (fx_jump={fx_jump:+.2f}) : "
        f"PV {val.pv:+,.2f} EUR | Par {par_bp:.2f} bp"
    )
