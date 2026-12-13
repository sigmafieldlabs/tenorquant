import tenorquant as tq

pairs = {
    "USD.SOFR.OIS:1Y": 0.0418,
    "USD.SOFR.OIS:2Y": 0.0402,
    "USD.SOFR.OIS:5Y": 0.0388,
    "USD.SOFR.OIS:10Y": 0.0398,
    "EUR.ESTR.OIS:1Y": 0.0238,
    "EUR.ESTR.OIS:2Y": 0.0228,
    "FX.SPOT:EURUSD": 1.0850,
    "FXOPT:EURUSD:1Y:ATM": 0.0845,
    "FXOPT:EURUSD:1Y:25RR": -0.0095,
    "FXOPT:EURUSD:1Y:25BF": 0.0032,
}
market = tq.Market.calibrate(
    tq.Quotes.from_pairs("2026-11-20", pairs),
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y", "10Y"],
        },
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["1Y", "2Y"],
        },
        {"type": "fx_spot", "pair": "EURUSD"},
        {"type": "fx_vol_surface", "pair": "EURUSD", "expiries": ["1Y"]},
    ],
)

book = tq.Book.from_trades(
    [
        tq.Trade.fx_option(
            "EURUSD-CALL-1Y",
            "EURUSD",
            "1Y",
            strike=1.1300,
            base_notional=25_000_000.0,
            call=True,
            desk="FX Vol",
        ),
        tq.Trade.ois(
            "USD-OIS-10Y",
            "USD.SOFR.OIS",
            "10Y",
            notional=25_000_000.0,
            fixed_rate=0.0398,
            pay_fixed=False,
            desk="Rates",
        ),
    ]
)

risk = book.risk(market, reporting_currency="USD", gamma=True)
keys = risk.quote_keys
idx = {k: i for i, k in enumerate(keys)}
g = risk.gamma

print("Diagonal Gamma (USD / +1 bp^2):")
for k in [
    "FX.SPOT:EURUSD",
    "FXOPT:EURUSD:1Y:ATM",
    "USD.SOFR.OIS:10Y",
]:
    i = idx[k]
    print(f"  {k:<22} : {g[i][i]:+8.4f}")

print("Off-Diagonal Cross-Gamma (USD / +1 bp^2):")
for k1, k2 in [
    ("FX.SPOT:EURUSD", "FXOPT:EURUSD:1Y:ATM"),
    ("FX.SPOT:EURUSD", "USD.SOFR.OIS:1Y"),
    ("USD.SOFR.OIS:1Y", "FXOPT:EURUSD:1Y:ATM"),
]:
    i, j = idx[k1], idx[k2]
    label = f"{k1} x {k2}"
    print(f"  {label:<45} : {g[i][j]:+8.4f}")

print(risk)
risk.show()
