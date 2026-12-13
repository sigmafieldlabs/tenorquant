# Reference documentation

Reference pages describe conventions and exact API entry points. For mathematical derivations and numerical evidence, use the [method pages](../methods/README.md).

| Page | Contents |
| --- | --- |
| [Conventions](conventions.md) | Shared date, rate, currency, sign, fixing, error, and validation conventions |
| [API and bindings](api.md) | Two-tier Rust facade, Python `PyO3` package, WebAssembly `wasm-bindgen` + Web Worker client, and codegen types |
| [Python API reference](python.md) | Generated class, method, dataclass, and workflow signature reference for `tenorquant` (`PyO3`) |
| [JavaScript and TypeScript API reference](javascript.md) | Generated TypeScript declaration reference for `tenorquant`, `tenorquant/client.js`, and `tenorquant/types` |
| [Schema versioning and migration](migration.md) | `schema_version = 1` persistence catalogue, `"type"`-tagged unions, SHA-256 integrity, and compatibility guarantees |

The repository root `README.md` is the project entry point, and the [Library guides](../guides/README.md) provide the 12-module, 56-chapter progressive workbook across Python, JavaScript, and Rust.
