import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-12-15",
    {
        "USD.SOFR.OIS:1Y": 0.0400,
        "USD.SOFR.OIS:2Y": 0.0400,
        "USD.SOFR.OIS:5Y": 0.0400,
        "GBP.SONIA.OIS:1Y": 0.0400,
        "GBP.SONIA.OIS:2Y": 0.0400,
        "GBP.SONIA.OIS:5Y": 0.0400,
        "JPY.TONA.OIS:1Y": 0.0085,
        "JPY.TONA.OIS:2Y": 0.0095,
        "JPY.TONA.OIS:5Y": 0.0110,
        "CHF.SARON.OIS:1Y": 0.0120,
        "CHF.SARON.OIS:2Y": 0.0125,
        "CHF.SARON.OIS:5Y": 0.0135,
        "SEK.SIOR.OIS:1Y": 0.0250,
        "SEK.SIOR.OIS:2Y": 0.0245,
        "SEK.SIOR.OIS:5Y": 0.0240,
    },
)

tenors = ["1Y", "2Y", "5Y"]
convs = [
    "USD.SOFR.OIS",
    "GBP.SONIA.OIS",
    "JPY.TONA.OIS",
    "CHF.SARON.OIS",
    "SEK.SIOR.OIS",
]
stages = [
    {"type": "rate_curve", "convention": c, "tenors": tenors} for c in convs
]
market = tq.Market.calibrate(quotes, allow_provisional=True, stages=stages)

z_usd = market.zero_rate("USD", "2031-12-15") * 100.0
z_gbp = market.zero_rate("GBP", "2031-12-15") * 100.0
z_jpy = market.zero_rate("JPY", "2031-12-15") * 100.0

chf_lch = tq.Trade.ois(
    "CHF-LCH-2D",
    "CHF.SARON.OIS",
    "5Y",
    notional=10_000_000.0,
    fixed_rate=0.0120,
    clearing_profile="LCH.CHF.SARON.OIS",
)
chf_eux = tq.Trade.ois(
    "CHF-EUX-0D",
    "CHF.SARON.OIS",
    "5Y",
    notional=10_000_000.0,
    fixed_rate=0.0120,
    clearing_profile="EUREX.CHF.SARON.OIS.0D",
)
pv_lch = chf_lch.valuation(market).pv
pv_eux = chf_eux.valuation(market).pv

print(f"Calibrated curves : {','.join(market.curve_ids())}")
print(
    f"5Y zero @ 4% par  : USD={z_usd:.4f}% | GBP={z_gbp:.4f}%"
    f" | JPY={z_jpy:.4f}%"
)
print(
    f"CHF 5Y CCP lag    : LCH(2D)={pv_lch:+.2f} CHF"
    f" | Eurex(0D)={pv_eux:+.2f} CHF"
)
