#!/usr/bin/env python3
"""Check that version numbers and licence copies agree across the repository, that the READMEs'
code blocks fit 80 columns, and that every Rust program in README.md matches a file in
crates/tenorquant/examples/ byte-for-byte (and runs cleanly with --run-examples).
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
READMES = ["README.md", "bindings/python/README.md", "bindings/wasm/README.md"]
BLOCK = re.compile(r"```([\w,]*)\n(.*?)```", re.DOTALL)
EXAMPLES = ROOT / "crates/tenorquant/examples"


def rust_programs(readme: str) -> list[str]:
    return [
        body
        for language, body in BLOCK.findall(readme)
        if language.startswith("rust") and "fn main" in body
    ]


def readme_problems(run_examples: bool) -> list[str]:
    problems: list[str] = []
    for name in READMES:
        text = (ROOT / name).read_text(encoding="utf-8")
        for _, body in BLOCK.findall(text):
            for line in body.splitlines():
                if len(line) > 80:
                    problems.append(f"{name}: code line exceeds 80 columns ({len(line)}): {line}")

    examples = {path.read_text(encoding="utf-8"): path for path in sorted(EXAMPLES.glob("*.rs"))}
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    for code in rust_programs(readme):
        if code not in examples:
            first = code.splitlines()[0] if code else ""
            problems.append(
                f"README.md shows a Rust program that does not match any file in {EXAMPLES.relative_to(ROOT)}: {first}"
            )

    if not run_examples:
        return problems

    for path in sorted(EXAMPLES.glob("*.rs")):
        found = subprocess.run(
            [
                "cargo",
                "run",
                "--quiet",
                "--manifest-path",
                str(ROOT / "Cargo.toml"),
                "-p",
                "tenorquant",
                "--example",
                path.stem,
            ],
            cwd=ROOT,
            capture_output=True,
            text=True,
            env={**os.environ, "BROWSER": "true", "TQ_NO_BROWSER": "1"},
        )
        if found.returncode != 0:
            problems.append(f"example {path.name} failed:\n{found.stderr}")
    return problems


def main() -> int:
    problems: list[str] = []
    workspace = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    version = workspace["workspace"]["package"]["version"]

    for dep_name, dep_spec in workspace["workspace"]["dependencies"].items():
        if dep_name.startswith("tenorquant") and isinstance(dep_spec, dict):
            dep_ver = dep_spec.get("version")
            if dep_ver != version:
                problems.append(
                    f"Cargo.toml [workspace.dependencies].{dep_name} has version {dep_ver}, expected {version}"
                )

    package = json.loads((ROOT / "bindings/wasm/package.json").read_text(encoding="utf-8"))
    if package["version"] != version:
        problems.append(
            f"bindings/wasm/package.json has version {package['version']}, Cargo.toml has {version}"
        )

    packages = [ROOT / "bindings/python", *sorted(p.parent for p in ROOT.glob("crates/*/Cargo.toml"))]
    for licence_name in ("LICENSE-MIT", "LICENSE-APACHE"):
        expected = (ROOT / licence_name).read_bytes()
        for pkg_dir in packages:
            copy = pkg_dir / licence_name
            if not copy.exists() or copy.read_bytes() != expected:
                problems.append(f"{copy.relative_to(ROOT)} is missing or differs from {licence_name}")

    problems += readme_problems("--run-examples" in sys.argv)

    for problem in problems:
        print(f"error: {problem}", file=sys.stderr)
    if not problems:
        print(f"consistent: version {version}, licence copies match, READMEs and examples checked")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
