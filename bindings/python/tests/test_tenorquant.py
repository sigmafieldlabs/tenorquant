"""Python package smoke, front-door ADR-0021, codegen types, and P0-P7 numerical tests."""

import json
import math
import sys
from pathlib import Path

import pytest
import tenorquant as tq

ROOT = Path(__file__).resolve().parents[3]


def test_version_and_dates() -> None:
    assert tq.__version__ == "0.2.0"
    assert tq.date_add_days("2026-02-28", 1) == "2026-03-01"
    with pytest.raises(ValueError):
        tq.date_add_days("2026-02-30", 1)


def test_discount_factor() -> None:
    assert math.isclose(tq.discount_factor(0.04, 2.0), math.exp(-0.08), rel_tol=1e-14)


def test_covered_interest_forward() -> None:
    assert math.isclose(
        tq.covered_interest_forward(1.2, 0.98, 0.95),
        1.2 * 0.98 / 0.95,
        rel_tol=1e-14,
    )


def test_sofr_calibration() -> None:
    one_year, two_year = tq.calibrate_sofr()
    assert math.isclose(one_year, 0.97, rel_tol=1e-10)
    assert math.isclose(two_year, 0.94, rel_tol=1e-10)


def test_payoff_dsl_and_structured_template_json() -> None:
    dsl = """payoff "PY_NOTE" currency USD collateral USD {
  event 2027-05-20 {
    let s = observe("FX.EURUSD", 2027-05-20);
    if s > 1.08 {
      pay 5000.0 USD on 2027-05-24;
    }
  }
}"""
    payoff_json = tq.validate_payoff_dsl(dsl)
    assert '"name": "PY_NOTE"' in payoff_json
    with pytest.raises(ValueError):
        tq.validate_payoff_dsl(dsl.replace("FX.EURUSD", "UNREGISTERED.PAIR"))


def test_simm_and_trade_interop_json() -> None:
    crif_json = (ROOT / "data" / "demo" / "crif.json").read_text(encoding="utf-8")
    im = tq.compute_simm_public_json(crif_json)
    assert math.isfinite(im) and im > 0.0

    env_json = (ROOT / "data" / "demo" / "trade-envelope.json").read_text(encoding="utf-8")
    exported = tq.validate_trade_import_json("envelope", env_json)
    assert '"USD.SOFR.OIS"' in exported

    cdm_json = (
        '{"tradeId":"PY-CDM-1","payout":{"payoutType":"interestRateSwap",'
        '"convention":"USD.SOFR.OIS","tenor":"5Y","notional":1000000.0,'
        '"fixedRate":0.04,"payFixed":true}}'
    )
    from_cdm = tq.validate_trade_import_json("cdm", cdm_json)
    assert '"PY-CDM-1"' in from_cdm

    with pytest.raises(ValueError):
        tq.validate_trade_import_json("invalid_fmt", cdm_json)


