import tenorquant as tq

tenors = ["1Y", "2Y", "5Y", "10Y"]
quotes = tq.Quotes.from_pairs(
    "2026-12-12",
    {
        "USD.SOFR.OIS:1Y": 0.0430,
        "USD.SOFR.OIS:2Y": 0.0415,
        "USD.SOFR.OIS:5Y": 0.0405,
        "USD.SOFR.OIS:10Y": 0.0420,
        "EUR.ESTR.OIS:1Y": 0.0220,
        "EUR.ESTR.OIS:2Y": 0.0215,
        "EUR.ESTR.OIS:5Y": 0.0225,
        "EUR.ESTR.OIS:10Y": 0.0245,
        "FX.SPOT:EURUSD": 1.0650,
        "EURUSD.XCS:1Y": -0.0018,
        "EURUSD.XCS:2Y": -0.0020,
        "EURUSD.XCS:5Y": -0.0024,
        "EURUSD.XCS:10Y": -0.0026,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {"type": "rate_curve", "convention": "USD.SOFR.OIS", "tenors": tenors},
        {"type": "rate_curve", "convention": "EUR.ESTR.OIS", "tenors": tenors},
        {"type": "fx_spot", "pair": "EURUSD"},
        {
            "type": "xcs_curve",
            "base_ois_convention": "EUR.ESTR.OIS",
            "quote_ois_convention": "USD.SOFR.OIS",
            "tenors": tenors,
        },
    ],
)

usd_clean = tq.Trade.ois(
    "USD-5Y-ITM",
    "USD.SOFR.OIS",
    "5Y",
    notional=20_000_000.0,
    fixed_rate=0.0360,
    pay_fixed=True,
)
usd_eur_csa = usd_clean.with_policy(
    {"curve_framework": "multi_curve_csa", "collateral_currency": "EUR"}
)
usd_exp_fva = usd_clean.with_policy(
    {"funding_mode": "explicit_fva", "funding_spread": 0.0080}
)
usd_funded = usd_clean.with_policy(
    {"funding_mode": "discount_on_funding", "funding_spread": 0.0080}
)

pv_usd = usd_clean.valuation(market).pv
pv_eur_csa = usd_eur_csa.valuation(market).pv
pv_funded = usd_funded.valuation(market).pv
fva = usd_exp_fva.valuation(market).pv - pv_funded

csa_risk = usd_eur_csa.risk(market)
i_xcs = csa_risk.quote_keys.index("EURUSD.XCS:5Y")
xcs_5y = float(csa_risk.delta[i_xcs])

print(f"USD CSA clean PV   : {pv_usd:+.2f} USD")
print(
    f"EUR CSA PV         : {pv_eur_csa:+.2f} USD"
    f" | EURUSD.XCS:5Y delta {xcs_5y:+.2f} USD/bp"
)
print(
    f"Funded (+80bp) PV  : {pv_funded:+.2f} USD | Explicit FVA {fva:+.2f} USD"
)
