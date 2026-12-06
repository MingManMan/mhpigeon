# 依赖许可证清单（mhpigeon 本体 = MIT，见 LICENSE）

直接依赖（许可证取自本机 cargo registry 一手包内 Cargo.toml `license` 字段，2026-12-06）：

| crate | 版本(实测) | 许可证 |
|---|---|---|
| tokio | 1.54 | MIT |
| axum | 0.8.9 | MIT |
| rusqlite | 0.32.1 | MIT |
| serde | 1.0 | MIT OR Apache-2.0 |
| serde_json | 1.0 | MIT OR Apache-2.0 |
| clap | 4.6 | MIT OR Apache-2.0 |
| sha2 | 0.10 | MIT OR Apache-2.0 |
| rand | 0.8.x | MIT OR Apache-2.0 |
| tracing | 0.1 | MIT |
| tracing-subscriber | 0.3 | MIT |
| ureq | 2.12 | MIT OR Apache-2.0 |
| tempfile（仅 dev） | 3.27 | MIT OR Apache-2.0 |

- 嵌入式 SQLite C 源码（rusqlite `bundled`）：public domain，无传染性。
- 全部为 MIT/Apache-2.0/BSD 系宽松许可证，与 MIT 本体兼容。
- 传递依赖以 `Cargo.lock` 为准；发版流水线稳定后建议在 CI 引入 `cargo about` 生成全量机器清单（BACKLOG 挂账）。
- CI 使用 GitHub 官方 actions（checkout/upload-artifact/download-artifact，MIT）；零第三方 action，供应链面最小化。
