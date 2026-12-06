# TaiL (`tailctl`) 项目规约

## 1. 需求推进流程（OpenSpec + Wayfinder）

- 凡是**新需求或架构级改动**，必须按本仓库内置的 `.agents/skills/` 技能推进：
  - **OpenSpec**（`.agents/skills/openspec-*`）：使用 `openspec-propose` / `openspec-new-change` 建立变更提案、规范与任务清单，按 `openspec-apply-change` 落地，完成前用 `openspec-verify-change` 校验并按需归档。
  - **Wayfinder**（`.agents/skills/wayfinder`）：在跨模块探索、设计决策与代码导航阶段使用 Wayfinder 梳理边界与依赖，避免盲改。
- 仅纯格式修正、错别字或单行文档微调可跳过 OpenSpec 提案。

## 2. 测试先行（TDD）与防漂移验收

- **每次修改或新增功能必须测试先行**：
  1. 先写能稳定复现缺陷或覆盖新需求契约的失败测试（`cargo test` 或 `scripts/e2e.sh` 断言）；
  2. 再编写最小实现使测试通过；
  3. 禁止靠删减/放宽断言让测试通过。
- **GUI 与视觉改动防漂移**：
  - 必须覆盖文字栅格化（ASCII + 中文）、多视图像素墨量、HiDPI 分数缩放（`1.25x` / `2.0x`）、饼图缩略图输出与交互热区检查。
- **提交与发版前必跑**：
  - `just e2e`（`bash scripts/e2e.sh`）：涵盖 `cargo fmt --check`、`cargo test`、二进制动态库洁净检查（禁止引入 GTK/Qt/Vulkan/XKB/Fontconfig 等非便携 C 依赖）、CLI 契约、ActivityWatch 实测快照/饼图以及 `noctalia plugins lint`。

## 3. 代码与发布规范

- 保持零浏览器/零重型 C GUI 依赖的纯 Rust 原生 Wayland 架构，确保 GitHub Releases 单二进制可在 NixOS 与常规 Linux 间通过 `tailctl update` 直接运行。
- 提交信息使用中文 Conventional Commits（`feat` / `fix` / `chore` / `docs` / `test`）。
- 发版通过推送 `vX.Y.Z` tag 触发 `.github/workflows/release.yml`，发布后必须执行真实 `tailctl update` 与 `tailctl open` 端到端验收。
