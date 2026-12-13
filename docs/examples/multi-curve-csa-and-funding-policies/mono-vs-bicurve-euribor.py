import tenorquant as tq

tenors = ["1Y", "2Y", "5Y", "10Y"]
quotes = tq.Quotes.from_pairs(
    "2026-12-12",
    {
        "EUR.ESTR.OIS:1Y": 0.0220,
        "EUR.ESTR.OIS:2Y": 0.0215,
        "EUR.ESTR.OIS:5Y": 0.0225,
        "EUR.ESTR.OIS:10Y": 0.0245,
        "EUR.EURIBOR.6M.IRS:1Y": 0.0248,
        "EUR.EURIBOR.6M.IRS:2Y": 0.0246,
        "EUR.EURIBOR.6M.IRS:5Y": 0.0260,
        "EUR.EURIBOR.6M.IRS:10Y": 0.0282,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {"type": "rate_curve", "convention": "EUR.ESTR.OIS", "tenors": tenors},
        {
            "type": "ibor_curve",
            "convention": "EUR.EURIBOR.6M.IRS",
            "tenors": tenors,
            "interpolation": "monotone_convex",
        },
    ],
)

par_irs = tq.Trade.from_payload(
    "EUR-IRS-PAR",
    {
        "type": "ibor_swap",
        "convention": "EUR.EURIBOR.6M.IRS",
        "tenor": "5Y",
        "notional": 10_000_000.0,
        "fixed_or_spread": 0.0260,
        "pay_first": True,
    },
)
itm_bi = tq.Trade.from_payload(
    "EUR-IRS-ITM",
    {
        "type": "ibor_swap",
        "convention": "EUR.EURIBOR.6M.IRS",
        "tenor": "5Y",
        "notional": 10_000_000.0,
        "fixed_or_spread": 0.0220,
        "pay_first": True,
    },
)
itm_mono = itm_bi.with_policy(
    {"curve_framework": "mono_curve", "discount_curve_id": "EUR.EURIBOR.6M"}
)

pv_par = par_irs.valuation(market).pv
if abs(pv_par) < 1e-8:
    pv_par = 0.0
pv_bi = itm_bi.valuation(market).pv
pv_mono = itm_mono.valuation(market).pv
bi_risk = itm_bi.risk(market)

print(f"5Y Par IRS (2.60%) : PV {pv_par:+.2f} EUR")
print(f"5Y ITM Bi-Curve    : PV {pv_bi:+.2f} EUR")
print(f"5Y ITM Mono-Curve  : PV {pv_mono:+.2f} EUR")
print(bi_risk)
bi_risk.show()
