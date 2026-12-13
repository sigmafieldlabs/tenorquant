import tenorquant as tq

mkt0 = tq.datasets.calibrate_desk_market(tq.datasets.desk_quotes())
mkt1 = tq.datasets.calibrate_desk_market(tq.datasets.desk_next_quotes())
book = tq.datasets.desk_book()

ex1 = book.explain(mkt0, mkt1, reporting_currency="USD", second_order=False)
ex2 = book.explain(mkt0, mkt1, reporting_currency="USD", second_order=True)

print(
    f"Total EOD P&L : {ex2.total_pnl:+,.2f} | "
    f"Carry & Roll : {ex2.carry:+,.2f} USD"
)
print(f"1st-Order Unexplained Residual : {ex1.unexplained:+,.2f} USD")
print(f"2nd-Order Unexplained Residual : {ex2.unexplained:+,.2f} USD")
print(ex2)
ex2.show()
