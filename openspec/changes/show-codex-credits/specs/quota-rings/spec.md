# Spec Delta

## Purpose

区分 Codex 套餐剩余量和额外额度的可用性。

## ADDED Requirements

### Requirement: Codex credits after included quota exhaustion
TaiL SHALL preserve explicit credit availability per Codex window across gateway queries, manual refresh and cached previews without changing the measured remaining fraction.

#### Scenario: Credits available at zero
- **WHEN** an active Codex window has exactly zero remaining and `credits: true`
- **THEN** the ring shows `Credits`, the tooltip explains exhaustion and credit availability, and details retain the percentage and reset time without claiming a charge or a credit amount

#### Scenario: Missing or inapplicable credits
- **WHEN** the flag is absent or false, the balance is positive or unknown, or the window is expired, disabled or in error
- **THEN** the existing percentage or status takes precedence and no credit availability is inferred from another window or `holdsWhy`

#### Scenario: Remote refresh uses the user installation
- **WHEN** both a user-installed Magpie and an older system binary are available on the remote host
- **THEN** manual quota refresh prefers the user installation and preserves its per-window flag
