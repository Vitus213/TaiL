# Design

## Context

网关和手动刷新分别读取 HTTP 与远程 CLI。Magpie 0.1.6280 的 `windows[].credits` 表示套餐用尽后仍可继续请求。旧 CLI 可能只有 `holdsWhy`，它无法确认可用性。

## Goals / Non-Goals

保持两种读取路径和缓存的显示一致。保留原始百分比。无需估算余额、确认扣费或更改用卡操作。

## Decisions

- 远程刷新在该命令的 PATH 前加入用户的 `.local/bin`，本机查询沿用调用方环境。
- 按窗口在 `codex` 中保存布尔标记，缺失时默认为假。仅有效且比例恰为零的窗口显示 Credits，保留独立的重置时间。
- TaiL 生成圆环和提示。Noctalia 详情保留套餐百分比并单列额外额度状态。

## Risks / Trade-offs

旧快照无法说明额外额度是否可用。沿用普通百分比，等新采样再显示。避免让一个窗口或账号的标记影响其他窗口。
