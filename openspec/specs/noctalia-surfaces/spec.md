# noctalia-surfaces Specification

## Purpose
让用户在 TaiL 和 Voiceless 的原生与网页界面中，沿用一致的视觉线索识别主要操作、内容分组和浮层，同时保持正文、图表和交互区域清晰可辨。

## Requirements

### Requirement: Shared visual hierarchy

The applications SHALL present consistent Noctalia surface roles across pages, subpages and overlays while remaining independently buildable.

#### Scenario: Switch applications
- **WHEN** 用户在深色模式切换应用或进入详情
- **THEN** 夜蓝紫底色、淡紫强调色、圆角面板和选中状态保持一致，浮层与下方内容可区分

#### Scenario: Alternate renderers
- **WHEN** 打开网页、桌面外壳或录音浮窗
- **THEN** 主题沿用相同背景和强调色，保留录音、错误等状态提示

### Requirement: Legibility and interaction

TaiL SHALL preserve text, chart rendering and hit targets when applying translucent material.

#### Scenario: Fractional and integer scaling
- **WHEN** 以 1.25 倍和 2 倍绘制原生界面
- **THEN** 中英文可见，各视图有可辨内容，缩略图显示扇区，导航与日期操作热区有效
