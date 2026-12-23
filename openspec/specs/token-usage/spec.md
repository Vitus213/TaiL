# token-usage Specification

## Purpose
Collect local native Antigravity CLI (`agy`) token usage without external dependencies or PII leakage and merge multi-source token summaries (Magpie + `agy`) into a unified `TokenSummary`.

## Requirements

### Requirement: Local Antigravity CLI token collection
`AgyTokenClient` SHALL scan `<brain_dir>/*/.system_generated/logs/transcript.jsonl` in pure Rust without external C libraries or network calls, aggregate local-timezone native Antigravity token usage over `[date - 6 days ..= date]`, and return a `TokenSummary` with `source = "agy"`, `provider = "antigravity"`, `agent = "agy"`, and `cache_write_tokens = 0`.

#### Scenario: Multi-conversation parent and subagent aggregation
- **WHEN** `<brain_dir>` contains multiple conversation directories (parent and subagent workers) plus `transcript_full.jsonl` and `logs/chunks/`
- **THEN** only `*/.system_generated/logs/transcript.jsonl` files are counted, all disjoint turns across conversations are summed once, and duplicate files are ignored

#### Scenario: BYOK model exclusion and CHECKPOINT inheritance
- **WHEN** a transcript contains native `PLANNER_RESPONSE` turns (no `'/'` in `model`) followed by a `CHECKPOINT` without `model`, as well as BYOK `PLANNER_RESPONSE` turns (containing `'/'` such as `codex/gpt-6.3-astra` or `auto/glm-5.4`, with or without token fields) followed by a `CHECKPOINT` without `model`
- **THEN** native turns and their following `CHECKPOINT` are counted under the native model, while BYOK turns, checkpoints inheriting a BYOK model, and records with missing/empty effective `model` are skipped

#### Scenario: Concurrent write resilience and aborted turns
- **WHEN** a transcript contains a truncated/invalid trailing JSON line, invalid UTF-8 bytes, or an aborted `PLANNER_RESPONSE` lacking token fields
- **THEN** malformed lines and tokenless turns are skipped gracefully without failing the scan, while valid lines in the same file are counted accurately

#### Scenario: Local timezone bucketing and 7-day rollup
- **WHEN** token-bearing records have RFC3339 timestamps spanning UTC midnight and multiple days
- **THEN** each record is converted to the local timezone to populate `recent_days` in ascending order across all 7 dates `[date - 6 days ..= date]`, and records on `date` populate scalar totals (`total_tokens = input + output + cache_read`), `hourly_tokens[0..24]`, `models` (top 20), `agents`, and `cache_hit_ratio()`

#### Scenario: Environment configuration, disable, and missing directory
- **WHEN** `TAILCTL_AGY_DISABLE` is `1`/`true`/`yes` (case-insensitive) or `with_dir(None)` is used
- **THEN** `summary` returns `available = false`, `source = "agy"`, and `error = Some("已禁用")`
- **WHEN** the resolved `brain_dir` does not exist
- **THEN** `summary` returns `available = false`, `source = "agy"`, and `error = Some("未找到 agy 数据")`
- **WHEN** `TAILCTL_AGY_DIR` is set
- **THEN** `<dir>/brain` is used if that subdirectory exists, otherwise `<dir>` is used directly

#### Scenario: In-memory TTL caching and zero PII
- **WHEN** `summary(date, false)` is called repeatedly within 20 seconds and then `summary(date, true)` is called after new turns are written
- **THEN** the non-forced call serves the cached summary, the forced call rescans and returns updated totals, and neither `TokenSummary` nor error messages contain conversation UUIDs, filesystem paths, or prompt text

### Requirement: Multi-source token summary merging
`TokenSummary::merge` and `DashboardService` SHALL collect Magpie and Antigravity CLI token summaries independently and merge available sources into a unified `TokenSummary`.

#### Scenario: Both sources available
- **WHEN** both Magpie and `agy` return `available = true`
- **THEN** `TokenSummary::merge` sums scalar totals, `hourly_tokens`, `models` by `(model, provider)` (capped at 20), `agents` by `agent` (capped at 12), and 7-day `recent_days`, joining available source labels with `" + "`

#### Scenario: Partial or total unavailability
- **WHEN** only one source is available
- **THEN** the merged summary stays `available = true` using the available source's label and totals
- **WHEN** all sources are unavailable
- **THEN** the merged summary returns `available = false` with combined source labels and errors
