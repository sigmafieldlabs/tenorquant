//! Deterministic 80-column plain-text and self-contained Finalytics-grade HTML5/SVG tearsheets.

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
    /// Connected single-series pillar curve (discount factors, zero rates, survival probabilities).
    Line,
    /// Multi-series comparison curve or volatility-smile chart with color-coded legend swatches.
    MultiLine,
    /// Vertical signed bar chart.
    Bar,
    /// Horizontal signed tornado bar ladder for quote sensitivities.
    HorizontalBar,
    /// Proportional horizontal segmented bar (e.g. gross PV share by trading desk).
    SegmentedBar,
    /// Cumulative bridge waterfall chart (e.g. end-of-day P&L attribution).
    Waterfall,
}

/// One named data series inside a multi-line [`ReportChart`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ChartSeries {
    /// Human-readable series name shown in the legend.
    pub name: String,
    /// Optional formatted headline figure shown beside the legend label (such as `"3.95%"`).
    pub headline: String,
    /// Ordered `(x_label, y_value)` coordinates.
    pub points: Vec<(String, f64)>,
}

impl ChartSeries {
    /// Creates a named chart series with an optional legend headline value.
    pub fn new(
        name: impl Into<String>,
        headline: impl Into<String>,
        points: Vec<(String, f64)>,
    ) -> Self {
        Self {
            name: name.into(),
            headline: headline.into(),
            points,
        }
    }
}

/// One inline SVG chart specification included in a [`Report`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ReportChart {
    /// Chart heading.
    pub title: String,
    /// Optional plain-English subtitle rendered under the chart heading.
    pub subtitle: String,
    /// Axis unit label, such as `%`, `bp`, `USD`, or `DF`.
    pub unit: String,
    /// Visual representation kind.
    pub kind: ChartKind,
    /// Ordered `(label, value)` data points for single-series charts.
    pub series: Vec<(String, f64)>,
    /// Named series collection for [`ChartKind::MultiLine`] charts.
    pub multi_series: Vec<ChartSeries>,
    /// Optional HTML anchor identifier for in-page navigation pills.
    pub section_id: Option<String>,
}

impl ReportChart {
    /// Creates a single-series chart specification.
    pub fn new(
        title: impl Into<String>,
        unit: impl Into<String>,
        kind: ChartKind,
        series: Vec<(String, f64)>,
    ) -> Self {
        Self {
            title: title.into(),
            subtitle: String::new(),
            unit: unit.into(),
            kind,
            series,
            multi_series: Vec::new(),
            section_id: None,
        }
    }

    /// Creates a multi-series line or smile chart specification.
    pub fn multi_line(
        title: impl Into<String>,
        unit: impl Into<String>,
        multi_series: Vec<ChartSeries>,
    ) -> Self {
        Self {
            title: title.into(),
            subtitle: String::new(),
            unit: unit.into(),
            kind: ChartKind::MultiLine,
            series: Vec::new(),
            multi_series,
            section_id: None,
        }
    }

    /// Attaches an explanatory subtitle beneath the chart heading.
    pub fn with_subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// Assigns an HTML section anchor id so navigation pills can jump to this chart.
    pub fn with_section_id(mut self, id: impl Into<String>) -> Self {
        self.section_id = Some(id.into());
        self
    }

    fn has_data(&self) -> bool {
        match self.kind {
            ChartKind::MultiLine => self.multi_series.iter().any(|s| !s.points.is_empty()),
            _ => !self.series.is_empty(),
        }
    }
}

/// One tabular section inside a [`Report`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReportTable {
    /// Section heading.
    pub title: String,
    /// Optional plain-English subtitle rendered above the table.
    pub subtitle: String,
    /// Column headers.
    pub headers: Vec<String>,
    /// Row cells matching `headers.len()`.
    pub rows: Vec<Vec<String>>,
    /// Optional HTML anchor identifier for in-page navigation pills.
    pub section_id: Option<String>,
    /// Whether the first column should render color-coded series swatches.
    pub swatch_first_col: bool,
}

impl ReportTable {
    /// Creates a tabular report section.
    pub fn new(title: impl Into<String>, headers: Vec<String>, rows: Vec<Vec<String>>) -> Self {
        Self {
            title: title.into(),
            subtitle: String::new(),
            headers,
            rows,
            section_id: None,
            swatch_first_col: false,
        }
    }

    /// Attaches an explanatory subtitle beneath the table heading.
    pub fn with_subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// Assigns an HTML section anchor id for navigation pills.
    pub fn with_section_id(mut self, id: impl Into<String>) -> Self {
        self.section_id = Some(id.into());
        self
    }

