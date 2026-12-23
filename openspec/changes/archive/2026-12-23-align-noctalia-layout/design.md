# Design

## Context

Wayfinder 路径为 noctalia → theme → views → calendar，窗口初值由 ui 传入 Wayland，最小值通过 xdg_toplevel 声明。Voiceless GPUI 读取同一模块的本地副本。Tern 本机配置给出的灵感来自 anthracite 和 light-cyberpunk。

## Goals / Non-Goals

保留默认几何、配色和合成器调整能力，允许用户主动更换配色。无需 Tern 运行时，也不引入动态依赖。

## Decisions

共享逻辑像素常量，窗口边界转换为整数。原生保留紧凑步长，浮层锚定触发器。共享 default、anthracite、cyberpunk、lagoon、amber 五个 ID，每个可选深浅。采用自设计色板，沿用原始语义色角色。由应用各自管理偏好，缺失时回退。Web 使用同源色值。

## Risks / Trade-offs

两仓独立构建需要检查副本一致性。透明叠层可能降低可读性，测试覆盖各面板合成后的文字对比度。新增配色入口的可见变化应与布局重构分开验收。
