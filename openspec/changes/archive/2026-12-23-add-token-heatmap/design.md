# Design

## Context

The existing TokenSummary and collectors support one selected day plus a fixed seven-day preview. Magpie also has a latency-sensitive single-day disk and in-memory cache used by `/api/bar`. Agy scans local transcript files and currently keeps only single-day memory summaries.

## Goals / Non-Goals

**Goals:**

- Establish one domain representation for daily rollups, ranges, heatmap grids, trends, and period breakdowns.
- Make historical refresh incremental and restart-safe without coupling it to the bar fast path.
- Keep all cache writes atomic and private to the configured local cache directory.
- Expose one service method and one HTTP route for Pass 1 consumers.

**Non-Goals:**

- Native Wayland rendering, Web HTML layout, screenshots, and E2E script changes.
- New dependencies, remote database storage, or changes to existing `/api/bar` behavior.

## Decisions

1. `Year` uses the first day of the month eleven months before the anchor through the anchor date. Its twelve monthly trend buckets therefore partition exactly the period total, including a partial current month when the anchor is mid-month.
2. `heatmap_days` always uses a 53-week Monday-first grid ending on the Sunday of the anchor week. This gives a stable 371-cell display and includes every calendar day needed by monthly views.
3. `StoredDayBucket` is the shared persisted rollup. It contains daily counters, hourly counters, model rows, and agent rows. Domain builders derive all range summaries from these buckets so Magpie and Agy have identical aggregation semantics.
4. Magpie refreshes by byte cursor. Only newline-terminated records advance the cursor. A shrink resets the stored map and scans complete lines from zero.
5. Agy refreshes by hashed relative transcript key and `(mtime_secs, len)`. Cached values never contain filesystem paths, conversation identifiers, or transcript text.
6. `DashboardService::load_token_history` runs both collectors under `std::thread::scope`, then delegates additive combination to the domain layer.

## Risks / Trade-offs

- A 53-week grid is slightly wider than a strict trailing 365-day window, but gives stable Monday–Sunday columns and supports both heatmap and month selection without another query.
- Remote Magpie parsing depends on the existing Python 3 runtime. Local tests use the same cursor semantics through a Rust file helper.
- Agy cache keys are intentionally one-way hashes. They prevent cache PII while making manual cache inspection and migration less transparent.
