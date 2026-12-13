---
description: Deploy TenorQuant in headless servers, Jupyter notebooks, and browser Web Workers using dual 80-column text and light/dark HTML5 reports, off-main-thread Float64Array transfers, and structured ValidationError pipelines.
numbers: [1, 2, 3]
---

# Reports, workers and production

Across every module of this workbook, you saw `.show()` and `print(report)` render institutional
desk blotters and interactive charts across Python, JavaScript/WebAssembly, and Rust. In this final
workflow chapter, we peel back the operational architecture that lets the **exact same compiled Rust
engine** power:

1. **CLI batch servers & automated risk logs** (`80`-column plain-text tables via `Display` / `str` /
   `toString`),
2. **Jupyter notebooks, web apps & executive tearsheets** (zero-dependency light/dark `HTML5` +
   inline `SVG` charts via `.to_html()` / `toHtml()` / `set_show_handler`), and
3. **Zero-jank browser & Node.js workstations** (`TenorQuantWorkerClient` off-main-thread Web Worker
   RPC with `Float64Array` zero-copy buffer transfers and structured `ValidationError` recovery).

## Dual-format deterministic reports (`to_text`, `to_html`, `show`)

Why does TenorQuant synthesize both plain-text blotters and `HTML5 + SVG` tearsheets inside **Rust**
(`crates/tenorquant-api/src/reports.rs`) rather than relying on external Python charting libraries or
browser-only DOM frameworks?

- **Zero runtime bloat & sandbox safety:** Generated `HTML5` reports embed responsive inline `SVG`
  charts and `CSS` `prefers-color-scheme: dark` theming with **zero external CDN scripts, zero network
  requests, and zero I/O inside the core computation engine**.
- **Environment-aware `.show()` routing (`set_show_handler` / `setShowHandler`):**
  - In **Jupyter / IPython**, `Report._repr_html_()` renders inline cell `iframe` tearsheets automatically.
  - In **browsers (`bindings/wasm/js/index.js`)**, `report.show(containerEl)` mounts a self-sizing
    sandboxed `iframe` directly into your UI pane.
  - In **custom automation pipelines**, registering `tq.set_show_handler(fn)` (Python),
    `setShowHandler(fn)` (JS), or `tenorquant::set_show_handler(Some(...))` (Rust) intercepts every
    `.show()` HTML payload for custom archival, PDF conversion, or message-bus publishing!

Verify the dual-format guarantees (`80`-column width cap, inline `<svg>` charts, and automatic
light/dark CSS support) on `sample_book()`:

[dual-text-and-html-reports.py](../../examples/reports-workers-and-production/dual-text-and-html-reports.py)

Check the four operational invariants:

- Every plain-text line (`38` lines) respects the **`80`-column terminal budget** (`Max plain-text
  width : 80 cols`), never wrapping or corrupting server log aggregators.
- Every `to_html()` / `toHtml()` tearsheet is self-contained (`HTML5 contains <svg> : true`) and
  adapts automatically to user light/dark themes (`HTML5 dark-theme ready : true`).

## Off-main-thread Web Workers (`TenorQuantWorkerClient`)

In a browser derivatives workstation, calibrating a `10`-stage multi-currency market and running
`Dual2` cross-gamma or `2,048`-path Sobol Monte Carlo on the UI thread would freeze `60 fps` mouse
and keyboard responsiveness.

TenorQuant ships a ready-to-run **Web Worker & Node `worker_threads` RPC pair** (`tenorquant/client`
and `tenorquant/worker`) that runs heavy `WASM` math off the main thread and transfers large risk
arrays (`Float64Array` delta and gamma buffers) back via zero-copy `Transferable` `ArrayBuffer`s:

```javascript
import { TenorQuantWorkerClient } from "tenorquant/client";

const client = await TenorQuantWorkerClient.create();
const risk = await client.calibrateAndRiskBook({
  quotesCsv,
  bookJson,
  reportingCurrency: "USD",
  computeGamma: true,
});
// risk.deltas is a transferred Float64Array; UI stayed 100% responsive!
await client.terminate();
```

## Production hardening: lossless archival & multi-issue `ValidationError`

Two rules separate a research prototype from an institutional risk service:

1. **Bit-exact snapshot + book reproducibility:** Archiving `quotes.to_snapshot_json()` alongside
   `book.to_json()` (`schema_version = 1`) must reproduce the exact reporting-currency `PV` (`0.00`
   drift) on replay months later during an audit or P&L dispute.
2. **Never panic on malformed upstream feeds (`ValidationError`):** Dirty trade CSV uploads or stale
   vendor feeds happen every week. Instead of crashing a worker process or stopping at the first bad
   field, TenorQuant accumulates **field- and row-indexed validation diagnostics** (`err.issues` in
   Python and JS; `Error::Validation(ValidationReport)` in Rust) so UIs can highlight *every* broken
   cell in one round trip!

Verify both lossless archival replay and structured `ValidationError` capture:

[production-validation-and-archival.py](../../examples/reports-workers-and-production/production-validation-and-archival.py)

Inspect the production guarantees:

- Round-tripping the full G10 `MarketSnapshot` JSON and multi-currency `BookEnvelope` JSON reproduces
  **`48,050.81 USD`** identically (`diff 0.00`).
- Feeding a malformed CSV row (`kind = "mystery"`, negative notional `-10`) raises a structured
  `ValidationError` carrying machine-readable `.issues` across all three languages without crashing
  the host runtime!

## Try it live — Day-1 desk drills

1. **Inspect `err.issues` field paths:** Print `err.issues` (Python/JS) or `rep.issues()` (Rust) in
   `production-validation-and-archival.py` to inspect the exact row-indexed field path (`rows[0]...`)
   and diagnostic message returned for UI form highlighting.
2. **Custom `set_show_handler` sink:** In a standalone Python or Node script, register
   `tq.set_show_handler(lambda html: open("/tmp/tearsheet.html", "w").write(html))` and open the
   captured tearsheet in any browser offline!

See [API and bindings](../../reference/api.md) for `TenorQuantWorkerClient` RPC methods, `WASM`
`[Symbol.dispose]` memory management, and zero-GIL `PyO3` concurrency. Next, **Reference** provides
quick-lookup maps to TenorQuant's full API surface, mathematical methodology specs, and `0.2.0`
schema compatibility guarantees.
