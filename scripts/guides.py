#!/usr/bin/env python3
"""Run the guides' examples and check the guides, in docs/guides and docs/examples.

    python3 scripts/guides.py            run every example in each of its languages, and check
                                         that they print the same text and reports, that both are
                                         the ones recorded, and that the pages are sound
    python3 scripts/guides.py --record   run them and record their text and HTML reports, and write
                                         the list of Rust examples into docs/examples/Cargo.toml

    --languages python,javascript   only these languages (python, javascript, rust)
    --python PATH                   the Python that runs the examples, with tenorquant installed;
                                    the one running this script by default
    --page NAME                     only the examples of this page
    --allow-partial-contents        during incremental authoring, only check pages that already exist
"""

from __future__ import annotations

import argparse
import difflib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from dataclasses import dataclass, field
from decimal import ROUND_HALF_DOWN, ROUND_HALF_UP, Decimal, InvalidOperation
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GUIDES = ROOT / "docs" / "guides"
EXAMPLES = ROOT / "docs" / "examples"
CARGO = EXAMPLES / "Cargo.toml"
PACKAGE = "tenorquant-guides"
NPM = ROOT / "bindings" / "wasm" / "pkg"
LANGUAGES = {"python": ".py", "javascript": ".js", "rust": ".rs"}
SUFFIXES = {suffix: language for language, suffix in LANGUAGES.items()}
WIDTH = 80
VERSION_NOW = re.search(
    r'^version = "(.+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M
).group(1)
RECORDED_VERSION = re.compile(r"TenorQuant \d+\.\d+\.\d+(?:-[\w.]+)? ·")
NOT_PAGES = {"target", "node_modules"}

FRONT_MATTER = re.compile(r"\A---\n(.*?)\n---\n", re.DOTALL)
FENCE = re.compile(r"^(```|~~~).*?^\1[ \t]*$", re.DOTALL | re.MULTILINE)
DISPLAY_MATH = re.compile(r"\$\$.*?\$\$", re.DOTALL)
INLINE_MATH = re.compile(r"(?<!\\)\$(?!\$)(?:\\.|[^\\\$\n])+?(?<!\\)\$")
INLINE_CODE = re.compile(r"`[^`\n]+`")
LINK_TARGET = re.compile(r"\]\([^)]*\)")
COMMENT = re.compile(r"<!--.*?-->", re.DOTALL)
EXAMPLE = re.compile(
    r"^\[[^\]\n]+\]\(\.\./\.\./examples/([a-z0-9-]+)/([a-z0-9-]+)(\.py|\.js|\.rs)\)[ \t]*$",
    re.MULTILINE,
)
NUMBER = re.compile(r"(?<![\w.])([$€£¥]?)(-?\d[\d,_]*(?:\.\d+)?)(%?)")
VERSION = re.compile(
    r"(?<![\w.])\d+\.\d+\.\d+(?:-[\w.]+)?"
    r"|(?i:\b(?:python|node(?:\.js)?|rust|pyodide|typescript|tenorquant|fpml|isda|simm|version)\s+)\d+(?:\.\d+)+"
)


@dataclass
class Example:
    page: str
    name: str
    files: dict[str, Path] = field(default_factory=dict)

    @property
    def key(self) -> str:
        return f"{self.page}/{self.name}"

    @property
    def recorded(self) -> Path:
        return EXAMPLES / self.page / f"{self.name}.out"

    def recorded_page(self, number: int) -> Path:
        suffix = "" if number == 1 else f"-{number}"
        return EXAMPLES / self.page / f"{self.name}{suffix}.html"

    @property
    def recorded_pages(self) -> list[Path]:
        found = []
        pattern = re.compile(rf"{re.escape(self.name)}(?:-(\d+))?\.html")
        for path in EXAMPLES.glob(f"{self.page}/*.html"):
            match = pattern.fullmatch(path.name)
            if match:
                found.append((int(match.group(1) or 1), path))
        return [path for _, path in sorted(found)]

    @property
    def cargo_name(self) -> str:
        return f"{self.page}--{self.name}"


@dataclass
class RunResult:
    text: str
    pages: list[str]


