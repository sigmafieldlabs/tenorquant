#!/usr/bin/env python3
"""Builds the sample reports that the READMEs show and link to: the five reports built from the
bundled datasets, as self-contained HTML pages, with an index page and, with --screenshots, the top
of each page in light and dark for the READMEs' images.

    python scripts/sample-reports.py site --screenshots

Requires the tenorquant Python package, and Playwright with Chromium when --screenshots is passed.
The Sample reports workflow (.github/workflows/pages.yml) runs this on each release tag and
publishes the folder to https://sigmafieldlabs.github.io/tenorquant.
"""

from __future__ import annotations

import html
import pathlib
import sys

REPORTS = [
    (
        "calibration",
        "Market calibration report",
        "G10 RFR zero-rate curves, SPX SSVI option-chain smiles, EUR/USD SABR smiles, XCS basis, and ISDA CDS survival.",
    ),
    (
        "book",
        "Multi-desk trading book report",
        "20-trade multi-currency book loaded from CSV: valuation, desk exposure, chained quote Greeks, 99% VaR, and EOD P&L explain.",
    ),
    (
        "risk",
        "Book quote risk report",
        "Full-chain analytical quote delta ladder, rates DV01, volatility vega, credit CS01, and jump-to-default.",
    ),
    (
        "explain",
        "End-of-day P&L explain report",
        "Day-over-day attribution waterfall across carry, first-order quote moves, second-order cross-gamma, and residual.",
    ),
    (
        "hybrids",
        "Convertible bond cross-asset risk report",
        "American-convertible bond coupled to an ISDA survival curve, showing joint equity, rate, and credit sensitivities.",
    ),
]

WIDTH, HEIGHT = 1200, 760


def build() -> tuple[str, dict[str, object]]:
    import tenorquant as tq

    quotes = tq.datasets.desk_quotes()
    next_quotes = tq.datasets.desk_next_quotes()
    market = tq.datasets.calibrate_desk_market(quotes)
    next_market = tq.datasets.calibrate_desk_market(next_quotes)

    book = tq.Book.from_csv(tq.datasets.file("trades.csv"))

    book_report = book.report(market, next_market, reporting_currency="USD")
    risk = book.risk(market, reporting_currency="USD", gamma=True).report
    explain = book.explain(market, next_market, reporting_currency="USD", second_order=True).report

    hyb_quotes = tq.datasets.hybrid_cross_asset_quotes()
    hyb_market = tq.Market.calibrate(
        hyb_quotes,
        allow_provisional=True,
        stages=[
            {"type": "rate_curve", "convention": "USD.SOFR.OIS", "tenors": ["1Y", "2Y", "5Y"]},
            {"type": "rate_curve", "convention": "EUR.ESTR.OIS", "tenors": ["1Y", "2Y", "5Y"]},
            {"type": "rate_curve", "convention": "JPY.TONA.OIS", "tenors": ["1Y", "2Y", "5Y"]},
            {"type": "fx_spot", "pair": "EURUSD"},
            {"type": "fx_spot", "pair": "USDJPY"},
            {"type": "equity_spot", "index": "AAPL"},
            {
                "type": "cds_curve",
                "credit_id": "ACME.SNRFOR.USD.XR14",
                "terms": ["1Y", "3Y", "5Y"],
                "running_coupon": 0.01,
                "recovery_rate": 0.40,
            },
        ],
    )
    convertible = tq.Trade.structured(
        {
            "schema_version": 1,
            "trade_id": "AAPL-CB-2029",
            "product_category": "convertible",
            "setup": {
                "schema_version": 1,
                "name": "desk-hybrids",
                "category_assignments": {
                    "convertible": {
                        "model_id": "HYB.USDJPY.2CHW",
                        "engine": {"engine": "closed_form"},
                    }
                },
                "trade_overrides": {},
            },
            "spec": {
                "type": "convertible_bond",
                "underlying": "AAPL",
                "currency": "USD",
                "issuer_credit": [
                    {
                        "entity": "ACME",
                        "tier": "SNRFOR",
                        "doc_clause": "XR14",
                        "currency": "USD",
                    },
                    0.40,
                ],
                "credit_spread": 0.0,
                "face_amount": 100.0,
                "conversion_ratio": 0.44,
                "maturity_date": "2029-11-20",
                "coupon_schedule": [
                    ["2027-11-20", 2.5],
                    ["2028-11-20", 2.5],
                    ["2029-11-20", 2.5],
                ],
                "call_put_events": [
                    {
                        "time": 2.0,
                        "clean_call_price": 112.0,
                        "soft_call_trigger": None,
                        "clean_put_price": 95.0,
                    }
                ],
                "american_conversion": True,
                "volatility": 0.28,
                "dividend_yield": 0.005,
                "lattice_steps": 80,
            },
        }
    )
    hybrids = convertible.risk(hyb_market).report

    return tq.__version__, {
        "calibration": market.report(),
        "book": book_report,
        "risk": risk,
        "explain": explain,
        "hybrids": hybrids,
    }


