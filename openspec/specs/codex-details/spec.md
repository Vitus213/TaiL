# codex-details Specification

## Purpose
Ensure Codex quota detail views fetch fresh reset-card inventory on entry and after confirmation, preserve sibling providers, and clearly distinguish cached fallback states from live data.

## Requirements

### Requirement: Current Codex details
The panel SHALL request fresh Codex data on detail entry, Codex click and after reset, preserve other providers, label fallback data and keep receipts separate from inventory.
#### Scenario: Open while loading
- **WHEN** an ordinary query is pending on entry
- **THEN** a forced read follows and replaces old Codex data
#### Scenario: Confirmed use
- **WHEN** a reset succeeds
- **THEN** briefly show a separate receipt, refresh without resubmission and hide expiry for zero or missing count, distinguishing zero from unknown
#### Scenario: Failure
- **WHEN** a forced read fails
- **THEN** mark cached data and disable reset
