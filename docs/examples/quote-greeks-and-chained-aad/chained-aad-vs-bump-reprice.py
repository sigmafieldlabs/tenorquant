import tenorquant as tq

base_pairs = {
    "USD.SOFR.OIS:1Y": 0.0418,
    "USD.SOFR.OIS:2Y": 0.0402,
    "USD.SOFR.OIS:5Y": 0.0388,
    "EUR.ESTR.OIS:1Y": 0.0238,
    "EUR.ESTR.OIS:2Y": 0.0228,
    "EUR.ESTR.OIS:5Y": 0.0224,
    "FX.SPOT:EURUSD": 1.0850,
    "EURUSD.XCS:1Y": -0.0012,
    "EURUSD.XCS:2Y": -0.0015,
    "EURUSD.XCS:5Y": -0.0018,
}
stages = [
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
]

market = tq.Market.calibrate(
    tq.Quotes.from_pairs("2026-11-20", base_pairs), stages=stages
)
xcs = tq.Trade.rfr_xcs(
    "EURUSD-XCS-3Y",
    "EUR.ESTR.OIS",
    "USD.SOFR.OIS",
    "3Y",
    base_notional=25_000_000.0,
    base_spread=0.0010,
    initial_fx_rate=1.0850,
    pay_base=True,
)
risk = xcs.risk(market)
aad_map = dict(zip(risk.quote_keys, risk.delta))

check_keys = [
    "USD.SOFR.OIS:2Y",
    "USD.SOFR.OIS:5Y",
    "EUR.ESTR.OIS:2Y",
    "EUR.ESTR.OIS:5Y",
    "EURUSD.XCS:2Y",
    "EURUSD.XCS:5Y",
]
h = 0.5e-4
for key in check_keys:
    up = dict(base_pairs)
    dn = dict(base_pairs)
    up[key] += h
    dn[key] -= h
    m_up = tq.Market.calibrate(
        tq.Quotes.from_pairs("2026-11-20", up), stages=stages
    )
    m_dn = tq.Market.calibrate(
        tq.Quotes.from_pairs("2026-11-20", dn), stages=stages
    )
    pv_diff = xcs.valuation(m_up).pv - xcs.valuation(m_dn).pv
    fd_1bp = pv_diff / (2.0 * h) * 1e-4
    aad_1bp = aad_map[key]
    diff = abs(aad_1bp - fd_1bp)
    print(
        f"{key:<16} | AAD {aad_1bp:+8.2f} | "
        f"Central FD {fd_1bp:+8.2f} | Diff {diff:.4f} USD"
    )

print(risk)
risk.show()