def index_page(version: str) -> str:
    cards = "".join(
        f'<a class="card" href="reports/{name}.html"><picture>'
        f'<source media="(prefers-color-scheme: dark)" srcset="images/{name}-dark.png">'
        f'<img src="images/{name}-light.png" alt="{html.escape(title)}" width="{WIDTH}" height="{HEIGHT}" '
        f'loading="lazy"></picture><span class="t">{html.escape(title)}</span>'
        f'<span class="d">{html.escape(text)}</span></a>'
        for name, title, text in REPORTS
    )
    return f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>TenorQuant sample reports</title>
<style>
:root{{--bg:#f9f9f7;--surface:#fcfcfb;--ink:#0b0b0b;--ink2:#52514e;--ring:rgba(11,11,11,.10);--link:#1d63dc}}
@media (prefers-color-scheme:dark){{:root{{--bg:#0d0f14;--surface:#151821;--ink:#f0efec;--ink2:#a3a299;--ring:rgba(255,255,255,.10);--link:#5294ff;color-scheme:dark}}}}
*{{box-sizing:border-box}}
body{{margin:0;background:var(--bg);color:var(--ink);font:15px/1.45 system-ui,-apple-system,"Segoe UI",sans-serif}}
main{{max-width:1100px;margin:0 auto;padding:32px max(16px,env(safe-area-inset-left,0px)) 64px}}
h1{{margin:0;font-size:28px;font-weight:700;letter-spacing:-0.02em}}
p{{color:var(--ink2);max-width:72ch}}
a{{color:var(--link)}}
.grid{{display:grid;grid-template-columns:repeat(auto-fill,minmax(320px,1fr));gap:16px;margin-top:24px}}
.card{{display:flex;flex-direction:column;gap:4px;background:var(--surface);border:1px solid var(--ring);border-radius:12px;
padding:12px;text-decoration:none;color:var(--ink)}}
.card:hover,.card:focus-visible{{border-color:var(--link)}}
.card img{{width:100%;height:auto;border-radius:8px;border:1px solid var(--ring)}}
.t{{font-weight:600;margin-top:6px}}.d{{color:var(--ink2);font-size:14px}}
footer{{margin-top:40px;color:var(--ink2);font-size:13px}}
</style></head>
<body><main>
<h1>TenorQuant sample reports</h1>
<p>Each report is one self-contained HTML5 + inline SVG page, built by TenorQuant {html.escape(version)} from the
bundled datasets using the programs in the <a href="https://github.com/sigmafieldlabs/tenorquant#readme">README</a>.</p>
<div class="grid">{cards}</div>
<footer>TenorQuant provides quantitative derivatives pricing and risk analysis tools only. It is not investment advice.</footer>
</main></body></html>
"""


def screenshots(out: pathlib.Path) -> None:
    from playwright.sync_api import sync_playwright

    (out / "images").mkdir(exist_ok=True)
    with sync_playwright() as p:
        browser = p.chromium.launch()
        for name, _, _ in REPORTS:
            for scheme in ("light", "dark"):
                page = browser.new_page(viewport={"width": WIDTH, "height": HEIGHT}, color_scheme=scheme)
                page.goto((out / "reports" / f"{name}.html").resolve().as_uri())
                page.screenshot(path=str(out / "images" / f"{name}-{scheme}.png"))
                page.close()
        browser.close()


def main() -> int:
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(args) != 1:
        print(__doc__)
        return 2
    out = pathlib.Path(args[0])
    (out / "reports").mkdir(parents=True, exist_ok=True)
    version, reports = build()
    for name, report in reports.items():
        (out / "reports" / f"{name}.html").write_text(report.to_html(), encoding="utf-8")
    (out / "index.html").write_text(index_page(version), encoding="utf-8")
    if "--screenshots" in sys.argv:
        screenshots(out)
    print(f"wrote {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
