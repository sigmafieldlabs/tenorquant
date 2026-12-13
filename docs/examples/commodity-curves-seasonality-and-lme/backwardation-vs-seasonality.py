import tenorquant as tq

season = [
    1.18, 1.14, 1.00, 0.88, 0.86, 0.92,
    0.98, 1.00, 0.93, 0.91, 1.04, 1.16,
]
quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0425,
        "USD.SOFR.OIS:1Y": 0.0410,
        "USD.SOFR.OIS:2Y": 0.0395,
        "CM.FWD:WTI:H27": 74.20,
        "CM.FWD:WTI:M27": 72.60,
        "CM.FWD:WTI:U27": 71.30,
        "CM.FWD:WTI:Z27": 70.20,
        "CM.FWD:HENRY_HUB:H27": 3.45,
        "CM.FWD:HENRY_HUB:M27": 2.95,
        "CM.FWD:HENRY_HUB:U27": 3.05,
        "CM.FWD:HENRY_HUB:Z27": 3.85,
    },
)
mkt_seas = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["6M", "1Y", "2Y"],
        },
        {
            "type": "commodity_forward_curve",
            "index": "WTI",
            "contract_months": ["H27", "M27", "U27", "Z27"],
        },
        {
            "type": "commodity_forward_curve",
            "index": "HENRY_HUB",
            "contract_months": ["H27", "M27", "U27", "Z27"],
            "seasonality": season,
        },
    ],
)
mkt_flat = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["6M", "1Y", "2Y"],
        },
        {
            "type": "commodity_forward_curve",
            "index": "HENRY_HUB",
            "contract_months": ["H27", "M27", "U27", "Z27"],
        },
    ],
)

wti_h27 = mkt_seas.commodity_forward("WTI", "H27")
wti_k27 = mkt_seas.commodity_forward("WTI", "K27")
wti_z27 = mkt_seas.commodity_forward("WTI", "Z27")

ng_j27_s = mkt_seas.commodity_forward("HENRY_HUB", "J27")
ng_j27_f = mkt_flat.commodity_forward("HENRY_HUB", "J27")
ng_x27_s = mkt_seas.commodity_forward("HENRY_HUB", "X27")
ng_x27_f = mkt_flat.commodity_forward("HENRY_HUB", "X27")

print(
    f"WTI Backwardation  : H27 {wti_h27:.2f} | K27 {wti_k27:.2f} | "
    f"Z27 {wti_z27:.2f} USD/bbl (H27-Z27 {wti_h27 - wti_z27:+.2f})"
)
print(
    f"Henry Hub Apr J27  : Seasonal {ng_j27_s:.4f} vs "
    f"Unseasonal {ng_j27_f:.4f} USD/MMBtu"
)
print(
    f"Henry Hub Nov X27  : Seasonal {ng_x27_s:.4f} vs "
    f"Unseasonal {ng_x27_f:.4f} USD/MMBtu"
)
