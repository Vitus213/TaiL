# Design

## Context

归档需要同时保留屏幕、网页、分类、agy token 和已观测额度，并能在多台主机之间合并。写入路径必须适合 git 版本化，数据内容必须经过确定性排序和隐私清理。

## Decisions

1. `HostDailyArchive` 存放在 `daily/hosts/<host>/<YYYY>/<date>.json`，共享 Magpie 存放在 `daily/shared/magpie/<YYYY>/<date>.json`。schema 与 rollup 位于归档根目录。
2. 日归档使用显式 Rust 结构和 `serde_json::to_string_pretty`。同字节内容不重写，其他写入使用同目录临时文件和 rename。Rollup Top-K 使用带 `pct` 的 `RollupNamedSeconds`、`RollupTokenModel` 和 `RollupTokenAgent`，百分比始终引用完整月度或年度分母。
3. 应用、域名、模型、agent 采用稳定的 seconds/token 降序、名称升序排序。域名只保留 lowercase host，忽略域名按精确值或子域后缀折叠到 other。
4. live 服务结果优先。归档只补齐缺失的历史日，并在本机 live 日存在时跳过同主机归档，其他主机的屏幕与 token 作为额外主机贡献加入 heatmap。
5. 额度仅保存静态 source/group/window、数值状态和受控 issue label。历史日保留磁盘上已有快照，禁止把今日 live 快照复制到过去。
6. rollup 每次从全部日文件重建，确保删除日文件后不会遗留汇总数据。

## Mechanism

```mermaid
flowchart LR
  CLI[tailctl archive] --> S[DashboardService]
  S --> AW[ActivityWatch]
  S --> MP[Magpie]
  S --> AGY[agy]
  S --> W[ArchiveWriter]
  W --> D[daily host/shared JSON]
  D --> R[deterministic rollups]
  S --> F[archive fallback]
  F --> H[token history / heatmap]
```

## Risks

AW、Magpie 或 agy 离线时只能归档已有来源。跨主机归档无法推断 host 间的同一会话，因此按 host 分解并对本地 live 日期保持权威。
