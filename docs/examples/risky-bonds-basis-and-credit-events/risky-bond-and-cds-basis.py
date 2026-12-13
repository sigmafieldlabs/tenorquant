import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0420,
        "USD.SOFR.OIS:3Y": 0.0402,
        "USD.SOFR.OIS:5Y": 0.0392,
        "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0085,
        "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0115,
        "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0140,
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
            "type": "cds_curve",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "terms": ["1Y", "3Y", "5Y"],
            "running_coupon": 0.01,
            "recovery_rate": 0.40,
        },
    ],
)

risky_bond = tq.Trade.from_payload(
    "ACME-BOND-5Y",
    {
        "type": "risky_bond",
        "credit_id": "ACME.SNRFOR.USD.XR14",
        "issue_date": "2026-11-20",
        "maturity_date": "2031-11-20",
        "coupon_rate": 0.0525,
        "notional": 10_000_000.0,
        "recovery_rate": 0.40,
    },
)
credit_asw = tq.Trade.from_payload(
    "ACME-ASW-5Y",
    {
        "type": "credit_asset_swap",
        "credit_id": "ACME.SNRFOR.USD.XR14",
        "issue_date": "2026-11-20",
        "maturity_date": "2031-11-20",
        "coupon_rate": 0.0525,
        "notional": 10_000_000.0,
        "recovery_rate": 0.40,
        "bond_clean_price": 98.40,
        "float_convention": "USD.SOFR.OIS",
        "market_value_mode": False,
    },
)

pv_bond = risky_bond.valuation(market).pv
asw_sp_bp = (credit_asw.valuation(market).par_rate_or_spread or 0.0) * 10_000.0
cds_5y_bp = 140.0
basis_bp = cds_5y_bp - asw_sp_bp

print(f"5.25% Risky Corporate Bond PV : {pv_bond:,.2f} USD")
print(f"Par-Par ASW Spread @ 98.40 Px : {asw_sp_bp:+.2f} bps")
print(f"5Y CDS - ASW Bond Basis       : {basis_bp:+.2f} bps")
