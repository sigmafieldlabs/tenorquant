import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0425,
        "USD.SOFR.OIS:1Y": 0.0410,
        "CM.FWD:RBOB:M27": 90.60,
        "CM.FWD:RBOB:Z27": 84.20,
        "CM.FWD:WTI:M27": 72.60,
        "CM.FWD:WTI:Z27": 70.20,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["6M", "1Y"],
        },
        {
            "type": "commodity_forward_curve",
            "index": "RBOB",
            "contract_months": ["M27", "Z27"],
        },
        {
            "type": "commodity_forward_curve",
            "index": "WTI",
            "contract_months": ["M27", "Z27"],
        },
    ],
)


def make_crack(tid: str, corr: float, exact: bool) -> tq.Trade:
    return tq.Trade.from_payload(
        tid,
        {
            "type": "commodity_spread_option",
            "leg1_index": "RBOB",
            "leg1_month": "M27",
            "leg1_vol": 0.34,
            "leg2_index": "WTI",
            "leg2_month": "M27",
            "leg2_vol": 0.30,
            "expiry_date": "2027-05-25",
            "quantity": 100_000.0,
            "strike": 18.00,
            "correlation": corr,
            "call": True,
            "use_exact_quadrature": exact,
            "long": True,
        },
    )


k_88 = make_crack("CRACK-KIRK-88", 0.88, False)
q_88 = make_crack("CRACK-QUAD-88", 0.88, True)
k_40 = make_crack("CRACK-KIRK-40", 0.40, False)
q_40 = make_crack("CRACK-QUAD-40", 0.40, True)

vk88 = k_88.valuation(market)
vq88 = q_88.valuation(market)
vk40 = k_40.valuation(market)
vq40 = q_40.valuation(market)
fwd_sp = vq88.par_rate_or_spread or 0.0

print(
    f"M27 RBOB-WTI Crack (fwd {fwd_sp:.2f}, rho=0.88) : "
    f"Kirk {vk88.pv:,.2f} | Exact GH {vq88.pv:,.2f} USD"
)
print(
    f"M27 RBOB-WTI Crack (fwd {fwd_sp:.2f}, rho=0.40) : "
    f"Kirk {vk40.pv:,.2f} | Exact GH {vq40.pv:,.2f} USD"
)
print(q_88.risk(market))
