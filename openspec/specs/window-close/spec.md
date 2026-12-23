# window-close Specification

## Purpose
让用户在没有系统标题栏的桌面环境中也可以通过常用快捷键或可见控件关闭当前窗口，同时保留后台服务和已有数据。

## Requirements

### Requirement: Close the focused dashboard
The dashboard SHALL treat Ctrl+W and the close control like a system close request without stopping background services.

#### Scenario: Close by keyboard
- **WHEN** the user presses Ctrl+W outside shortcut recording
- **THEN** the current dashboard closes or hides according to tray policy

#### Scenario: Close by pointer
- **WHEN** the user clicks the close control
- **THEN** the same window closes or hides

#### Scenario: Ordinary typing
- **WHEN** the user presses W alone or Ctrl+Shift+W
- **THEN** the dashboard stays open
