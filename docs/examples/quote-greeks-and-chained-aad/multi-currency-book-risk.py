import tenorquant as tq

quotes = tq.datasets.desk_quotes()
market = tq.datasets.calibrate_desk_market(quotes)

book = tq.Book.from_trades(
    [
        tq.Trade.ois(
            "USD-OIS-5Y",
            "USD.SOFR.OIS",
            "5Y",
            notional=20_000_000.0,
            fixed_rate=0.0375,
            pay_fixed=True,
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
        tq.Trade.cds(
            "ACME-CDS-5Y",
            "ACME.SNRFOR.USD.XR14",
            "2031-12-20",
            notional=15_000_000.0,
            coupon=0.0100,
            protection_buyer=True,
            desk="Credit",
        ),
    ]
)

risk = book.risk(market, reporting_currency="USD")
delta_map = dict(zip(risk.quote_keys, risk.delta))
active = sum(1 for d in risk.delta if abs(d) > 1e-6)
cs01 = risk.total_cs01 or 0.0
jtd = risk.total_jump_to_default or 0.0

print(f"Book PV (USD)                : {risk.pv:+,.2f} USD")
print(f"Active quote delta buckets   : {active} / {len(risk.quote_keys)}")
for key in [
    "USD.SOFR.OIS:5Y",
    "FX.SPOT:EURUSD",
    "FXOPT:EURUSD:1Y:ATM",
    "FXOPT:EURUSD:1Y:25RR",
    "CDS.ACME.SNRFOR.USD.XR14:5Y",
]:
    print(f"  {key:<28} : {delta_map[key]:+9.2f} USD / +1 bp")
print(f"Aggregate Credit CS01        : {cs01:+,.2f} USD / +1 bp")
print(f"Aggregate Jump-to-Default    : {jtd:+,.2f} USD")
