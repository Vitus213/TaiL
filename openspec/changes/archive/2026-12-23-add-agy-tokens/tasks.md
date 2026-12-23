## 1. Antigravity CLI 本地采集器（`agy-collector`）

- [x] 1.1 建立 OpenSpec 提案、设计、规范与任务清单（`openspec/changes/add-agy-tokens/`）
- [x] 1.2 TDD：在 `src/infra/agy_tokens.rs` 编写失败单测，覆盖多会话聚合、BYOK `/` 去重与 `CHECKPOINT` 继承、截断行与无 token 中止轮次容错、本地时区与 7 天汇总、禁用/缺目录降级、`force` 缓存刷新与零 PII 校验
- [x] 1.3 实现纯 Rust `AgyTokenClient`（`from_env`、`with_dir`、`summary`、`summary_nonblocking`）并在 `src/infra/mod.rs` 导出 `pub mod agy_tokens;`
- [x] 1.4 运行 `cargo test agy_tokens` 与 `cargo fmt --check` 通过

## 2. 多源合并、界面适配与端到端验收（`token-integrator`）

- [x] 2.1 TDD：在 `src/domain.rs` 实现 `TokenSummary::merge` 及多场景合并单元测试
- [x] 2.2 更新 `src/ui/mod.rs`、`src/web/index.html` 单源文案，并在 `src/ui/tests.rs` 增加合并来源与 `agy` 渲染测试
- [x] 2.3 在 `src/service.rs` 接入 `AgyTokenClient` 并行采集与合并，并补充服务层集成测试
- [x] 2.4 更新 `scripts/e2e.sh` 确定性离线 `TAILCTL_AGY_DIR` 夹具校验与 `README.md` 文档
- [x] 2.5 运行 `cargo fmt`、`cargo test`、`cargo build --release --locked` 与全量 `just e2e` 验收
