//! Generate versioned JSON Schemas, Python `_types.py`, and TypeScript `types.d.ts` from Rust types,
//! and verify that committed artifacts are current (`--check`).

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::io;

use schemars::schema_for;
use serde_json::Value;
use tenorquant_analytics::{CrifDocument, HullWhiteWwrSpec, StrategyIndexSpec};
use tenorquant_api::{BookEnvelope, MarketSpec, ModelTemplate, StructuredTemplate, TradeEnvelope};
use tenorquant_commodity::CommodityDocument;
use tenorquant_credit::CreditDocument;
use tenorquant_data::{AssetHistoryDocument, ReferenceDataDocument, SnapshotDocument};
use tenorquant_equity::EquityDocument;
use tenorquant_fx::FxDocument;
use tenorquant_market::{CorrelationSpec, CsaSpec, CurveSpec, SolverSpec};
use tenorquant_pricing::{CashflowTable, Payoff, PricingSetup, ProductState};
use tenorquant_rates::{RateCurveSpec, RatesDocument};

fn snake_to_pascal(raw: &str) -> String {
    let mut out = String::new();
    for part in raw.split(|c: char| !c.is_ascii_alphanumeric()) {
        if part.is_empty() {
            continue;
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            for rest in chars {
                out.push(rest);
            }
        }
    }
    out
}

fn sanitize_ident(raw: &str) -> String {
    let mut out: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        out.push_str("Unnamed");
    }
    if out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    out
}

fn py_safe_field(name: &str) -> String {
    match name {
        "from" | "in" | "is" | "not" | "and" | "or" | "class" | "def" | "return" | "yield"
        | "global" | "import" | "pass" | "break" | "continue" | "lambda" | "try" | "except" => {
            format!("{name}_")
        }
        other => sanitize_ident(other),
    }
}

fn ref_name(r: &str) -> String {
    let tail = r.rsplit('/').next().unwrap_or(r);
    sanitize_ident(tail)
}

fn map_ts_type(node: &Value, known: &BTreeSet<String>) -> String {
    if let Some(r) = node.get("$ref").and_then(Value::as_str) {
        let name = ref_name(r);
        return if known.contains(&name) {
            name
        } else {
            "unknown".into()
        };
    }
    if let Some(c) = node.get("const") {
        if let Some(s) = c.as_str() {
            return format!("{s:?}");
        }
        return c.to_string();
    }
    if let Some(en) = node.get("enum").and_then(Value::as_array) {
        let parts: Vec<String> = en
            .iter()
            .map(|v| {
                if let Some(s) = v.as_str() {
                    format!("{s:?}")
                } else {
                    v.to_string()
                }
            })
            .collect();
        if !parts.is_empty() {
            return parts.join(" | ");
        }
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(arr) = node.get(key).and_then(Value::as_array) {
            let mut parts = Vec::new();
            for item in arr {
                let mapped = map_ts_type(item, known);
                if !parts.contains(&mapped) {
                    parts.push(mapped);
                }
            }
            if !parts.is_empty() {
                return parts.join(" | ");
            }
        }
    }
    if let Some(ty) = node.get("type") {
        if let Some(arr) = ty.as_array() {
            let parts: Vec<String> = arr
                .iter()
                .filter_map(Value::as_str)
                .map(|s| scalar_ts(s, node, known))
                .collect();
            return parts.join(" | ");
        }
        if let Some(s) = ty.as_str() {
            return scalar_ts(s, node, known);
        }
    }
    "unknown".into()
}

fn scalar_ts(ty: &str, node: &Value, known: &BTreeSet<String>) -> String {
    match ty {
        "string" => "string".into(),
        "number" | "integer" => "number".into(),
        "boolean" => "boolean".into(),
        "null" => "null".into(),
        "array" => {
            if let Some(prefix) = node.get("prefixItems").and_then(Value::as_array) {
                let elems: Vec<String> = prefix.iter().map(|p| map_ts_type(p, known)).collect();
                format!("[{}]", elems.join(", "))
            } else if let Some(items) = node.get("items") {
                let inner = map_ts_type(items, known);
                if inner.contains(" | ") {
                    format!("Array<{inner}>")
                } else {
                    format!("{inner}[]")
                }
            } else {
                "unknown[]".into()
            }
        }
        "object" => {
            if let Some(add) = node.get("additionalProperties")
                && add.is_object()
            {
                return format!("Record<string, {}>", map_ts_type(add, known));
            }
            "Record<string, unknown>".into()
        }
        _ => "unknown".into(),
    }
}