@dataclass
class Page:
    path: Path
    slug: str
    meta: dict[str, object]
    text: str
    shown: list[tuple[str, str, str]]


def examples() -> dict[str, Example]:
    found: dict[str, Example] = {}
    if not EXAMPLES.exists():
        return found
    folders = (
        p
        for p in EXAMPLES.iterdir()
        if p.is_dir() and p.name not in NOT_PAGES and not p.name.startswith(".")
    )
    for folder in sorted(folders):
        for path in sorted(folder.iterdir()):
            language = SUFFIXES.get(path.suffix)
            if language is None:
                continue
            example = found.setdefault(
                f"{folder.name}/{path.stem}", Example(folder.name, path.stem)
            )
            example.files[language] = path
    return found


def front_matter(text: str) -> tuple[dict[str, object], str]:
    match = FRONT_MATTER.match(text)
    if not match:
        return {}, text
    meta: dict[str, object] = {}
    for line in match.group(1).splitlines():
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        key, _, raw = line.partition(":")
        raw = raw.strip()
        if raw.startswith("[") and raw.endswith("]"):
            meta[key.strip()] = [
                v.strip().strip("\"'") for v in raw[1:-1].split(",") if v.strip()
            ]
        else:
            meta[key.strip()] = raw.strip("\"'")
    return meta, text[match.end() :]


def pages() -> list[Page]:
    found = []
    for path in sorted(GUIDES.glob("*/*.md")):
        meta, body = front_matter(path.read_text(encoding="utf-8"))
        shown = [(m.group(1), m.group(2), m.group(3)) for m in EXAMPLE.finditer(body)]
        found.append(Page(path, path.stem, meta, body, shown))
    return found


def prose(text: str) -> str:
    """A page's narrative prose: without code fences, math blocks, comments, inline code, or URLs."""
    for pattern in (FENCE, DISPLAY_MATH, COMMENT, INLINE_CODE, INLINE_MATH, LINK_TARGET):
        text = pattern.sub(" ", text)
    return text


def value(match: re.Match[str]) -> tuple[Decimal, int, bool] | None:
    digits = match.group(2).replace(",", "").replace("_", "")
    try:
        number = Decimal(digits)
    except InvalidOperation:
        return None
    return number, len(digits.partition(".")[2]), bool(match.group(3))


def known_numbers(texts: list[str]) -> tuple[set[Decimal], set[Decimal]]:
    percentages: set[Decimal] = set()
    others: set[Decimal] = set()
    for text in texts:
        for match in NUMBER.finditer(text.replace("\u2212", "-")):
            parsed = value(match)
            if parsed:
                number, _, percent = parsed
                (percentages if percent else others).update({number, -number})
    return percentages, others


def quoted(number: Decimal, places: int, known: set[Decimal]) -> bool:
    step = Decimal(1).scaleb(-places)
    return any(
        k.quantize(step, rounding=mode) == number
        for k in known
        if abs(k) < 10**15
        for mode in (ROUND_HALF_UP, ROUND_HALF_DOWN)
    )


