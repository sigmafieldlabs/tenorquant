import tenorquant as tq

book = tq.datasets.sample_book()
pnl_days = [
    (i * 310.0 - 3800.0) if i % 15 != 0 else -18500.0 - i * 120.0
    for i in range(60)
]
n = len(pnl_days)
mean_pnl = sum(pnl_days) / n
var_pnl = sum((x - mean_pnl) ** 2 for x in pnl_days) / (n - 1)

hist_95 = book.historical_var(pnl_days, confidence=0.95)
hist_99 = book.historical_var(pnl_days, confidence=0.99)
para_99 = book.parametric_var(mean_pnl, var_pnl, confidence=0.99)

print(
    f"Empirical 95% Historical VaR : {hist_95['var']:,.2f} | "
    f"ES {hist_95['expected_shortfall']:,.2f} USD"
)
print(
    f"Empirical 99% Historical VaR : {hist_99['var']:,.2f} | "
    f"ES {hist_99['expected_shortfall']:,.2f} USD"
)
print(
    f"Gaussian  99% Parametric VaR : {para_99['var']:,.2f} | "
    f"ES {para_99['expected_shortfall']:,.2f} USD"
)
