//! Deterministic 80-column plain-text and self-contained HTML/SVG reports.

use std::fmt;
use std::sync::{Arc, Mutex};

use tenorquant_core::Diagnostics;

/// Custom HTML display callback invoked by [`Report::show`] (used by Pyodide, Jupyter, Web Workers,
/// and tests).
pub type ShowHandler = Arc<dyn Fn(&str) + Send + Sync>;

static SHOW_HANDLER: Mutex<Option<ShowHandler>> = Mutex::new(None);

/// Installs or clears the process-wide HTML report display handler used by [`Report::show`] (`ADR-0021`).
pub fn set_show_handler(handler: Option<ShowHandler>) {
    if let Ok(mut guard) = SHOW_HANDLER.lock() {
        *guard = handler;
    }
}

/// Maximum line width in characters for plain-text desk blotters.
pub const MAX_TEXT_WIDTH: usize = 80;

/// Visual chart style rendered inside HTML reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChartKind {
    /// Connected monotone pillar curve (discount factors, zero rates, survival probabilities).
    Line,
    /// Signed horizontal/vertical bar ladder (bucketed delta, scenario P&L, attribution).
    Bar,
}

/// One inline SVG chart specification included in a [`Report`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ReportChart {
    /// Chart heading.
    pub title: String,
    /// Axis unit label, such as `bp`, `USD`, or `DF`.
    pub unit: String,
    /// Visual representation kind.
    pub kind: ChartKind,
    /// Ordered `(label, value)` data points.
    pub series: Vec<(String, f64)>,
}

impl ReportChart {
    /// Creates a chart specification.
    pub fn new(
        title: impl Into<String>,
        unit: impl Into<String>,
        kind: ChartKind,
        series: Vec<(String, f64)>,
    ) -> Self {
        Self {
            title: title.into(),
            unit: unit.into(),
            kind,
            series,
        }
    }
}

/// One tabular section inside a [`Report`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReportTable {
    /// Section heading.
    pub title: String,
    /// Column headers.
    pub headers: Vec<String>,
    /// Row cells matching `headers.len()`.
    pub rows: Vec<Vec<String>>,
}

impl ReportTable {
    /// Creates a tabular report section.
    pub fn new(title: impl Into<String>, headers: Vec<String>, rows: Vec<Vec<String>>) -> Self {
        Self {
            title: title.into(),
            headers,
            rows,
        }
    }
}

/// Self-contained text and HTML/SVG report produced by TenorQuant front-door workflows.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Report {
    /// Primary report title.
    pub title: String,
    /// Context subtitle (such as valuation date, reporting currency, or snapshot hash).
    pub subtitle: String,
    /// Key-value summary metrics rendered at the top of the report.
    pub metrics: Vec<(String, String)>,
    /// Ordered tabular sections.
    pub tables: Vec<ReportTable>,
    /// Ordered inline SVG charts rendered in HTML output.
    pub charts: Vec<ReportChart>,
    /// Calculation diagnostics and convention warnings.
    pub diagnostics: Diagnostics,
}

