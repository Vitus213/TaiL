## Why
短窗口停用时，用户需要区分周额度耗尽和上游停用；同时圆环面板隐藏重置时间，用户不悬停就看不到何时恢复，且账号失效（如 Codex 登出）被折叠为未知窗口并误报为「未提供 7d 额度」。

## What Changes
1. 圆环显示简短状态，并在每个圆环下方直接展示紧凑的本地重置时间（`ring_resets`：`HH:MM` / `明HH:MM` / `MM-DD`）；「周耗尽」继承对应周窗口的重置时间；「过期」悬停提示保留重置时间。
2. 对上游账号报错进行脱敏分类（`QuotaIssue::AuthRequired` / `Unavailable`，不落盘原始报错与账号标识），以琥珀色圆环显示「需重登」/「异常」与对应提示，CLI/原生界面同步显示「需重登」/「获取失败」，Noctalia 网格中单列异常账号居中展示且不产生被裁切的第 3 行或误导性的「未提供 7d 额度」。

## Capabilities
### New Capabilities
- `quota-rings` 精简额度状态、可见重置时间与脱敏异常提示。

## Impact
TaiL 领域模型（`domain::quota`）、Magpie 额度解析（`infra::magpie::quota`）、原生界面与预览输出（`ui` / `main`）及 Noctalia 插件；保持既有 `YYYY-MM-DD.json` 缓存和旧插件向后兼容，不持久化任何原始错误信息或隐私字段。
