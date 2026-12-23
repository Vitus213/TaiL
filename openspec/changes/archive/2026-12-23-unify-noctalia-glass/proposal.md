# Proposal

## Why

TaiL 和 Voiceless 各自维护颜色与控件，切换应用、浏览子页或打开浮层时视觉层次不一致。两者都有原生 Rust 界面，可以共享设计规则。

## What Changes

- 共享 Noctalia 风格的明暗主题、尺寸和玻璃表面状态，统一导航、卡片、控件与浮层。
- 适配 TaiL 原生和网页视图，协同 Voiceless 的 GPUI、控制台、桌面外壳和录音浮窗。提供跨仓一致性检查。

## Capabilities

### New Capabilities

- `noctalia-surfaces` 定义跨界面的视觉层级、可读性和状态反馈。

### Modified Capabilities

无。

## Impact

影响界面渲染及视觉测试。保留原有数据接口、独立构建和 Wayland 单二进制。Voiceless 由其同名变更跟踪。
