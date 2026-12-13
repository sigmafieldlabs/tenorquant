# TenorQuant documentation

This folder contains TenorQuant's public project, mathematical, data, and API documentation. It explains what the library computes, the conventions it uses, and how those calculations are validated.

## Reading paths

### Learn by doing

Start with the [Library guides and Derivatives Workbook](guides/README.md) — a 12-module, 56-chapter progressive workbook covering derivatives theory, market conventions, calibration, pricing, AAD risk, P&L explain, XVA, regulatory capital, and QIS strategies with verified runnable code in Python, JavaScript, and Rust.

### Understand the project

1. [Vision and scope](00-vision-scope.md): intended users, coverage, and acceptance criteria.
2. [Architecture](01-architecture.md): crates, traits, features, bindings, and execution rules.
3. [Module map](02-module-map.md): financial module identifiers and dependency layers.
4. [Roadmap](04-roadmap.md): dependency-ordered phases and exit gates.

### Check a calculation

Start with [Methods and numerical contracts](methods/README.md). Method pages define formulas, units, assumptions, implementation behavior, limitations, and independent validation.

- [Time and schedules](methods/time-and-schedules.md)
- [Calibration and solver chains](methods/calibration-and-solver-chains.md)
- [FX and cross-currency products](methods/fx-and-cross-currency.md)
- [Portfolio and P&L explain](methods/portfolio-and-pnl.md)

### Use data and APIs

- [Data formats and conventions](data.md): snapshots, fixings, quote units, reference data, and schemas.
- [Reference documentation](reference/README.md): conventions and Rust/Python/WebAssembly API entry points.
- [Performance baseline](performance.md): measured workloads and limitations.

### Contribute or review validation

- [Testing and definition of done](03-testing.md): test levels, tolerances, and evidence requirements.
- [Mathematical and market references](05-references.md): global bibliography; individual method pages provide calculation-specific references.

## Source-of-truth rules

| Concern | Source of truth |
|---|---|
| Task-by-task workbook & verified examples | `guides/` and `examples/` |
| Exact item signatures and errors | Rustdoc and generated binding declarations (`reference/python.md`, `reference/javascript.md`) |
| Mathematical and market meaning | `methods/` |
| Machine-readable input contracts | `schema/` |
| Reference-data provenance | Versioned reference JSON |
| Numerical validation | Tests and `scripts/reference/` |
| Measured performance | `performance.md` |
