## Why

用户希望 Voiceless 采用 TaiL 的真实窗口和浮层比例，并能选择更多配色。两端若分别维护数字和颜色就难以持续对齐。

## What Changes

- 将 TaiL 现有窗口、导航、控件与浮层几何值收进两仓共享的 Rust 模块，保持默认布局与配色。
- 参考 Tern 的主题风格增加四组深浅色板，接入 TaiL 原生和 Web 的配色选择与记忆。

## Capabilities

### New Capabilities
- `noctalia-layout`：共享窗口与浮层尺寸、多色板选择和默认外观回归保护。

### Modified Capabilities

无。

## Impact

影响 TaiL Wayland、Web、配置与测试。Voiceless 的应用接线和录音提示由其 align-tail-layout 变更覆盖。两仓保持独立构建。
