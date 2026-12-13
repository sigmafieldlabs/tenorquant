import tenorquant as tq

unhedged_records = [
    {
        "risk_type": "Risk_IRCurve",
        "qualifier": "USD",
        "bucket": "USD",
        "label1": "5Y",
        "label2": "OIS",
        "amount_usd": 45_000.0,
    },
    {
        "risk_type": "Risk_FX",
        "qualifier": "EUR",
        "bucket": "1",
        "label1": "",
        "label2": "",
        "amount_usd": 12_000_000.0,
    },
]
hedged_records = [
    *unhedged_records,
    {
        "risk_type": "Risk_IRCurve",
        "qualifier": "USD",
        "bucket": "USD",
        "label1": "10Y",
        "label2": "OIS",
        "amount_usd": -40_000.0,
    },
]

im_unhedged = tq.compute_simm(
    {
        "schema_version": 1,
        "portfolio_id": "NS-UNHEDGED",
        "calculation_currency": "USD",
        "records": unhedged_records,
    }
)
im_hedged = tq.compute_simm(
    {
        "schema_version": 1,
        "portfolio_id": "NS-CURVE-HEDGED",
        "calculation_currency": "USD",
        "records": hedged_records,
    }
)

print(f"Unhedged 5Y IR + EUR FX SIMM IM   : {im_unhedged:,.2f} USD")
print(f"5s10s Curve-Hedged Book SIMM IM   : {im_hedged:,.2f} USD")
print(f"Initial Margin Saved by 10Y Hedge : {im_unhedged - im_hedged:,.2f} USD")
