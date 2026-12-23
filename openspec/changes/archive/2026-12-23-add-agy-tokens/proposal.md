## Why
当前 TaiL 的 Token 统计仅接入 Magpie 网关（`usage.jsonl`），本地通过官方 Antigravity CLI（`agy`）直连原生模型（如 `gemini-4-neon-high`、`claude-*`）的消耗未被纳入看板、状态栏与导出结果，导致每日与近 7 天 Token 总量缺失原生 `agy` 用量。同时 `agy usage --json` 仅返回远程额度比例且耗时 15–20s，无法用于按日/按小时/按模型的 Token 统计。

## What Changes
1. 新增纯 Rust 本地采集器 `src/infra/agy_tokens.rs`（`AgyTokenClient`），直接流式扫描 `~/.gemini/antigravity-cli/brain/*/.system_generated/logs/transcript.jsonl`，无任何新增外部 crate 或 C 依赖。
2. 精确过滤 BYOK 路由模型（凡有效 `model` 缺失、为空或包含 `/` 的记录一律跳过，包括继承了 BYOK 模型的 `CHECKPOINT` 压缩轮次），避免与 Magpie 网关日志重复计费；原生模型的 `CHECKPOINT` 继承同文件上一轮有效 `model`。
3. 严格对齐 `TokenSummary` 语义：`input_tokens` 为未命中缓存输入，`cache_write_tokens = 0`，`total_tokens = input + output + cache_read + cache_write`，按本地时区归入当日小时分布与近 7 天汇总，`provider = "antigravity"`、`agent = "agy"`、`source = "agy"`，并提供 20s 内存 TTL 缓存与 `TAILCTL_AGY_DISABLE` / `TAILCTL_AGY_DIR` 环境变量控制。
4. 在领域层实现 `TokenSummary::merge`，在 `DashboardService` 中并行采集并合并 Magpie 与 `agy` 两个来源（单源不可用时自动降级展示可用源），同步更新 GUI/Web 文案、离线 E2E 校验与文档。

## Capabilities
### New Capabilities
- `token-usage`: 多来源 Token 用量采集与合并（Magpie + 本地 Antigravity CLI 原生模型统计、BYOK 去重与零 PII 脱敏）。

### Modified Capabilities
- 无。

## Impact
- `src/infra/agy_tokens.rs`、`src/infra/mod.rs`：新增纯 Rust `agy` 本地 Token 采集器与单元测试。
- `src/domain.rs`、`src/service.rs`：新增 `TokenSummary::merge` 并在 `DashboardService` 中接入 `AgyTokenClient`。
- `src/ui/mod.rs`、`src/ui/tests.rs`、`src/web/index.html`：移除单源 `"Magpie"` 硬编码文案，展示合并后的来源、模型与 Agent 行。
- `scripts/e2e.sh`、`README.md`：补充确定性离线 E2E 夹具与环境变量说明。
- 保持 `Cargo.toml` 零新增依赖、`ldd` 动态库洁净及 Noctalia `BarSummary` 协议完全向后兼容。