def test_front_door_quotes_market_book_reports_numpy_and_validation_issues() -> None:
    # 1. Multi-issue ValidationError carries `.issues` with indexed paths
    with pytest.raises(tq.ValidationError) as exc_info:
        tq.Quotes.from_csv("2026-11-20", "instrument,value\n,not_a_number\nBAD:KEY,nan\n")
    assert len(exc_info.value.issues) >= 2
    assert exc_info.value.issues[0]["path"].startswith("rows[")

    # 2. Generated `_types.py` frozen dataclasses build calibrated Market & TradeEnvelope
    quotes = tq.Quotes.from_pairs(
        "2026-11-20",
        {
            "USD.SOFR.OIS:1Y": 0.0425,
            "USD.SOFR.OIS:2Y": 0.0410,
            "USD.SOFR.OIS:5Y": 0.0395,
        },
    )
    stage = tq.types.MarketStageSpecRateCurve(
        convention="USD.SOFR.OIS", tenors=["1Y", "2Y", "5Y"]
    )
    market = tq.Market.calibrate(quotes, stages=[stage])
    dfs = market.discount_factors("USD", ["2027-11-20", "2028-11-20", "2031-11-20"])
    mv = memoryview(dfs)
    assert mv.format == "d" and len(dfs) == 3
    assert dfs[0] > dfs[1] > dfs[2]

    # 3. 80-column blotter + `_repr_html_()` + `set_show_handler`
    rep = market.report()
    for line in str(rep).splitlines():
        assert len(line) <= 80
    assert "<svg " in rep._repr_html_()
    seen_html: list[str] = []
    tq.set_show_handler(seen_html.append)
    try:
        assert rep.show() is True
        assert len(seen_html) == 1 and "<!DOCTYPE html>" in seen_html[0]
    finally:
        tq.set_show_handler(None)

    # 4. Datasets + Book valuation, NumPy delta/gamma, VaR, and second-order EOD P&L explain
    q0 = tq.datasets.g10_cross_currency_quotes()
    q1 = tq.datasets.g10_cross_currency_next_quotes()
    m0 = tq.datasets.calibrate_g10_market(q0)
    m1 = tq.datasets.calibrate_g10_market(q1)
    book = tq.datasets.sample_book()
    val = book.valuation(m0, reporting_currency="USD")
    assert math.isfinite(val.total_pv) and len(val.positions) == len(book)

    risk = book.risk(m0, reporting_currency="USD", gamma=True)
    assert memoryview(risk.delta).format == "d" and len(risk.delta) == len(risk.quote_keys)
    assert risk.gamma is not None and len(risk.gamma) == len(risk.quote_keys)
    assert len(risk.gamma[0]) == len(risk.quote_keys)

    explain_1 = book.explain(m0, m1, reporting_currency="USD", second_order=False)
    explain_2 = book.explain(m0, m1, reporting_currency="USD", second_order=True)
    assert math.isclose(explain_1.total_pnl, explain_2.total_pnl, rel_tol=1e-12)

    # 5. P7 Hybrid Wrong-Way-Risk CVA via generated `HullWhiteWwrSpec` dataclass
    wwr_spec = tq.types.HullWhiteWwrSpec(
        times=[1.0, 2.0, 3.0],
        exposures=[[1.4, 2.1, 2.6], [0.2, 0.4, 0.5]],
        discount_factors=[0.96, 0.92, 0.88],
        market_survival_probabilities=[0.98, 0.96, 0.94],
        lgd=0.60,
        wwr_slope_b=0.35,
    )
    wwr_res = json.loads(tq.compute_hull_white_wwr_cva_json(wwr_spec))
    assert wwr_res["cva"] > 0.0
    assert math.isclose(wwr_res["model_survival_probabilities"][2], 0.94, abs_tol=1e-8)


