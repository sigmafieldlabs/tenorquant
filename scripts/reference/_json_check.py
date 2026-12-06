"""Architecture-portable structural JSON comparison for QuantLib/SciPy reference fixtures."""

from __future__ import annotations

import json
import math
from pathlib import Path
from typing import Any


def assert_json_close(
    actual: Any,
    expected: Any,
    path: str = "$",
    *,
    rel_tol: float = 1e-8,
    abs_tol: float = 1e-9,
) -> None:
    """Recursively verify exact non-float equality and cross-architecture float equivalence.

    Default tolerances (``rel_tol=1e-8``, ``abs_tol=1e-9``) accommodate cross-platform C++/libm
    and FMA differences in QuantLib iterative solvers, adaptive Gauss-Kronrod quadrature
    (``NumericHaganPricer`` precision ``1e-8``), Brent root-finders (``1e-8``..``1e-10``), and
    1D/2D ADI finite-difference grids while still enforcing 8+ significant digits of agreement.
    """
    if isinstance(expected, dict):
        if not isinstance(actual, dict):
            raise ValueError(f"type mismatch at {path}: expected dict, got {type(actual).__name__}")
        if set(actual.keys()) != set(expected.keys()):
            missing = sorted(set(expected.keys()) - set(actual.keys()))
            extra = sorted(set(actual.keys()) - set(expected.keys()))
            raise ValueError(f"key mismatch at {path}: missing={missing}, extra={extra}")
        for key in expected:
            assert_json_close(
                actual[key], expected[key], f"{path}.{key}", rel_tol=rel_tol, abs_tol=abs_tol
            )
    elif isinstance(expected, list):
        if not isinstance(actual, list):
            raise ValueError(f"type mismatch at {path}: expected list, got {type(actual).__name__}")
        if len(actual) != len(expected):
            raise ValueError(
                f"length mismatch at {path}: got {len(actual)}, expected {len(expected)}"
            )
        for idx, (act_item, exp_item) in enumerate(zip(actual, expected)):
            assert_json_close(
                act_item, exp_item, f"{path}[{idx}]", rel_tol=rel_tol, abs_tol=abs_tol
            )
    elif isinstance(expected, bool) or isinstance(actual, bool):
        if type(actual) is not type(expected) or actual != expected:
            raise ValueError(f"boolean mismatch at {path}: got {actual!r}, expected {expected!r}")
    elif isinstance(expected, float) or isinstance(actual, float):
        if not isinstance(actual, (int, float)) or not isinstance(expected, (int, float)):
            raise ValueError(
                f"numeric type mismatch at {path}: got {actual!r}, expected {expected!r}"
            )
        if not math.isclose(float(actual), float(expected), rel_tol=rel_tol, abs_tol=abs_tol):
            diff = abs(float(actual) - float(expected))
            scale = max(abs(float(actual)), abs(float(expected)), 1e-30)
            rel = diff / scale
            raise ValueError(
                f"float mismatch at {path}: got {actual!r}, expected {expected!r} "
                f"(diff={diff:.3e}, rel={rel:.3e})"
            )
    else:
        if type(actual) is not type(expected) or actual != expected:
            raise ValueError(f"value mismatch at {path}: got {actual!r}, expected {expected!r}")


def check_json_file(
    fixture_path: Path,
    generated: Any,
    *,
    rel_tol: float = 1e-8,
    abs_tol: float = 1e-9,
) -> None:
    """Load ``fixture_path`` and verify structural + numerical equivalence to ``generated``."""
    if not fixture_path.exists():
        raise SystemExit(f"missing reference fixture: {fixture_path}")
    saved = json.loads(fixture_path.read_text(encoding="utf-8"))
    expected = json.loads(json.dumps(generated))
    try:
        assert_json_close(saved, expected, rel_tol=rel_tol, abs_tol=abs_tol)
    except ValueError as exc:
        raise SystemExit(f"{fixture_path} does not match reference output: {exc}") from exc
