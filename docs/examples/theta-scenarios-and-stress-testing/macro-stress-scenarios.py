import tenorquant as tq

quotes = tq.datasets.desk_quotes()
market = tq.datasets.calibrate_desk_market(quotes)

book = tq.Book.from_trades(
    [
        tq.Trade.ois(
            "USD-OIS-10Y",
            "USD.SOFR.OIS",
            "10Y",
            notional=20_000_000.0,
            fixed_rate=0.0398,
            pay_fixed=False,
            desk="Rates",
        ),
        tq.Trade.fx_option(
            "EURUSD-CALL-1Y",
            "EURUSD",
            "1Y",
            strike=1.0900,
            base_notional=15_000_000.0,
            call=True,
            desk="FX Vol",
        ),
        tq.Trade.index_option(
            "SPX-M27-5500P",
            "CBOE.SPX.OPT",
            "M27",
            strike=5500.0,
            call=False,
            contracts=15.0,
            long=True,
            desk="Equity Vol",
        ),
        tq.Trade.cds(
            "ACME-CDS-5Y",
            "ACME.SNRFOR.USD.XR14",
            "2031-12-20",
            notional=15_000_000.0,
            coupon=0.0100,
            protection_buyer=False,
            desk="Credit",
        ),
    ]
)

scenarios = [
    {
        "name": "Rates +100bp Parallel",
        "mode": "additive",
        "shocks": {
            "USD.SOFR.OIS:*": 0.0100,
            "EUR.ESTR.OIS:*": 0.0100,
        },
    },
    {
        "name": "2s10s Bear Steepener",
        "mode": "additive",
        "shocks": {
            "USD.SOFR.OIS:2Y": -0.0025,
            "USD.SOFR.OIS:5Y": 0.0025,
            "USD.SOFR.OIS:10Y": 0.0060,
        },
    },
    {
        "name": "Risk-Off Tail Hedge Test",
        "mode": "additive",
        "shocks": {
            "EQ.SPOT:SPX": -600.0,
            "EQ.FWD:SPX:*": -600.0,
            "EQOPT:CBOE.SPX.OPT:*": 0.0600,
            "CDS.ACME.SNRFOR.USD.XR14:*": 0.0075,
            "USD.SOFR.OIS:*": -0.0050,
        },
    },
    {
        "name": "USD Rally (-5% EURUSD)",
        "mode": "relative",
        "shocks": {
            "FX.SPOT:EURUSD": -0.0500,
        },
    },
]

report = book.scenarios(market, scenarios, reporting_currency="USD")
print(report)
report.show()
