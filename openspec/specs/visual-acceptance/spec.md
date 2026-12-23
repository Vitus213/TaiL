# visual-acceptance Specification

## Purpose
把运行真实应用、交互截图和判定结果整合为可重复的开发命令，在隔离环境获取当次证据，保留失败原因和可浏览报告，支持跨仓共同验收。

## Requirements

### Requirement: Capture isolated applications
The visual check SHALL exercise actual TaiL native and Web applications without capturing personal desktops, data or live audio.

#### Scenario: Interactive capture
- **WHEN** `just visual-check` runs
- **THEN** fresh PNGs and checks cover populated windows, compact layout, anchored overlays, palette changes and interaction

### Requirement: Evidence and failure propagation
The command SHALL produce a readable local report and reject incomplete evidence.

#### Scenario: Failure
- **WHEN** a dependency, assertion, required screenshot or child command fails
- **THEN** the command returns nonzero and retains available diagnostic output without reusing a previous run

#### Scenario: Two repositories
- **WHEN** `just visual-check-all` runs
- **THEN** both repositories are attempted and the summary links to both sets of results, succeeding only if both succeed with current screenshots
