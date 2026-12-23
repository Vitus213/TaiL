# Proposal

## Why

TaiL 当前 Token 页面只提供单日与固定七日摘要，无法支撑 GitHub 风格热力图、按月或按年聚合，也无法在 Magpie 日志增长时避免重复扫描。需要在保持 `/api/bar` 低延迟和现有单日协议兼容的前提下，增加可增量更新的历史数据层。

## What Changes

- 增加 `TokenRange`、可扩展的 `TokenDayUsage`、`StoredDayBucket` 和 `TokenHistorySummary` 领域模型。
- 增加纯函数日期边界、趋势构建、来源合并、缓存命中率和热力等级量化算法。
- 为 Magpie 增加独立的增量字节游标历史缓存，支持追加、截断重置、部分行保留、原子写入和 Unix `0600` 权限。
- 为 Antigravity 增加独立的按 transcript 文件 `(mtime, len)` 增量历史缓存，使用 FNV-1a 相对路径键，缓存不保存 UUID、绝对路径或提示文本。
- 在服务层并行加载两个历史来源并合并。
- 增加 `GET /api/tokens/history`，并在 Web 主题 CSS 中导出 `--heat-0` 到 `--heat-4`。
- 保持现有 `/api/bar` 快路径和既有 Magpie 单日缓存不变。

## Capabilities

### New Capabilities

- `token-heatmap`

### Modified Capabilities

- None.

## Impact

涉及 `src/domain.rs`、`src/infra/magpie.rs`、`src/infra/agy_tokens.rs`、`src/service.rs`、`src/web.rs` 和本变更目录。无新增 crate 或 C 依赖。Native UI、Web 页面布局和 E2E 脚本留给后续 Pass 2。