impl Report {
    /// Creates a new report with title and subtitle.
    pub fn new(title: impl Into<String>, subtitle: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            subtitle: subtitle.into(),
            metrics: Vec::new(),
            tables: Vec::new(),
            charts: Vec::new(),
            diagnostics: Diagnostics::new(),
        }
    }

    /// Appends a summary key-value metric.
    pub fn with_metric(mut self, label: impl Into<String>, value: impl Into<String>) -> Self {
        self.metrics.push((label.into(), value.into()));
        self
    }

    /// Appends a tabular section.
    pub fn with_table(mut self, table: ReportTable) -> Self {
        self.tables.push(table);
        self
    }

    /// Appends an inline chart for HTML rendering.
    pub fn with_chart(mut self, chart: ReportChart) -> Self {
        self.charts.push(chart);
        self
    }

    /// Attaches calculation diagnostics.
    pub fn with_diagnostics(mut self, diagnostics: Diagnostics) -> Self {
        self.diagnostics = diagnostics;
        self
    }

    /// Formats a deterministic plain-text desk blotter where every line is at most 80 characters.
    pub fn to_text(&self) -> String {
        let mut lines = Vec::new();
        let rule = "=".repeat(MAX_TEXT_WIDTH);
        let thin = "-".repeat(MAX_TEXT_WIDTH);
        lines.push(rule.clone());
        lines.push(clamp_line(&self.title, MAX_TEXT_WIDTH));
        if !self.subtitle.is_empty() {
            lines.push(clamp_line(&self.subtitle, MAX_TEXT_WIDTH));
        }
        lines.push(rule);

        if !self.metrics.is_empty() {
            for (label, value) in &self.metrics {
                lines.push(format_kv_line(label, value, MAX_TEXT_WIDTH));
            }
            lines.push(thin.clone());
        }

        for table in &self.tables {
            lines.push(clamp_line(&format!("[{}]", table.title), MAX_TEXT_WIDTH));
            render_text_table(table, &mut lines);
            lines.push(thin.clone());
        }

        if !self.diagnostics.is_empty() {
            lines.push("Diagnostics:".to_owned());
            for entry in self.diagnostics.entries() {
                let text = format!("  [{:?}] {}: {}", entry.severity, entry.code, entry.message);
                lines.push(clamp_line(&text, MAX_TEXT_WIDTH));
            }
            lines.push(thin);
        }

        lines.join("\n")
    }

    /// Renders a deterministic, self-contained HTML5 document with light/dark CSS and inline SVG.
    pub fn to_html(&self) -> String {
        let mut html = String::with_capacity(4096);
        html.push_str("<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">");
        html.push_str("<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">");
        html.push_str("<title>");
        push_escaped(&mut html, &self.title);
        html.push_str(" — TenorQuant</title><style>");
        html.push_str(REPORT_CSS);
        html.push_str("</style></head><body><main class=\"tq-report\">");
        html.push_str("<header class=\"tq-header\"><div><h1>");
        push_escaped(&mut html, &self.title);
        html.push_str("</h1>");
        if !self.subtitle.is_empty() {
            html.push_str("<p class=\"tq-sub\">");
            push_escaped(&mut html, &self.subtitle);
            html.push_str("</p>");
        }
        html.push_str("</div><span class=\"tq-badge\">TenorQuant ");
        push_escaped(&mut html, env!("CARGO_PKG_VERSION"));
        html.push_str("</span></header>");

        if !self.metrics.is_empty() {
            html.push_str("<section class=\"tq-metrics\">");
            for (label, value) in &self.metrics {
                html.push_str("<div class=\"tq-card\"><span class=\"tq-label\">");
                push_escaped(&mut html, label);
                html.push_str("</span><strong class=\"tq-val\">");
                push_escaped(&mut html, value);
                html.push_str("</strong></div>");
            }
            html.push_str("</section>");
        }

        for chart in &self.charts {
            if !chart.series.is_empty() {
                render_svg_chart(&mut html, chart);
            }
        }

        for table in &self.tables {
            html.push_str("<section class=\"tq-section\"><h2>");
            push_escaped(&mut html, &table.title);
            html.push_str("</h2><table><thead><tr>");
            for (col_idx, header) in table.headers.iter().enumerate() {
                let numeric_col = col_idx > 0
                    && !table.rows.is_empty()
                    && table
                        .rows
                        .iter()
                        .all(|r| r.get(col_idx).is_some_and(|c| looks_numeric(c)));
                if numeric_col {
                    html.push_str("<th class=\"num\">");
                } else {
                    html.push_str("<th>");
                }
                push_escaped(&mut html, header);
                html.push_str("</th>");
            }
            html.push_str("</tr></thead><tbody>");
            for row in &table.rows {
                html.push_str("<tr>");
                for (col_idx, cell) in row.iter().enumerate() {
                    if col_idx > 0 && looks_numeric(cell) {
                        html.push_str("<td class=\"num\">");
                    } else {
                        html.push_str("<td>");
                    }
                    push_escaped(&mut html, cell);
                    html.push_str("</td>");
                }
                html.push_str("</tr>");
            }
            html.push_str("</tbody></table></section>");
        }

        if !self.diagnostics.is_empty() {
            html.push_str("<section class=\"tq-diag\"><h2>Diagnostics</h2><ul>");
            for entry in self.diagnostics.entries() {
                html.push_str("<li><code>");
                push_escaped(&mut html, entry.code.as_str());
                html.push_str("</code>: ");
                push_escaped(&mut html, &entry.message);
                html.push_str("</li>");
            }
            html.push_str("</ul></section>");
        }

        html.push_str("<footer class=\"tq-footer\">TenorQuant ");
        push_escaped(&mut html, env!("CARGO_PKG_VERSION"));
        html.push_str(
            " · Quantitative pricing and risk analysis tools only. Not investment advice.</footer>",
        );
        html.push_str("</main></body></html>");
        html
    }

    /// Passes the rendered self-contained HTML document to an explicit display sink (such as a
    /// Pyodide notebook display callback, Web Worker message bridge, or test harness).
    pub fn show_with(&self, handler: impl FnOnce(&str)) {
        let html = self.to_html();
        handler(&html);
    }

    /// Renders this report via the registered [`set_show_handler`] callback if installed, returning
    /// `true` when dispatched and `false` when no handler is active (`ADR-0021`).
    pub fn show(&self) -> bool {
        let handler = SHOW_HANDLER.lock().ok().and_then(|g| g.clone());
        if let Some(cb) = handler {
            cb(&self.to_html());
            true
        } else {
            false
        }
    }
}

impl fmt::Display for Report {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_text())
    }
}

