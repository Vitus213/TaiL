## Backend

- [x] Add deterministic archive schema, privacy sanitization, Top-K folding, atomic idempotent writes.
- [x] Add monthly/yearly rollups and Markdown report generation.
- [x] Add archive-backed service fallback for token history and overview heatmap.

## CLI

- [x] Add `tailctl archive` parsing, collection, backfill clamping, and JSON summary.
- [x] Add optional git commit and upstream-aware push behavior.

## Verification

- [x] Add regression tests for Top-K sums, domain sanitization, privacy, idempotency, rollups, fallback, date clamping, CLI parsing, and git idempotency.
- [x] Run `cargo fmt --check`, `cargo test`, and ownership checks.

## Integration

- [x] Add `services.tailctl.archive` Home Manager options and the `tailctl-archive` oneshot service and timer in `nix/module.nix`.

## End-to-End

- [x] Add an offline deterministic `scripts/e2e.sh` section with mock ActivityWatch and Magpie covering archive layout, rollups, zero PII, idempotent second run, and archive-backed `/api/overview/heatmap`.
- [x] Run `cargo build --release --locked`, `bash scripts/e2e.sh`, and `tailctl --help` from `~/.local/bin/tailctl`.

## Documentation

- [x] Document `tailctl archive`, the `VitusData` layout, `TAILCTL_ARCHIVE_DIR`, `TAILCTL_ARCHIVE_IGNORE_DOMAINS`, and the Home Manager archive timer in `README.md`.
