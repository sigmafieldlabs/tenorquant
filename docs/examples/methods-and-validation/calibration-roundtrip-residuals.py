import tenorquant as tq

quotes = tq.datasets.desk_quotes()
market = tq.datasets.calibrate_desk_market(quotes)
rep = market.report()
print(rep)
rep.show()
