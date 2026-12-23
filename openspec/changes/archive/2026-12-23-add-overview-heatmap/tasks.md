# Tasks

## Backend / API

- [x] 1.1 Add overview heat modes, ranges, daily cells, summary aggregation, 371-day chronological grid, and quantile helpers.
- [x] 1.2 Add isolated AW daily history cache with instance hash, bucket-created clamping, batched backfill, atomic 0600 persistence, live today, offline fallback, and 60-second TTL.
- [x] 1.3 Add parallel service loading and source-aware AW/Token merge.
- [x] 1.4 Add `/api/overview/heatmap` query handling and goal configuration.
- [x] 1.5 Export `--token-heat-0` through `--token-heat-4` and Lagoon contrast behavior.
- [x] 1.6 Add backend regression tests for cache permissions, atomic persistence, route CSS schema, theme contrast, and aggregation edge cases.

## Native Wayland UI

- [x] 2.1 Add Overview dual-dimension state, metric/range pills, and hit actions.
- [x] 2.2 Render the 53-week diagonal split grid and monthly calendar using the shared heat levels and ramps.
- [x] 2.3 Add HiDPI visual tests and preview PNG generation for the three required sizes.

## Web UI / E2E / Docs

- [x] 3.1 Upgrade the Overview Web card to the dual-dimension layout and CSS ramp usage.
- [x] 3.2 Add responsive range/mode interaction and heatmap selection.
- [x] 3.3 Extend E2E assertions and run the full acceptance workflow.
- [x] 3.4 Update user-facing documentation and release notes in the Web/E2E pass.