fn map_py_type(node: &Value, known: &BTreeSet<String>) -> String {
    if let Some(r) = node.get("$ref").and_then(Value::as_str) {
        let name = ref_name(r);
        return if known.contains(&name) {
            name
        } else {
            "Any".into()
        };
    }
    if let Some(c) = node.get("const")
        && let Some(s) = c.as_str()
    {
        return format!("Literal[{s:?}]");
    }
    if let Some(en) = node.get("enum").and_then(Value::as_array) {
        let strs: Vec<String> = en
            .iter()
            .filter_map(Value::as_str)
            .map(|s| format!("{s:?}"))
            .collect();
        if !strs.is_empty() && strs.len() == en.len() {
            return format!("Literal[{}]", strs.join(", "));
        }
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(arr) = node.get(key).and_then(Value::as_array) {
            let mut parts = Vec::new();
            for item in arr {
                let mapped = map_py_type(item, known);
                if !parts.contains(&mapped) {
                    parts.push(mapped);
                }
            }
            if !parts.is_empty() {
                return parts.join(" | ");
            }
        }
    }
    if let Some(ty) = node.get("type") {
        if let Some(arr) = ty.as_array() {
            let parts: Vec<String> = arr
                .iter()
                .filter_map(Value::as_str)
                .map(|s| scalar_py(s, node, known))
                .collect();
            return parts.join(" | ");
        }
        if let Some(s) = ty.as_str() {
            return scalar_py(s, node, known);
        }
    }
    "Any".into()
}

fn scalar_py(ty: &str, node: &Value, known: &BTreeSet<String>) -> String {
    match ty {
        "string" => "str".into(),
        "integer" => "int".into(),
        "number" => "float".into(),
        "boolean" => "bool".into(),
        "null" => "None".into(),
        "array" => {
            if let Some(prefix) = node.get("prefixItems").and_then(Value::as_array) {
                let elems: Vec<String> = prefix.iter().map(|p| map_py_type(p, known)).collect();
                format!("tuple[{}]", elems.join(", "))
            } else if let Some(items) = node.get("items") {
                format!("list[{}]", map_py_type(items, known))
            } else {
                "list[Any]".into()
            }
        }
        "object" => {
            if let Some(add) = node.get("additionalProperties")
                && add.is_object()
            {
                return format!("dict[str, {}]", map_py_type(add, known));
            }
            "dict[str, Any]".into()
        }
        _ => "Any".into(),
    }
}

fn collect_defs(roots: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let mut defs = BTreeMap::new();
    for (_, root) in roots {
        if let Some(map) = root.get("$defs").and_then(Value::as_object) {
            for (k, v) in map {
                defs.entry(sanitize_ident(k)).or_insert_with(|| v.clone());
            }
        }
        if let Some(title) = root.get("title").and_then(Value::as_str) {
            defs.insert(sanitize_ident(title), root.clone());
        }
    }
    defs
}

fn emit_typescript(defs: &BTreeMap<String, Value>) -> String {
    let known: BTreeSet<String> = defs.keys().cloned().collect();
    let mut out = String::from(
        "// Auto-generated by `cargo run -p tenorquant-codegen`. Do not edit manually.\n\n",
    );

    for (name, schema) in defs {
        if let Some(props) = schema.get("properties").and_then(Value::as_object) {
            let req: BTreeSet<&str> = schema
                .get("required")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            out.push_str(&format!("export interface {name} {{\n"));
            for (field, f_schema) in props {
                let opt = if req.contains(field.as_str()) {
                    ""
                } else {
                    "?"
                };
                let ts_t = map_ts_type(f_schema, &known);
                out.push_str(&format!("  readonly {field}{opt}: {ts_t};\n"));
            }
            out.push_str("}\n\n");
            continue;
        }

        if let Some(variants) = schema
            .get("oneOf")
            .or_else(|| schema.get("anyOf"))
            .and_then(Value::as_array)
        {
            let mut union_members = Vec::new();
            for (idx, var) in variants.iter().enumerate() {
                if let Some(props) = var.get("properties").and_then(Value::as_object) {
                    let disc = props
                        .values()
                        .find_map(|p| p.get("const").and_then(Value::as_str))
                        .map(snake_to_pascal)
                        .unwrap_or_else(|| format!("Variant{idx}"));
                    let var_name = format!("{name}{disc}");
                    let req: BTreeSet<&str> = var
                        .get("required")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(Value::as_str).collect())
                        .unwrap_or_default();
                    out.push_str(&format!("export interface {var_name} {{\n"));
                    for (field, f_schema) in props {
                        let opt = if req.contains(field.as_str()) {
                            ""
                        } else {
                            "?"
                        };
                        let ts_t = map_ts_type(f_schema, &known);
                        out.push_str(&format!("  readonly {field}{opt}: {ts_t};\n"));
                    }
                    out.push_str("}\n\n");
                    union_members.push(var_name);
                } else {
                    union_members.push(map_ts_type(var, &known));
                }
            }
            if !union_members.is_empty() {
                out.push_str(&format!(
                    "export type {name} = {};\n\n",
                    union_members.join(" | ")
                ));
                continue;
            }
        }

        let alias = map_ts_type(schema, &known);
        out.push_str(&format!("export type {name} = {alias};\n\n"));
    }

    out.push_str(
        "export interface ValidationIssue {\n  readonly path: string;\n  readonly message: string;\n}\n\n",
    );
    out.push_str(
        "export interface WorkerRiskResponse {\n  readonly pv: number;\n  readonly currency: string;\n  readonly quoteKeys: string[];\n  readonly delta: Float64Array;\n  readonly gamma?: Float64Array;\n  readonly reportText: string;\n  readonly reportHtml: string;\n}\n",
    );
    out
}

