"""SigmaField Open Feed Protocol local loopback bridge (`python -m tenorquant.bridge`).

Exposes local CSV/JSON/SQLite/DuckDB files, internal non-CORS REST pricing endpoints, or locally
licensed Bloomberg Desktop (`blpapi`) / LSEG Workspace (`lseg.data`) sessions to the browser-hosted
SigmaField Derivatives Workstation over `http://127.0.0.1:7840` with W3C Private Network Access
(`Access-Control-Allow-Private-Network: true`) and optional shared-token authentication.

No market data or trade books ever transit SigmaField servers: the browser connects directly to the
user's loopback interface (`127.0.0.1`).
"""

from __future__ import annotations

import argparse
import csv
import datetime as dt
import json
import os
import sqlite3
import sys
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any
from urllib.parse import parse_qs, urlparse

import tenorquant

PROTOCOL_VERSION = "1.0"


def _today_iso() -> str:
    return dt.date.today().isoformat()


def _parse_quotes_csv(csv_text: str) -> tuple[dict[str, float], list[dict[str, Any]]]:
    quotes: dict[str, float] = {}
    fixings: list[dict[str, Any]] = []
    reader = csv.reader(line for line in csv_text.splitlines() if line.strip())
    for idx, row in enumerate(reader):
        if not row:
            continue
        first = row[0].strip()
        if idx == 0 and first.lower() in {"instrument", "shorthand", "quote_key", "key"}:
            continue
        if len(row) < 2:
            continue
        try:
            val = float(row[1].strip())
        except ValueError:
            continue
        unit = row[2].strip().lower() if len(row) > 2 else ""
        if unit in {"percent", "%"}:
            val *= 0.01
        elif unit in {"bp", "bps"}:
            val *= 0.0001
        if first.startswith("FIXING:"):
            parts = first.split(":")
            if len(parts) == 3:
                fixings.append(
                    {
                        "index": parts[1],
                        "date": parts[2],
                        "value": val,
                        "revised": False,
                    }
                )
        else:
            quotes[first] = val
    return quotes, fixings


