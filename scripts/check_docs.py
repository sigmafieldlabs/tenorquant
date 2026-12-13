#!/usr/bin/env python3
"""Validate public documentation structure and local Markdown links."""

from __future__ import annotations

import re
import sys
from pathlib import Path
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parent.parent
DOCS = ROOT / "docs"
REQUIRED = [
    "README.md",
    "docs/README.md",
    "docs/00-vision-scope.md",
    "docs/01-architecture.md",
    "docs/02-module-map.md",
    "docs/03-testing.md",
    "docs/04-roadmap.md",
    "docs/05-references.md",
    "docs/data.md",
    "docs/performance.md",
    "docs/methods/README.md",
    "docs/methods/time-and-schedules.md",
    "docs/methods/calibration-and-solver-chains.md",
    "docs/methods/fx-and-cross-currency.md",
    "docs/methods/portfolio-and-pnl.md",
    "docs/reference/README.md",
    "docs/reference/conventions.md",
    "docs/reference/api.md",
]
PRIVATE_REQUIRED_WHEN_PRESENT = [
    ".private/AGENTS.md",
    ".private/STATUS.md",
    ".private/modules",
    ".private/adr",
    ".private/reviews",
    ".private/review-input",
]
FENCE = re.compile(r"^(```|~~~).*?^\1[ \t]*$", re.DOTALL | re.MULTILINE)
INLINE_CODE = re.compile(r"`[^`\n]+`")
LINK = re.compile(r"(?<!!)\[[^\]]+\]\(([^)]+)\)")
LEGACY_MATH = re.compile(r"\\[\[\]\(\)](?!\d)")


def fail(message: str, errors: list[str]) -> None:
    errors.append(message)


def main() -> int:
    errors: list[str] = []
    for relative in REQUIRED:
        if not (ROOT / relative).exists():
            fail(f"missing required documentation path: {relative}", errors)
    if (ROOT / ".private").exists() and "--public-only" not in sys.argv:
        for relative in PRIVATE_REQUIRED_WHEN_PRESENT:
            if not (ROOT / relative).exists():
                fail(f"missing private working path: {relative}", errors)
    if (DOCS / "guides").exists() and not (DOCS / "guides" / "contents.json").exists():
        fail("docs/guides exists without docs/guides/contents.json", errors)
    ignore = (ROOT / ".gitignore").read_text(encoding="utf-8")
    if "/.private/" not in ignore:
        fail(".gitignore does not exclude /.private/", errors)
    if re.search(r"^/docs/\s*$", ignore, re.MULTILINE):
        fail("public docs/ must not be excluded by .gitignore", errors)

    sources = [ROOT / "README.md", *DOCS.rglob("*.md")]
    for source in sources:
        text = source.read_text(encoding="utf-8")
        if LEGACY_MATH.search(text):
            fail(f"{source.relative_to(ROOT)} uses legacy math delimiters; use $...$ and $$...$$", errors)
        if text.count("$$") % 2:
            fail(f"{source.relative_to(ROOT)} has an unbalanced display-math block", errors)
        unquoted = INLINE_CODE.sub(" ", FENCE.sub(" ", text))
        for raw in LINK.findall(unquoted):
            target = raw.strip()
            if target.startswith("<") and target.endswith(">"):
                target = target[1:-1]
            target = target.split(maxsplit=1)[0]
            if not target or target.startswith(("http://", "https://", "mailto:", "#")):
                continue
            target = unquote(target.split("#", maxsplit=1)[0])
            if not target:
                continue
            if ".private" in Path(target).parts:
                fail(f"{source.relative_to(ROOT)} links to private material: {raw}", errors)
                continue
            resolved = (source.parent / target).resolve()
            try:
                resolved.relative_to(ROOT)
            except ValueError:
                fail(f"{source.relative_to(ROOT)} links outside the repository: {raw}", errors)
                continue
            if not resolved.exists():
                fail(f"{source.relative_to(ROOT)} has broken local link: {raw}", errors)
    if errors:
        for error in errors:
            print(f"error: {error}", file=sys.stderr)
        return 1
    print(f"valid: {len(sources)} public Markdown files and local links")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
