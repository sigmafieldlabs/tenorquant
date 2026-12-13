import tenorquant as tq

quotes = tq.datasets.desk_quotes()
market = tq.datasets.calibrate_desk_market(quotes)

spot_eu = market.fx_spot("EURUSD")
d_1y = "2027-11-22"
df_eur = market.discount_factor("EUR", d_1y)
df_usd = market.discount_factor("USD", d_1y)
cip_eu = tq.covered_interest_forward(spot_eu, df_eur, df_usd)
mkt_fwd_eu = market.fx_forward("EURUSD", d_1y)
pts_eu = (mkt_fwd_eu - spot_eu) * 10_000.0

spot_uj = market.fx_spot("USDJPY")
mkt_fwd_uj = market.fx_forward("USDJPY", d_1y)
pts_uj = (mkt_fwd_uj - spot_uj) * 100.0

fwd_trade = tq.Trade.fx_forward(
    "EURUSD-FWD-1Y",
    "EURUSD",
    "1Y",
    base_notional=10_000_000.0,
    fixed_forward=1.0850,
)
val = fwd_trade.valuation(market)
par_fwd = val.par_rate_or_spread or 0.0

print(
    f"EURUSD Spot {spot_eu:.4f} | 1Y CIP {cip_eu:.4f} | "
    f"Pts {pts_eu:+.1f} pips"
)
print(
    f"USDJPY Spot {spot_uj:.2f} | 1Y Fwd {mkt_fwd_uj:.2f} | "
    f"Pts {pts_uj:+.1f} sen"
)
print(
    f"EUR 10M Fwd @ 1.0850 : PV {val.pv:+,.2f} USD | "
    f"Fair Fwd {par_fwd:.4f}"
)
