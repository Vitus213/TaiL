# Proposal

## Why

TaiL 的 Overview 目前只有单维屏幕活动数据，无法在同一张稳定的 GitHub 风格网格中表达屏幕时长与 Token 使用的关系，也无法跨越 ActivityWatch 的历史查询边界。需要一个独立的历史缓存、统一领域聚合和可供 Native/Web 消费的 API，同时保持 `/api/bar` 快路径不变。

## What Changes

- 增加 Overview 双维热力图领域类型、371 天周对齐网格、Year/Month 聚合和独立热度量化。
- 为 ActivityWatch 增加按 AW 实例隔离的每日活动秒数缓存，支持批量补齐、创建日期裁剪、原子写入、0600 权限、离线回退和 60 秒内存 TTL。
- 在服务层并行加载 ActivityWatch 与 Token 年历史并合并为统一摘要。
- 增加 `GET /api/overview/heatmap`，并导出 `--token-heat-0` 至 `--token-heat-4`。
- 为 Lagoon 主题选择 emerald Token ramp，避免与 cyan 屏幕色混淆。

## Impact

涉及 `src/domain.rs`、`src/infra/aw.rs`、`src/service.rs`、`src/ui/theme.rs`、`src/web.rs`。Native Wayland 布局、Web 页面交互、E2E 和文档发布留给后续 Pass 2。
