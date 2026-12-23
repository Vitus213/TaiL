## Why
Noctalia 顶部状态栏重启或首次悬停预览时，`tailctl quota --rings <dir>` 默认执行实时查询（`QuotaRequest::Live`），需同步等待 `agy usage --json`（8–22s）和 Magpie SSH 网关返回，导致悬浮窗长时间停留在「读取额度中…」。即使 `--passive` 也会在缓存满 60 秒或跨午夜无当日文件时同步阻塞在 Magpie SSH 查询，且无法回退读取前一日的本地缓存快照。

## What Changes
1. 在本地存储层新增 `quota_store::latest_history(source, on_or_before)`：优先直接读取 `{on_or_before}.json`，未命中时扫描同目录 `YYYY-MM-DD.json` 并按日期降序返回最新有效快照（忽略未来日期与非日期文件）。
2. 在应用服务层新增 `QuotaRequest::Cached(NaiveDate)`：纯本地只读加载 Antigravity 与 Magpie 最新缓存（零子进程、零网络、零写入），允许跨午夜回退（不因 `observed_at.date_naive() != date` 丢弃），同时仍按当前 `Local::now()` 对已过 `reset_time` 的窗口执行过期归一化（`expired = true`）；若两侧均无缓存则返回明确错误 `"暂无本地额度缓存"`。
3. 在 CLI 新增 `tailctl quota --cached`（与 `--date`、`--passive`、`--refresh-codex`、`--statusline`、`--confirm` 互斥），完全兼容 `--rings <dir>` 与 `--json`，使 Noctalia 插件可在 ~33ms 内完成冷启动与首屏环图水合（SWR）。
4. 补充离线单元测试、`scripts/e2e.sh` 离线契约测试与 `README.md` 文档说明。

## Capabilities
### New Capabilities
- `quota-preview`：纯本地离线额度缓存读取（含跨午夜回退与实时过期判定）及 `--cached` CLI 入口。

## Impact
仅影响 TaiL 存储层（`src/infra/quota_store.rs`）、服务层（`src/service.rs`）、CLI（`src/main.rs`）、E2E 校验（`scripts/e2e.sh`）与文档（`README.md`）；零新增外部或 C 依赖，不改动既有 `Live` / `Preview` / `History` / `RefreshCodex` 行为与磁盘快照格式。