    /// Renders color-coded series swatches beside cells in the first column.
    pub fn with_swatches(mut self, enabled: bool) -> Self {
        self.swatch_first_col = enabled;
        self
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
    kicker: String,
    provenance: Vec<String>,
    overview_lead: String,
    metric_subtexts: Vec<Option<String>>,
    nav_items: Vec<(String, String)>,
    pair_charts_from: Option<usize>,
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
            kicker: String::new(),
            provenance: Vec::new(),
            overview_lead: String::new(),
            metric_subtexts: Vec::new(),
            nav_items: Vec::new(),
            pair_charts_from: None,
        }
    }

    /// Sets the uppercase category kicker displayed beneath the primary heading.
    pub fn with_kicker(mut self, kicker: impl Into<String>) -> Self {
        self.kicker = kicker.into();
        self
    }

    /// Sets right-aligned multi-line provenance lines in the report header.
    pub fn with_provenance<I, S>(mut self, lines: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.provenance = lines.into_iter().map(Into::into).collect();
        self
    }

    /// Sets the plain-English lead sentence beneath the `Overview` section heading.
    pub fn with_overview_lead(mut self, lead: impl Into<String>) -> Self {
        self.overview_lead = lead.into();
        self
    }

    /// Configures rounded in-page navigation pills (`(anchor_id, label)`).
    pub fn with_nav<I, A, L>(mut self, items: I) -> Self
    where
        I: IntoIterator<Item = (A, L)>,
        A: Into<String>,
        L: Into<String>,
    {
        self.nav_items = items
            .into_iter()
            .map(|(a, l)| (a.into(), l.into()))
            .collect();
        self
    }

    /// Pairs two consecutive charts starting at `chart_index` side-by-side in a 2-column grid.
    pub fn with_paired_charts_at(mut self, chart_index: usize) -> Self {
        self.pair_charts_from = Some(chart_index);
        self
    }

    /// Appends a summary key-value metric.
    pub fn with_metric(mut self, label: impl Into<String>, value: impl Into<String>) -> Self {
        self.metrics.push((label.into(), value.into()));
        self.metric_subtexts.push(None);
        self
    }

    /// Appends a 3-tier summary KPI card with a contextual sub-caption underneath the headline figure.
    pub fn with_metric_detail(
        mut self,
        label: impl Into<String>,
        value: impl Into<String>,
        subtext: impl Into<String>,
    ) -> Self {
        self.metrics.push((label.into(), value.into()));
        self.metric_subtexts.push(Some(subtext.into()));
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

    /// Renders a deterministic, self-contained HTML5 tearsheet with light/dark CSS and inline SVG.
    pub fn to_html(&self) -> String {
        let mut html = String::with_capacity(12_288);
        html.push_str("<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">");
        html.push_str("<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">");
        html.push_str("<title>");
        push_escaped(&mut html, &self.title);
        html.push_str(" — TenorQuant</title><style>");
        html.push_str(REPORT_CSS);
        html.push_str("</style></head><body><main class=\"tq-report\">");

        // Header: embedded light/dark Option B logo + title + kicker on left, provenance on right.
        html.push_str("<header class=\"tq-top\"><div class=\"tq-brand-col\">");
        html.push_str(LOGO_LIGHT_SVG);
        html.push_str(LOGO_DARK_SVG);
        html.push_str("<h1>");
        push_escaped(&mut html, &self.title);
        html.push_str("</h1>");
        if !self.kicker.is_empty() {
            html.push_str("<div class=\"tq-kicker\">");
            push_escaped(&mut html, &self.kicker);
            html.push_str("</div>");
        }
        html.push_str("</div><div class=\"tq-meta\">");
        if !self.provenance.is_empty() {
            for line in &self.provenance {
                html.push_str("<div>");
                push_escaped(&mut html, line);
                html.push_str("</div>");
            }
        } else if !self.subtitle.is_empty() {
            for part in self.subtitle.split(" | ") {
                html.push_str("<div>");
                push_escaped(&mut html, part);
                html.push_str("</div>");
            }
        }
        html.push_str("<div>TenorQuant ");
        push_escaped(&mut html, env!("CARGO_PKG_VERSION"));
        html.push_str("</div></div></header>");

        // Navigation pills when multiple logical sections exist.
        if !self.nav_items.is_empty() {
            html.push_str("<nav class=\"tq-nav\" aria-label=\"Report sections\">");
            for (anchor, label) in &self.nav_items {
                html.push_str("<a href=\"#");
                push_escaped(&mut html, anchor);
                html.push_str("\">");
                push_escaped(&mut html, label);
                html.push_str("</a>");
            }
            html.push_str("</nav>");
        }

        // Overview section & 3-tier KPI cards.
        if !self.metrics.is_empty() {
            html.push_str("<section id=\"overview\" class=\"tq-block\">");
            if !self.overview_lead.is_empty() || !self.nav_items.is_empty() {
                html.push_str("<div class=\"tq-sec-head\"><h2>Overview</h2>");
                if !self.overview_lead.is_empty() {
                    html.push_str("<p class=\"tq-sec-sub\">");
                    push_escaped(&mut html, &self.overview_lead);
                    html.push_str("</p>");
                }
                html.push_str("</div>");
            }
            let cols_class = if self.metrics.len() >= 6 {
                "tq-metrics tq-metrics-6"
            } else if self.metrics.len() == 5 {
                "tq-metrics tq-metrics-5"
            } else {
                "tq-metrics"
            };
            html.push_str("<div class=\"");
            html.push_str(cols_class);
            html.push_str("\">");
            for (idx, (label, value)) in self.metrics.iter().enumerate() {
                html.push_str("<div class=\"tq-kpi\"><span class=\"tq-label\">");
                push_escaped(&mut html, label);
                html.push_str("</span><strong class=\"tq-val\">");
                push_escaped(&mut html, value);
                html.push_str("</strong>");
                if let Some(Some(sub)) = self.metric_subtexts.get(idx)
                    && !sub.is_empty()
                {
                    html.push_str("<span class=\"tq-subval\">");
                    push_escaped(&mut html, sub);
                    html.push_str("</span>");
                }
                html.push_str("</div>");
            }
            html.push_str("</div></section>");
        }

        // Render charts (supporting optional side-by-side 2-up pairing for compact hero layouts).
        let active_charts: Vec<&ReportChart> =
            self.charts.iter().filter(|c| c.has_data()).collect();
        let mut idx = 0_usize;
        while idx < active_charts.len() {
            if self.pair_charts_from == Some(idx) && idx + 1 < active_charts.len() {
                let left = active_charts[idx];
                let right = active_charts[idx + 1];
                if let Some(sec_id) = &left.section_id {
                    html.push_str("<div id=\"");
                    push_escaped(&mut html, sec_id);
                    html.push_str("\"></div>");
                }
                if let Some(sec_id) = &right.section_id {
                    html.push_str("<div id=\"");
                    push_escaped(&mut html, sec_id);
                    html.push_str("\"></div>");
                }
                html.push_str("<div class=\"tq-grid-2\">");
                render_svg_chart(&mut html, left, true);
                render_svg_chart(&mut html, right, true);
                html.push_str("</div>");
                idx += 2;
            } else {
                render_svg_chart(&mut html, active_charts[idx], false);
                idx += 1;
            }
        }

        // Render tables.
        for table in &self.tables {
            html.push_str("<section");
            if let Some(sec_id) = &table.section_id {
                html.push_str(" id=\"");
                push_escaped(&mut html, sec_id);
                html.push('"');
            }
            html.push_str(" class=\"tq-card tq-table-card\"><h3>");
            push_escaped(&mut html, &table.title);
            html.push_str("</h3>");
            if !table.subtitle.is_empty() {
                html.push_str("<p class=\"tq-card-sub\">");
                push_escaped(&mut html, &table.subtitle);
                html.push_str("</p>");
            }
            html.push_str("<div class=\"tq-table-wrap\"><table><thead><tr>");
            let col_numeric: Vec<bool> = (0..table.headers.len())
                .map(|col_idx| is_numeric_column(&table.rows, col_idx))
                .collect();
            for (col_idx, header) in table.headers.iter().enumerate() {
                if col_numeric.get(col_idx).copied().unwrap_or(false) {
                    html.push_str("<th class=\"num\">");
                } else {
                    html.push_str("<th>");
                }
                push_escaped(&mut html, header);
                html.push_str("</th>");
            }
            html.push_str("</tr></thead><tbody>");
            for (row_idx, row) in table.rows.iter().enumerate() {
                html.push_str("<tr>");
                for (col_idx, cell) in row.iter().enumerate() {
                    let is_num = col_numeric.get(col_idx).copied().unwrap_or(false)
                        || (col_idx > 0 && looks_numeric_value(cell));
                    if is_num {
                        html.push_str("<td class=\"num\">");
                    } else {
                        html.push_str("<td>");
                    }
                    if col_idx == 0 && table.swatch_first_col {
                        let color = series_color_var(row_idx);
                        html.push_str("<span class=\"tq-sw\" style=\"background:");
                        html.push_str(color);
                        html.push_str("\"></span>");
                    }
                    push_escaped(&mut html, cell);
                    html.push_str("</td>");
                }
                html.push_str("</tr>");
            }
            html.push_str("</tbody></table></div></section>");
        }

        if !self.diagnostics.is_empty() {
            html.push_str("<section class=\"tq-card tq-diag\"><h3>Diagnostics</h3><ul>");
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
            " · Quantitative derivatives pricing and risk analysis tools only. Not investment advice.</footer>",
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

const LOGO_LIGHT_SVG: &str = "<svg class=\"lg-light\" viewBox=\"14 -4 636 154\" height=\"30\" role=\"img\" aria-label=\"TenorQuant\"><polygon points=\"28.0,5.8 41.0,30.8 54.0,49.2 67.0,60.9 80.0,66.0 93.0,64.4 106.0,56.2 119.0,41.3 132.0,19.8 180.0,35.1 167.0,76.2 154.0,105.0 141.0,121.6 128.0,126.0 115.0,118.1 102.0,98.0 89.0,65.7 76.0,21.1\" fill=\"#1E40AF\" fill-opacity=\"0.10\"/><path d=\"M 28.0 5.8 L 34.5 19.1 L 41.0 30.8 L 47.5 40.8 L 54.0 49.2 L 60.5 55.9 L 67.0 60.9 L 73.5 64.3 L 80.0 66.0 L 86.5 66.0 L 93.0 64.4 L 99.5 61.1 L 106.0 56.2 L 112.5 49.6 L 119.0 41.3 L 125.5 31.4 L 132.0 19.8\" fill=\"none\" stroke=\"#0D9488\" stroke-width=\"4.8\" stroke-linecap=\"round\"/><path d=\"M 44.0 10.9 L 50.5 27.7 L 57.0 42.4 L 63.5 55.0 L 70.0 65.5 L 76.5 73.8 L 83.0 80.0 L 89.5 84.1 L 96.0 86.0 L 102.5 85.8 L 109.0 83.5 L 115.5 79.0 L 122.0 72.5 L 128.5 63.8 L 135.0 52.9 L 141.5 40.0 L 148.0 24.9\" fill=\"none\" stroke=\"#0D9488\" stroke-width=\"3.0\" stroke-linecap=\"round\"/><path d=\"M 60.0 16.0 L 66.5 36.3 L 73.0 54.1 L 79.5 69.2 L 86.0 81.8 L 92.5 91.7 L 99.0 99.1 L 105.5 103.8 L 112.0 106.0 L 118.5 105.6 L 125.0 102.6 L 131.5 97.0 L 138.0 88.8 L 144.5 78.0 L 151.0 64.6 L 157.5 48.6 L 164.0 30.0\" fill=\"none\" stroke=\"#1E40AF\" stroke-width=\"3.0\" stroke-linecap=\"round\"/><path d=\"M 76.0 21.1 L 82.5 44.9 L 89.0 65.7 L 95.5 83.4 L 102.0 98.0 L 108.5 109.6 L 115.0 118.1 L 121.5 123.6 L 128.0 126.0 L 134.5 125.3 L 141.0 121.6 L 147.5 114.9 L 154.0 105.0 L 160.5 92.1 L 167.0 76.2 L 173.5 57.2 L 180.0 35.1\" fill=\"none\" stroke=\"#1E40AF\" stroke-width=\"4.8\" stroke-linecap=\"round\"/><path d=\"M 28.0 5.8 L 76.0 21.1\" fill=\"none\" stroke=\"#1E40AF\" stroke-width=\"2.4\" stroke-opacity=\"0.65\" stroke-linecap=\"round\"/><path d=\"M 54.0 49.2 L 102.0 98.0\" fill=\"none\" stroke=\"#1E40AF\" stroke-width=\"2.4\" stroke-opacity=\"0.65\" stroke-linecap=\"round\"/><path d=\"M 80.0 66.0 L 128.0 126.0\" fill=\"none\" stroke=\"#1E40AF\" stroke-width=\"4.4\" stroke-linecap=\"round\"/><path d=\"M 106.0 56.2 L 154.0 105.0\" fill=\"none\" stroke=\"#1E40AF\" stroke-width=\"2.4\" stroke-opacity=\"0.65\" stroke-linecap=\"round\"/><path d=\"M 132.0 19.8 L 180.0 35.1\" fill=\"none\" stroke=\"#1E40AF\" stroke-width=\"2.4\" stroke-opacity=\"0.65\" stroke-linecap=\"round\"/><circle cx=\"80.0\" cy=\"66.0\" r=\"4.6\" fill=\"#1E40AF\"/><circle cx=\"96.0\" cy=\"86.0\" r=\"4.6\" fill=\"#1E40AF\"/><circle cx=\"112.0\" cy=\"106.0\" r=\"4.6\" fill=\"#1E40AF\"/><circle cx=\"128.0\" cy=\"126.0\" r=\"4.6\" fill=\"#1E40AF\"/><text x=\"210\" y=\"102\" font-family=\"system-ui,-apple-system,'Segoe UI',sans-serif\" font-size=\"80\" font-weight=\"700\" letter-spacing=\"-2.0\" fill=\"#0F172A\">Tenor<tspan fill=\"#1D63DC\">Quant</tspan></text></svg>";

const LOGO_DARK_SVG: &str = "<svg class=\"lg-dark\" viewBox=\"14 -4 636 154\" height=\"30\" role=\"img\" aria-label=\"TenorQuant\"><polygon points=\"28.0,5.8 41.0,30.8 54.0,49.2 67.0,60.9 80.0,66.0 93.0,64.4 106.0,56.2 119.0,41.3 132.0,19.8 180.0,35.1 167.0,76.2 154.0,105.0 141.0,121.6 128.0,126.0 115.0,118.1 102.0,98.0 89.0,65.7 76.0,21.1\" fill=\"#60A5FA\" fill-opacity=\"0.10\"/><path d=\"M 28.0 5.8 L 34.5 19.1 L 41.0 30.8 L 47.5 40.8 L 54.0 49.2 L 60.5 55.9 L 67.0 60.9 L 73.5 64.3 L 80.0 66.0 L 86.5 66.0 L 93.0 64.4 L 99.5 61.1 L 106.0 56.2 L 112.5 49.6 L 119.0 41.3 L 125.5 31.4 L 132.0 19.8\" fill=\"none\" stroke=\"#2DD4BF\" stroke-width=\"4.8\" stroke-linecap=\"round\"/><path d=\"M 44.0 10.9 L 50.5 27.7 L 57.0 42.4 L 63.5 55.0 L 70.0 65.5 L 76.5 73.8 L 83.0 80.0 L 89.5 84.1 L 96.0 86.0 L 102.5 85.8 L 109.0 83.5 L 115.5 79.0 L 122.0 72.5 L 128.5 63.8 L 135.0 52.9 L 141.5 40.0 L 148.0 24.9\" fill=\"none\" stroke=\"#2DD4BF\" stroke-width=\"3.0\" stroke-linecap=\"round\"/><path d=\"M 60.0 16.0 L 66.5 36.3 L 73.0 54.1 L 79.5 69.2 L 86.0 81.8 L 92.5 91.7 L 99.0 99.1 L 105.5 103.8 L 112.0 106.0 L 118.5 105.6 L 125.0 102.6 L 131.5 97.0 L 138.0 88.8 L 144.5 78.0 L 151.0 64.6 L 157.5 48.6 L 164.0 30.0\" fill=\"none\" stroke=\"#60A5FA\" stroke-width=\"3.0\" stroke-linecap=\"round\"/><path d=\"M 76.0 21.1 L 82.5 44.9 L 89.0 65.7 L 95.5 83.4 L 102.0 98.0 L 108.5 109.6 L 115.0 118.1 L 121.5 123.6 L 128.0 126.0 L 134.5 125.3 L 141.0 121.6 L 147.5 114.9 L 154.0 105.0 L 160.5 92.1 L 167.0 76.2 L 173.5 57.2 L 180.0 35.1\" fill=\"none\" stroke=\"#60A5FA\" stroke-width=\"4.8\" stroke-linecap=\"round\"/><path d=\"M 28.0 5.8 L 76.0 21.1\" fill=\"none\" stroke=\"#60A5FA\" stroke-width=\"2.4\" stroke-opacity=\"0.65\" stroke-linecap=\"round\"/><path d=\"M 54.0 49.2 L 102.0 98.0\" fill=\"none\" stroke=\"#60A5FA\" stroke-width=\"2.4\" stroke-opacity=\"0.65\" stroke-linecap=\"round\"/><path d=\"M 80.0 66.0 L 128.0 126.0\" fill=\"none\" stroke=\"#60A5FA\" stroke-width=\"4.4\" stroke-linecap=\"round\"/><path d=\"M 106.0 56.2 L 154.0 105.0\" fill=\"none\" stroke=\"#60A5FA\" stroke-width=\"2.4\" stroke-opacity=\"0.65\" stroke-linecap=\"round\"/><path d=\"M 132.0 19.8 L 180.0 35.1\" fill=\"none\" stroke=\"#60A5FA\" stroke-width=\"2.4\" stroke-opacity=\"0.65\" stroke-linecap=\"round\"/><circle cx=\"80.0\" cy=\"66.0\" r=\"4.6\" fill=\"#60A5FA\"/><circle cx=\"96.0\" cy=\"86.0\" r=\"4.6\" fill=\"#60A5FA\"/><circle cx=\"112.0\" cy=\"106.0\" r=\"4.6\" fill=\"#60A5FA\"/><circle cx=\"128.0\" cy=\"126.0\" r=\"4.6\" fill=\"#60A5FA\"/><text x=\"210\" y=\"102\" font-family=\"system-ui,-apple-system,'Segoe UI',sans-serif\" font-size=\"80\" font-weight=\"700\" letter-spacing=\"-2.0\" fill=\"#F8FAFC\">Tenor<tspan fill=\"#60A5FA\">Quant</tspan></text></svg>";

const REPORT_CSS: &str = ":root{color-scheme:light dark;--bg:#f9f9f7;--fg:#0b0b0b;--card:#ffffff;--muted:#52514e;--border:rgba(11,11,11,.10);--grid:rgba(11,11,11,.07);--s1:#1d63dc;--s2:#e05d26;--s3:#0d9488;--s4:#7c3aed;--s5:#be185d;--accent:#1d63dc;--accent-soft:rgba(29,99,220,.10);--pos:#0d9488;--neg:#d9483b}@media(prefers-color-scheme:dark){:root{--bg:#0d0f14;--fg:#f0efec;--card:#151821;--muted:#a3a299;--border:rgba(255,255,255,.10);--grid:rgba(255,255,255,.07);--s1:#5294ff;--s2:#fb923c;--s3:#2dd4bf;--s4:#a78bfa;--s5:#f472b6;--accent:#5294ff;--accent-soft:rgba(82,148,255,.14);--pos:#2dd4bf;--neg:#f87171}.lg-light{display:none!important}.lg-dark{display:block!important}}*{box-sizing:border-box}html{scroll-behavior:smooth}body{margin:0;padding:20px 32px 44px;background:var(--bg);color:var(--fg);font:14px/1.46 system-ui,-apple-system,\"Segoe UI\",sans-serif}.tq-report{max-width:1060px;margin:0 auto}.lg-light{display:block;height:27px;width:auto;margin-bottom:6px}.lg-dark{display:none;height:27px;width:auto;margin-bottom:6px}.tq-top{display:flex;justify-content:space-between;align-items:flex-end;gap:20px;border-bottom:1px solid var(--border);padding-bottom:12px;margin-bottom:12px}.tq-brand-col{min-width:0}h1{margin:0;font-size:24px;font-weight:700;letter-spacing:-0.02em;line-height:1.18}.tq-kicker{margin-top:3px;font-size:11px;font-weight:600;letter-spacing:0.08em;text-transform:uppercase;color:var(--muted)}.tq-meta{text-align:right;font-size:12.5px;line-height:1.48;color:var(--muted);font-variant-numeric:tabular-nums;flex-shrink:0}.tq-nav{display:flex;flex-wrap:wrap;gap:7px;margin-bottom:13px}.tq-nav a{text-decoration:none;color:var(--fg);font-size:12.5px;font-weight:500;padding:4px 12px;border:1px solid var(--border);border-radius:999px;background:var(--card);transition:border-color .15s}.tq-nav a:hover{border-color:var(--accent);color:var(--accent)}.tq-block{margin-bottom:11px}.tq-sec-head{margin-bottom:8px}h2{margin:0;font-size:17px;font-weight:700;letter-spacing:-0.01em}.tq-sec-sub{margin:2px 0 0;font-size:12.5px;color:var(--muted)}h3{margin:0;font-size:14.5px;font-weight:650;letter-spacing:-0.01em}.tq-card-sub{margin:2px 0 6px;font-size:12px;color:var(--muted)}.tq-metrics{display:grid;grid-template-columns:repeat(auto-fit,minmax(170px,1fr));gap:9px}.tq-metrics-5{grid-template-columns:repeat(5,minmax(0,1fr))}.tq-metrics-6{grid-template-columns:repeat(6,minmax(0,1fr))}@media(max-width:920px){.tq-metrics-5,.tq-metrics-6{grid-template-columns:repeat(auto-fit,minmax(160px,1fr))}.tq-top{flex-direction:column;align-items:flex-start}.tq-meta{text-align:left}}.tq-kpi{background:var(--card);border:1px solid var(--border);border-radius:11px;padding:11px 14px;display:flex;flex-direction:column;gap:1px}.tq-label{font-size:12px;font-weight:500;color:var(--muted);line-height:1.28}.tq-val{font-size:20px;font-weight:700;letter-spacing:-0.02em;font-variant-numeric:tabular-nums;line-height:1.25;margin-top:2px}.tq-subval{font-size:11px;color:var(--muted);font-variant-numeric:tabular-nums;margin-top:2px}.tq-grid-2{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:11px;margin-bottom:11px}@media(max-width:860px){.tq-grid-2{grid-template-columns:1fr}}.tq-card{background:var(--card);border:1px solid var(--border);border-radius:11px;padding:12px 15px;margin-bottom:11px}.tq-grid-2 .tq-card{margin-bottom:0}.tq-legend{display:flex;flex-wrap:wrap;gap:13px;margin:5px 0 5px;font-size:11.5px;color:var(--muted);font-variant-numeric:tabular-nums}.tq-leg-item{display:inline-flex;align-items:center;gap:5px}.tq-sw{display:inline-block;width:9px;height:9px;border-radius:2.5px;flex-shrink:0;margin-right:6px;vertical-align:middle}.tq-leg-item .tq-sw{margin-right:0}.tq-table-wrap{overflow-x:auto;margin-top:6px}table{width:100%;border-collapse:collapse;font-variant-numeric:tabular-nums;font-size:12.5px}th,td{text-align:left;padding:7px 10px;border-bottom:1px solid var(--border)}tbody tr:last-child td{border-bottom:none}th{color:var(--muted);font-weight:600;font-size:11.5px}th.num,td.num{text-align:right}.tick{fill:var(--muted);font-size:10px;font-variant-numeric:tabular-nums}.axis-title{fill:var(--muted);font-size:10px}.bar-lbl{fill:var(--fg);font-size:10px;font-weight:600;font-variant-numeric:tabular-nums}.seg-lbl{fill:#fff;font-size:10.5px;font-weight:650;font-variant-numeric:tabular-nums}.tq-footer{margin-top:20px;padding-top:12px;border-top:1px solid var(--border);color:var(--muted);font-size:12px}@media print{body{padding:0;background:#fff;color:#000}.tq-card,.tq-kpi{break-inside:avoid}}";

const SERIES_VARS: [&str; 5] = [
    "var(--s1)",
    "var(--s2)",
    "var(--s3)",
    "var(--s4)",
    "var(--s5)",
];

fn series_color_var(idx: usize) -> &'static str {
    SERIES_VARS[idx % SERIES_VARS.len()]
}

// ============================================================================
// Financial Number Formatting Helpers
// ============================================================================

/// Formats an unsigned integer with thousands commas (`1482650` -> `"1,482,650"`).
pub(crate) fn fmt_commas(value: u128) -> String {
    let digits = value.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Formats a floating-point number with `decimals` fractional digits, thousands commas, and
/// Unicode minus `−` (`\u{2212}`), clamping `-0.0` to unsigned zero.
pub(crate) fn fmt_num(val: f64, decimals: usize) -> String {
    if !val.is_finite() {
        return "—".to_owned();
    }
    let scale = 10_f64.powi(decimals.min(9) as i32);
    let rounded = (val * scale).round();
    if rounded == 0.0 {
        return if decimals == 0 {
            "0".to_owned()
        } else {
            format!("0.{}", "0".repeat(decimals))
        };
    }
    let neg = rounded < 0.0;
    let abs_scaled = rounded.abs() as u128;
    let factor = 10_u128.pow(decimals.min(9) as u32);
    let int_part = fmt_commas(abs_scaled / factor);
    let sign = if neg { "−" } else { "" };
    if decimals == 0 {
        format!("{sign}{int_part}")
    } else {
        let frac = abs_scaled % factor;
        format!("{sign}{int_part}.{frac:0width$}", width = decimals)
    }
}

/// Formats a signed number (`+12,480` / `−12,480`), rendering `"—"` when rounded to zero.
pub(crate) fn fmt_signed_num(val: f64, decimals: usize) -> String {
    if !val.is_finite() {
        return "—".to_owned();
    }
    let scale = 10_f64.powi(decimals.min(9) as i32);
    let rounded = (val * scale).round();
    if rounded == 0.0 {
        return "—".to_owned();
    }
    let abs_str = fmt_num(val.abs(), decimals);
    if rounded > 0.0 {
        format!("+{abs_str}")
    } else {
        format!("−{abs_str}")
    }
}

fn currency_symbol(ccy: &str) -> Option<&'static str> {
    match ccy {
        "USD" => Some("$"),
        "EUR" => Some("€"),
        "GBP" => Some("£"),
        "JPY" => Some("¥"),
        _ => None,
    }
}

fn money_decimals(abs_amount: f64, ccy: &str) -> usize {
    if ccy == "JPY" || abs_amount >= 1_000.0 {
        0
    } else {
        2
    }
}

/// Formats a monetary headline figure (`$1,482,650`, `−€18,450`, `12,400 CHF`).
pub(crate) fn fmt_money(amount: f64, ccy: &str) -> String {
    if !amount.is_finite() {
        return "—".to_owned();
    }
    let decimals = money_decimals(amount.abs(), ccy);
    let scale = 10_f64.powi(decimals as i32);
    let rounded = (amount * scale).round();
    let neg = rounded < 0.0;
    let mag = fmt_num(amount.abs(), decimals);
    let sign = if neg { "−" } else { "" };
    if let Some(sym) = currency_symbol(ccy) {
        format!("{sign}{sym}{mag}")
    } else {
        format!("{sign}{mag} {ccy}")
    }
}

/// Formats a monetary table cell, returning `"—"` when effectively zero.
pub(crate) fn fmt_money_cell(amount: f64, ccy: &str) -> String {
    if !amount.is_finite() {
        return "—".to_owned();
    }
    let zero_tol = if ccy == "JPY" { 0.5 } else { 0.005 };
    if amount.abs() < zero_tol {
        return "—".to_owned();
    }
    fmt_money(amount, ccy)
}

/// Formats a signed monetary change or Greek (`+$69,297`, `−$11,840`, `"—"` when zero).
pub(crate) fn fmt_signed_money(amount: f64, ccy: &str) -> String {
    if !amount.is_finite() {
        return "—".to_owned();
    }
    let zero_tol = if ccy == "JPY" { 0.5 } else { 0.005 };
    if amount.abs() < zero_tol {
        return "—".to_owned();
    }
    let decimals = if ccy == "JPY" || amount.abs() >= 100.0 {
        0
    } else {
        2
    };
    let mag = fmt_num(amount.abs(), decimals);
    let sign = if amount >= 0.0 { "+" } else { "−" };
    if let Some(sym) = currency_symbol(ccy) {
        format!("{sign}{sym}{mag}")
    } else {
        format!("{sign}{mag} {ccy}")
    }
}

/// Formats a decimal rate or volatility as a percentage (`0.0395` -> `"3.95%"`).
pub(crate) fn fmt_pct(decimal_rate: f64, decimals: usize) -> String {
    format!("{}%", fmt_num(decimal_rate * 100.0, decimals))
}

/// Formats a decimal spread or rate in basis points (`0.0105` -> `"105.0 bp"`, `-0.0012` -> `"−12.0 bp"`).
pub(crate) fn fmt_bps(decimal_rate: f64, decimals: usize) -> String {
    format!("{} bp", fmt_num(decimal_rate * 10_000.0, decimals))
}

/// Formats a calibration solver residual cleanly in basis points.
pub(crate) fn fmt_residual_bps(abs_residual: f64) -> String {
    let bps = abs_residual * 10_000.0;
    if bps < 0.01 {
        "< 0.01 bp".to_owned()
    } else {
        format!("{:.2} bp", bps)
    }
}

/// Formats a compact readable label from a canonical quote shorthand for chart axes.
pub(crate) fn human_quote_label(shorthand: &str) -> String {
    let parts: Vec<&str> = shorthand.split(':').collect();
    match parts.as_slice() {
        ["FX.SPOT", pair] => {
            if pair.len() == 6 {
                format!("{}/{} Spot", &pair[..3], &pair[3..])
            } else {
                format!("{pair} Spot")
            }
        }
        ["EQ.SPOT", idx] => format!("{idx} Spot"),
        ["EQ.FWD", idx, term] => format!("{idx} {term} Fwd"),
        ["FXOPT" | "FX.OPT", pair, exp, smile] => {
            let p = if pair.len() == 6 {
                format!("{}/{}", &pair[..3], &pair[3..])
            } else {
                (*pair).to_owned()
            };
            format!("{p} {exp} {smile}")
        }
        ["EQOPT" | "EQ.OPT", contract, exp, strike, ..] => {
            let root = contract.split('.').nth(1).unwrap_or(contract);
            format!("{root} {exp} {strike}")
        }
        ["SWAPTION", conv, term, ..] => {
            let ccy = conv.split('.').next().unwrap_or(conv);
            format!("{ccy} {term} Swptn")
        }
        ["CAP" | "FLOOR", conv, term, strike, ..] => {
            let ccy = conv.split('.').next().unwrap_or(conv);
            format!("{ccy} {term} {strike} {}", parts[0])
        }
        [lhs, rhs] if lhs.ends_with(".XCS") => {
            let pair = lhs.trim_end_matches(".XCS");
            if pair.len() == 6 {
                format!("{}/{} {rhs} Basis", &pair[..3], &pair[3..])
            } else {
                format!("{pair} {rhs} Basis")
            }
        }
        [lhs, rhs, ..] if lhs.starts_with("CDS.") => {
            let entity = lhs.split('.').nth(1).unwrap_or("CDS");
            format!("{entity} {rhs} CDS")
        }
        ["CDS", credit_id, rhs, ..] => {
            let entity = credit_id.split('.').next().unwrap_or("CDS");
            format!("{entity} {rhs} CDS")
        }
        [lhs, rhs] => {
            let segs: Vec<&str> = lhs.split('.').collect();
            if segs.len() >= 2 {
                format!("{} {} {rhs}", segs[0], segs[1])
            } else {
                format!("{lhs} {rhs}")
            }
        }
        _ => clamp_line(shorthand, 20),
    }
}

// ============================================================================
// Table Numeric Detection & Plain-Text Blotter Helpers
// ============================================================================

fn is_dash_placeholder(trimmed: &str) -> bool {
    trimmed == "—" || trimmed == "-" || trimmed == "–"
}

fn looks_numeric_value(cell: &str) -> bool {
    let mut s = cell.trim();
    if s.is_empty() || is_dash_placeholder(s) {
        return false;
    }
    s = s.trim_start_matches(['<', '>', '≈', ' ']);
    s = s.trim_start_matches(['+', '-', '−', '$', '€', '£', '¥', ' ']);
    s = s.trim_start_matches(['$', '€', '£', '¥', ' ']);
    s = s.trim_end_matches("bps").trim_end_matches("bp");
    s = s.trim_end_matches('%');
    s = s.trim_end_matches(|c: char| c.is_ascii_uppercase() || c == ' ');
    let cleaned = s.trim().replace(['−', ','], "");
    if cleaned.is_empty() {
        return false;
    }
    cleaned.parse::<f64>().is_ok()
}

fn is_numeric_column(rows: &[Vec<String>], col_idx: usize) -> bool {
    if col_idx == 0 || rows.is_empty() {
        return false;
    }
    let mut saw_number = false;
    for row in rows {
        let Some(cell) = row.get(col_idx) else {
            return false;
        };
        let trimmed = cell.trim();
        if trimmed.is_empty() || is_dash_placeholder(trimmed) {
            continue;
        }
        if looks_numeric_value(trimmed) {
            saw_number = true;
        } else {
            return false;
        }
    }
    saw_number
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

// ============================================================================
// Nice-Number Axis Ticks & SVG Chart Renderer
// ============================================================================

fn nice_ticks(min_raw: f64, max_raw: f64, target_count: usize) -> (f64, f64, Vec<f64>) {
    let (mut lo, mut hi) = if !min_raw.is_finite() || !max_raw.is_finite() {
        (0.0, 1.0)
    } else if (max_raw - min_raw).abs() < 1e-12 {
        if min_raw.abs() < 1e-12 {
            (0.0, 1.0)
        } else {
            let delta = min_raw.abs() * 0.1;
            (min_raw - delta, max_raw + delta)
        }
    } else {
        (min_raw, max_raw)
    };
    if lo > hi {
        std::mem::swap(&mut lo, &mut hi);
    }
    let rough = (hi - lo) / (target_count.max(2) as f64);
    let mag = 10_f64.powf(rough.log10().floor());
    let norm = rough / mag;
    let nice_mult = if norm <= 1.0 {
        1.0
    } else if norm <= 2.0 {
        2.0
    } else if norm <= 2.5 {
        2.5
    } else if norm <= 5.0 {
        5.0
    } else {
        10.0
    };
    let step = nice_mult * mag;
    let tick_min = (lo / step).floor() * step;
    let tick_max = (hi / step).ceil() * step;
    let count = ((tick_max - tick_min) / step).round() as usize;
    let mut ticks = Vec::with_capacity(count.saturating_add(1).min(16));
    for idx in 0..=count.min(14) {
        let mut v = tick_min + (idx as f64) * step;
        if v.abs() < step * 1e-9 {
            v = 0.0;
        }
        ticks.push(v);
    }
    let actual_max = ticks.last().copied().unwrap_or(tick_max);
    (tick_min, actual_max, ticks)
}

fn format_axis_tick(val: f64, step: f64, unit: &str) -> String {
    let abs = val.abs();
    if unit.starts_with('%') {
        let dec = if step >= 1.0 {
            0
        } else if step >= 0.1 {
            1
        } else {
            2
        };
        return format!("{}%", fmt_num(val, dec));
    }
    if let Some(sym) = currency_symbol(unit) {
        let sign = if val < -1e-9 { "−" } else { "" };
        if abs >= 1_000_000.0 || (abs > 0.0 && step >= 1_000_000.0) {
            return format!("{sign}{sym}{}M", fmt_num(abs / 1_000_000.0, 1));
        }
        if abs > 0.0 && step >= 1_000.0 {
            let dec = if (step % 1_000.0).abs() < 1e-6 { 0 } else { 1 };
            return format!("{sign}{sym}{}k", fmt_num(abs / 1_000.0, dec));
        }
        let dec = if step >= 1.0 { 0 } else { 2 };
        return format!("{sign}{sym}{}", fmt_num(abs, dec));
    }
    if abs >= 1_000_000.0 {
        format!("{}M", fmt_num(val / 1_000_000.0, 1))
    } else if abs > 0.0 && step >= 1_000.0 {
        let dec = if (step % 1_000.0).abs() < 1e-6 { 0 } else { 1 };
        format!("{}k", fmt_num(val / 1_000.0, dec))
    } else if step >= 1.0 {
        fmt_num(val, 0)
    } else if step >= 0.1 {
        fmt_num(val, 1)
    } else if step >= 0.01 {
        fmt_num(val, 2)
    } else {
        fmt_num(val, 4)
    }
}

fn format_callout_val(val: f64, unit: &str) -> String {
    if currency_symbol(unit).is_some() {
        fmt_signed_money(val, unit)
    } else if unit.starts_with('%') {
        format!("{}%", fmt_signed_num(val, 2))
    } else if unit == "bp" {
        format!("{} bp", fmt_signed_num(val, 1))
    } else {
        fmt_signed_num(val, 2)
    }
}

fn render_svg_chart(html: &mut String, chart: &ReportChart, compact: bool) {
    html.push_str("<section");
    if !compact && let Some(sec_id) = &chart.section_id {
        html.push_str(" id=\"");
        push_escaped(html, sec_id);
        html.push('"');
    }
    html.push_str(" class=\"tq-card\"><h3>");
    push_escaped(html, &chart.title);
    html.push_str("</h3>");
    if !chart.subtitle.is_empty() {
        html.push_str("<p class=\"tq-card-sub\">");
        push_escaped(html, &chart.subtitle);
        html.push_str("</p>");
    }

    match chart.kind {
        ChartKind::SegmentedBar => render_segmented_bar(html, chart),
        ChartKind::HorizontalBar => render_horizontal_bar(html, chart, compact),
        ChartKind::MultiLine => render_multi_line(html, chart, compact),
        ChartKind::Waterfall => render_waterfall(html, chart, compact),
        ChartKind::Bar => render_vertical_bar(html, chart, compact),
        ChartKind::Line => render_single_line(html, chart, compact),
    }

    html.push_str("</section>");
}

fn render_segmented_bar(html: &mut String, chart: &ReportChart) {
    let total: f64 = chart.series.iter().map(|(_, v)| v.abs()).sum();
    if total <= 0.0 {
        html.push_str("<svg viewBox=\"0 0 760 28\" width=\"100%\" height=\"28\"></svg>");
        return;
    }
    let width = 960.0_f64;
    let bar_h = 30.0_f64;
    let gap = 3.0_f64;
    let non_zero: Vec<(usize, &str, f64)> = chart
        .series
        .iter()
        .enumerate()
        .filter(|(_, (_, v))| v.abs() > 0.0)
        .map(|(i, (l, v))| (i, l.as_str(), v.abs()))
        .collect();
    let total_gaps = gap * (non_zero.len().saturating_sub(1) as f64);
    let usable_w = (width - total_gaps).max(10.0);

    html.push_str(&format!(
        "<svg viewBox=\"0 0 {width:.0} {bar_h:.0}\" width=\"100%\" height=\"{bar_h:.0}\" style=\"margin-top:8px\" role=\"img\" aria-label=\""
    ));
    push_escaped(html, &chart.title);
    html.push_str("\">");

    let mut x = 0.0_f64;
    for (idx, (color_idx, label, val)) in non_zero.iter().copied().enumerate() {
        let share = val / total;
        let seg_w = if idx + 1 == non_zero.len() {
            (width - x).max(2.0)
        } else {
            (usable_w * share).max(2.0)
        };
        let color = series_color_var(color_idx);
        html.push_str(&format!(
            "<rect x=\"{x:.1}\" y=\"0\" width=\"{seg_w:.1}\" height=\"{bar_h:.0}\" rx=\"5\" fill=\"{color}\"><title>"
        ));
        push_escaped(html, label);
        html.push_str(&format!(": {:.1}%</title></rect>", share * 100.0));
        if share >= 0.085 {
            html.push_str(&format!(
                "<text class=\"seg-lbl\" x=\"{:.1}\" y=\"19\" text-anchor=\"start\">{:.0}%</text>",
                x + 9.0,
                share * 100.0
            ));
        }
        x += seg_w + gap;
    }
    html.push_str("</svg><div class=\"tq-legend\">");
    for (color_idx, label, val) in non_zero {
        let share = val / total * 100.0;
        let color = series_color_var(color_idx);
        html.push_str("<span class=\"tq-leg-item\"><span class=\"tq-sw\" style=\"background:");
        html.push_str(color);
        html.push_str("\"></span>");
        push_escaped(html, label);
        html.push(' ');
        if currency_symbol(&chart.unit).is_some() {
            let formatted = fmt_money(val, &chart.unit);
            push_escaped(html, &format!("{share:.1}% ({formatted})"));
        } else {
            push_escaped(html, &format!("{share:.1}%"));
        }
        html.push_str("</span>");
    }
    html.push_str("</div>");
}

fn render_horizontal_bar(html: &mut String, chart: &ReportChart, compact: bool) {
    let width = if compact { 480.0_f64 } else { 880.0_f64 };
    let pad_left = if compact { 128.0_f64 } else { 176.0_f64 };
    let pad_right = if compact { 68.0_f64 } else { 86.0_f64 };
    let pad_top = 8.0_f64;
    let pad_bottom = 22.0_f64;
    let row_h = if compact { 21.0_f64 } else { 25.0_f64 };
    let max_rows = if compact { 6 } else { 14 };
    let slice = &chart.series[..chart.series.len().min(max_rows)];
    let plot_h = (slice.len() as f64 * row_h).max(40.0);
    let height = pad_top + plot_h + pad_bottom;
    let plot_w = (width - pad_left - pad_right).max(80.0);

    let min_v = slice.iter().map(|(_, v)| *v).fold(0.0_f64, f64::min);
    let max_v = slice.iter().map(|(_, v)| *v).fold(0.0_f64, f64::max);
    let (lo, hi, ticks) = nice_ticks(min_v, max_v, if compact { 4 } else { 5 });
    let span = (hi - lo).max(1e-12);
    let step = if ticks.len() >= 2 {
        (ticks[1] - ticks[0]).abs()
    } else {
        span
    };

    html.push_str(&format!(
        "<svg viewBox=\"0 0 {width:.0} {height:.0}\" width=\"100%\" height=\"{height:.0}\" style=\"margin-top:6px\" role=\"img\" aria-label=\""
    ));
    push_escaped(html, &chart.title);
    html.push_str("\">");

    for tv in &ticks {
        let gx = pad_left + ((*tv - lo) / span) * plot_w;
        html.push_str(&format!(
            "<line x1=\"{gx:.1}\" y1=\"{pad_top:.1}\" x2=\"{gx:.1}\" y2=\"{:.1}\" stroke=\"var(--grid)\"/>",
            pad_top + plot_h
        ));
        html.push_str(&format!(
            "<text class=\"tick\" x=\"{gx:.1}\" y=\"{:.1}\" text-anchor=\"middle\">{}</text>",
            height - 6.0,
            format_axis_tick(*tv, step, &chart.unit)
        ));
    }

    let zero_x = pad_left + ((0.0 - lo) / span).clamp(0.0, 1.0) * plot_w;
    html.push_str(&format!(
        "<line x1=\"{zero_x:.1}\" y1=\"{pad_top:.1}\" x2=\"{zero_x:.1}\" y2=\"{:.1}\" stroke=\"var(--border)\" stroke-width=\"1.2\"/>",
        pad_top + plot_h
    ));

    let bar_h = (row_h * 0.58).clamp(8.0, 16.0);
    for (idx, (label, val)) in slice.iter().enumerate() {
        let cy = pad_top + (idx as f64 + 0.5) * row_h;
        let y = cy - bar_h * 0.5;
        let vx = pad_left + ((*val - lo) / span).clamp(0.0, 1.0) * plot_w;
        let x = zero_x.min(vx);
        let w = (vx - zero_x).abs().max(1.5);
        let fill = if *val >= 0.0 {
            "var(--s1)"
        } else {
            "var(--neg)"
        };

        let pretty_label = human_quote_label(label);
        html.push_str(&format!(
            "<text class=\"tick\" x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\">",
            pad_left - 8.0,
            cy + 3.5
        ));
        push_escaped(
            html,
            &clamp_line(&pretty_label, if compact { 18 } else { 24 }),
        );
        html.push_str("</text>");

        html.push_str(&format!(
            "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{bar_h:.1}\" rx=\"3\" fill=\"{fill}\"><title>"
        ));
        push_escaped(html, &pretty_label);
        html.push_str(": ");
        push_escaped(html, &format_callout_val(*val, &chart.unit));
        html.push_str("</title></rect>");

        let callout = format_callout_val(*val, &chart.unit);
        html.push_str(&format!(
            "<text class=\"bar-lbl\" x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\">",
            width - 4.0,
            cy + 3.5
        ));
        push_escaped(html, &callout);
        html.push_str("</text>");
    }
    html.push_str("</svg>");
}

fn render_multi_line(html: &mut String, chart: &ReportChart, compact: bool) {
    html.push_str("<div class=\"tq-legend\">");
    for (s_idx, series) in chart.multi_series.iter().enumerate() {
        let color = series_color_var(s_idx);
        html.push_str("<span class=\"tq-leg-item\"><span class=\"tq-sw\" style=\"background:");
        html.push_str(color);
        html.push_str("\"></span>");
        push_escaped(html, &series.name);
        if !series.headline.is_empty() {
            html.push(' ');
            push_escaped(html, &series.headline);
        }
        html.push_str("</span>");
    }
    html.push_str("</div>");

    let width = if compact { 480.0_f64 } else { 880.0_f64 };
    let height = if compact { 196.0_f64 } else { 230.0_f64 };
    let pad_left = if compact { 48.0_f64 } else { 62.0_f64 };
    let pad_right = 18.0_f64;
    let pad_top = 12.0_f64;
    let pad_bottom = 28.0_f64;
    let plot_w = width - pad_left - pad_right;
    let plot_h = height - pad_top - pad_bottom;

    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    for s in &chart.multi_series {
        for (_, v) in &s.points {
            min_v = min_v.min(*v);
            max_v = max_v.max(*v);
        }
    }
    let (lo, hi, ticks) = nice_ticks(min_v, max_v, 4);
    let span = (hi - lo).max(1e-12);
    let step = if ticks.len() >= 2 {
        (ticks[1] - ticks[0]).abs()
    } else {
        span
    };

    html.push_str(&format!(
        "<svg viewBox=\"0 0 {width:.0} {height:.0}\" width=\"100%\" height=\"{height:.0}\" role=\"img\" aria-label=\""
    ));
    push_escaped(html, &chart.title);
    html.push_str("\">");

    for tv in &ticks {
        let gy = pad_top + ((hi - *tv) / span) * plot_h;
        html.push_str(&format!(
            "<line x1=\"{pad_left:.1}\" y1=\"{gy:.1}\" x2=\"{:.1}\" y2=\"{gy:.1}\" stroke=\"var(--grid)\"/>",
            width - pad_right
        ));
        html.push_str(&format!(
            "<text class=\"tick\" x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>",
            pad_left - 7.0,
            gy + 3.5,
            format_axis_tick(*tv, step, &chart.unit)
        ));
    }

    // X-axis labels from the longest series.
    if let Some(longest) = chart
        .multi_series
        .iter()
        .max_by_key(|s| s.points.len())
        .filter(|s| !s.points.is_empty())
    {
        let denom = (longest.points.len().saturating_sub(1)).max(1) as f64;
        let stride = longest
            .points
            .len()
            .div_ceil(if compact { 6 } else { 8 })
            .max(1);
        for (idx, (lbl, _)) in longest.points.iter().enumerate() {
            if idx % stride == 0 || idx + 1 == longest.points.len() {
                let x = pad_left + (idx as f64 / denom) * plot_w;
                html.push_str(&format!(
                    "<text class=\"tick\" x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"middle\">",
                    height - 7.0
                ));
                push_escaped(html, &clamp_line(lbl, 12));
                html.push_str("</text>");
            }
        }
    }

    for (s_idx, series) in chart.multi_series.iter().enumerate() {
        if series.points.is_empty() {
            continue;
        }
        let color = series_color_var(s_idx);
        let denom = (series.points.len().saturating_sub(1)).max(1) as f64;
        let mut poly = String::new();
        for (idx, (_, val)) in series.points.iter().enumerate() {
            let x = pad_left + (idx as f64 / denom) * plot_w;
            let y = pad_top + ((hi - *val) / span).clamp(0.0, 1.0) * plot_h;
            if !poly.is_empty() {
                poly.push(' ');
            }
            poly.push_str(&format!("{x:.1},{y:.1}"));
        }
        html.push_str(&format!(
            "<polyline fill=\"none\" stroke=\"{color}\" stroke-width=\"2.3\" stroke-linecap=\"round\" stroke-linejoin=\"round\" points=\"{poly}\"/>"
        ));
        for (idx, (lbl, val)) in series.points.iter().enumerate() {
            let x = pad_left + (idx as f64 / denom) * plot_w;
            let y = pad_top + ((hi - *val) / span).clamp(0.0, 1.0) * plot_h;
            html.push_str(&format!(
                "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"3.1\" fill=\"{color}\"><title>"
            ));
            push_escaped(html, &series.name);
            html.push_str(" (");
            push_escaped(html, lbl);
            html.push_str(&format!("): {}</title></circle>", fmt_num(*val, 2)));
        }
    }
    html.push_str("</svg>");
}

fn render_waterfall(html: &mut String, chart: &ReportChart, compact: bool) {
    let width = if compact { 480.0_f64 } else { 880.0_f64 };
    let height = if compact { 156.0_f64 } else { 236.0_f64 };
    let pad_left = if compact { 52.0_f64 } else { 66.0_f64 };
    let pad_right = 16.0_f64;
    let pad_top = 12.0_f64;
    let pad_bottom = 24.0_f64;
    let plot_w = width - pad_left - pad_right;
    let plot_h = height - pad_top - pad_bottom;

    // Build floating cumulative steps + final Total bar.
    let mut bars: Vec<(String, f64, f64, f64, bool)> = Vec::with_capacity(chart.series.len() + 1);
    let mut running = 0.0_f64;
    let mut min_v = 0.0_f64;
    let mut max_v = 0.0_f64;
    for (lbl, delta) in &chart.series {
        let start = running;
        let end = running + *delta;
        min_v = min_v.min(start).min(end);
        max_v = max_v.max(start).max(end);
        bars.push((lbl.clone(), start, end, *delta, false));
        running = end;
    }
    bars.push(("Total P&L".to_owned(), 0.0, running, running, true));
    min_v = min_v.min(running);
    max_v = max_v.max(running);

    let (lo, hi, ticks) = nice_ticks(min_v, max_v, 4);
    let span = (hi - lo).max(1e-12);
    let step = if ticks.len() >= 2 {
        (ticks[1] - ticks[0]).abs()
    } else {
        span
    };

    html.push_str(&format!(
        "<svg viewBox=\"0 0 {width:.0} {height:.0}\" width=\"100%\" height=\"{height:.0}\" style=\"margin-top:6px\" role=\"img\" aria-label=\""
    ));
    push_escaped(html, &chart.title);
    html.push_str("\">");

    for tv in &ticks {
        let gy = pad_top + ((hi - *tv) / span) * plot_h;
        html.push_str(&format!(
            "<line x1=\"{pad_left:.1}\" y1=\"{gy:.1}\" x2=\"{:.1}\" y2=\"{gy:.1}\" stroke=\"var(--grid)\"/>",
            width - pad_right
        ));
        html.push_str(&format!(
            "<text class=\"tick\" x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>",
            pad_left - 7.0,
            gy + 3.5,
            format_axis_tick(*tv, step, &chart.unit)
        ));
    }

    let zero_y = pad_top + ((hi - 0.0) / span).clamp(0.0, 1.0) * plot_h;
    html.push_str(&format!(
        "<line x1=\"{pad_left:.1}\" y1=\"{zero_y:.1}\" x2=\"{:.1}\" y2=\"{zero_y:.1}\" stroke=\"var(--border)\"/>",
        width - pad_right
    ));

    let count = bars.len() as f64;
    let col_step = plot_w / count.max(1.0);
    let bar_w = (col_step * 0.58).clamp(10.0, 54.0);

    for (idx, (lbl, start, end, delta, is_total)) in bars.iter().enumerate() {
        let cx = pad_left + (idx as f64 + 0.5) * col_step;
        let x = cx - bar_w * 0.5;
        let y_start = pad_top + ((hi - *start) / span).clamp(0.0, 1.0) * plot_h;
        let y_end = pad_top + ((hi - *end) / span).clamp(0.0, 1.0) * plot_h;
        let top = y_start.min(y_end);
        let h = (y_start - y_end).abs().max(2.0);
        let fill = if *is_total {
            "var(--s1)"
        } else if *delta >= 0.0 {
            "var(--pos)"
        } else {
            "var(--neg)"
        };

        if !*is_total && idx + 1 < bars.len() {
            let next_cx = pad_left + ((idx + 1) as f64 + 0.5) * col_step;
            html.push_str(&format!(
                "<line x1=\"{:.1}\" y1=\"{y_end:.1}\" x2=\"{:.1}\" y2=\"{y_end:.1}\" stroke=\"var(--border)\" stroke-dasharray=\"2,2\"/>",
                x + bar_w,
                next_cx - bar_w * 0.5
            ));
        }

        html.push_str(&format!(
            "<rect x=\"{x:.1}\" y=\"{top:.1}\" width=\"{bar_w:.1}\" height=\"{h:.1}\" rx=\"3\" fill=\"{fill}\"><title>"
        ));
        push_escaped(html, lbl);
        html.push_str(": ");
        push_escaped(html, &format_callout_val(*delta, &chart.unit));
        html.push_str("</title></rect>");

        html.push_str(&format!(
            "<text class=\"tick\" x=\"{cx:.1}\" y=\"{:.1}\" text-anchor=\"middle\">",
            height - 8.0
        ));
        push_escaped(html, &clamp_line(lbl, if compact { 9 } else { 14 }));
        html.push_str("</text>");
    }
    html.push_str("</svg>");
}

fn render_vertical_bar(html: &mut String, chart: &ReportChart, compact: bool) {
    let width = if compact { 480.0_f64 } else { 880.0_f64 };
    let height = if compact { 205.0_f64 } else { 225.0_f64 };
    let pad_left = if compact { 52.0_f64 } else { 66.0_f64 };
    let pad_right = 18.0_f64;
    let pad_top = 14.0_f64;
    let pad_bottom = 32.0_f64;
    let plot_w = width - pad_left - pad_right;
    let plot_h = height - pad_top - pad_bottom;

    let min_v = chart.series.iter().map(|(_, v)| *v).fold(0.0_f64, f64::min);
    let max_v = chart.series.iter().map(|(_, v)| *v).fold(0.0_f64, f64::max);
    let (lo, hi, ticks) = nice_ticks(min_v, max_v, 4);
    let span = (hi - lo).max(1e-12);
    let step = if ticks.len() >= 2 {
        (ticks[1] - ticks[0]).abs()
    } else {
        span
    };

    html.push_str(&format!(
        "<svg viewBox=\"0 0 {width:.0} {height:.0}\" width=\"100%\" height=\"{height:.0}\" style=\"margin-top:6px\" role=\"img\" aria-label=\""
    ));
    push_escaped(html, &chart.title);
    html.push_str("\">");

    for tv in &ticks {
        let gy = pad_top + ((hi - *tv) / span) * plot_h;
        html.push_str(&format!(
            "<line x1=\"{pad_left:.1}\" y1=\"{gy:.1}\" x2=\"{:.1}\" y2=\"{gy:.1}\" stroke=\"var(--grid)\"/>",
            width - pad_right
        ));
        html.push_str(&format!(
            "<text class=\"tick\" x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>",
            pad_left - 7.0,
            gy + 3.5,
            format_axis_tick(*tv, step, &chart.unit)
        ));
    }

    let zero_y = pad_top + ((hi - 0.0) / span).clamp(0.0, 1.0) * plot_h;
    html.push_str(&format!(
        "<line x1=\"{pad_left:.1}\" y1=\"{zero_y:.1}\" x2=\"{:.1}\" y2=\"{zero_y:.1}\" stroke=\"var(--border)\"/>",
        width - pad_right
    ));

    let count = chart.series.len() as f64;
    let col_step = plot_w / count.max(1.0);
    let bar_w = (col_step * 0.60).clamp(4.0, 52.0);
    let label_stride = chart
        .series
        .len()
        .div_ceil(if compact { 6 } else { 9 })
        .max(1);

    for (idx, (label, value)) in chart.series.iter().enumerate() {
        let cx = pad_left + (idx as f64 + 0.5) * col_step;
        let x = cx - bar_w * 0.5;
        let val_y = pad_top + ((hi - *value) / span).clamp(0.0, 1.0) * plot_h;
        let top = zero_y.min(val_y);
        let bar_h = (zero_y - val_y).abs().max(1.5);
        let fill = if *value >= 0.0 {
            "var(--s1)"
        } else {
            "var(--neg)"
        };
        html.push_str(&format!(
            "<rect x=\"{x:.1}\" y=\"{top:.1}\" width=\"{bar_w:.1}\" height=\"{bar_h:.1}\" rx=\"2.5\" fill=\"{fill}\"><title>"
        ));
        push_escaped(html, &human_quote_label(label));
        html.push_str(": ");
        push_escaped(html, &format_callout_val(*value, &chart.unit));
        html.push_str("</title></rect>");
        if idx % label_stride == 0 {
            html.push_str(&format!(
                "<text class=\"tick\" x=\"{cx:.1}\" y=\"{:.1}\" text-anchor=\"middle\">",
                height - 8.0
            ));
            push_escaped(
                html,
                &clamp_line(&human_quote_label(label), if compact { 11 } else { 14 }),
            );
            html.push_str("</text>");
        }
    }
    html.push_str("</svg>");
}

fn render_single_line(html: &mut String, chart: &ReportChart, compact: bool) {
    let width = if compact { 480.0_f64 } else { 880.0_f64 };
    let height = if compact { 205.0_f64 } else { 225.0_f64 };
    let pad_left = if compact { 52.0_f64 } else { 66.0_f64 };
    let pad_right = 18.0_f64;
    let pad_top = 14.0_f64;
    let pad_bottom = 30.0_f64;
    let plot_w = width - pad_left - pad_right;
    let plot_h = height - pad_top - pad_bottom;

    let min_v = chart
        .series
        .iter()
        .map(|(_, v)| *v)
        .fold(f64::INFINITY, f64::min);
    let max_v = chart
        .series
        .iter()
        .map(|(_, v)| *v)
        .fold(f64::NEG_INFINITY, f64::max);
    let (lo, hi, ticks) = nice_ticks(min_v, max_v, 4);
    let span = (hi - lo).max(1e-12);
    let step = if ticks.len() >= 2 {
        (ticks[1] - ticks[0]).abs()
    } else {
        span
    };

    html.push_str(&format!(
        "<svg viewBox=\"0 0 {width:.0} {height:.0}\" width=\"100%\" height=\"{height:.0}\" style=\"margin-top:6px\" role=\"img\" aria-label=\""
    ));
    push_escaped(html, &chart.title);
    html.push_str("\">");

    for tv in &ticks {
        let gy = pad_top + ((hi - *tv) / span) * plot_h;
        html.push_str(&format!(
            "<line x1=\"{pad_left:.1}\" y1=\"{gy:.1}\" x2=\"{:.1}\" y2=\"{gy:.1}\" stroke=\"var(--grid)\"/>",
            width - pad_right
        ));
        html.push_str(&format!(
            "<text class=\"tick\" x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>",
            pad_left - 7.0,
            gy + 3.5,
            format_axis_tick(*tv, step, &chart.unit)
        ));
    }

    let denom = (chart.series.len().saturating_sub(1)).max(1) as f64;
    let mut points = String::new();
    let mut area_points = format!("{pad_left:.1},{:.1}", pad_top + plot_h);
    for (idx, (_, value)) in chart.series.iter().enumerate() {
        let x = pad_left + (idx as f64 / denom) * plot_w;
        let y = pad_top + plot_h * ((hi - *value) / span).clamp(0.0, 1.0);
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
        "<polyline fill=\"none\" stroke=\"var(--s1)\" stroke-width=\"2.3\" stroke-linecap=\"round\" stroke-linejoin=\"round\" points=\"{points}\"/>"
    ));
    let label_stride = chart.series.len().div_ceil(7).max(1);
    for (idx, (label, value)) in chart.series.iter().enumerate() {
        let x = pad_left + (idx as f64 / denom) * plot_w;
        let y = pad_top + plot_h * ((hi - *value) / span).clamp(0.0, 1.0);
        html.push_str(&format!(
            "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"3.4\" fill=\"var(--s1)\"><title>"
        ));
        push_escaped(html, label);
        html.push_str(&format!(": {}</title></circle>", fmt_num(*value, 4)));
        if idx % label_stride == 0 || idx + 1 == chart.series.len() {
            html.push_str(&format!(
                "<text class=\"tick\" x=\"{x:.1}\" y=\"{:.1}\" text-anchor=\"middle\">",
                height - 8.0
            ));
            push_escaped(html, &clamp_line(label, 12));
            html.push_str("</text>");
        }
    }
    html.push_str("</svg>");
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
