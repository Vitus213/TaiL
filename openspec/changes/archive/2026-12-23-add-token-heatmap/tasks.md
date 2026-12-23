# Tasks

## Backend/API

- [x] 1.1 Add TokenRange, StoredDayBucket, TokenHistorySummary, shared rollup construction, range bounds, merge, cache ratio, and heat-level quantiles.
- [x] 1.2 Add isolated incremental Magpie history cursor, partial-line handling, truncate reset, hourly pruning, atomic `0600` persistence, and tests.
- [x] 1.3 Add isolated Agy transcript mtime/length cache, BYOK filtering, CHECKPOINT inheritance, hashed keys, privacy checks, and tests.
- [x] 1.4 Add parallel service history loading and `/api/tokens/history` query handling.
- [x] 1.5 Export `--heat-0` through `--heat-4` in generated theme CSS and cover the route/CSS contract.

## Native Wayland UI

- [x] 2.1 Add Token range state and range switcher.
- [x] 2.2 Add full-width heatmap, monthly calendar, overview, trend, hourly, model, and agent layout.
- [x] 2.3 Add selected-day interactions, hover tooltips, scroll exclusion, and HiDPI visual tests.

## Web UI / E2E

- [x] 3.1 Upgrade the Tokens tab to the Neon three-band layout.
- [x] 3.2 Add range switching, heatmap selection, theme ramp usage, and responsive styling.
- [x] 3.3 Extend E2E assertions and run the full web/native acceptance suite.
