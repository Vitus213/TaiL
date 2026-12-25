# Proposal

## Why

Magpie 在 Codex 套餐用尽后仍可能允许使用 Credits。TaiL 丢失了这个标记，用户只看到红色 0%。远程非交互 SSH 还可能调用不返回该字段的旧版本。

## What Changes

- 逐窗口保留 Codex 的 Credits 标记，远程刷新优先使用用户安装的 Magpie。
- 区分套餐用尽但可用 Credits 与普通零余额，保留原始比例、重置时间和右键交互。

## Capabilities

### New Capabilities

无。

### Modified Capabilities

- `quota-rings` 支持显示 Codex 额外额度可用状态。

## Impact

涉及 TaiL 的 Magpie 读取、缓存和预览输出，以及 Noctalia 详情。无需迁移历史数据或修改上游账户。