def check_page(
    page: Page, by_key: dict[str, Example], outputs: dict[str, str]
) -> list[str]:
    problems = []
    where = page.path.relative_to(ROOT)
    if not page.text.lstrip().startswith("# "):
        problems.append(f"{where}: starts without a title (# ...)")
    if "description" not in page.meta:
        problems.append(f"{where}: has no description in its front matter")
    for folder, name, suffix in page.shown:
        example = by_key.get(f"{folder}/{name}")
        if folder != page.slug:
            problems.append(
                f"{where}: shows {folder}/{name}, which belongs to the page {folder}"
            )
        elif example is None:
            problems.append(
                f"{where}: shows {folder}/{name}, which docs/examples does not have"
            )
        elif SUFFIXES[suffix] not in example.files:
            problems.append(
                f"{where}: links to {folder}/{name}{suffix}, which does not exist"
            )
    printed: list[str] = []
    given: list[str] = []
    for folder, name, _ in page.shown:
        example = by_key.get(f"{folder}/{name}")
        if example is None:
            continue
        given += [path.read_text(encoding="utf-8") for path in example.files.values()]
        if example.key in outputs:
            printed.append(outputs[example.key])
        elif example.recorded.exists():
            printed.append(example.recorded.read_text(encoding="utf-8"))
    printed_percentages, printed_others = known_numbers(printed)
    given_percentages, given_others = known_numbers(given)
    as_percentages = (
        printed_percentages | given_percentages | {n * 100 for n in given_others}
    )
    # Also allow basis-point conversions (0.0388 <-> 388 bps, 0.0025 <-> 25 bps)
    as_others = (
        printed_others
        | given_others
        | {n * 10000 for n in given_others}
        | {n / 100 for n in printed_percentages}
    )
    listed = page.meta.get("numbers") or []
    allowed = {
        str(n).lstrip("\\")
        for n in (listed if isinstance(listed, list) else [listed])
    }
    text = VERSION.sub(" ", prose(page.text).replace("\u2212", "-").replace("\\$", "$"))
    for match in NUMBER.finditer(text):
        token = match.group(0)
        bare = match.group(2) + match.group(3)
        if (
            not (match.group(1) or match.group(3) or "." in match.group(2))
            or token in allowed
            or bare in allowed
        ):
            continue
        parsed = value(match)
        if parsed is None:
            continue
        number, places, percent = parsed
        if not quoted(number, places, as_percentages if percent else as_others):
            problems.append(
                f"{where}: the prose says {token}, which no example of the page prints or is given"
                " (quote a number as an example prints it, or list it under `numbers` in the front"
                " matter if it is not a result)"
            )
    return problems


def check_layout(
    found: dict[str, Example],
    all_pages: list[Page],
    allow_partial_contents: bool = False,
) -> list[str]:
    problems = []
    shown = {f"{f}/{n}" for page in all_pages for f, n, _ in page.shown}
    for key, example in found.items():
        if key not in shown:
            problems.append(f"docs/examples/{key}: no page shows it")
        for path in example.files.values():
            for k, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                if len(line) > WIDTH:
                    problems.append(
                        f"{path.relative_to(ROOT)}:{k}: wider than {WIDTH} columns ({len(line)})"
                    )
    contents = json.loads((GUIDES / "contents.json").read_text(encoding="utf-8"))
    listed = [
        f"{group['folder']}/{slug}"
        for group in contents["groups"]
        for slug in group["pages"]
    ]
    files = [f"{p.path.parent.name}/{p.slug}" for p in all_pages]
    for missing in sorted(set(files) - set(listed)):
        problems.append(
            f"docs/guides/{missing}.md is not in docs/guides/contents.json"
        )
    if not allow_partial_contents:
        for missing in sorted(set(listed) - set(files)):
            problems.append(
                f"docs/guides/contents.json lists {missing}, which has no page"
            )
    slugs = [p.slug for p in all_pages]
    for slug in sorted({s for s in slugs if slugs.count(s) > 1}):
        problems.append(
            f"two pages are named {slug}: a page's name is its address"
        )
    return problems


MARK_START = "# The examples, written by scripts/guides.py --record.\n"


def cargo_examples(found: dict[str, Example]) -> str:
    entries = [
        f'[[example]]\nname = "{e.cargo_name}"\npath = "{e.page}/{e.name}.rs"\n'
        for e in found.values()
        if "rust" in e.files
    ]
    return "\n".join(entries)


def write_cargo(found: dict[str, Example]) -> list[str]:
    if not any("rust" in e.files for e in found.values()):
        return [
            f"{CARGO.relative_to(ROOT)} needs a Rust example: cargo refuses a package without one"
        ]
    text = CARGO.read_text(encoding="utf-8")
    head = text.split(MARK_START)[0].rstrip("\n") + "\n\n"
    new = head + MARK_START + "\n" + cargo_examples(found)
    if new != text:
        CARGO.write_text(new, encoding="utf-8")
        print(f"wrote the Rust examples into {CARGO.relative_to(ROOT)}")
    return []


