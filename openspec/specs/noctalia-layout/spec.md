# noctalia-layout Specification

## Purpose
固定 TaiL 已有的真实窗口、导航与日历浮层尺寸，让独立构建的桌面客户端可复用同一布局与配色，并保证默认体验和浅深主题的可读性。

## Requirements

### Requirement: Shared desktop geometry
TaiL SHALL use shared logical dimensions and preserve compositor resizing.

#### Scenario: Desktop and compact windows
- **WHEN** the application opens
- **THEN** it requests 1220×800 with minimum 860×560, a 72-wide rail, 58×56 items, 56-high title area and content origin (100,72)

#### Scenario: Calendar
- **WHEN** the date control is activated
- **THEN** the 336×360 panel opens centered 10 below the control with 14×12 padding

### Requirement: Selectable schemes
TaiL SHALL offer five named schemes in light and dark variants with readable text.

#### Scenario: Selection and restart
- **WHEN** a user chooses a scheme in native or Web UI and returns
- **THEN** the chosen palette is remembered and an unknown scheme falls back to the original default

#### Scenario: Glass legibility
- **WHEN** a scheme is applied
- **THEN** primary, secondary, muted and accent text maintain at least 4.5 to 1 contrast against each standard surface over the base
