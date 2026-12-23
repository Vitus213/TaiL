# quota-preview Specification

## Purpose
为 `tailctl quota` 提供纯本地离线、支持跨午夜回退与实时过期判定的快速缓存读取能力（`--cached`），支持桌面预览与 CLI 在零网络阻塞下毫秒级呈现最近可用额度快照。

## Requirements

### Requirement: Latest local quota history lookup with cross-midnight fallback
The local quota store SHALL provide `latest_history(source, on_or_before)` that loads `{on_or_before}.json` directly when present and otherwise falls back to the newest valid `YYYY-MM-DD.json` snapshot on or before `on_or_before`.

#### Scenario: Fast path exact date hit
- **WHEN** `{on_or_before}.json` exists and contains valid `QuotaDay` JSON
- **THEN** `latest_history` returns `Ok(Some(day))` for `on_or_before` directly

#### Scenario: Cross-midnight fallback to previous day
- **WHEN** `{on_or_before}.json` does not exist, and an earlier snapshot such as `{on_or_before - 1}.json` exists
- **THEN** `latest_history` returns `Ok(Some(day))` from the newest valid file with `date <= on_or_before`

#### Scenario: Future dates and non-date files are ignored
- **WHEN** the source directory contains future-dated files (`date > on_or_before`) and non-date files (e.g. `.reset-*`, `notes.json`, `bad.tmp.1`)
- **THEN** `latest_history` ignores them and only considers valid `YYYY-MM-DD.json` files with `date <= on_or_before`

#### Scenario: Missing directory or no eligible snapshot
- **WHEN** the source directory does not exist or contains no valid snapshot on or before `on_or_before`
- **THEN** `latest_history` returns `Ok(None)` without error

### Requirement: Pure-local cached quota service query
`DashboardService::quota(QuotaRequest::Cached(date))` SHALL read only local disk snapshots without invoking `agy`, SSH, HTTP, or writing to disk, while preserving cross-midnight fallbacks and normalizing expired windows against `Local::now()`.

#### Scenario: Offline cross-midnight fallback with expiry normalization
- **WHEN** `QuotaRequest::Cached(today)` runs with `PATH=""` and only yesterday's Antigravity and/or Magpie snapshots on disk, including a window whose `reset_time <= Local::now()` and a window whose `reset_time > Local::now()`
- **THEN** it succeeds without spawning subprocesses or network calls, retains yesterday's snapshot without rejecting `observed_at.date_naive() != today`, marks the past window `expired = true` with `remaining_fraction = None` and `remaining_amount = None`, and leaves the future window active

#### Scenario: Empty cache error
- **WHEN** `QuotaRequest::Cached(date)` finds neither an Antigravity nor a Magpie local snapshot
- **THEN** it returns an error containing `"暂无本地额度缓存"`

### Requirement: CLI `--cached` mode for `tailctl quota`
`tailctl quota --cached` SHALL map to `QuotaRequest::Cached(today())`, reject conflicting mode flags, and support `--rings <dir>` and `--json`.

#### Scenario: Mode flag mutual exclusion
- **WHEN** `--cached` is combined with `--date`, `--passive`, `--refresh-codex`, `--statusline`, or `--confirm`
- **THEN** argument parsing returns an error

#### Scenario: Offline rings preview output
- **WHEN** `tailctl quota --cached --rings <dir>` runs offline against cached snapshots (including yesterday fallback)
- **THEN** it writes `tail-quota-*.png` files into `<dir>` and outputs valid JSON containing `ring_tips` and `ring_resets`