class BridgeProvider:
    """Composable local provider backing `/v1/health`, `/v1/quotes`, `/v1/fixings`, and `/v1/books`."""

    def __init__(
        self,
        *,
        as_of: str | None = None,
        quotes_csv: Path | None = None,
        quotes_json: Path | None = None,
        book_json: Path | None = None,
        trades_csv: Path | None = None,
        sqlite_db: Path | None = None,
        sqlite_quotes_query: str = "SELECT shorthand, value FROM quotes",
        sqlite_fixings_query: str = "SELECT index_id, fixing_date, value FROM fixings",
        upstream_url: str | None = None,
        upstream_header: tuple[str, str] | None = None,
        enable_blpapi: bool = False,
        blp_mapping_json: Path | None = None,
        enable_lseg: bool = False,
        lseg_mapping_json: Path | None = None,
    ) -> None:
        self.as_of = as_of
        self.quotes_csv = quotes_csv
        self.quotes_json = quotes_json
        self.book_json = book_json
        self.trades_csv = trades_csv
        self.sqlite_db = sqlite_db
        self.sqlite_quotes_query = sqlite_quotes_query
        self.sqlite_fixings_query = sqlite_fixings_query
        self.upstream_url = upstream_url
        self.upstream_header = upstream_header
        self.enable_blpapi = enable_blpapi
        self.blp_mapping_json = blp_mapping_json
        self.enable_lseg = enable_lseg
        self.lseg_mapping_json = lseg_mapping_json

    def capabilities(self) -> list[str]:
        caps = ["health", "quotes", "fixings", "books"]
        if self.sqlite_db is not None:
            caps.append("sqlite")
        if self.upstream_url is not None:
            caps.append("upstream_proxy")
        if self.enable_blpapi:
            caps.append("blpapi")
        if self.enable_lseg:
            caps.append("lseg_workspace")
        return caps

    def load_quotes_and_fixings(self) -> tuple[str, dict[str, float], list[dict[str, Any]], str]:
        as_of = self.as_of or "2026-11-23"
        quotes: dict[str, float] = {}
        fixings: list[dict[str, Any]] = []
        source = "tenorquant.datasets.desk_next_quotes"

        if self.quotes_csv is not None and self.quotes_csv.exists():
            q, f = _parse_quotes_csv(self.quotes_csv.read_text(encoding="utf-8"))
            quotes.update(q)
            fixings.extend(f)
            source = f"csv:{self.quotes_csv.name}"
        elif self.quotes_json is not None and self.quotes_json.exists():
            payload = json.loads(self.quotes_json.read_text(encoding="utf-8"))
            if isinstance(payload, dict):
                as_of = str(payload.get("as_of", as_of))
                raw_q = payload.get("quotes", payload)
                if isinstance(raw_q, dict):
                    for k, v in raw_q.items():
                        if isinstance(v, (int, float)):
                            quotes[str(k)] = float(v)
                raw_f = payload.get("fixings", [])
                if isinstance(raw_f, list):
                    fixings.extend(raw_f)
            source = f"json:{self.quotes_json.name}"
        elif self.sqlite_db is not None and self.sqlite_db.exists():
            with sqlite3.connect(self.sqlite_db) as conn:
                cur = conn.cursor()
                for sh, val in cur.execute(self.sqlite_quotes_query):
                    quotes[str(sh)] = float(val)
                try:
                    for idx_id, f_date, val in cur.execute(self.sqlite_fixings_query):
                        fixings.append(
                            {
                                "index": str(idx_id),
                                "date": str(f_date),
                                "value": float(val),
                                "revised": False,
                            }
                        )
                except sqlite3.OperationalError:
                    pass
            source = f"sqlite:{self.sqlite_db.name}"
        elif self.upstream_url is not None:
            req = urllib.request.Request(self.upstream_url.rstrip("/") + "/quotes")
            if self.upstream_header is not None:
                req.add_header(self.upstream_header[0], self.upstream_header[1])
            with urllib.request.urlopen(req, timeout=10) as resp:  # noqa: S310
                payload = json.loads(resp.read().decode("utf-8"))
            as_of = str(payload.get("as_of", as_of))
            for k, v in payload.get("quotes", {}).items():
                quotes[str(k)] = float(v)
            fixings.extend(payload.get("fixings", []))
            source = "upstream_rest"
        else:
            q, f = _parse_quotes_csv(tenorquant.datasets.file("next_quotes.csv"))
            quotes.update(q)
            fixings.extend(f)

        if self.enable_blpapi and self.blp_mapping_json is not None and self.blp_mapping_json.exists():
            quotes.update(self._poll_blpapi())
            source = "blpapi_localhost"

        if self.enable_lseg and self.lseg_mapping_json is not None and self.lseg_mapping_json.exists():
            quotes.update(self._poll_lseg())
            source = "lseg_workspace"

        return as_of, quotes, fixings, source

    def _poll_blpapi(self) -> dict[str, float]:
        import blpapi  # type: ignore[import-not-found]

        mapping: dict[str, dict[str, Any]] = json.loads(
            self.blp_mapping_json.read_text(encoding="utf-8")  # type: ignore[union-attr]
        )
        opts = blpapi.SessionOptions()
        opts.setServerHost("127.0.0.1")
        opts.setServerPort(8194)
        session = blpapi.Session(opts)
        if not session.start() or not session.openService("//blp/refdata"):
            raise RuntimeError("unable to connect to local Bloomberg Terminal blpapi on 127.0.0.1:8194")
        try:
            svc = session.getService("//blp/refdata")
            req = svc.createRequest("ReferenceDataRequest")
            ticker_to_targets: dict[str, list[tuple[str, str, float]]] = {}
            for shorthand, spec in mapping.items():
                tkr = str(spec["ticker"])
                fld = str(spec.get("field", "PX_LAST"))
                scale = float(spec.get("scale", 1.0))
                ticker_to_targets.setdefault(tkr, []).append((shorthand, fld, scale))
            for tkr in ticker_to_targets:
                req.getElement("securities").appendValue(tkr)
            fields_seen: set[str] = set()
            for targets in ticker_to_targets.values():
                for _, fld, _ in targets:
                    if fld not in fields_seen:
                        req.getElement("fields").appendValue(fld)
                        fields_seen.add(fld)
            session.sendRequest(req)
            out: dict[str, float] = {}
            done = False
            while not done:
                ev = session.nextEvent(5000)
                for msg in ev:
                    if msg.hasElement("securityData"):
                        sec_arr = msg.getElement("securityData")
                        for i in range(sec_arr.numValues()):
                            sec = sec_arr.getValueAsElement(i)
                            tkr = sec.getElementAsString("security")
                            fdata = sec.getElement("fieldData")
                            for shorthand, fld, scale in ticker_to_targets.get(tkr, []):
                                if fdata.hasElement(fld):
                                    out[shorthand] = float(fdata.getElementAsFloat(fld)) * scale
                if ev.eventType() == blpapi.Event.RESPONSE:
                    done = True
            return out
        finally:
            session.stop()

    def _poll_lseg(self) -> dict[str, float]:
        import lseg.data as ld  # type: ignore[import-not-found]

        mapping: dict[str, dict[str, Any]] = json.loads(
            self.lseg_mapping_json.read_text(encoding="utf-8")  # type: ignore[union-attr]
        )
        ld.open_session()
        try:
            rics = [str(spec["ric"]) for spec in mapping.values()]
            fields = list({str(spec.get("field", "BID")) for spec in mapping.values()})
            df = ld.get_data(universe=rics, fields=fields)
            out: dict[str, float] = {}
            for shorthand, spec in mapping.items():
                ric = str(spec["ric"])
                fld = str(spec.get("field", "BID"))
                scale = float(spec.get("scale", 1.0))
                rows = df[df["Instrument"] == ric]
                if not rows.empty and fld in rows.columns:
                    out[shorthand] = float(rows.iloc[0][fld]) * scale
            return out
        finally:
            ld.close_session()

    def load_books(self) -> list[dict[str, Any]]:
        if self.book_json is not None and self.book_json.exists():
            raw = json.loads(self.book_json.read_text(encoding="utf-8"))
            if isinstance(raw, dict) and "trades" in raw:
                return [
                    {
                        "id": self.book_json.stem,
                        "name": f"Local Book ({self.book_json.name})",
                        "trade_count": len(raw["trades"]),
                        "book_envelope": raw,
                    }
                ]
        if self.trades_csv is not None and self.trades_csv.exists():
            book = tenorquant.Book.from_csv(self.trades_csv.read_text(encoding="utf-8"))
            env = json.loads(book.to_json())
            return [
                {
                    "id": self.trades_csv.stem,
                    "name": f"Local CSV Book ({self.trades_csv.name})",
                    "trade_count": len(book),
                    "book_envelope": env,
                }
            ]
        sample = tenorquant.datasets.desk_book()
        return [
            {
                "id": "tenorquant-desk-sample",
                "name": "TenorQuant Multi-Desk Sample Book (20 Trades)",
                "trade_count": len(sample),
                "book_envelope": json.loads(sample.to_json()),
            }
        ]


