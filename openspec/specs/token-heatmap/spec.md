# token-heatmap Specification

## Purpose
为 Token 页面提供可按日、周、月、年查询的历史摘要、热力图日桶和分项统计，同时保持单日 API 与状态栏的兼容性和低延迟。

## Requirements

### Requirement: Token history summary contract

The system SHALL expose a serialized history summary containing the selected date, range bounds, source availability, period token counters, active-day metrics, peak day, full Monday-first heatmap days, range trend buckets, capped model and agent breakdowns, and the selected day's 24 hourly counters.

#### Scenario: Range-specific trend
- **WHEN** a client requests `day`, `week`, `month`, or `year`
- **THEN** the summary returns respectively seven daily buckets, seven daily buckets, every day in the selected calendar month, or twelve monthly buckets whose totals equal the period total.

#### Scenario: Complete heatmap grid
- **WHEN** a history summary is built for any anchor date
- **THEN** `heatmap_days` contains every date in a Monday-through-Sunday aligned trailing 52–53 week grid, including zero-use dates.

### Requirement: Pure range aggregation

The system SHALL parse range names, compute deterministic date bounds, merge available sources additively, cap models at 20 and agents at 12 after descending token sort, and compute cache-hit ratio as cache-read tokens divided by input plus cache-read tokens.

#### Scenario: Mixed source merge
- **WHEN** Magpie and Agy both provide data for overlapping dates
- **THEN** requests, token counters, hourly counters, daily totals, models, agents, active days, average, and peak metrics are the additive combined values.

#### Scenario: Backward-compatible daily data
- **WHEN** old `TokenDayUsage` JSON omits the added token-counter fields
- **THEN** deserialization succeeds and each omitted field is zero.

### Requirement: Heat level scaling

The system SHALL map zero-token days to level 0, use max-relative thresholds for at most four nonzero days, and use p25, p50, and p75 thresholds for larger nonzero populations.

#### Scenario: Sparse and spiky data
- **WHEN** a sparse or spike-heavy set of nonzero totals is scaled
- **THEN** levels are deterministic and preserve levels 1 through 4 where the quantile distribution permits them.

### Requirement: Isolated incremental collectors

The system SHALL maintain Magpie and Agy history state in separate caches from the existing `/api/bar` caches. Magpie SHALL process only complete appended lines, retain a cursor at the last complete newline, reset on truncation, and atomically persist a `0600` cache. Agy SHALL reparse only transcript files whose size or modification time changed, prune deleted files, and persist only hashed relative-path keys plus token aggregates.

#### Scenario: Partial append and rotation
- **WHEN** a Magpie file receives an unterminated line or is truncated
- **THEN** the partial line remains for a later refresh, and truncation causes a full reset scan from offset zero.

#### Scenario: Agy privacy and reuse
- **WHEN** an unchanged transcript is rescanned
- **THEN** its cached aggregate is reused, deleted files disappear, and the persisted JSON contains no UUID, absolute path, prompt, or transcript text.

### Requirement: History HTTP endpoint and theme variables

The system SHALL provide `GET /api/tokens/history` with optional `date`, `range`, and `refresh` query parameters. Missing or invalid date/range values SHALL use local today and `day`. The response SHALL be JSON matching the history summary contract. Generated theme CSS SHALL expose `--heat-0`, `--heat-1`, `--heat-2`, `--heat-3`, and `--heat-4`.

#### Scenario: Default request
- **WHEN** a client requests `/api/tokens/history`
- **THEN** the service uses local today, `day`, and a non-forced refresh.
