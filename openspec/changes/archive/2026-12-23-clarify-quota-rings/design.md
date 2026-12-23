## Context
TaiL 渲染圆环并生成索引对齐的提示与重置标签，Noctalia 负责网格布局、紧凑重置副标题和悬停交互。上游 Magpie 的 `card.error` 可能包含邮箱等隐私信息，绝不能持久化或直接输出。

## Goals / Non-Goals
- 在不改变 Noctalia 面板尺寸（`424×622`）的前提下，于圆环下方直接展示紧凑本地重置时间。
- 用封闭枚举 `QuotaIssue::{AuthRequired, Unavailable}` 表达脱敏后的上游异常状态，保留历史 `YYYY-MM-DD.json` 与旧客户端兼容。
- 非目标：不保存或透传原始 `card.error` 文本，不在无重置时间时推测恢复日期。

## Decisions
- 同一来源和组内匹配周窗口；`周耗尽` 同时继承周窗口的悬停重置时间与紧凑重置标签。
- `QuotaWindow::compact_reset_label(now)` 按本地日历日输出 `HH:MM`（当日）、`明HH:MM`（次日）或 `MM-DD`（其余）。
- `render_quota_rings` 返回 `RingPreview { tips, resets }`，在 `--rings` JSON 中保持 `ring_tips` 并新增向后兼容的 `ring_resets`（与 `antigravity.windows ++ magpie.windows` 1:1 索引对齐，`balance` 项为空串）。
- `parse_cards` 仅在空窗口且非余额卡时对非空 `card.error` 做大小写不敏感的封闭分类（认证失效 -> `AuthRequired`，其余 -> `Unavailable`），不保留原文。
- `quota_ring` 对含 `issue` 的窗口使用琥珀色圆环与文字（「需重登」/「异常」），视觉区别于灰色的「停用」/「过期」/「—」。

## Risks / Trade-offs
- 不从四舍五入后的百分比推断耗尽；无时间时不推测恢复日期。
- 认证失效关键词基于常见上游报错短语匹配，未命中的报错仍安全归为 `Unavailable`（「异常」/「获取失败」），不会静默变成「未提供」。