fn emit_python(defs: &BTreeMap<String, Value>) -> String {
    let known: BTreeSet<String> = defs.keys().cloned().collect();
    let mut out = String::from(
        "\"\"\"Auto-generated by `cargo run -p tenorquant-codegen`. Do not edit manually.\"\"\"\n\nfrom __future__ import annotations\n\nfrom dataclasses import asdict, dataclass\nfrom typing import Any, Literal, TypeAlias\n\n\ndef _strip_none(value: Any) -> Any:\n    if isinstance(value, dict):\n        return {k: _strip_none(v) for k, v in value.items() if v is not None}\n    if isinstance(value, list):\n        return [_strip_none(v) for v in value]\n    return value\n\n\n",
    );

    let mut aliases = Vec::new();
    let mut classes = Vec::new();

    for (name, schema) in defs {
        if let Some(props) = schema.get("properties").and_then(Value::as_object) {
            let req: BTreeSet<&str> = schema
                .get("required")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            classes.push(render_py_dataclass(name, props, &req, &known));
            continue;
        }

        if let Some(variants) = schema
            .get("oneOf")
            .or_else(|| schema.get("anyOf"))
            .and_then(Value::as_array)
        {
            let mut union_members = Vec::new();
            for (idx, var) in variants.iter().enumerate() {
                if let Some(props) = var.get("properties").and_then(Value::as_object) {
                    let disc = props
                        .values()
                        .find_map(|p| p.get("const").and_then(Value::as_str))
                        .map(snake_to_pascal)
                        .unwrap_or_else(|| format!("Variant{idx}"));
                    let var_name = format!("{name}{disc}");
                    let req: BTreeSet<&str> = var
                        .get("required")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(Value::as_str).collect())
                        .unwrap_or_default();
                    classes.push(render_py_dataclass(&var_name, props, &req, &known));
                    union_members.push(var_name);
                } else {
                    let mapped = map_py_type(var, &known);
                    if !union_members.contains(&mapped) {
                        union_members.push(mapped);
                    }
                }
            }
            if !union_members.is_empty() {
                aliases.push(format!(
                    "{name}: TypeAlias = {}\n",
                    union_members.join(" | ")
                ));
                continue;
            }
        }

        let alias = map_py_type(schema, &known);
        aliases.push(format!("{name}: TypeAlias = {alias}\n"));
    }

    for cls in classes {
        out.push_str(&cls);
        out.push('\n');
    }
    for al in aliases {
        out.push_str(&al);
    }
    out
}

fn render_py_dataclass(
    name: &str,
    props: &serde_json::Map<String, Value>,
    req: &BTreeSet<&str>,
    known: &BTreeSet<String>,
) -> String {
    let mut s = format!("@dataclass(frozen=True, kw_only=True)\nclass {name}:\n");
    if props.is_empty() {
        s.push_str("    pass\n");
        return s;
    }
    for (field, f_schema) in props {
        let py_field = py_safe_field(field);
        let py_t = map_py_type(f_schema, known);
        if let Some(const_str) = f_schema.get("const").and_then(Value::as_str) {
            s.push_str(&format!("    {py_field}: {py_t} = {const_str:?}\n"));
        } else if req.contains(field.as_str()) {
            s.push_str(&format!("    {py_field}: {py_t}\n"));
        } else if py_t.contains("None") {
            s.push_str(&format!("    {py_field}: {py_t} = None\n"));
        } else {
            s.push_str(&format!("    {py_field}: {py_t} | None = None\n"));
        }
    }
    s.push_str(
        "\n    def to_dict(self) -> dict[str, Any]:\n        return _strip_none(asdict(self))\n",
    );
    s
}

