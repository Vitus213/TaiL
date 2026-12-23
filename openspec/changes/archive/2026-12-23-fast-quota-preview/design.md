## Context
`tailctl quota` 已有四种模式：`History(date)`（精确读取某日文件且不做过期判定）、`Preview`（`--passive`，AG 读当日文件、Magpie 缓存 >60s 时同步 SSH 查询）、`RefreshCodex` 与 `Live`（同时阻塞在 `agy` 与 Magpie）。在冷启动或跨午夜后首次打开预览时，这四种模式都无法同时满足「<50ms 纯本地响应」「跨日回退到最新快照」「对已过重置时间的窗口标为过期」。

## Goals / Non-Goals
- 目标：提供确定性纯本地只读入口 `tailctl quota --cached`，不触发任何 `agy`、`ssh`、HTTP 或磁盘写入，在 ~33ms 内生成完整 `QuotaReport` / `--rings` PNG 与 JSON（含 `ring_tips` 与 `ring_resets`）。
- 目标：支持跨午夜回退读取 `<= on_or_before` 的最新合法 `YYYY-MM-DD.json`，且在存在当日文件时保持 O(1) 单文件快路径。
- 目标：抽离共享过期归一化逻辑 `mark_expired(day, now)`，确保缓存回退展示不会把已过期窗口误显示为有效余量。
- 非目标：不引入后台守护进程或跨进程锁队列；不修改既有 `YYYY-MM-DD.json` 持久化结构；不在本仓库修改 Noctalia 插件代码。

## Decisions
- `quota_store::latest_history(source, on_or_before)`：
  - 快路径：先尝试读取 `{on_or_before}.json`；若存在且可反序列化为 `QuotaDay`，直接返回 `Ok(Some(day))`，避免目录遍历开销。
  - 回退路径：遍历 `$XDG_STATE_HOME/tailctl/<source>/`，仅匹配严格 `YYYY-MM-DD.json` 文件名，过滤 `date <= on_or_before`（忽略未来日期、`.tmp.*`、`.reset-*` 及非日期文件），按日期降序依次尝试读取并返回第一个合法 `QuotaDay`。
  - 目录不存在或无匹配文件时返回 `Ok(None)`。
- `DashboardService::quota(QuotaRequest::Cached(date))`：
  - 独立早返回分支：直接调用 `quota_store::latest_history(ANTIGRAVITY, date)` 与 `self.magpie.quota_source().map(|id| quota_store::latest_history(&id, date))`，零线程开销、零网络/子进程、零写入。
  - 不校验 `day.observed_at.date_naive() == date`，允许展示昨日或更早的最后一次有效快照。
  - 对每个返回的 `QuotaDay` 执行 `mark_expired(&mut day, Local::now())`，与 `Live`/`Preview` 保持一致（`reset_time <= now` 时置 `expired = true` 并清空 `remaining_fraction` / `remaining_amount`）。
  - 两侧均为 `None` 时返回 `bail!("暂无本地额度缓存")`。
- CLI 参数 `tailctl quota --cached`：
  - 注册为无值布尔选项，映射到 `QuotaRequest::Cached(today())`。
  - 借助 `Args::parse` 现有的单次 `take()` + 残留参数校验，天然与 `--date`、`--passive`、`--refresh-codex`、`--statusline`、`--confirm`/`--use-codex-reset` 及非 `quota` 子命令互斥。
  - 复用 `Command::Quota` 现有的 `--rings <dir>` 与 `--json` 输出通道。

## Risks / Trade-offs
- 若缓存快照来自较早日期且某些窗口已跨重置时间，`mark_expired` 会准确将其标为「过期」避免误导，但最新余量仍需后续异步 `Live` 刷新补齐（由 Noctalia SWR 流程保证）。
- 若当日文件恰好损坏，`latest_history` 回退扫描会跳过损坏文件并尽量展示前一日合法快照，提高预览容错性；精确日期查询 `history()` 仍保持严格报错。
