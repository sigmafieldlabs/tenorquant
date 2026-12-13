import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0425,
        "USD.SOFR.OIS:1Y": 0.0410,
        "USD.SOFR.OIS:2Y": 0.0395,
        "EUR.ESTR.OIS:6M": 0.0245,
        "EUR.ESTR.OIS:1Y": 0.0235,
        "EUR.ESTR.OIS:2Y": 0.0230,
        "FX.SPOT:EURUSD": 1.0850,
        "CM.FWD:WTI:Z27": 70.20,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["6M", "1Y", "2Y"],
        },
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["6M", "1Y", "2Y"],
        },
        {"type": "fx_spot", "pair": "EURUSD"},
        {
            "type": "commodity_forward_curve",
            "index": "WTI",
            "contract_months": ["Z27"],
        },
    ],
)


def build_note(trade_id: str, corr: float, quanto_corr: float) -> tq.Trade:
    return tq.Trade.from_payload(
        trade_id,
        {
            "type": "cross_asset_worst_of",
            "currency": "EUR",
            "notional": 10_000_000.0,
            "maturity_date": "2027-11-22",
            "redemption_floor_pct": 1.00,
            "upside_participation": 1.50,
            "strike_ratio": 1.00,
            "legs": [
                ["CM:WTI:Z27", 70.20, 0.30, 0.08, quanto_corr],
                ["FX:EURUSD", 1.0850, 0.08, 0.0, 0.0],
            ],
            "correlation": corr,
            "mc_paths": 1024,
            "mc_seed": 42,
        },
    )


note_neg = build_note("WORSTOF-NEG-35", -0.35, 0.0)
note_pos_no_q = build_note("WORSTOF-POS-NOQ", 0.35, 0.0)
note_pos_quanto = build_note("WORSTOF-POS-QUANTO", 0.35, -0.35)

pv_neg = note_neg.valuation(market).pv
pv_noq = note_pos_no_q.valuation(market).pv
pv_qto = note_pos_quanto.valuation(market).pv

print(f"Worst-Of EUR Note (rho = -0.35, no quanto) : {pv_neg:,.2f} EUR")
print(f"Worst-Of EUR Note (rho = +0.35, no quanto) : {pv_noq:,.2f} EUR")
print(
    f"Worst-Of EUR Note (rho = +0.35, quanto)    : {pv_qto:,.2f} EUR "
    f"(Quanto {pv_qto - pv_noq:+,.2f} EUR)"
)
risk = note_pos_quanto.risk(market)
print(risk)
