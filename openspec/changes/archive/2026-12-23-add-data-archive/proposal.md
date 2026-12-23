# Proposal

## Why

TaiL 当前的 AW、Magpie 与 agy 历史缓存分散且不可直接版本化。需要一个隐私受控、幂等、可跨主机合并的每日归档，作为个人数据备份和历史查询回退来源。

## What Changes

- 增加 `tailctl archive`，生成按主机和共享 token 数据分区的 JSON 日归档。
- 每次运行重建月度、年度 JSON rollup 以及年度 Markdown 报告。
- 对应用、域名、模型、agent 和额度信息执行固定 Top-K、排序与敏感信息清理。
- 在 token history 与 overview heatmap 缺少 live 历史时读取归档，保持 `/api/bar` 快路径不访问归档。
- 支持原子写入、内容不变时不改写、backfill 日期裁剪和可选 git commit/push。

## Impact

涉及 `src/infra/archive.rs`、`src/infra/mod.rs`、`src/service.rs`、`src/main.rs`，以及本变更的 OpenSpec 文件。无新增 crate 或 C 依赖。