const REPORT_CSS: &str = ":root{color-scheme:light dark;--bg:#f9f9f7;--fg:#0f172a;--card:#ffffff;--muted:#525866;--border:#e2e5ea;--grid:#eef0f4;--accent:#1d63dc;--accent-soft:rgba(29,99,220,.12);--neg:#d13438}@media(prefers-color-scheme:dark){:root{--bg:#0d0f14;--fg:#f1f5f9;--card:#151922;--muted:#94a3b8;--border:#252c3b;--grid:#1e2433;--accent:#4b91f7;--accent-soft:rgba(75,145,247,.16);--neg:#f87171}}*{box-sizing:border-box}body{margin:0;padding:28px 32px 40px;background:var(--bg);color:var(--fg);font:14px/1.5 system-ui,-apple-system,\"Segoe UI\",sans-serif}.tq-report{max-width:1040px;margin:0 auto}.tq-header{display:flex;justify-content:space-between;align-items:flex-start;border-bottom:1px solid var(--border);padding-bottom:14px;margin-bottom:18px}h1{margin:0;font-size:22px;font-weight:650;letter-spacing:-0.01em}h2{margin:0 0 10px;font-size:14px;font-weight:600;letter-spacing:0.01em}.tq-sub{margin:4px 0 0;color:var(--muted);font-size:13px}.tq-badge{font-size:11px;font-weight:600;padding:4px 10px;border:1px solid var(--border);border-radius:999px;background:var(--card);color:var(--accent);white-space:nowrap}.tq-metrics{display:grid;grid-template-columns:repeat(auto-fit,minmax(175px,1fr));gap:12px;margin-bottom:16px}.tq-card,.tq-section,.tq-diag{background:var(--card);border:1px solid var(--border);border-radius:10px;padding:14px 16px;margin-bottom:14px}.tq-label{display:block;font-size:11px;font-weight:500;text-transform:uppercase;letter-spacing:0.04em;color:var(--muted);margin-bottom:2px}.tq-val{font-size:18px;font-weight:650;font-variant-numeric:tabular-nums}table{width:100%;border-collapse:collapse;font-variant-numeric:tabular-nums;font-size:13px}th,td{text-align:left;padding:7px 10px;border-bottom:1px solid var(--border)}tbody tr:last-child td{border-bottom:none}th{color:var(--muted);font-weight:600;font-size:12px}th.num,td.num{text-align:right}.tick{fill:var(--muted);font-size:10.5px;font-variant-numeric:tabular-nums}.tq-footer{margin-top:20px;padding-top:12px;border-top:1px solid var(--border);color:var(--muted);font-size:12px}@media print{body{padding:0;background:#fff;color:#000}.tq-section,.tq-card{break-inside:avoid}}";

fn looks_numeric(cell: &str) -> bool {
    let trimmed = cell.trim();
    if trimmed.is_empty() {
        return false;
    }
    let core = trimmed
        .trim_end_matches("bp")
        .trim_end_matches('%')
        .trim_end_matches(|c: char| c.is_ascii_uppercase() || c == ' ');
    let candidate = if core.is_empty() { trimmed } else { core };
    candidate.replace(',', "").parse::<f64>().is_ok()
}

fn clamp_line(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    if max_chars <= 3 {
        return text.chars().take(max_chars).collect();
    }
    let prefix: String = text.chars().take(max_chars - 3).collect();
    format!("{prefix}...")
}

fn format_kv_line(label: &str, value: &str, width: usize) -> String {
    let label_clamped = clamp_line(label, width / 2);
    let remaining = width.saturating_sub(label_clamped.chars().count() + 2);
    let value_clamped = clamp_line(value, remaining);
    let pad = width.saturating_sub(label_clamped.chars().count() + value_clamped.chars().count());
    format!("{label_clamped}{}{value_clamped}", " ".repeat(pad.max(1)))
}

