# overview-heatmap Specification

## Purpose
为 TaiL Overview 提供屏幕时长与 Token 使用的双维日热力图摘要、独立 AW 历史缓存和稳定的 HTTP 数据协议。

## Requirements

### Requirement: Overview heatmap summary

The system SHALL serialize `OverviewHeatmapSummary` with anchor date, range, exact range bounds, a 371-day Monday-first ascending grid, screen aggregates, token aggregates, synergy days, peak dates, source, and availability.

#### Scenario: Chronological grid

- **WHEN** a client loads any anchor date
- **THEN** `days` contains 371 dates from the oldest Monday through the anchor week's Sunday in strictly ascending order.

#### Scenario: Range aggregation

- **WHEN** range is `year`
- **THEN** aggregates cover the grid through `min(range_end, today)`.
- **WHEN** range is `month`
- **THEN** aggregates cover the calendar month containing the anchor date.

### Requirement: ActivityWatch daily cache

The system SHALL persist only date-to-active-seconds data under an AW-instance-specific `aw-history-<hash16>.json` path, use atomic writes and Unix 0600 permissions, clamp backfill to bucket creation, batch missing past days, compute today live, and retain cached values during AW outages.

#### Scenario: Instance-specific cache file

- **WHEN** the AW URL, window bucket, or AFK bucket differs from another instance
- **THEN** history is stored under a different `aw-history-<hash16>.json` name containing only date-to-active-seconds pairs.

#### Scenario: Atomic private write

- **WHEN** the cache is saved
- **THEN** it is written to a temporary file, renamed into place, and has Unix 0600 permissions.

#### Scenario: Batched backfill

- **WHEN** past dates are missing from the cache on or after the bucket `created` date
- **THEN** they are fetched in one AW query carrying multiple timeperiods.

#### Scenario: Creation clamp, live today, zero future

- **WHEN** the requested grid starts before the bucket `created` date
- **THEN** earlier dates are not requested
- **AND** today is always computed live while future dates stay 0.

#### Scenario: AW outage keeps cache

- **WHEN** ActivityWatch is unreachable
- **THEN** previously cached dates are retained unchanged and still served.

### Requirement: Service merge

The system SHALL load AW history and Token Year history in parallel, merge them by date, set source to `activitywatch+tokens`, `activitywatch`, `tokens`, or `none`, and set `available` when either source is usable.

#### Scenario: Both sources usable

- **WHEN** AW history and Token Year history both load
- **THEN** they are merged by date with source `activitywatch+tokens` and `available` true.

#### Scenario: Single source

- **WHEN** only AW history loads
- **THEN** source is `activitywatch` with `available` true
- **WHEN** only Token Year history loads
- **THEN** source is `tokens` with `available` true.

#### Scenario: No source

- **WHEN** neither source is usable
- **THEN** source is `none` and `available` is false.

#### Scenario: Parallel loading

- **WHEN** the heatmap is requested
- **THEN** AW history and Token Year history are requested concurrently rather than sequentially.

### Requirement: Theme and HTTP contract

The system SHALL export `--token-heat-0` through `--token-heat-4` and serve `GET /api/overview/heatmap?date=YYYY-MM-DD&range=year|month&refresh=0|1` as JSON matching `OverviewHeatmapSummary`. Lagoon Token colors SHALL use emerald to contrast its cyan accent.

#### Scenario: Theme variables

- **WHEN** theme CSS is generated for any theme
- **THEN** `--token-heat-0` through `--token-heat-4` are exported as a five-step ramp
- **WHEN** the theme is Lagoon
- **THEN** the Token levels use emerald instead of its cyan accent.

#### Scenario: Heatmap endpoint

- **WHEN** `GET /api/overview/heatmap?date=YYYY-MM-DD&range=year|month&refresh=0|1` is requested
- **THEN** the response is JSON matching `OverviewHeatmapSummary`
- **AND** `refresh=1` bypasses the cached history.

#### Scenario: Bar fast path untouched

- **WHEN** the heatmap is loaded
- **THEN** `/api/bar` shares no state with the AW history cache and its latency is unaffected.
