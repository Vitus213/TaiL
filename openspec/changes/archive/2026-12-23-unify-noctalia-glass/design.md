# Design

## Context

Wayfinder 依赖图从两个原生入口出发。TaiL 的 Wayland 画布通过 tiny-skia 绘制七视图、日历和提示，网页独立输出。Voiceless 的 GPUI 主题驱动十四个页面及弹层，另有 Vite、Tauri 和 Eww 入口。

## Goals / Non-Goals

统一面板、交互与浮层状态，保留排版和操作所需的本地适配。终端保留 ANSI 语义，外部 Noctalia 插件仓库和桌面合成器配置不在改动范围。

## Decisions

- **共享边界**。在 TaiL 的 `src/noctalia.rs` 定义纯 Rust 明暗调色板、逻辑尺寸与表面组件。Voiceless 的 `voiceless-ui/src/noctalia.rs` 随源码分发相同副本。这样各应用可以离线独立构建，也避免让 TaiL 链接 GPUI。两仓同步时从 TaiL 执行 `bash scripts/check-noctalia.sh ../voiceless`。
- **玻璃层次**。以深色 `#131320` 和 `#c4b5fd` 或浅色 `#f4f3fb` 和 `#6346b4` 为基准。卡片、侧栏、行、悬停、选中、浮层和胶囊分别取填充、描边、亮边、柔影与半径。采用本地透明叠色，浮层保持较高不透明度，无需系统模糊支持。
- **入口覆盖**。TaiL 概览、应用、网页、Token、轨迹、管理、额度及详情、日期选择、加载和错误状态通过公共绘制层接入，网页通过样式变量接入。Voiceless 由同名提案负责。

## Risks / Trade-offs

副本可能漂移，跨仓检查逐字节比较 Rust 并核对网页与浮窗基础色。透明叠加可能降低可读性，测试检查文字对比度、缩放、像素与热区。