fn render_text_table(table: &ReportTable, lines: &mut Vec<String>) {
    let cols = table.headers.len();
    if cols == 0 {
        return;
    }
    let separators = (cols - 1) * 2;
    let budget = MAX_TEXT_WIDTH.saturating_sub(separators);
    let base_col = (budget / cols).max(4);
    let mut widths = vec![base_col; cols];
    if let Some(first) = widths.first_mut() {
        *first += budget.saturating_sub(base_col * cols);
    }
    let format_row = |cells: &[String]| -> String {
        let mut out = String::new();
        for (idx, width) in widths.iter().copied().enumerate() {
            if idx > 0 {
                out.push_str("  ");
            }
            let raw = cells.get(idx).map_or("", String::as_str);
            let cell = clamp_line(raw, width);
            let pad = width.saturating_sub(cell.chars().count());
            out.push_str(&cell);
            if idx + 1 < cols {
                out.push_str(&" ".repeat(pad));
            }
        }
        clamp_line(&out, MAX_TEXT_WIDTH)
    };
    lines.push(format_row(&table.headers));
    for row in &table.rows {
        lines.push(format_row(row));
    }
}

fn format_axis_num(val: f64) -> String {
    let abs = val.abs();
    if abs >= 1_000_000.0 {
        format!("{:.2}M", val / 1_000_000.0)
    } else if abs >= 10_000.0 {
        format!("{:.1}k", val / 1_000.0)
    } else if abs >= 10.0 {
        format!("{val:.1}")
    } else if abs >= 0.1 || abs == 0.0 {
        format!("{val:.3}")
    } else {
        format!("{val:.4}")
    }
}

fn short_tick_label(label: &str) -> String {
    if let Some((lhs, rhs)) = label.split_once(':') {
        if lhs == "FX.SPOT" {
            return clamp_line(rhs, 15);
        }
        let parts: Vec<&str> = lhs.split('.').collect();
        let head = if parts.first() == Some(&"CDS") && parts.len() >= 2 {
            parts[1]
        } else {
            parts.first().copied().unwrap_or(lhs)
        };
        return clamp_line(&format!("{head} {rhs}"), 15);
    }
    clamp_line(label, 15)
}

