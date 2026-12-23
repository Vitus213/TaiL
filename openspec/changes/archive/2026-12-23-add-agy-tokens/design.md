## Context
- `agy` 将每个会话（含顶层会话与子 Agent / swarm worker 会话）的轮次日志落盘至 `~/.gemini/antigravity-cli/brain/<uuid>/.system_generated/logs/transcript.jsonl`；父子会话严格互斥，扫描全部 `brain/*/transcript.jsonl` 即可完整覆盖且不会重复统计。
- `transcript_full.jsonl` 与 `logs/chunks/` 为重复副本，SQLite 会话库体量过大且会引入 `libsqlite3` 非便携 C 依赖，因此仅读取 `transcript.jsonl`。
- `agy` 历史会话中存在通过 Magpie 路由的 BYOK 模型（如 `codex/gpt-6.3-astra`、`auto/glm-5.4`、`glm/glm-5.4`，均带 `/`），原生模型（如 `gemini-4-neon-high`、`claude-opus-5-5-high`）不含 `/`。
- `transcript.jsonl` 中的 `input_tokens` 已验证为未命中缓存的输入 Token，`output_tokens` 已包含思考 Token，与 TaiL `TokenSummary::cache_hit_ratio()` 公式完全一致。

## Goals / Non-Goals
- 目标：
  - 零外部依赖、零网络调用、冷扫描 ~10–25ms、热缓存亚毫秒级，满足 Noctalia 轮询与 GUI 实时刷新延迟预算。
  - 严格防止 BYOK 模型在 Magpie 与 `agy` 双边重复计数。
  - 并发安全：容忍 `agy` 正在追加写入导致的尾部截断/畸形 JSON 行或无效 UTF-8 字节。
  - 零 PII：不在 `TokenSummary`、缓存或错误文案中泄露会话 UUID、文件路径或对话正文。
- 非目标：
  - 不通过 `agy usage --json` 采集 Token（该命令仅提供远程额度比例且耗时过长）。
  - 不读取 `conversations/*.db` 或解析未公开 protobuf 结构。
  - 不改变 `BarSummary` 或 Noctalia 插件接口字段。

## Decisions
1. **文件过滤与扫描策略**：仅扫描 `<brain_dir>/*/.system_generated/logs/transcript.jsonl`，以 `(date - 7 days)` 本地零点作为 `mtime` 剪枝阈值（较 7 天窗口 `[date - 6 days ..= date]` 多留 1 天安全余量）。使用 `BufReader` 按字节行流式读取，预过滤含 `"PLANNER_RESPONSE"` 或 `"CHECKPOINT"` 的行，并仅反序列化所需标量字段以跳过大体积正文。
2. **模型继承与 BYOK 去重**：单文件内维护 `last_model`。遇到 `PLANNER_RESPONSE` 时即刻更新 `last_model`（即便该行因中止/报错缺少 token 字段）；遇到 `CHECKPOINT` 且未携带 `model` 时继承 `last_model`。仅统计携带 token 字段且有效 `model` 非空、不含 `'/'` 的 `PLANNER_RESPONSE` / `CHECKPOINT` 记录。
3. **环境变量与降级语义**：
   - `TAILCTL_AGY_DISABLE` 为 `1`/`true`/`yes`（忽略大小写）时禁用，返回 `TokenSummary::unavailable(date, "agy", "已禁用")`。
   - `TAILCTL_AGY_DIR` 存在时若 `<dir>/brain` 为目录则取 `<dir>/brain`，否则直接取 `<dir>`；未设置时默认 `$HOME/.gemini/antigravity-cli/brain`。目录不存在时返回 `TokenSummary::unavailable(date, "agy", "未找到 agy 数据")`。
4. **缓存与合并**：`AgyTokenClient` 内置 20s TTL 内存缓存（`Arc<Mutex<...>>`，上限 31 个日期，`force == true` 时绕过）。`TokenSummary::merge` 作为 Layer 1 纯函数汇总多源数据，仅合并 `available == true` 的来源并按 `" + "` 拼接来源标签。

## Risks / Trade-offs
- 若未来 `agy` 引入不含 `/` 的第三方路由模型名或更改 JSONL 字段名，需同步更新过滤规则与单元测试。
- `mtime` 剪枝依赖文件系统修改时间准确；留出 1 天缓冲可覆盖时区偏移与跨午夜写入场景。
- 内存缓存按进程生命周期生效；由于纯 Rust 本地扫描仅需十余毫秒，冷 CLI 调用无需额外落盘缓存即可满足性能与零 PII 要求。