def create_server(
    host: str = "127.0.0.1",
    port: int = 7840,
    *,
    provider: BridgeProvider | None = None,
    token: str | None = None,
    allowed_origin: str = "*",
) -> ThreadingHTTPServer:
    """Creates a configured `ThreadingHTTPServer` implementing the SigmaField Open Feed Protocol."""
    active_provider = provider or BridgeProvider()
    expected_token = token or os.environ.get("SIGMAFIELD_BRIDGE_TOKEN")

    class OpenFeedHandler(BaseHTTPRequestHandler):
        server_version = f"TenorQuantBridge/{tenorquant.__version__}"

        def log_message(self, fmt: str, *args: Any) -> None:
            return

        def _write_cors_headers(self) -> None:
            req_origin = self.headers.get("Origin")
            origin_val = (
                req_origin
                if allowed_origin == "*" and req_origin
                else allowed_origin
            )
            self.send_header("Access-Control-Allow-Origin", origin_val)
            self.send_header("Access-Control-Allow-Methods", "GET, OPTIONS")
            self.send_header(
                "Access-Control-Allow-Headers",
                "Content-Type, Authorization, X-SigmaField-Token, Access-Control-Request-Private-Network",
            )
            self.send_header("Access-Control-Allow-Private-Network", "true")
            self.send_header("Vary", "Origin")

        def _authorized(self) -> bool:
            if not expected_token:
                return True
            auth = self.headers.get("Authorization", "")
            hdr = self.headers.get("X-SigmaField-Token", "")
            return auth == f"Bearer {expected_token}" or hdr == expected_token

        def _send_json(self, status: int, payload: dict[str, Any]) -> None:
            body = json.dumps(payload).encode("utf-8")
            self.send_response(status)
            self._write_cors_headers()
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_OPTIONS(self) -> None:  # noqa: N802
            self.send_response(204)
            self._write_cors_headers()
            self.send_header("Content-Length", "0")
            self.end_headers()

        def do_GET(self) -> None:  # noqa: N802
            if not self._authorized():
                self._send_json(
                    401,
                    {
                        "error": "unauthorized",
                        "message": "Provide Authorization: Bearer <token> or X-SigmaField-Token",
                    },
                )
                return

            parsed = urlparse(self.path)
            path = parsed.path.rstrip("/") or "/"
            query = parse_qs(parsed.query)

            try:
                if path == "/v1/health":
                    self._send_json(
                        200,
                        {
                            "status": "ok",
                            "protocol": "sigmafield.open-feed",
                            "protocol_version": PROTOCOL_VERSION,
                            "engine_version": tenorquant.__version__,
                            "capabilities": active_provider.capabilities(),
                            "timestamp": dt.datetime.now(dt.timezone.utc).isoformat(),
                        },
                    )
                elif path == "/v1/quotes":
                    as_of, quotes, fixings, source = active_provider.load_quotes_and_fixings()
                    req_as_of = query.get("as_of", [as_of])[0]
                    self._send_json(
                        200,
                        {
                            "schema_version": 1,
                            "as_of": req_as_of,
                            "source": source,
                            "quote_count": len(quotes),
                            "quotes": quotes,
                            "fixings": fixings,
                        },
                    )
                elif path == "/v1/fixings":
                    as_of, _, fixings, source = active_provider.load_quotes_and_fixings()
                    idx_filter = query.get("index", [None])[0]
                    filtered = (
                        [f for f in fixings if f.get("index") == idx_filter]
                        if idx_filter
                        else fixings
                    )
                    self._send_json(
                        200,
                        {
                            "schema_version": 1,
                            "as_of": as_of,
                            "source": source,
                            "fixings": filtered,
                        },
                    )
                elif path == "/v1/books":
                    books = active_provider.load_books()
                    book_id = query.get("id", [None])[0]
                    if book_id:
                        books = [b for b in books if b["id"] == book_id]
                    self._send_json(
                        200,
                        {
                            "schema_version": 1,
                            "as_of": active_provider.as_of or _today_iso(),
                            "books": books,
                        },
                    )
                else:
                    self._send_json(
                        404,
                        {
                            "error": "not_found",
                            "endpoints": ["/v1/health", "/v1/quotes", "/v1/fixings", "/v1/books"],
                        },
                    )
            except Exception as exc:  # noqa: BLE001
                self._send_json(500, {"error": "bridge_provider_error", "message": str(exc)})

    return ThreadingHTTPServer((host, port), OpenFeedHandler)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        prog="python -m tenorquant.bridge",
        description="Local loopback SigmaField Open Feed Protocol gateway (127.0.0.1:7840).",
    )
    parser.add_argument("--host", default="127.0.0.1", help="Bind address (default: 127.0.0.1)")
    parser.add_argument("--port", type=int, default=7840, help="TCP port (default: 7840)")
    parser.add_argument("--as-of", default=None, help="Override valuation close date (YYYY-MM-DD)")
    parser.add_argument("--token", default=None, help="Optional bearer/header token")
    parser.add_argument("--origin", default="*", help="Allowed CORS Origin header (default: *)")
    parser.add_argument("--quotes-csv", type=Path, default=None, help="Local shorthand quotes CSV")
    parser.add_argument("--quotes-json", type=Path, default=None, help="Local quotes JSON")
    parser.add_argument("--book-json", type=Path, default=None, help="Local BookEnvelope JSON")
    parser.add_argument("--trades-csv", type=Path, default=None, help="Local trades CSV")
    parser.add_argument("--sqlite", type=Path, default=None, help="Local SQLite database file")
    parser.add_argument("--upstream-url", default=None, help="Internal non-CORS REST base URL")
    parser.add_argument("--blpapi", action="store_true", help="Poll local Bloomberg blpapi (8194)")
    parser.add_argument("--blp-map", type=Path, default=None, help="Bloomberg ticker mapping JSON")
    parser.add_argument("--lseg", action="store_true", help="Poll local LSEG Workspace session")
    parser.add_argument("--lseg-map", type=Path, default=None, help="LSEG RIC mapping JSON")
    args = parser.parse_args(argv)

    provider = BridgeProvider(
        as_of=args.as_of,
        quotes_csv=args.quotes_csv,
        quotes_json=args.quotes_json,
        book_json=args.book_json,
        trades_csv=args.trades_csv,
        sqlite_db=args.sqlite,
        upstream_url=args.upstream_url,
        enable_blpapi=args.blpapi,
        blp_mapping_json=args.blp_map,
        enable_lseg=args.lseg,
        lseg_mapping_json=args.lseg_map,
    )
    server = create_server(
        args.host,
        args.port,
        provider=provider,
        token=args.token,
        allowed_origin=args.origin,
    )
    sys.stdout.write(
        f"TenorQuant Open Feed Bridge v{tenorquant.__version__} listening on "
        f"http://{args.host}:{server.server_port}/v1/health\n"
    )
    sys.stdout.flush()
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
