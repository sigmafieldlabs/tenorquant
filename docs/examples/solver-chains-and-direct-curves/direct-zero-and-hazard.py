import tenorquant as tq

base_pairs = {
    "ZERO:USD.SCRATCH:1Y": 0.0420,
    "ZERO:USD.SCRATCH:2Y": 0.0410,
    "ZERO:USD.SCRATCH:5Y": 0.0400,
    "ZERO:USD.SCRATCH:10Y": 0.0415,
    "HAZARD:ACME.SNRFOR.USD.XR14:1Y": 0.0120,
    "HAZARD:ACME.SNRFOR.USD.XR14:3Y": 0.0140,
    "HAZARD:ACME.SNRFOR.USD.XR14:5Y": 0.0165,
}
stages = [
    {
        "type": "direct_rate_curve",
        "curve_id": "USD.SCRATCH",
        "currency": "USD",
        "is_discount_default": True,
        "input_kind": "zero_rate",
        "compounding": "continuous",
        "day_count": "act_365_f",
        "interpolation": "linear_zero_rate",
        "pillars": ["1Y", "2Y", "5Y", "10Y"],
    },
    {
        "type": "direct_credit_curve",
        "credit_id": "ACME.SNRFOR.USD.XR14",
        "input_kind": "hazard_rate",
        "recovery_rate": 0.40,
        "interpolation": "log_linear",
        "pillars": ["1Y", "3Y", "5Y"],
    },
]
market = tq.Market.calibrate(
    tq.Quotes.from_pairs("2026-12-15", base_pairs), stages=stages
)

swap = tq.Trade.ois(
    "SCRATCH-OIS-5Y",
    "USD.SOFR.OIS",
    "5Y",
    notional=10_000_000.0,
    fixed_rate=0.0390,
    pay_fixed=True,
)
s_risk = swap.risk(market)
i_z5 = s_risk.quote_keys.index("ZERO:USD.SCRATCH:5Y")
aad_5y = float(s_risk.delta[i_z5])

bumped = dict(base_pairs)
bumped["ZERO:USD.SCRATCH:5Y"] += 1e-4
m_bump = tq.Market.calibrate(
    tq.Quotes.from_pairs("2026-12-15", bumped), stages=stages
)
fd_5y = swap.valuation(m_bump).pv - s_risk.pv

cds = tq.Trade.cds(
    "SCRATCH-CDS-5Y",
    "ACME.SNRFOR.USD.XR14",
    "5Y",
    notional=10_000_000.0,
    coupon=0.0100,
)
c_risk = cds.risk(market)
i_h5 = c_risk.quote_keys.index("HAZARD:ACME.SNRFOR.USD.XR14:5Y")
haz_5y = float(c_risk.delta[i_h5])

print(
    f"Direct OIS 5Y : PV {s_risk.pv:+.2f} USD"
    f" | AAD 5Y={aad_5y:+.2f} vs FD={fd_5y:+.2f}"
)
print(
    f"Direct CDS 5Y : PV {c_risk.pv:+.2f} USD"
    f" | 5Y Hazard Delta={haz_5y:+.2f} USD/bp"
)
