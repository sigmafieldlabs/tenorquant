import tenorquant as tq

tenors = ["1Y", "2Y", "5Y"]
quotes = tq.Quotes.from_pairs(
    "2026-12-12",
    {
        "USD.SOFR.OIS:1Y": 0.0430,
        "USD.SOFR.OIS:2Y": 0.0415,
        "USD.SOFR.OIS:5Y": 0.0405,
        "EUR.ESTR.OIS:1Y": 0.0220,
        "EUR.ESTR.OIS:2Y": 0.0215,
        "EUR.ESTR.OIS:5Y": 0.0225,
        "FX.SPOT:EURUSD": 1.0650,
        "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0065,
        "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0082,
        "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0098,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {"type": "rate_curve", "convention": "USD.SOFR.OIS", "tenors": tenors},
        {"type": "rate_curve", "convention": "EUR.ESTR.OIS", "tenors": tenors},
        {"type": "fx_spot", "pair": "EURUSD"},
        {
            "type": "cds_curve",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "terms": ["1Y", "3Y", "5Y"],
            "running_coupon": 0.01,
            "recovery_rate": 0.40,
        },
    ],
)

cdm_irs = {
    "tradeId": "CDM-IRS-5Y",
    "tradeDate": "2026-12-12",
    "counterparty": "ALPHA_BANK",
    "payout": {
        "payoutType": "interestRateSwap",
        "convention": "USD.SOFR.OIS",
        "tenor": "5Y",
        "notional": 15_000_000.0,
        "fixedRate": 0.0385,
        "payFixed": True,
    },
}
fpml_fx = "\n".join(
    [
        "<FpML><trade>",
        "  <tradeId>FPML-FX-2027</tradeId><tradeDate>2026-12-12</tradeDate>",
        "  <fxSingleLeg>",
        "    <currencyPair>EURUSD</currencyPair>",
        "    <valueDate>2027-12-16</valueDate>",
        "    <baseNotional>8000000</baseNotional>",
        "    <exchangeRate>1.0820</exchangeRate>",
        "  </fxSingleLeg>",
        "</trade></FpML>",
    ]
)
fpml_cds = "\n".join(
    [
        "<FpML><trade>",
        "  <tradeId>FPML-CDS-5Y</tradeId><tradeDate>2026-12-12</tradeDate>",
        "  <creditDefaultSwap>",
        "    <referenceEntity>ACME.SNRFOR.USD.XR14</referenceEntity>",
        "    <scheduledTerminationDate>5Y</scheduledTerminationDate>",
        "    <notional>10000000</notional><fixedRate>0.0100</fixedRate>",
        "    <protectionBuyer>true</protectionBuyer>",
        "  </creditDefaultSwap>",
        "</trade></FpML>",
    ]
)

t_irs = tq.Trade.from_json(tq.validate_trade_import("cdm", cdm_irs))
t_fx = tq.Trade.from_json(tq.validate_trade_import("fpml", fpml_fx))
t_cds = tq.Trade.from_json(tq.validate_trade_import("fpml", fpml_cds))
trades = [t_irs, t_fx, t_cds]

for t in trades:
    v = t.valuation(market)
    print(f"{t.id:<13} | {t.summary:<21} | PV {v.pv:+.2f} {v.currency}")
ibook = tq.Book.from_trades(trades)
tot = ibook.valuation(market).total_pv
print(f"Imported Book : {len(ibook)} trades | Total PV {tot:+.2f} USD")
