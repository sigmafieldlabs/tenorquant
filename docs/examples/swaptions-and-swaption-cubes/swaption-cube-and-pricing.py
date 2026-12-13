import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0418,
        "USD.SOFR.OIS:2Y": 0.0402,
        "USD.SOFR.OIS:5Y": 0.0388,
        "USD.SOFR.OIS:10Y": 0.0398,
        "USD.SOFR.OIS:15Y": 0.0406,
        "SWAPTION:USD.SOFR.OIS:1Yx5Y": 0.0086,
        "SWAPTION:USD.SOFR.OIS:1Yx10Y": 0.0082,
        "SWAPTION:USD.SOFR.OIS:2Yx5Y": 0.0089,
        "SWAPTION:USD.SOFR.OIS:2Yx10Y": 0.0085,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y", "10Y", "15Y"],
        },
        {
            "type": "swaption_atm_cube",
            "convention": "USD.SOFR.OIS",
            "expiries": ["1Y", "2Y"],
            "swap_tenors": ["5Y", "10Y"],
            "model": {"type": "normal"},
        },
    ],
)

phys = {"type": "physical"}
atm_pay = tq.Trade.swaption(
    "SWPT-1Yx5Y-ATM-P",
    "USD.SOFR.OIS",
    "1Y",
    "5Y",
    notional=10_000_000.0,
    payer=True,
    settlement=phys,
)
atm_rec = tq.Trade.swaption(
    "SWPT-1Yx5Y-ATM-R",
    "USD.SOFR.OIS",
    "1Y",
    "5Y",
    notional=10_000_000.0,
    payer=False,
    settlement=phys,
)
otm_pay = tq.Trade.swaption(
    "SWPT-1Yx5Y-410-P",
    "USD.SOFR.OIS",
    "1Y",
    "5Y",
    notional=10_000_000.0,
    strike=0.0410,
    payer=True,
    settlement=phys,
)
interp = tq.Trade.swaption(
    "SWPT-18Mx7Y-ATM",
    "USD.SOFR.OIS",
    "18M",
    "7Y",
    notional=10_000_000.0,
    payer=True,
    settlement=phys,
)

v_pay = atm_pay.valuation(market)
v_rec = atm_rec.valuation(market)
v_otm = otm_pay.valuation(market)
v_int = interp.valuation(market)
f_1x5 = (v_pay.par_rate_or_spread or 0.0) * 100.0
f_int = v_int.par_rate_or_spread or 0.0
vol_int = market.swaption_vol("USD.SOFR.OIS", 1.5, 7.0, f_int, f_int) * 1e4

print(
    f"1Yx5Y fwd par : {f_1x5:.4f}% | ATM Payer : ${v_pay.pv:.2f}"
    f" | ATM Rec : ${v_rec.pv:.2f}"
)
print(
    f"1Yx5Y 4.10% P : ${v_otm.pv:.2f} | 18Mx7Y ATM : ${v_int.pv:.2f}"
    f" ({vol_int:.2f} bp)"
)
risk = otm_pay.risk(market)
print(risk)
risk.show()
