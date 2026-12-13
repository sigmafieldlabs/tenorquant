import tenorquant as tq

quotes = tq.datasets.g10_cross_currency_quotes()
market = tq.datasets.calibrate_g10_market(quotes)
book = tq.datasets.sample_book()

report = book.report(market, reporting_currency="USD")
text_lines = str(report).splitlines()
html = report.to_html()
has_svg = "true" if "<svg" in html else "false"
has_dark = "true" if "prefers-color-scheme" in html else "false"

max_w = max(len(line) for line in text_lines)
print(f"Plain-text blotter lines : {len(text_lines)}")
print(f"Max plain-text width     : {max_w} cols")
print(f"HTML5 contains <svg>     : {has_svg}")
print(f"HTML5 dark-theme ready   : {has_dark}")
report.show()
