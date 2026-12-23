# data-archive Specification

## Purpose
提供隐私受控、幂等、可跨主机合并的 TaiL 每日数据归档，并以归档补齐 token history 与 overview heatmap 缺失的历史日期。

## Requirements

### Requirement: Daily archive schema

The system SHALL write schema version 1 daily host and shared Magpie JSON under the documented `daily/` layout, including screen totals, deterministic Top-K app/domain/model/agent data, exact other remainders, hourly arrays, finalized state, and sanitized quota windows.

#### Scenario: Daily files per run

- **WHEN** `tailctl archive` runs for a date
- **THEN** the host day is written to `daily/hosts/<host>/<YYYY>/<date>.json` and the shared Magpie day to `daily/shared/magpie/<YYYY>/<date>.json`
- **AND** `schema.json` at the archive root records `schema_version` 1, the Top-K limits, and the known hosts.

#### Scenario: Deterministic Top-K with exact remainder

- **WHEN** an app, domain, model, or agent list exceeds its Top-K limit
- **THEN** the retained entries are sorted by seconds or tokens descending and name ascending
- **AND** the `other` remainder equals the exact sum of every dropped entry.

#### Scenario: Domain folding

- **WHEN** a domain is listed in the ignore-domain configuration by exact value or subdomain suffix
- **THEN** its seconds are folded into `other` instead of appearing as a named domain.

### Requirement: Privacy and deterministic persistence

The system SHALL remove window titles, prompts, paths, URL schemes, paths, queries, userinfo, emails, and raw quota errors from archive and rollup output. JSON and Markdown output SHALL be deterministic. Unchanged byte content SHALL not be rewritten. Writes SHALL be atomic.

#### Scenario: URL and label sanitization

- **WHEN** raw usage contains a URL with scheme, userinfo, path, or query, or a label containing an email
- **THEN** the archive stores only the lowercase host or the cleaned label
- **AND** no title, prompt, path, scheme, query, userinfo, or email text appears in the generated JSON or Markdown.

#### Scenario: Quota errors

- **WHEN** a live quota window carries a raw provider error
- **THEN** the archive keeps only static source/group/window, numeric state, and a controlled issue label.

#### Scenario: Unchanged content is preserved

- **WHEN** a regenerated file is byte-identical to the file on disk
- **THEN** the file is not rewritten.

#### Scenario: Atomic replace

- **WHEN** a file's content changes
- **THEN** it is written to a temporary file in the same directory and renamed over the target.

#### Scenario: Finalized days stay final

- **WHEN** archiving a past date finds an existing daily file
- **THEN** its finalized state is kept and today's live snapshot is not copied into the past.

### Requirement: Rollups

Every archive run SHALL rebuild monthly and annual JSON rollups and annual Markdown from all daily files. Rollups SHALL include totals, active/goal/synergy days, monthly deltas, hourly profiles, screen/offscreen token split, exact percentages, host breakdown, weekday/weekend comparison, busiest days, quota exhaustion counts, and deterministic tables.

#### Scenario: Rebuild from all daily files

- **WHEN** an archive run finishes writing daily files
- **THEN** monthly and annual JSON rollups and the annual Markdown report are rebuilt from every daily file under the archive root
- **AND** `rollups_updated` lists the files whose content changed.

#### Scenario: Deleted day disappears

- **WHEN** a daily file is removed before the next run
- **THEN** the rebuilt rollups no longer count that day.

#### Scenario: Multi-host breakdown

- **WHEN** daily files from several hosts fall in the same month
- **THEN** the monthly rollup reports a per-host breakdown
- **AND** every percentage uses the full monthly or annual denominator.

### Requirement: History fallback

Token history and overview heatmap SHALL merge archive data for missing past dates. Local live data remains authoritative for existing local dates and today. Additional host archives may contribute screen and token data. `/api/bar` SHALL not read archives.

#### Scenario: Archive fills missing token dates

- **WHEN** `TAILCTL_ARCHIVE_DIR` points to an existing archive root and live token history lacks a past date that the archive has
- **THEN** the token history summary includes that date from the archive
- **AND** dates present locally keep their live values.

#### Scenario: Other hosts add screen time

- **WHEN** the archive root holds daily files from other hosts
- **THEN** the overview heatmap adds their active seconds to those dates
- **AND** this host's archived days are skipped for dates that local live data already covers.

#### Scenario: Fast path stays clean

- **WHEN** `/api/bar` is requested
- **THEN** no archive file is read.

### Requirement: CLI

`tailctl archive` SHALL support `--dir`, `--date`, `--days`, `--backfill-days`, `--commit`, `--push`, and `--json`. The command SHALL report dates, writes, rollup updates, commit, and push status, and SHALL clamp backfill to the earliest real source date.

#### Scenario: Archive directory resolution

- **WHEN** `--dir` is given
- **THEN** it is used as the archive root
- **WHEN** it is omitted and `TAILCTL_ARCHIVE_DIR` is non-empty
- **THEN** that path is used even if it does not exist yet
- **WHEN** neither is set
- **THEN** `$HOME/work/VitusData/tail` is used.

#### Scenario: Backfill clamps to earliest data

- **WHEN** `--backfill-days N` reaches back before the earliest real source date
- **THEN** the run starts at the earliest source date instead.

#### Scenario: Run report

- **WHEN** the run completes
- **THEN** the report lists archived dates, files written, rollups updated, and commit and push status
- **AND** `--json` emits the same summary as JSON.

#### Scenario: Optional commit and push

- **WHEN** `--commit` is passed and the archive tree has changes
- **THEN** only the archive root is added and committed with message `chore(tail): archive <date>`
- **WHEN** nothing changed, no commit is created
- **WHEN** `--push` is passed and the branch has an upstream
- **THEN** the root is pulled with rebase and autostash before pushing.
