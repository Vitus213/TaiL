# quota-rings Specification

## Purpose
让用户通过紧凑圆环区分周额度耗尽、上游停用、账号异常和缺失窗口，在圆环下方直接看到本地重置时间，并在悬停时查看对应额度的原因和完整本地重置时间，避免混淆不同账户或来源，同时严格隔离上游原始报错中的隐私信息。

## Requirements

### Requirement: Compact quota states and visible reset times
The preview SHALL distinguish weekly exhaustion, disabled, expired, account issues, and missing windows with concise contextual tooltips and compact local reset labels.

#### Scenario: Visible compact reset label
- **WHEN** a quota window has a `reset_time`
- **THEN** `compact_reset_label(now)` formats it in local timezone as `HH:MM` on the same local date, `明HH:MM` on the next local date, or `MM-DD` otherwise, and `--rings` JSON emits `ring_resets` aligned 1:1 with `ring_tips`

#### Scenario: Weekly exhaustion
- **WHEN** a disabled 5h window has a depleted active weekly bucket for the same source and group
- **THEN** show `周耗尽` with both the weekly full reset in tooltip and the weekly compact reset label in `ring_resets` when available

#### Scenario: Disabled without weekly exhaustion
- **WHEN** the weekly balance is positive or unknown
- **THEN** a disabled window shows `停用` with its own reset in tooltip and `ring_resets` if known

#### Scenario: Expired window
- **WHEN** a window is marked `expired`
- **THEN** show `过期` with empty `ring_resets` and include `· MM-DD HH:MM 重置` in its tooltip when `reset_time` is present

#### Scenario: Missing window
- **WHEN** an account with concrete windows lacks a period shown for other accounts
- **THEN** show `—` with a short missing-window tooltip

### Requirement: Sanitized account issue status
The quota pipeline SHALL classify upstream provider errors into closed non-PII `QuotaIssue` variants without persisting or serializing raw error text or account identifiers.

#### Scenario: Signed-out or revoked account
- **WHEN** an upstream card has empty `windows`, no `balance`, and an auth-related `error` (e.g. signed out, revoked, 401, token refresh failed)
- **THEN** record `issue: Some(QuotaIssue::AuthRequired)` without raw error text, render an amber `需重登` ring with tooltip `登录已失效，请重新登录` and empty compact reset, and show `需重登` in CLI/GUI `remaining()`

#### Scenario: Other upstream query error
- **WHEN** an upstream card has empty `windows`, no `balance`, and a non-auth `error`
- **THEN** record `issue: Some(QuotaIssue::Unavailable)` without raw error text, render an amber `异常` ring with tooltip `上游查询失败，请稍后刷新` and empty compact reset, and show `获取失败` in CLI/GUI `remaining()`

#### Scenario: Backward compatibility with cached snapshots
- **WHEN** loading an existing `YYYY-MM-DD.json` snapshot without an `issue` field
- **THEN** deserialize `issue` as `None` cleanly without error