def cargo_current(found: dict[str, Example]) -> bool:
    text = CARGO.read_text(encoding="utf-8")
    return (
        MARK_START in text
        and text.split(MARK_START)[1].strip() == cargo_examples(found).strip()
    )


def build_rust(chosen: list[Example]) -> tuple[dict[str, Path], str]:
    rust_names = [e.cargo_name for e in chosen if "rust" in e.files]
    if not rust_names:
        return {}, ""
    cmd = [
        "cargo",
        "build",
        "--quiet",
        "--manifest-path",
        str(CARGO),
        "--target-dir",
        str(ROOT / "target"),
        "--message-format=json",
    ]
    if len(rust_names) <= 12:
        for name in rust_names:
            cmd += ["--example", name]
    else:
        cmd.append("--examples")
    try:
        found = subprocess.run(
            cmd,
            cwd=ROOT,
            capture_output=True,
            text=True,
            encoding="utf-8",
        )
    except OSError as error:
        return {}, f"cannot run cargo: {error}"
    if found.returncode != 0:
        messages = [
            json.loads(line)
            for line in found.stdout.splitlines()
            if line.startswith("{")
        ]
        rendered = [
            m["message"]["rendered"]
            for m in messages
            if m.get("reason") == "compiler-message"
        ]
        return {}, "".join(rendered) or found.stderr
    programs = {}
    for line in found.stdout.splitlines():
        message = json.loads(line) if line.startswith("{") else {}
        if message.get("reason") == "compiler-artifact" and message.get("executable"):
            programs[message["target"]["name"]] = Path(message["executable"])
    return programs, ""


def scratch() -> Path:
    here = Path(tempfile.mkdtemp(prefix="tenorquant-guide-"))
    (here / "package.json").write_text('{ "type": "module" }\n', encoding="utf-8")
    (here / "node_modules").mkdir()
    return here


def install_npm(here: Path) -> None:
    for target in (here / "node_modules" / "tenorquant", here / "tenorquant"):
        try:
            os.symlink(NPM, target, target_is_directory=True)
        except OSError:
            shutil.copytree(NPM, target)


PYTHON_RUNNER = """\
import json, os, runpy, sys
from pathlib import Path
import tenorquant
pages = []
tenorquant.set_show_handler(pages.append)
path = sys.argv[1]
sys.argv = [path]
runpy.run_path(path, run_name="__main__")
Path(os.environ["TENORQUANT_GUIDE_PAGES"]).write_text(json.dumps(pages), encoding="utf-8")
"""

JAVASCRIPT_RUNNER = """\
import {{ writeFile }} from "node:fs/promises";
import {{ Worker }} from "node:worker_threads";
import {{ setShowHandler }} from "tenorquant";
globalThis.Worker ??= Worker;
const pages = [];
setShowHandler((page) => pages.push(page));
await import("./{name}");
await writeFile(process.env.TENORQUANT_GUIDE_PAGES, JSON.stringify(pages), "utf8");
"""


def run(
    example: Example, language: str, python: str, programs: dict[str, Path]
) -> tuple[RunResult | None, str]:
    here = scratch()
    try:
        source = example.files[language]
        if language == "python":
            command = [python, "-c", PYTHON_RUNNER, str(source)]
        elif language == "javascript":
            install_npm(here)
            shutil.copy(source, here / source.name)
            runner = here / "run-example.js"
            runner.write_text(
                JAVASCRIPT_RUNNER.format(name=source.name), encoding="utf-8"
            )
            command = ["node", str(runner)]
        else:
            program = programs.get(example.cargo_name)
            if program is None:
                return None, f"cargo built no program {example.cargo_name}"
            command = [str(program)]
        browser = "cmd /c rem" if os.name == "nt" else "true"
        pages_path = here / "pages.json"
        env = {
            **os.environ,
            "BROWSER": browser,
            "TQ_NO_BROWSER": "1",
            "TENORQUANT_GUIDE_PAGES": str(pages_path),
            "PYTHONIOENCODING": "utf-8",
            "NO_COLOR": "1",
        }
        try:
            found = subprocess.run(
                command,
                cwd=here,
                capture_output=True,
                text=True,
                encoding="utf-8",
                env=env,
            )
        except OSError as error:
            return None, f"cannot run {command[0]}: {error}"
        if found.returncode != 0:
            return None, found.stderr.strip() or f"exit status {found.returncode}"
        try:
            captured = (
                json.loads(pages_path.read_text(encoding="utf-8"))
                if pages_path.exists()
                else []
            )
        except ValueError as error:
            return None, f"cannot read the captured reports: {error}"
        if not isinstance(captured, list) or not all(
            isinstance(page, str) for page in captured
        ):
            return None, "the captured reports are not a list of HTML strings"
        return RunResult(found.stdout, captured), ""
    finally:
        shutil.rmtree(here, ignore_errors=True)


