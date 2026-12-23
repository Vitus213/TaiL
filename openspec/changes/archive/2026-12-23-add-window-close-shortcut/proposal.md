## Why
桌面窗口缺少常用的 Ctrl+W 关闭方式。

## What Changes
TaiL Wayland 看板沿用左下角 × 和合成器的关闭路径。按物理键码跟踪左右修饰键，焦点变化时同步状态，避免引入 XKB 动态库。

## Capabilities
### New Capabilities
- `window-close` 支持键盘与鼠标关闭窗口。

## Impact
仅影响桌面窗口，后台服务保持运行。
