import tenorquant as tq

quotes = tq.datasets.g10_cross_currency_quotes()
market = tq.datasets.calibrate_g10_market(quotes)

spot = market.fx_spot("EURUSD")
df_eur = market.discount_factor("EUR", "2027-11-22")
df_usd = market.discount_factor("USD", "2027-11-22")
fwd_parity = tq.covered_interest_forward(spot, df_eur, df_usd)
df_usd_5y = market.discount_factor("USD", "2031-11-20")

print(f"TenorQuant {tq.__version__} | as_of {market.as_of_date}")
print(f"Quotes loaded : {len(quotes)} (sha256 {quotes.hash()[:12]})")
print(f"USD 5Y DF     : {df_usd_5y:.6f}")
print(f"EURUSD spot   : {spot:.4f} -> 1Y CIP forward : {fwd_parity:.4f}")
