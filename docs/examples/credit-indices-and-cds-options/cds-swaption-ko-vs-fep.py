import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0420,
        "USD.SOFR.OIS:3Y": 0.0402,
        "USD.SOFR.OIS:5Y": 0.0392,
        "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0120,
        "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0150,
        "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0175,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "3Y", "5Y"],
        },
        {
            "type": "cds_curve",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "terms": ["1Y", "3Y", "5Y"],
            "running_coupon": 0.01,
            "recovery_rate": 0.40,
        },
    ],
)


def make_swaption(tid: str, payer: bool, fep: bool) -> tq.Trade:
    return tq.Trade.from_payload(
        tid,
        {
            "type": "cds_option",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "expiry_or_tenor": "6M",
            "cds_maturity_or_tenor": "2031-12-20",
            "notional": 10_000_000.0,
            "strike_spread": 0.0175,
            "running_coupon": 0.0100,
            "recovery_rate": 0.40,
            "spread_volatility": 0.48,
            "payer": payer,
            "front_end_protection": fep,
            "long": True,
        },
    )


payer_ko = make_swaption("PAYER-KO", True, False)
recv_ko = make_swaption("RECV-KO", False, False)
payer_fep = make_swaption("PAYER-FEP", True, True)

val_p = payer_ko.valuation(market)
val_r = recv_ko.valuation(market)
fwd_sp_bp = (val_p.par_rate_or_spread or 0.0) * 10_000.0
jtd_ko = tq.Book.from_trades([payer_ko]).risk(market).total_jump_to_default
jtd_fep = tq.Book.from_trades([payer_fep]).risk(market).total_jump_to_default

print(
    f"Forward 6Mx5Y CDS Spread : {fwd_sp_bp:.2f} bps (Strike 175.00 bps)"
)
print(
    f"Payer Option PV : {val_p.pv:,.2f} | "
    f"Receiver Option PV : {val_r.pv:,.2f} USD"
)
print(
    f"Immediate JTD   : Single-Name KO {jtd_ko:+,.2f} vs "
    f"Index FEP {jtd_fep:+,.2f} USD"
)
