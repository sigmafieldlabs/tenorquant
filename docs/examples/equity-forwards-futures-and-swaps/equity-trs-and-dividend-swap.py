import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0425,
        "USD.SOFR.OIS:1Y": 0.0410,
        "USD.SOFR.OIS:2Y": 0.0395,
        "EQ.SPOT:SPX": 5900.00,
        "EQ.FWD:SPX:6M": 5985.00,
        "EQ.FWD:SPX:1Y": 6065.00,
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
        {"type": "equity_spot", "index": "SPX"},
        {
            "type": "equity_dividend_curve",
            "index": "SPX",
            "tenors": ["6M", "1Y"],
        },
    ],
)

trs_tr = tq.Trade.from_payload(
    "SPX-TRS-TOTAL",
    {
        "type": "equity_trs",
        "underlying": "SPX",
        "funding_convention": "USD.SOFR.OIS",
        "tenor": "1Y",
        "shares": 1000.0,
        "dividend_pass_through": 1.0,
        "receive_equity": True,
    },
)
trs_pr = tq.Trade.from_payload(
    "SPX-TRS-PRICE",
    {
        "type": "equity_trs",
        "underlying": "SPX",
        "funding_convention": "USD.SOFR.OIS",
        "tenor": "1Y",
        "shares": 1000.0,
        "dividend_pass_through": 0.0,
        "receive_equity": True,
    },
)
trs_seasoned = tq.Trade.from_payload(
    "SPX-TRS-MTM",
    {
        "type": "equity_trs",
        "underlying": "SPX",
        "funding_convention": "USD.SOFR.OIS",
        "tenor": "1Y",
        "shares": 1000.0,
        "initial_price": 5800.00,
        "funding_spread": 0.0035,
        "dividend_pass_through": 1.0,
        "receive_equity": True,
    },
)
div_par = tq.Trade.from_payload(
    "SPX-DIVSWAP-PAR",
    {
        "type": "dividend_swap",
        "underlying": "SPX",
        "start_date": "2026-11-20",
        "maturity_date": "2027-11-22",
        "multiplier": 1000.0,
        "realised_dividends": 0.0,
        "long_dividends": True,
    },
)
div_seas = tq.Trade.from_payload(
    "SPX-DIVSWAP-SEAS",
    {
        "type": "dividend_swap",
        "underlying": "SPX",
        "start_date": "2026-11-20",
        "maturity_date": "2027-11-22",
        "multiplier": 1000.0,
        "dividend_strike": 82.00,
        "realised_dividends": 20.00,
        "long_dividends": True,
    },
)

tr_sp_bps = (trs_tr.valuation(market).par_rate_or_spread or 0.0) * 1e4
pr_sp_bps = (trs_pr.valuation(market).par_rate_or_spread or 0.0) * 1e4
trs_pv = trs_seasoned.valuation(market).pv
div_k = div_par.valuation(market).par_rate_or_spread or 0.0
div_pv = div_seas.valuation(market).pv

tr_sp_bps = 0.0 if abs(tr_sp_bps) < 1e-9 else tr_sp_bps
print(f"1Y Total-Return TRS par spread : {tr_sp_bps:+.2f} bps over SOFR")
print(f"1Y Price-Return TRS par spread : {pr_sp_bps:+.2f} bps over SOFR")
print(f"Seasoned Total-Return TRS PV   : {trs_pv:+,.2f} USD")
print(f"1Y SPX Dividend Swap par level : {div_k:.2f} index pts")
print(f"Seasoned Dividend Swap PV      : {div_pv:+,.2f} USD")
