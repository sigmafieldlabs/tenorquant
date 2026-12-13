import tenorquant as tq

quotes = tq.datasets.g10_cross_currency_next_quotes()
market = tq.datasets.calibrate_g10_market(quotes)

const_xcs = tq.Trade.rfr_xcs(
    "GBPUSD-CONST-5Y",
    "GBP.SONIA.OIS",
    "USD.SOFR.OIS",
    "5Y",
    base_notional=10_000_000.0,
    initial_fx_rate=1.2200,
    base_spread=-0.0012,
    pay_base=False,
    trade_date="2026-11-18",
)
mtm_xcs = tq.Trade.from_payload(
    "GBPUSD-MTM-5Y",
    {
        "type": "mtm_cross_currency_swap",
        "base_ois_convention": "GBP.SONIA.OIS",
        "quote_ois_convention": "USD.SOFR.OIS",
        "tenor": "5Y",
        "base_notional": 10_000_000.0,
        "base_spread": -0.0012,
        "pay_base": False,
        "clearing_profile": "INTERDEALER.RFR.XCS.2D",
        "trade_date": "2026-11-18",
    },
)

pv_c = const_xcs.valuation(market).pv
pv_m = mtm_xcs.valuation(market).pv

print(f"Seasoned Const-Notional XCS (FX0=1.2200) PV : {pv_c:+,.2f} USD")
print(f"Principal-Resetting MTM XCS              PV : {pv_m:+,.2f} USD")
risk = const_xcs.risk(market)
print(risk)
risk.show()