fn write_or_check(path: &str, generated: String, check: bool) -> Result<(), Box<dyn Error>> {
    if check {
        let current = fs::read_to_string(path).map_err(|error| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("{path}: {error}; run cargo run -p tenorquant-codegen"),
            )
        })?;
        if current != generated {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{path} is not current; run cargo run -p tenorquant-codegen"),
            )
            .into());
        }
    } else {
        if let Some(parent) = std::path::Path::new(path).parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, generated)?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let check = std::env::args()
        .skip(1)
        .any(|argument| argument == "--check");

    let schema_values: Vec<(&str, Value)> = vec![
        (
            "schema/reference-data.schema.json",
            serde_json::to_value(schema_for!(ReferenceDataDocument))?,
        ),
        (
            "schema/snapshot.schema.json",
            serde_json::to_value(schema_for!(SnapshotDocument))?,
        ),
        (
            "schema/rates.schema.json",
            serde_json::to_value(schema_for!(RatesDocument))?,
        ),
        (
            "schema/fx.schema.json",
            serde_json::to_value(schema_for!(FxDocument))?,
        ),
        (
            "schema/credit.schema.json",
            serde_json::to_value(schema_for!(CreditDocument))?,
        ),
        (
            "schema/equity.schema.json",
            serde_json::to_value(schema_for!(EquityDocument))?,
        ),
        (
            "schema/commodity.schema.json",
            serde_json::to_value(schema_for!(CommodityDocument))?,
        ),
        (
            "schema/asset-history.schema.json",
            serde_json::to_value(schema_for!(AssetHistoryDocument))?,
        ),
        (
            "schema/strategy-index.schema.json",
            serde_json::to_value(schema_for!(StrategyIndexSpec))?,
        ),
        (
            "schema/curve.schema.json",
            serde_json::to_value(schema_for!(CurveSpec))?,
        ),
        (
            "schema/correlation.schema.json",
            serde_json::to_value(schema_for!(CorrelationSpec))?,
        ),
        (
            "schema/solver.schema.json",
            serde_json::to_value(schema_for!(SolverSpec))?,
        ),
        (
            "schema/rate-curve.schema.json",
            serde_json::to_value(schema_for!(RateCurveSpec))?,
        ),
        (
            "schema/pricing-setup.schema.json",
            serde_json::to_value(schema_for!(PricingSetup))?,
        ),
        (
            "schema/payoff.schema.json",
            serde_json::to_value(schema_for!(Payoff))?,
        ),
        (
            "schema/cashflow-table.schema.json",
            serde_json::to_value(schema_for!(CashflowTable))?,
        ),
        (
            "schema/product-state.schema.json",
            serde_json::to_value(schema_for!(ProductState))?,
        ),
        (
            "schema/model-template.schema.json",
            serde_json::to_value(schema_for!(ModelTemplate))?,
        ),
        (
            "schema/structured-template.schema.json",
            serde_json::to_value(schema_for!(StructuredTemplate))?,
        ),
        (
            "schema/csa.schema.json",
            serde_json::to_value(schema_for!(CsaSpec))?,
        ),
        (
            "schema/crif.schema.json",
            serde_json::to_value(schema_for!(CrifDocument))?,
        ),
        (
            "schema/wwr-cva.schema.json",
            serde_json::to_value(schema_for!(HullWhiteWwrSpec))?,
        ),
        (
            "schema/market-spec.schema.json",
            serde_json::to_value(schema_for!(MarketSpec))?,
        ),
        (
            "schema/trade-envelope.schema.json",
            serde_json::to_value(schema_for!(TradeEnvelope))?,
        ),
        (
            "schema/book-envelope.schema.json",
            serde_json::to_value(schema_for!(BookEnvelope))?,
        ),
    ];

    for (path, val) in &schema_values {
        let pretty = serde_json::to_string_pretty(val)? + "\n";
        write_or_check(path, pretty, check)?;
    }

    let front_door_roots: Vec<(&str, Value)> = schema_values
        .iter()
        .filter(|(p, _)| {
            matches!(
                *p,
                "schema/market-spec.schema.json"
                    | "schema/trade-envelope.schema.json"
                    | "schema/book-envelope.schema.json"
                    | "schema/model-template.schema.json"
                    | "schema/structured-template.schema.json"
                    | "schema/pricing-setup.schema.json"
                    | "schema/product-state.schema.json"
                    | "schema/strategy-index.schema.json"
                    | "schema/wwr-cva.schema.json"
                    | "schema/crif.schema.json"
                    | "schema/csa.schema.json"
            )
        })
        .map(|(p, v)| (*p, v.clone()))
        .collect();

    let defs = collect_defs(&front_door_roots);
    let ts_code = emit_typescript(&defs);
    let py_code = emit_python(&defs);

    write_or_check("bindings/wasm/types.d.ts", ts_code, check)?;
    write_or_check("bindings/python/tenorquant/_types.py", py_code, check)?;

    Ok(())
}