def test_python_readme_workflows_run_end_to_end() -> None:
    import tenorquant

    shown: list[str] = []
    tenorquant.set_show_handler(shown.append)
    try:
        # 1. Calibration
        quotes = tenorquant.datasets.g10_cross_currency_quotes()
        market = tenorquant.Market.calibrate(
            quotes,
            stages=[
                {"type": "rate_curve", "convention": "USD.SOFR.OIS", "tenors": ["1Y", "2Y", "5Y"]},
                {"type": "rate_curve", "convention": "EUR.ESTR.OIS", "tenors": ["1Y", "2Y", "5Y"]},
                {"type": "rate_curve", "convention": "GBP.SONIA.OIS", "tenors": ["1Y", "2Y", "5Y"]},
                {"type": "fx_spot", "pair": "EURUSD"},
                {"type": "fx_spot", "pair": "GBPUSD"},
                {
                    "type": "xcs_curve",
                    "base_ois_convention": "GBP.SONIA.OIS",
                    "quote_ois_convention": "USD.SOFR.OIS",
                    "tenors": ["1Y", "2Y", "5Y"],
                },
                {
                    "type": "cds_curve",
                    "credit_id": "ACME.SNRFOR.USD.XR14",
                    "terms": ["1Y", "3Y", "5Y"],
                    "running_coupon": 0.01,
                    "recovery_rate": 0.40,
                },
            ],
        )
        assert len(market.discount_factors("USD", ["2027-11-20", "2028-11-20", "2031-11-20"])) == 3
        assert market.report().show() is True

        # 2. Multi-currency Book, Greeks & P&L explain
        next_market = tenorquant.datasets.calibrate_g10_market(
            tenorquant.datasets.g10_cross_currency_next_quotes()
        )
        book = tenorquant.Book(
            [
                tenorquant.Trade.ois(
                    "USD-OIS-5Y",
                    "USD.SOFR.OIS",
                    "5Y",
                    trade_date="2026-11-20",
                    notional=10_000_000,
                    fixed_rate=0.0390,
                    pay_fixed=True,
                    desk="RATES",
                ),
                tenorquant.Trade.fx_forward(
                    "EURUSD-FWD-6M",
                    "EURUSD",
                    "6M",
                    trade_date="2026-11-20",
                    base_notional=3_000_000,
                    fixed_forward=1.0920,
                    desk="FX",
                ),
                tenorquant.Trade.rfr_xcs(
                    "GBPUSD-XCS-2Y",
                    "GBP.SONIA.OIS",
                    "USD.SOFR.OIS",
                    "2Y",
                    trade_date="2026-11-20",
                    base_notional=4_000_000,
                    initial_fx_rate=1.2620,
                    base_spread=-0.0009,
                    pay_base=False,
                    desk="FX",
                ),
                tenorquant.Trade.cds(
                    "ACME-CDS-5Y",
                    "ACME.SNRFOR.USD.XR14",
                    "2031-12-20",
                    trade_date="2026-11-20",
                    notional=5_000_000,
                    coupon=0.01,
                    protection_buyer=True,
                    desk="CREDIT",
                ),
            ]
        )
        valuation = book.valuation(market, reporting_currency="USD")
        risk = book.risk(market, reporting_currency="USD", gamma=True)
        explain = book.explain(market, next_market, reporting_currency="USD", second_order=True)
        assert "Book Valuation Report" in str(valuation)
        assert "<svg " in valuation._repr_html_()
        assert valuation.show() is True
        assert risk.show() is True
        assert explain.show() is True

        # 3. Structured payoffs & hybrids
        hyb_quotes = tenorquant.datasets.hybrid_cross_asset_quotes()
        hyb_market = tenorquant.Market.calibrate(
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
        prdc = tenorquant.Trade.structured(
            {
                "schema_version": 1,
                "trade_id": "USDJPY-PRDC-3Y",
                "product_category": "prdc",
                "setup": {
                    "schema_version": 1,
                    "name": "desk-hybrids",
                    "category_assignments": {
                        "prdc": {
                            "model_id": "HYB.USDJPY.2CHW",
                            "engine": {
                                "engine": "monte_carlo",
                                "paths": 256,
                                "seed": 42,
                                "quasi_random": False,
                                "antithetic": True,
                                "brownian_bridge": False,
                            },
                        }
                    },
                    "trade_overrides": {},
                },
                "spec": {
                    "type": "callable_prdc",
                    "pair": "USDJPY",
                    "notional": 100_000_000.0,
                    "initial_fx": 150.0,
                    "foreign_gearing": 0.08,
                    "domestic_deduction": 0.04,
                    "coupon_cap": 0.10,
                    "coupon_dates": ["2027-11-22", "2028-11-20", "2029-11-20"],
                    "accruals": [1.0, 1.0, 1.0],
                    "callable_from_index": 1,
                },
            },
            models=[
                {
                    "schema_version": 1,
                    "id": "HYB.USDJPY.2CHW",
                    "spec": {
                        "type": "two_currency_rates_fx",
                        "pair": "USDJPY",
                        "a_dom": 0.03,
                        "sigma_dom": 0.007,
                        "a_for": 0.05,
                        "sigma_for": 0.010,
                        "sigma_fx": 0.11,
                        "rho_df": 0.25,
                        "rho_dx": -0.30,
                        "rho_fx": -0.20,
                    },
                }
            ],
        )
        assert prdc.valuation(hyb_market).show() is True

        # 4. SIMM, WWR CVA & CDM import
        assert (
            tenorquant.compute_simm(
                {
                    "schema_version": 1,
                    "portfolio_id": "NETTING.SET.01",
                    "calculation_currency": "USD",
                    "records": [
                        {
                            "trade_id": "IRS-USD-5Y",
                            "risk_type": "Risk_IRCurve",
                            "qualifier": "USD",
                            "bucket": "USD",
                            "label1": "5Y",
                            "label2": "OIS",
                            "amount_usd": 4500.0,
                        }
                    ],
                }
            )
            > 0.0
        )
        wwr = tenorquant.compute_wwr_cva(
            {
                "times": [1.0, 2.0],
                "exposures": [[1.25, 1.80], [0.45, 0.70]],
                "discount_factors": [0.96, 0.92],
                "market_survival_probabilities": [0.98, 0.96],
                "lgd": 0.60,
                "wwr_slope_b": 0.35,
            }
        )
        assert wwr["cva"] > 0.0
        env = tenorquant.validate_trade_import(
            "cdm",
            {
                "tradeId": "CDM-SOFR-5Y",
                "payout": {
                    "payoutType": "interestRateSwap",
                    "convention": "USD.SOFR.OIS",
                    "tenor": "5Y",
                    "notional": 10_000_000.0,
                    "fixedRate": 0.04,
                    "payFixed": True,
                },
            },
        )
        assert tenorquant.Trade.from_json(env).id == "CDM-SOFR-5Y"

        # 5. Flagship CSV desk book & unified tearsheet
        desk_q0 = tenorquant.Quotes.from_csv("2026-11-20", tenorquant.datasets.file("quotes.csv"))
        desk_m0 = tenorquant.datasets.calibrate_desk_market(desk_q0)
        desk_m1 = tenorquant.datasets.calibrate_desk_market(tenorquant.datasets.desk_next_quotes())
        desk_book = tenorquant.Book.from_csv(tenorquant.datasets.file("trades.csv"))
        assert len(desk_book) == 20
        unified = desk_book.report(desk_m0, desk_m1, reporting_currency="USD")
        assert "Multi-Desk Derivatives Book" in unified.to_html()
        assert unified.show() is True

        assert len(shown) == 6
    finally:
        tenorquant.set_show_handler(None)


@pytest.mark.skipif(
    sys.platform == "emscripten",
    reason="Loopback TCP bridge server requires native OS sockets",
)
def test_open_feed_local_bridge_protocol_and_pna_headers() -> None:
    import threading
    import urllib.error
    import urllib.request
    from tenorquant.bridge import BridgeProvider, create_server

    server = create_server("127.0.0.1", 0, provider=BridgeProvider(), token="secret-desk-token")
    port = server.server_port
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        # 1. OPTIONS preflight returns CORS + Private Network Access headers
        opt_req = urllib.request.Request(
            f"http://127.0.0.1:{port}/v1/quotes",
            method="OPTIONS",
            headers={
                "Origin": "https://sigmafield.io",
                "Access-Control-Request-Private-Network": "true",
            },
        )
        with urllib.request.urlopen(opt_req, timeout=5) as resp:
            assert resp.status == 204
            assert resp.headers.get("Access-Control-Allow-Origin") == "https://sigmafield.io"
            assert resp.headers.get("Access-Control-Allow-Private-Network") == "true"

        # 2. Unauthenticated GET rejected with 401
        with pytest.raises(urllib.error.HTTPError) as exc_info:
            urllib.request.urlopen(f"http://127.0.0.1:{port}/v1/health", timeout=5)
        assert exc_info.value.code == 401

        # 3. Authenticated GET /v1/health, /v1/quotes, /v1/books succeed
        headers = {"Authorization": "Bearer secret-desk-token"}
        for path, expected_key in [
            ("/v1/health", "protocol"),
            ("/v1/quotes", "quotes"),
            ("/v1/fixings", "fixings"),
            ("/v1/books", "books"),
        ]:
            req = urllib.request.Request(f"http://127.0.0.1:{port}{path}", headers=headers)
            with urllib.request.urlopen(req, timeout=5) as resp:
                assert resp.status == 200
                body = json.loads(resp.read().decode("utf-8"))
                assert expected_key in body
    finally:
        server.shutdown()
        server.server_close()

