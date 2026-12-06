#!/usr/bin/env python3
"""Validate versioned data documents against generated Rust schemas."""

import json
from pathlib import Path

from jsonschema import validators

ROOT = Path(__file__).resolve().parent.parent
CASES = [
    ("schema/reference-data.schema.json", "data/reference/initial.json"),
    ("schema/rates.schema.json", "data/reference/rates.json"),
    ("schema/fx.schema.json", "data/reference/fx.json"),
    ("schema/credit.schema.json", "data/reference/credit.json"),
    ("schema/equity.schema.json", "data/reference/equity.json"),
    ("schema/commodity.schema.json", "data/reference/commodity.json"),
    ("schema/asset-history.schema.json", "data/demo/asset-history.json"),
    ("schema/strategy-index.schema.json", "data/demo/strategy-index.json"),
    ("schema/snapshot.schema.json", "data/demo/snapshot.json"),
    ("schema/curve.schema.json", "data/demo/curve-spec.json"),
    ("schema/correlation.schema.json", "data/demo/correlation-spec.json"),
    ("schema/solver.schema.json", "data/demo/solver-spec.json"),
    ("schema/rate-curve.schema.json", "data/demo/rate-curve-spec.json"),
    ("schema/pricing-setup.schema.json", "data/demo/pricing-setup.json"),
    ("schema/payoff.schema.json", "data/demo/payoff.json"),
    ("schema/cashflow-table.schema.json", "data/demo/cashflow-table.json"),
    ("schema/product-state.schema.json", "data/demo/product-state.json"),
    ("schema/model-template.schema.json", "data/demo/model-template.json"),
    ("schema/structured-template.schema.json", "data/demo/structured-template.json"),
    ("schema/csa.schema.json", "data/demo/csa.json"),
    ("schema/crif.schema.json", "data/demo/crif.json"),
    ("schema/wwr-cva.schema.json", "data/demo/wwr-cva.json"),
    ("schema/market-spec.schema.json", "data/demo/market-spec.json"),
    ("schema/trade-envelope.schema.json", "data/demo/trade-envelope.json"),
    ("schema/book-envelope.schema.json", "data/demo/book-envelope.json"),
]


def main() -> None:
    for schema_path, document_path in CASES:
        schema = json.loads((ROOT / schema_path).read_text(encoding="utf-8"))
        document = json.loads((ROOT / document_path).read_text(encoding="utf-8"))
        validator = validators.validator_for(schema)(schema)
        errors = sorted(validator.iter_errors(document), key=lambda error: list(error.path))
        if errors:
            messages = "\n".join(f"{document_path}: {error.message}" for error in errors)
            raise SystemExit(messages)
        print(f"valid: {document_path} against {schema_path}")

    bundled_dir = ROOT / "crates/tenorquant-api/data/reference"
    for ref_file in sorted((ROOT / "data/reference").glob("*.json")):
        packaged = bundled_dir / ref_file.name
        if not packaged.exists() or packaged.read_bytes() != ref_file.read_bytes():
            raise SystemExit(
                f"crates/tenorquant-api/data/reference/{ref_file.name} is out of sync with data/reference/{ref_file.name}"
            )
    print("valid: crates/tenorquant-api/data/reference matches data/reference")


if __name__ == "__main__":
    main()
