## Why

应用布局和配色需要在运行时验证。每次手动启动隔离桌面、切换页面和核对截图很容易漏测，也缺少可复查的失败记录。

## What Changes

- 提供 `just visual-check`，自动启动隔离的 TaiL 原生和 Web 应用、交互、截图并做可失败的断言。
- 提供可选 `just visual-check-all` 汇总 TaiL 与 Voiceless 实际运行结果，保留截图、日志与分项报告。

## Capabilities

### New Capabilities
- `visual-acceptance`：隔离执行、当次截图验收、报告和失败传播。

### Modified Capabilities

无。

## Impact

仅影响开发验收工具、文档和测试。真实运行使用开发机上的隔离显示环境和浏览器，发行二进制不增加依赖。