def diff(a: str, b: str, a_name: str, b_name: str) -> str:
    lines = difflib.unified_diff(
        a.splitlines(keepends=True),
        b.splitlines(keepends=True),
        a_name,
        b_name,
        n=1,
    )
    return "".join(list(lines)[:40])


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--record", action="store_true")
    parser.add_argument("--languages", default=",".join(LANGUAGES))
    parser.add_argument("--python", default=sys.executable)
    parser.add_argument("--page")
    parser.add_argument("--allow-partial-contents", action="store_true")
    args = parser.parse_args()
    if os.sep in args.python or (os.altsep and os.altsep in args.python):
        args.python = str(Path(args.python).absolute())
    languages = [lang.strip() for lang in args.languages.split(",") if lang.strip()]
    unknown = sorted(set(languages) - set(LANGUAGES))
    if unknown:
        parser.error(
            f"unknown languages: {', '.join(unknown)} (expected {', '.join(LANGUAGES)})"
        )
    if args.record and set(languages) != set(LANGUAGES):
        parser.error(
            "--record runs every language, so that the output recorded is theirs"
        )

    sys.path.insert(0, str(ROOT / "scripts"))
    from reference_docs import sync as sync_reference_docs

    found = examples()
    all_pages = pages()
    if args.page and args.page not in {p.slug for p in all_pages} | {
        e.page for e in found.values()
    }:
        parser.error(f"no page {args.page!r} found in docs/guides or docs/examples")
    problems = sync_reference_docs(
        write=args.record,
        allow_missing_javascript=not (NPM / "index.d.ts").exists(),
    )
    problems += check_layout(
        found,
        all_pages,
        allow_partial_contents=args.allow_partial_contents or bool(args.page),
    )
    names = [e.cargo_name for e in found.values() if "rust" in e.files]
    for name in sorted({n for n in names if names.count(n) > 1}):
        problems.append(f"two Rust examples would both be the program {name}")
    rust_listed = True
    if args.record:
        problems += write_cargo(found)
    elif not cargo_current(found):
        rust_listed = False
        problems.append(
            f"{CARGO.relative_to(ROOT)} does not list the Rust examples as they are: run scripts/guides.py --record"
        )

    chosen = [e for e in found.values() if args.page in (None, e.page)]
    programs: dict[str, Path] = {}
    if "rust" in languages and rust_listed and any("rust" in e.files for e in chosen):
        programs, error = build_rust(chosen)
        if error:
            problems.append(f"the Rust examples did not build:\n{error}")
    outputs: dict[str, str] = {}
    for example in chosen:
        ran: dict[str, RunResult] = {}
        for language in languages:
            if language not in example.files or (language == "rust" and not programs):
                continue
            output, error = run(example, language, args.python, programs)
            if output is None:
                problems.append(
                    f"{example.files[language].relative_to(ROOT)} failed:\n{error}"
                )
            else:
                ran[language] = output
        if not ran:
            continue
        first, first_result = next(iter(ran.items()))
        text = first_result.text

        def comparable(val: str) -> str:
            val = re.sub(r"(· (?:inputs|digest) )[0-9a-f]{12}", r"\1<digest>", val)
            return re.sub(
                r"((?:input )?digest <code>)[0-9a-f]{12}(</code>)",
                r"\1<digest>\2",
                val,
            )

        for language, result in ran.items():
            if comparable(result.text) != comparable(text):
                problems.append(
                    f"docs/examples/{example.key}: {language} prints otherwise than {first}:\n"
                    + diff(text, result.text, first, language)
                )
        reference_language, reference = next(
            ((lang, res) for lang, res in ran.items() if lang != "rust"),
            (first, first_result),
        )
        reports = reference.pages
        captures_reports = reference_language != "rust"
        for language, result in ran.items():
            if language == "rust" or result.pages == reports:
                continue
            if len(result.pages) != len(reports):
                problems.append(
                    f"docs/examples/{example.key}: {language} shows {len(result.pages)} reports, "
                    f"but {reference_language} shows {len(reports)}"
                )
                continue
            for number, (wanted, found_page) in enumerate(
                zip(reports, result.pages), 1
            ):
                if comparable(found_page) != comparable(wanted):
                    problems.append(
                        f"docs/examples/{example.key}: {language}'s report {number} differs from "
                        f"{reference_language}'s:\n"
                        + diff(wanted, found_page, reference_language, language)
                    )
                    break
        outputs[example.key] = text
        if args.record:
            if len(ran) == len(example.files):
                example.recorded.write_text(text, encoding="utf-8")
                for stale in example.recorded_pages:
                    stale.unlink()
                for number, report in enumerate(reports, 1):
                    example.recorded_page(number).write_text(report, encoding="utf-8")
        elif not example.recorded.exists():
            problems.append(
                f"docs/examples/{example.key} has no recorded output: run scripts/guides.py --record"
            )
        else:
            recorded = example.recorded.read_text(encoding="utf-8")
            then = RECORDED_VERSION.search(recorded)
            for language, result in ran.items():
                if result.text == recorded or comparable(result.text) == comparable(
                    recorded
                ):
                    continue
                if then and result.text == recorded.replace(
                    then.group(0), f"TenorQuant {VERSION_NOW} ·"
                ):
                    problems.append(
                        f"docs/examples/{example.key} was recorded with {then.group(0)[:-2]}, and the"
                        f" library is now {VERSION_NOW}: record it again (scripts/guides.py --record)"
                    )
                    break
                problems.append(
                    f"docs/examples/{example.key}: {language} prints otherwise than recorded:\n"
                    + diff(recorded, result.text, "recorded", language)
                )
            if captures_reports:
                recorded_pages = example.recorded_pages
                if len(recorded_pages) != len(reports):
                    problems.append(
                        f"docs/examples/{example.key} has {len(recorded_pages)} recorded reports, "
                        f"but the example shows {len(reports)}: record them again (scripts/guides.py --record)"
                    )
                else:
                    for number, (path, report) in enumerate(
                        zip(recorded_pages, reports), 1
                    ):
                        recorded_page = path.read_text(encoding="utf-8")
                        if comparable(recorded_page) != comparable(report):
                            problems.append(
                                f"{path.relative_to(ROOT)} differs from the example's report {number}:\n"
                                + diff(recorded_page, report, "recorded", reference_language)
                            )
    for stale in sorted(EXAMPLES.glob("*/*.out")):
        if f"{stale.parent.name}/{stale.stem}" not in found:
            problems.append(
                f"{stale.relative_to(ROOT)} is the output of an example that does not exist"
            )
    for stale in sorted(EXAMPLES.glob("*/*.html")):
        match = re.fullmatch(r"([a-z0-9-]+?)(?:-\d+)?\.html", stale.name)
        key = f"{stale.parent.name}/{match.group(1) if match else stale.stem}"
        if key not in found:
            problems.append(
                f"{stale.relative_to(ROOT)} is the report of an example that does not exist"
            )

    by_key = {e.key: e for e in found.values()}
    checked_pages = [
        p for p in all_pages if args.page in (None, p.slug)
    ]
    for page in checked_pages:
        problems += check_page(page, by_key, outputs)

    for problem in problems:
        print(f"error: {problem}", file=sys.stderr)
    if problems:
        return 1
    verb = "recorded" if args.record else "checked"
    print(
        f"guides {verb}: {len(checked_pages)} pages, {len(chosen)} examples in {', '.join(languages)}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
