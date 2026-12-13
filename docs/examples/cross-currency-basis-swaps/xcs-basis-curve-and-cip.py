import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0425,
        "USD.SOFR.OIS:2Y": 0.0410,
        "USD.SOFR.OIS:5Y": 0.0395,
        "EUR.ESTR.OIS:1Y": 0.0245,
        "EUR.ESTR.OIS:2Y": 0.0235,
        "EUR.ESTR.OIS:5Y": 0.0230,
        "FX.SPOT:EURUSD": 1.0850,
        "EURUSD.XCS:1Y": -0.0018,
        "EURUSD.XCS:2Y": -0.0022,
        "EURUSD.XCS:5Y": -0.0026,
    },
)
mkt_basis = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        },
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        },
        {"type": "fx_spot", "pair": "EURUSD"},
        {
            "type": "xcs_curve",
            "base_ois_convention": "EUR.ESTR.OIS",
            "quote_ois_convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        },
    ],
)

d_5y = "2031-11-20"
spot = mkt_basis.fx_spot("EURUSD")
df_usd = mkt_basis.discount_factor("USD", d_5y)
df_eur_ois = mkt_basis.discount_factor("EUR", d_5y)
df_eur_csa = mkt_basis.curve_discount_factor("EURUSD.XCS.DISC", d_5y)

fwd_naive = tq.covered_interest_forward(spot, df_eur_ois, df_usd)
fwd_basis = tq.covered_interest_forward(spot, df_eur_csa, df_usd)
wedge_pips = (fwd_basis - fwd_naive) * 10_000.0

xcs_5y = tq.Trade.rfr_xcs(
    "EURUSD-XCS-5Y",
    "EUR.ESTR.OIS",
    "USD.SOFR.OIS",
    "5Y",
    base_notional=10_000_000.0,
    pay_base=True,
)
par_bp = (xcs_5y.valuation(mkt_basis).par_rate_or_spread or 0.0) * 10_000.0

print(f"5Y EUR DF (EUR-CSA vs USD-CSA) : {df_eur_ois:.6f} vs {df_eur_csa:.6f}")
print(f"5Y EURUSD Naive OIS-CIP Fwd    : {fwd_naive:.4f}")
print(
    f"5Y EURUSD Basis-Adjusted Fwd   : {fwd_basis:.4f} ({wedge_pips:+.1f} pips)"
)
print(f"Repriced 5Y EURUSD XCS Basis   : {par_bp:+.2f} bps")