fn render_svg_chart(html: &mut String, chart: &ReportChart) {
    html.push_str("<section class=\"tq-section\"><h2>");
    push_escaped(html, &chart.title);
    if !chart.unit.is_empty() {
        html.push_str(" (");
        push_escaped(html, &chart.unit);
        html.push(')');
    }
    html.push_str("</h2>");
    let width = 760.0_f64;
    let height = 210.0_f64;
    let pad_left = 64.0_f64;
    let pad_right = 24.0_f64;
    let pad_top = 18.0_f64;
    let pad_bottom = 34.0_f64;
    let plot_w = width - pad_left - pad_right;
    let plot_h = height - pad_top - pad_bottom;

    html.push_str(
        "<svg viewBox=\"0 0 760 210\" width=\"100%\" height=\"210\" role=\"img\" aria-label=\"",
    );
    push_escaped(html, &chart.title);
    html.push_str("\">");

    match chart.kind {
        ChartKind::Bar => {
            let min_v = chart.series.iter().map(|(_, v)| *v).fold(0.0_f64, f64::min);
            let max_v = chart.series.iter().map(|(_, v)| *v).fold(0.0_f64, f64::max);
            let span = if (max_v - min_v).abs() < 1e-12 {
                1.0
            } else {
                max_v - min_v
            };
            for frac in [0.0_f64, 0.5, 1.0] {
                let gy = pad_top + frac * plot_h;
                let gv = max_v - frac * span;
                html.push_str(&format!(
                    "<line x1=\"{pad_left:.1}\" y1=\"{gy:.1}\" x2=\"{:.1}\" y2=\"{gy:.1}\" stroke=\"var(--grid)\"/>",
                    width - pad_right
                ));
                html.push_str(&format!(
                    "<text class=\"tick\" x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>",
                    pad_left - 8.0,
                    gy + 3.5,
                    format_axis_num(gv)
                ));
            }
            let zero_y = pad_top + plot_h * (max_v / span).clamp(0.0, 1.0);
            html.push_str(&format!(
                "<line x1=\"{pad_left:.1}\" y1=\"{zero_y:.1}\" x2=\"{:.1}\" y2=\"{zero_y:.1}\" stroke=\"var(--border)\"/>",
                width - pad_right
            ));
            let count = chart.series.len() as f64;
            let step = plot_w / count.max(1.0);
            let bar_w = (step * 0.62).clamp(4.0, 56.0);
            let label_stride = chart.series.len().div_ceil(8).max(1);
            for (idx, (label, value)) in chart.series.iter().enumerate() {
                let cx = pad_left + (idx as f64 + 0.5) * step;
                let x = cx - bar_w * 0.5;
                let val_y = pad_top + plot_h * ((max_v - *value) / span).clamp(0.0, 1.0);
                let top = zero_y.min(val_y);
                let bar_h = (zero_y - val_y).abs().max(1.5);
                let fill = if *value >= 0.0 {
                    "var(--accent)"
                } else {
                    "var(--neg)"
                };
                html.push_str(&format!(
                    "<rect x=\"{x:.1}\" y=\"{top:.1}\" width=\"{bar_w:.1}\" height=\"{bar_h:.1}\" rx=\"2.5\" fill=\"{fill}\"><title>"
                ));
                push_escaped(html, label);
                html.push_str(&format!(": {value:.6}</title></rect>"));
                if idx % label_stride == 0 {
                    html.push_str(&format!(
                        "<text class=\"tick\" x=\"{cx:.1}\" y=\"{:.1}\" text-anchor=\"middle\">",
                        height - 10.0
                    ));
                    push_escaped(html, &short_tick_label(label));
                    html.push_str("</text>");
                }
            }
        }
        ChartKind::Line => {
            let low = chart
                .series
                .iter()
                .map(|(_, v)| *v)
                .fold(f64::INFINITY, f64::min);
            let high = chart
                .series
                .iter()
                .map(|(_, v)| *v)
                .fold(f64::NEG_INFINITY, f64::max);
            let range = if (high - low).abs() < 1e-12 {
                1.0
            } else {
                high - low
            };
            for frac in [0.0_f64, 0.5, 1.0] {
                let gy = pad_top + frac * plot_h;
                let gv = high - frac * range;
                html.push_str(&format!(
                    "<line x1=\"{pad_left:.1}\" y1=\"{gy:.1}\" x2=\"{:.1}\" y2=\"{gy:.1}\" stroke=\"var(--grid)\"/>",
                    width - pad_right
                ));
                html.push_str(&format!(
                    "<text class=\"tick\" x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>",
                    pad_left - 8.0,
                    gy + 3.5,
                    format_axis_num(gv)
                ));
            }
            let denom = (chart.series.len().saturating_sub(1)).max(1) as f64;
            let mut points = String::new();
            let mut area_points = format!("{pad_left:.1},{:.1}", pad_top + plot_h);
            for (idx, (_, value)) in chart.series.iter().enumerate() {
                let x = pad_left + (idx as f64 / denom) * plot_w;
                let y = pad_top + plot_h * ((high - *value) / range).clamp(0.0, 1.0);
                if !points.is_empty() {
                    points.push(' ');
                }
                points.push_str(&format!("{x:.1},{y:.1}"));
                area_points.push_str(&format!(" {x:.1},{y:.1}"));
            }
            let last_x = if chart.series.len() <= 1 {
                pad_left
            } else {
                pad_left + plot_w
            };
            area_points.push_str(&format!(" {last_x:.1},{:.1}", pad_top + plot_h));
            if chart.series.len() > 1 {
                html.push_str(&format!(
                    "<polygon fill=\"var(--accent-soft)\" points=\"{area_points}\"/>"
                ));
            }
            html.push_str(&format!(
                "<polyline fill=\"none\" stroke=\"var(--accent)\" stroke-width=\"2.2\" points=\"{points}\"/>"
            ));
            let label_stride = chart.series.len().div_ceil(7).max(1);
            for (idx, (label, value)) in chart.series.iter().enumerate() {
                let x = pad_left + (idx as f64 / denom) * plot_w;
                let y = pad_top + plot_h * ((high - *value) / range).clamp(0.0, 1.0);
                html.push_str(&format!(
                    "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"3.8\" fill=\"var(--accent)\"><title>"
                ));
                push_escaped(html, label);
                html.push_str(&format!(": {value:.6}</title></circle>"));
                if idx % label_stride == 0 || idx + 1 == chart.series.len() {
                    html.push_str(&format!(
                        "<text class=\"tick\" x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"middle\">",
                        height - 10.0
                    ));
                    push_escaped(html, &short_tick_label(label));
                    html.push_str("</text>");
                }
            }
        }
    }
    html.push_str("</svg></section>");
}

fn push_escaped(target: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => target.push_str("&amp;"),
            '<' => target.push_str("&lt;"),
            '>' => target.push_str("&gt;"),
            '"' => target.push_str("&quot;"),
            '\'' => target.push_str("&#39;"),
            other => target.push(other),
        }
    }
}
