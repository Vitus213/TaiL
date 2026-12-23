## 1. 本地存储层 (`src/infra/quota_store.rs`)

- [x] 1.1 TDD：编写 `latest_history` 单元测试（当日命中、跨午夜回退前一日、忽略未来日期与非日期文件、空目录/不存在返回 `Ok(None)`）
- [x] 1.2 实现 `quota_store::latest_history(source, on_or_before)`

## 2. 应用服务层 (`src/service.rs`)

- [x] 2.1 TDD：编写 `QuotaRequest::Cached` 单元测试（完全离线零 `agy`/网络、跨午夜回退昨日快照、按 `Local::now()` 标记过期窗口、无缓存返回 `"暂无本地额度缓存"`）
- [x] 2.2 抽离 `mark_expired` 并实现 `QuotaRequest::Cached(NaiveDate)` 纯本地查询分支

## 3. CLI 与文档 (`src/main.rs`, `README.md`)

- [x] 3.1 TDD：在 `src/main.rs` 补充 `--cached` 参数解析与冲突测试（互斥 `--date`/`--passive`/`--refresh-codex`/`--statusline`/`--confirm`，兼容 `--rings`/`--json`/`--magpie-host`）
- [x] 3.2 实现 `tailctl quota --cached` 参数解析与 `--help` 说明
- [x] 3.3 更新 `README.md` 文档说明 `tailctl quota --cached`

## 4. 离线 E2E 与发版校验 (`scripts/e2e.sh`)

- [x] 4.1 在 `scripts/e2e.sh` 补充 `PATH='' tailctl quota --cached --rings <tmpdir>` 离线跨日回退与环图 PNG/`ring_tips`/`ring_resets` 校验
- [x] 4.2 运行 `cargo fmt`、`cargo test`、`cargo build --release --locked` 与 `bash scripts/e2e.sh` 全量验收
