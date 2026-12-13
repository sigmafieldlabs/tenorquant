# The guides

A progressive Derivatives Theory & Trading-Desk Practice Workbook and task-by-task guide to
TenorQuant, with runnable implementations in Python, JavaScript and Rust. They are published at
[sigmafield.app/libraries/tenorquant](https://sigmafield.app/libraries/tenorquant), where the
Python and JavaScript examples execute directly in the page. This folder is their single source of
truth, and every example in it runs in CI across all three languages so the guides and the engine
cannot drift apart.

## Layout

| Path | What it holds |
| --- | --- |
| `contents.json` | The curriculum sidebar: its 12 modules in pedagogical order, each with its folder and its pages. |
| `<group>/<page>.md` | A workbook chapter. Its file name is its address (`rates-linear/ois-and-ibor-swaps.md` is published as `guides/ois-and-ibor-swaps`), so no two pages share a name. |
| `../examples/<page>/<example>.py`, `.js`, `.rs` | The chapter's examples: one standalone program in each language. |
| `../examples/<page>/<example>.out` | The deterministic stdout recorded by `scripts/guides.py --record`. |
| `../examples/<page>/<example>.html` | Any self-contained HTML5 + inline SVG tearsheet captured from `.show()`. |
| `../examples/Cargo.toml` | The Rust examples compiled together as one unpublished package, `tenorquant-guides`. |

## A chapter

A chapter starts with YAML front matter, then an imperative `#` title:

```markdown
---
description: Bootstrap a multi-currency OIS curve, price a swap, solve for its par fixed rate, and read its risk blotter.
numbers: [2008]
---

# Price your first trade and book
```

- `description` (required): one or two sentences beneath the title describing what the reader will
  understand and build.
- `learn` (optional): a matching SigmaField Learn lesson path when applicable.
- `numbers` (optional): non-result numbers stated in the prose (such as historical years or
  regulatory multipliers) that do not come directly from an example's code or output.

Sections use `##` headings, which populate the page's "On this page" table of contents. Every
technical chapter progresses from trading-desk intuition and market conventions through the
governing pricing/risk equations (`$...$` and `$$...$$`) to runnable multi-language examples,
line-by-line output interpretation, and interactive "Try it live" drills.

**Examples.** An example appears where a paragraph holds only a link to its Python file:

```markdown
[first-swap.py](../../examples/your-first-trade-and-book/first-swap.py)
```

On SigmaField, that link renders the interactive Python, JavaScript and Rust tabbed runner with
its recorded blotter and HTML tearsheet; on GitHub, the link opens the source file directly.

**Callouts.** Trading-desk conventions, sign rules, and Day-1 pitfalls appear as GitHub alerts:
`> [!NOTE]`, `> [!TIP]`, or `> [!WARNING]`.

## An example

- **One whole program.** It imports `tenorquant`, constructs or loads its market data and trades,
  and runs standalone in the browser, in a terminal, or in a notebook.
- **Identical output across languages.** Every example prints the exact same text in Python,
  JavaScript, and Rust, character for character, and CI fails on any discrepancy. The only
  exception is the Rust engine-extension deep dive (`beneath-the-front-door-rust`), which teaches
  generic Rust `Priceable<T: Real>` trait implementation directly.
- **80 columns.** Every line of `.py`, `.js`, and `.rs` fits within 80 columns.
- **Numbers in the prose.** Every decimal, percentage, basis-point figure, or currency amount in a
  chapter's narrative prose (outside `$...$` / `$$...$$` equations and inline code) must match a
  number given to or printed by that chapter's examples, or be declared in `numbers`.

## Running and recording

```sh
python3 scripts/guides.py --record   # run all examples, sync Cargo.toml & API refs, record outputs
python3 scripts/guides.py            # CI check: run all examples and verify outputs & prose numbers
```
