# tailctl（TaiL v2）

> niri 桌面的时间记录：事件驱动采集器 + ActivityWatch 存储 + 纯 Rust 原生 Wayland 桌面仪表盘（零浏览器、零 Electron）+ Noctalia 顶部状态栏绿松石入口 + GitHub Releases 自更新。

原生看板用 `wayland-client`、`tiny-skia`、`ab_glyph` 和 `resvg` 绘制。运行时用 `fc-match` 查找字体，建议安装 Maple Mono NF CN 或文泉驿微米黑以显示中文。可选 Web 看板内嵌在二进制中，无需单独编译前端。

## 架构

```mermaid
flowchart LR
  niri["niri event-stream<br/>(NIRI_SOCKET)"] -->|焦点 / 标题 / 窗口变化| watch["tailctl watch"]
  idle["ext-idle-notify v2<br/>(Wayland)"] -->|Idled / Resumed| watch
  watch -->|"/api/0/buckets/<br/>aw-watcher-{window,afk}_<host>/events<br/>显式 ID upsert"| aw["aw-server-rust<br/>127.0.0.1:5600"]
  adapters["Wayland / HTTP / CLI 导出"] --> service["DashboardService"]
  service --> domain["domain · 时长、分类、专注与报表"]
  service --> infra["infra · AW、Magpie、Antigravity、XDG 图标与设置"]
  tui["TUI / 文本状态"] --> infra
  infra --> aw
  infra -->|划过时钟或手动刷新| agy["官方 agy usage --json"]
  statusLine["agy statusLine"] -->|仅本机| quota["tailctl quota --statusline"] --> service
```

- **采集**：直接连 niri IPC socket 订阅 `EventStream`（无子进程、无轮询），用
  `ext-idle-notify-v1` v2 的 `get_input_idle_notification` 判断空闲；单线程 `poll`
  同时等待 niri、Wayland 与信号，一个轻量线程负责 HTTP 写入。
- **存储**：ActivityWatch 兼容的两个 bucket：`aw-watcher-window_<host>`（`app`/`title`）
  与 `aw-watcher-afk_<host>`（`status`）。aw-webui、aw-sync 等生态工具可直接读取。
- **看板**使用同一套统计模型。`ui` 分开管理事件、视图、控件、栅格绘制和 Wayland 协议。新增指标时先在 `domain` 测试算法，再通过 `service` 提供给不同界面。

## 记录精度

- 窗口切换、标题变化、焦点清空都在事件到达的瞬间切段；每 10 秒心跳延长当前事件，
  进程退出前把当前事件裁到最后时刻，异常退出最多丢失最后 10 秒。
- 无焦点（锁屏、启动器、overview、空工作区）记为 `app=""`，并在查询时与 AFK 一起排除。
- 空闲超过 `--idle` 秒（默认 180，与 hypridle 的首个 listener 对齐）记为 AFK；AFK 从
  通知到达时刻回溯 `idle` 秒，并撤回此前推测的活跃尾段，所以短暂离开不会被算作使用。
- 挂起、时钟跳变或长时间无法观察时截断到已知时刻，唤醒后保持 AFK 直到检测到新输入。
- 看板里的“活跃时长”= 窗口事件 ∩ not-afk 事件，跨日事件按本地日历午夜裁剪。

aw-server-rust 0.13.2 的 `heartbeat` 端点按“最大 endtime”改写行，同 endtime 的多条区间会
被一起覆盖，因此窗口与 AFK 都改用 `/events` 显式 ID upsert：首次插入取回 ID，之后按 ID
延长或裁剪。

## 安装（NixOS + Home Manager）

在 nix-config 里添加 input 并启用模块：

```nix
# flake.nix
inputs.tailctl = {
  url = "github:Vitus213/TaiL";
  inputs.nixpkgs.follows = "nixpkgs";
};

# 桌面 home 模块（需要 niri 会话）
{ tailctl, ... }: {
  imports = [ tailctl.homeManagerModules.default ];
  services.tailctl.enable = true;
}
```

模块会一并启用 `services.activitywatch`（`pkgs.aw-server-rust`，默认 127.0.0.1:5600），
安装 `tailctl`，并注册用户服务 `tailctl.service`：`BindsTo=niri.service`，随 niri
启停；要求会话环境里有 `NIRI_SOCKET` 与 `WAYLAND_DISPLAY`（niri `--session` 会导入）。

可选参数：

| 选项 | 默认 | 说明 |
| --- | --- | --- |
| `services.tailctl.idleSeconds` | `180` | 无输入多少秒算 AFK |
| `services.tailctl.server.url` | `http://127.0.0.1:5600` | ActivityWatch 地址 |
| `services.tailctl.server.enable` | `true` | 是否由本模块启用 aw-server-rust |
| `services.tailctl.hostname` | `null` | bucket 主机名，默认系统 hostname |
| `services.tailctl.extraOptions` | `[]` | 追加给 `tailctl watch` 的参数 |

### 个人数据归档（`tailctl archive`）

`tailctl archive` 把 ActivityWatch、Magpie、agy 与已观测额度汇总为经过隐私清理、可入 git 的
每日归档，并重建月度/年度 rollups。内容不变时不重写文件，因此重复运行是幂等的。

```
tailctl archive                                    # 最近 2 天，写到默认目录
tailctl archive --date 2026-12-16                  # 指定单日
tailctl archive --days 14                          # 最近 14 天
tailctl archive --backfill-days 365                # 回填到最早的真实数据日为止
tailctl archive --dir ~/work/VitusData/tail --commit --push --json
```

| 参数 | 说明 |
| --- | --- |
| `--dir PATH` | 归档根目录；优先级高于 `TAILCTL_ARCHIVE_DIR` |
| `--date` / `--days N` / `--backfill-days N` | 单日 / 最近 N 天（默认 2）/ 回填 N 天，起点不早于最早的 AW、Magpie 或 agy 数据 |
| `--commit` | 有变更时 `git add -- .` 并提交 `chore(tail): archive <日期>` |
| `--push` | 配置了上游时先 `pull --rebase --autostash` 再 `push`；无上游则跳过 |
| `--json` | 输出摘要：`dates_archived`、`files_written`、`rollups_updated`、`committed`、`pushed` |

目录解析顺序：`--dir` → 非空的 `TAILCTL_ARCHIVE_DIR`（目录可以尚不存在）→ `$HOME/work/VitusData/tail`
→ `work/VitusData/tail`。目录布局：

```
VitusData/tail/
├── schema.json                         # 版本、Top-K 上限与已知主机
├── daily/hosts/<host>/<YYYY>/<YYYY-MM-DD>.json   # 屏幕、分类、应用、域名、agy Token、日终额度
├── daily/shared/magpie/<YYYY>/<YYYY-MM-DD>.json  # 跨主机共享的 Magpie Token 与日终额度
└── rollups/<YYYY>-<MM>.json, <YYYY>.json, <YYYY>.md   # 每次运行从全部日文件重建
```

归档只保留小写主机名、应用名、模型、agent 和额度窗口的静态信息；窗口标题、URL 协议、路径、
查询串、userinfo、邮箱和原始额度报错都不会写入。`TAILCTL_ARCHIVE_IGNORE_DOMAINS`（逗号分隔，
精确匹配或子域后缀）把匹配的域名折叠进 `web_other_seconds`。

`tailctl serve` 与原生看板在 live 数据缺少历史日时读取 `TAILCTL_ARCHIVE_DIR` 下的归档：Token
热力图补齐缺失日期的 Token，「活动节奏」热力图（`GET /api/overview/heatmap?date=YYYY-MM-DD&range=year|month`）
补齐屏幕秒数并计入其他主机。本机已有的 live 日期保持权威，`/api/bar` 不读取归档。

Home Manager 模块可用定时任务代替手动运行：

```nix
services.tailctl.archive = {
  enable = true;
  dir = "%h/work/VitusData/tail";   # 应是独立的 git 仓库
  onCalendar = [ "00:10" "23:30" ];
  commit = true;
  push = true;
};
```

生成 `systemd.user.timers.tailctl-archive`（`Persistent = true`，随机延迟 3 分钟）与
`tailctl-archive.service`（`Type=oneshot`，沿用 `server.url`、`hostname` 与 `web.magpieHost`）。
查看状态：`systemctl --user list-timers tailctl-archive.timer`。

其他发行版：`nix run github:Vitus213/TaiL`，或自行运行 `aw-server-rust` 后执行
`tailctl watch --server http://127.0.0.1:5600`。

## 使用

```
tailctl open              # 一键打开或聚焦纯 Rust 原生 Wayland 仪表盘（零浏览器）
tailctl gui               # 前台启动原生 Wayland 仪表盘
tailctl update            # 从 GitHub Releases 更新到 ~/.local/bin/tailctl（不依赖 Nix 重建）
tailctl update --check    # 仅检查最新版本
tailctl status --json     # JSON 摘要（含今日活跃时长、Top 应用、Magpie 与 agy Token）
tailctl quota             # 手动查询当前 agy 账号和 Magpie 各 provider 额度，支持 --json
tailctl quota --cached    # 纯本地离线读取最新缓存（可跨午夜回退并标记已过期窗口），支持 --json/--rings
tailctl quota --passive   # 使用本机 AG 记录，同步 Magpie，不调用 agy
tailctl quota --date 2026-12-16  # 仅读取指定日期的本机记录，支持 --json
tailctl export > apps.csv # 导出当日应用时长、分类和占比
tailctl export --date 2026-12-06 --json > day.json  # 含时间轨迹和 Token 统计
tailctl serve             # 可选：启动本地 Web/HTTP API 服务（127.0.0.1:5678）
tailctl tui               # 终端看板（默认今天）
tailctl watch --idle 180  # 采集器（由 systemd 用户服务启动）
tailctl archive           # 归档最近两天（默认目录，见下）
```

原生看板用 `1` 到 `7` 切换视图。点击分类图例筛选应用，点击域名筛选页面，点击七日趋势切换日期。管理页可勾选应用分组和查看采集心跳。顶栏目标按 4、6、8、10 小时循环，随分组保存在 `~/.config/tailctl/categories.json`。点击「导出 CSV」会写入 `$XDG_DATA_HOME/tailctl/exports/`，默认位于 `~/.local/share/`。Web 也支持 `GET /api/export.csv?date=YYYY-MM-DD`。

按 `Ctrl+W` 或点击左下角的 × 关闭看板，后台采集继续运行。

### 活动节奏热力图

Web 概览页在四个指标卡下方是「活动节奏」卡，按天同时展示屏幕时长和 Token 用量：每个格子沿对角线一分为二，左上为屏幕时长，右下为 Token，两维各自按非零天数的分位数分五档取色，互不压缩。`双维` / `时长` / `Token` 切换只重绘不重新请求；`年` 显示近一年按周排列的日历格，`月` 显示当月日历与「周节奏」每周小计。悬停查看该日的时长和 Token，点击今天及以前的任意一天切换到该日，切换区间时保留已显示的热力图。右侧是区间内屏幕总时长、达标天数、Token 总量、活跃天数、日均和协同天数。

ActivityWatch 的按日活跃时长缓存在 `$XDG_CACHE_HOME/tailctl/aw-history-<标识>.json`（`0600`），只保存日期到秒数的映射，不含窗口标题、应用或网址；今天的数据始终实时计算。接口为 `GET /api/overview/heatmap?date=YYYY-MM-DD&range=year|month`，ActivityWatch 不可达时仅返回 Token 维度。

### Token 热力图

原生看板和 Web 的「Token」页顶部是按天汇总的 Token 热力图，颜色由少到多分五档，按可见天数的分位数取档，个别高峰日不会压平其余日期。悬停查看日期、Token 数、请求数和缓存命中率，点击任意一天切换到该日。右侧是所选区间的总量、请求数、活跃天数、输入 / 输出、日均与峰值，下方依次是所选日期的 24 小时分布、区间趋势、模型和 Agent 占比。

右上角的 `1天` / `7天` / `1月` / `1年` 切换统计区间，默认 `1天`：

| 区间 | 趋势 | 热力图 |
| --- | --- | --- |
| `1天` | 最近七天 | 近一年按周排列的日历格 |
| `7天` | 最近七天 | 同上，标出最近七天 |
| `1月` | 本月每日 | 本月日历与每周小计 |
| `1年` | 近 12 月 | 近一年按周排列的日历格 |

Magpie 与 Antigravity 的按天汇总分别缓存在 `$XDG_CACHE_HOME/tailctl/magpie-history-<标识>.json` 和 `agy-history-<标识>.json`（`0600`），只保存日期、模型、Agent 和计数，不保存会话 ID、文件路径或对话内容。Web 接口为 `GET /api/tokens/history?date=YYYY-MM-DD&range=day|week|month|year`。

点击顶栏日期或按 `C` 打开日历。左右键移动一天，上下键移动一周，`Page Up` / `Page Down` 翻月。点击日期或按 `Enter` 加载，按 `Esc` 或点击外部取消。`T` 回到今天，`R` 刷新看板。

在 Noctalia 状态栏的 TaiL 时钟上悬停，可查看今日环图、应用排行、Token 用量和各账户的剩余额度。每个小环表示一个窗口内的剩余比例，下方直接展示紧凑的本地重置时间（当日 `HH:MM`、次日 `明HH:MM`、其余 `MM-DD`），5h 和 7d 分别表示 5 小时和 7 天。5h 停用且同组周额度为零时显示「周耗尽」并沿用周重置时间，其他停用显示「停用」，登录失效或上游异常分别以琥珀色圆环显示「需重登」或「异常」（不保存原始报错或账号标识），未提供的窗口显示「—」。悬停查看原因、精确比例或完整本地重置时间，点击任一圆环刷新全部额度。悬停额度标题查看两侧采样时间，点击钱包图标查看账户余额，点击圆环图标切回。进入预览可滚动，移出后自动收起。左键点击状态栏时钟打开或聚焦原生看板，右键刷新活动摘要。预览右上角的刷新图标会同时更新活动和额度。

专注分是回顾用的估算值。活跃占比占 45 分，最长连续窗口使用时间占 35 分（1 小时封顶），切换频率占 20 分。窗口间隔超过 3 分钟开始新段，满 15 分钟计入长专注。同一时段的重叠窗口只计算一次，窗口之间的空隙不计时。轨迹依据窗口记录，可能包含离开电脑的时间。活跃时长另按 AFK 交集计算。

### Antigravity 和 Magpie 额度

Codex 某个窗口的套餐额度用尽且 Magpie 明确允许使用额外额度时，圆环显示 `Credits`。悬停查看原因和重置时间，右键查看套餐剩余比例与额外额度状态。`Credits` 不表示具体余额或已发生扣费。远程手动刷新优先使用 `~/.local/bin/magpie`，旧快照缺少此标记时仍显示套餐比例。

右键点击 Magpie 的 Codex 圆环，可查看该账号的重置卡数量和到期时间、当前额度窗口的自然重置时间及订阅到期时间。时间按本机时区显示，多张卡按到期先后排列。Noctalia 打开详情、左键点击 Codex 环或完成用卡后会通过 `tailctl quota --refresh-codex` 请求最新额度。查询不会用卡。未返回卡数显示「—」，零张显示「0 张」，两者均隐藏卡片到期行。刷新失败时标记缓存并禁用用卡。点返回箭头回到圆环，左键点击圆环仍可刷新。TaiL 不保存卡片 ID。

用卡时，点击详情右上角的票券图标，核对账号、当前剩余额度和最早到期的卡。点叉号或移出并关闭悬浮窗即可取消。只有点击确认页的红色对勾才会提交，消耗 1 张卡并重置该账号当前所有额度窗口，无法撤销。确认后在配置的 Magpie 主机上调用 `magpie quota reset`，需要支持 `--card` 的版本。账号或卡片无法核实时不会确认。提交后自动刷新额度，结果未知时请先核对 Magpie，TaiL 不会自动重试。

鼠标划过 Noctalia 的 TaiL 时钟就会在后台并行查询 Antigravity 和 Magpie。停留半秒才弹出悬浮窗，提前移开也会完成查询。刷新期间保留上次结果。自动查询在上次完成后 60 秒内复用结果，悬浮窗保持打开时随活动摘要检查是否需要更新。点击刷新可跳过缓存，已有查询进行时共用同一次请求。关闭悬浮窗后不再定时查询额度。

在原生看板按 `7` 查看各来源，滚动可看全部账户。今天的页面可按 `R` 或点「查询最新额度」，等同于 `tailctl quota`。时钟划过触发的自动查询和手动查询都使用[官方 `agy usage --json`](https://antigravity.google/docs/cli/commands/usage.md)，可能联网。需要已登录的官方 Antigravity CLI 和 GNU `timeout`。命令从 agy 1.5.22 起提供，建议用 [1.5.28 或更新版](https://antigravity.google/docs/changelog.md)以区分余额未知和零。Gemini API Key 登录不支持此查询。

原生看板今天的额度页自动更新时使用 `tailctl quota --passive` 的取数方式。Antigravity 只读本机记录。TaiL 默认通过 SSH 在 `j1900` 运行 `curl`，只读查询已运行的 Magpie 网关 `GET http://127.0.0.1:3425/v1/magpie/quotas`，无需导入登录信息或提供密钥。需要网关在默认端口允许本机查询。可用 `--magpie-host local` 或 `TAILCTL_MAGPIE_HOST` 切换主机，设 `TAILCTL_MAGPIE_DISABLE=1` 关闭 Magpie。Magpie 快照在一分钟内复用。查询失败时提示并保留当日可用记录。两个来源的采样时间分别显示。`--cached` 纯本地只读加载最新缓存（零网络/零子进程，跨午夜未同步时自动回退前一日快照并按当前时间标记已过期窗口），`--date` 只读指定日期的本地历史，`--rings DIR` 额外生成供 Noctalia 使用的 2x PNG 并输出 JSON。

同一 provider 的多个账号按登录标识排序编号，账号增删后编号可能变化。若没有账号名的 `glm` 套餐与唯一一个智谱账号的套餐、到期日、每个窗口的读数和重置时间完全相同，且有明确的周重置时间，TaiL 只展示该智谱账号的额度，保留余额。此操作不会更改 Magpie 配置。

只保存序号和额度数据，不保存登录名。Magpie 每日快照保存在 `$XDG_STATE_HOME/tailctl/magpie-<来源标识>/`。JSON 中的 `magpie` 为独立记录，原顶层 `windows` 仍属于 Antigravity。只提供余额的账户保留币种和金额。没有总限额时无法推算百分比。

[个人套餐](https://antigravity.google/docs/plans.md)按工作量和模型组计算。每周、5 小时等限制各自生效，不能相加或换算成 Token 数。周额度耗尽时，5 小时窗口可能暂停。只能看到数量时显示剩余数量。未返回每日窗口时，固定日限额未知。另购 AI credits 独立计费。

**当日观测消耗**从本地日期的首次采样开始。只累计同一额度桶、同一有效重置时间内观测到的余额下降。例如从 85% 降到 60% 记为 25 个百分点。跨重置的两次采样不作差，漏采和首次记录之前的消耗无法补齐。「—」表示没有可比数据。若同一窗口内余额回升，按 `R` 确认新余额后继续累计。仅靠状态行可能少计这部分消耗，因为并行会话可能重复上报旧余额。切换日期仅显示当时的快照，重置后需重新查询。

#### 可选的离线状态行插件

使用交互式 agy 时，可把以下字段合入 `~/.gemini/antigravity-cli/settings.json`，将 `tailctl` 指向支持 `quota` 的可信二进制。已有自定义状态行时保留原配置或自行组合命令。也可用 `agy --settings '{"statusLine":{"type":"command","command":"tailctl quota --statusline","stack_with_default":true}}'` 仅对一次会话启用。

```json
{
  "statusLine": {
    "type": "command",
    "command": "tailctl quota --statusline",
    "stack_with_default": true
  }
}
```

[官方状态行](https://antigravity.google/docs/cli/statusline.md)会在会话状态变化时向命令传入 JSON。插件只处理 `quota`，不发网络请求，不读取凭据，不保存邮箱、会话或项目路径。仅靠状态行不会在 agy 关闭时采样。`tailctl quota --date "$(date +%F)"` 可离线查看今天的记录。

每天一份本地额度记录，保存在 `$XDG_STATE_HOME/tailctl/antigravity/YYYY-MM-DD.json`（默认 `~/.local/state/` 下），新文件权限 `0600`。自动查询、手动查询与状态行共用记录。按单一登录账号使用，切换账号时为各账号分别设置 `XDG_STATE_HOME` 以隔离历史。额度不会发送给 Magpie，也不向 HTTP 服务、状态摘要或活动报表公开。

[Google 条款第 6 条](https://antigravity.google/terms/)允许通过受支持的接口使用未修改的官方客户端，禁止在外部软件中直接使用其凭据或把它改成推理代理。开源实现中，[antigravity-statusline](https://github.com/mark-wu-cnc/antigravity-statusline/blob/9f43737cb202c84a2d44a6461057b6597544c00b/statusline.py#L699-L731)也读取状态行额度，[AgyQuotaBar](https://github.com/aczidongji/AgyQuotaBar/blob/12aafca2f9a8593d87fb3bcf77da68ff1d8353d4/main.swift#L952-L953)会启动官方查询。TaiL 直接使用这两个官方入口，无需安装第三方插件，也不采用[依赖内部 RPC 的方案](https://github.com/codavidgarcia/antigravity-pulse/blob/93ec31b56ad1c7a39c066a90430ebc4d3603768b/src/quota-fetcher.ts#L146-L192)。

### 终端快捷键

| 按键 | 作用 |
| --- | --- |
| `j` / `k` | 选择应用 |
| `←` / `→` | 前一天 / 后一天 |
| `t` | 回到今天 |
| `r` | 立即刷新 |
| `/` | 搜索应用（Enter 应用，Esc 清除） |
| `s` | 按时长 / 名称排序 |
| `?` | 帮助 |
| `q` / `Esc` / `Ctrl+C` | 退出 |

顶栏状态：`LIVE recording` 正在记录，`LIVE idle` 空闲，`no focus` 无焦点窗口，
`collector stale/offline` 采集器超过 30 s / 120 s 没有心跳，`STALE` 表示服务器请求失败
（保留上一帧数据但不再标 LIVE）。

界面参照 htop 的默认配色与信息密度：`Mem[|||||  1.2G]` 式括号计量条、黑字绿底的表头
（排序列反白）、黑字青底的选中行、底部青色功能键栏（按键白字黑底嵌入）；绿色表示活跃、蓝色表示
空闲、青色表示计量文字与一小时以内的时长、绿色表示一小时以上，当前小时/当天反白。

布局随终端尺寸切换：宽 ≥ 100 列且高 ≥ 24 行为完整看板——顶部 24 个小时计量条
（每行 8/6/4 个，标题标注峰值时段）、中部“应用 | 选中应用的窗口标题 | 当前焦点”三栏、底部最近
7 天计量条；宽度 ≥ 90 列退化为“应用 | 焦点”两栏；更窄为上下堆叠，只保留应用列表与焦点。
顶栏左侧是应用数、首次活跃时刻与专注占比，右侧是活跃/空闲时长与主机名。标题明细每 10 秒、
周视图每 30 秒各发一次附加查询，其余刷新只读取主快照。

## 数据与隐私

Magpie 默认通过 SSH 在 `j1900` 运行 Python 3 聚合脚本。可用 `TAILCTL_MAGPIE_HOST=local` 和 `TAILCTL_MAGPIE_PATH` 指定本机日志，或设 `TAILCTL_MAGPIE_DISABLE=1` 禁用。最近一次成功的汇总会写入 `$XDG_CACHE_HOME/tailctl/`（默认 `~/.cache/tailctl/`），20 秒内可复用。

Antigravity CLI（`agy`）的本机 Token 统计默认以纯 Rust 离线扫描 `~/.gemini/antigravity-cli/brain/*/.system_generated/logs/transcript.jsonl`，并与 Magpie 结果合并展示（例如 `magpie@j1900 + agy`）。采集时自动过滤带 `/` 的 BYOK 转发模型以避免与 Magpie 重复统计，仅提取时间、模型与 token 计数，不输出对话正文或会话 ID，结果在内存中缓存 20 秒。可用 `TAILCTL_AGY_DIR` 指定数据目录（根目录或 `brain` 目录），或设 `TAILCTL_AGY_DISABLE=1` 禁用。

JSON 报表和 HTTP 接口可能含窗口标题及网页地址，请只在受信任的环境分享。`tailctl archive`
生成的 `VitusData` 归档与 rollups 不含标题、URL、路径、查询串和邮箱，可用于 git 同步，但会保留
应用名、站点主机名、模型与 agent 名称，推送前请确认目标仓库的可见范围。

窗口标题会原样写入本机 `~/.local/share/activitywatch/aw-server-rust/` 的 SQLite，
不对外上传。aw-server 只监听 127.0.0.1；如需鉴权，设置 `AW_API_KEY`，tailctl 会以
`Authorization: Bearer` 发送（0.13.2 本身不校验，供后续版本使用）。

## 验证

```bash
systemctl --user status tailctl.service activitywatch.service
tailctl status
curl -s -H 'Host: localhost' http://127.0.0.1:5600/api/0/buckets/ | head
```

停止记录：`systemctl --user stop tailctl.service`；卸载：删除模块声明后重新部署，
数据库文件保留。

## 开发

```bash
nix develop            # rust-analyzer / rustfmt / clippy / pkg-config / wayland
cargo test
cargo clippy --all-targets -- -D warnings
nix build .#default
```

使用支持 Rust 2024 和 let chains 的稳定工具链。`just e2e` 会构建当前发布二进制，并检查字体、七个视图、分数缩放、交互热区和动态库。在有 ActivityWatch 和 Noctalia 的桌面上还会检查实际报表、快照、环图和插件。

### 应用截图验收

```bash
just visual-check                         # TaiL 原生窗口与 Web
just visual-check-all                     # 再验收同级目录的 voiceless
just visual-check-all ../voiceless ./run  # 自定义仓库位置与输出目录
python3 tests/test_visual_check.py        # 单独验证报告和失败处理
```

TaiL 构建发布版后，在独立的无头 Sway 会话和浏览器中使用合成数据。原生 13 张覆盖七个视图、环图、两种窗口尺寸的日历、配色选择与重启。Web 11 张覆盖 1220 和 375 像素宽的五个视图、搜索与刷新后的配色。此命令独立于 `just e2e`，无需访问个人桌面、ActivityWatch 历史或麦克风。

准备 `just`、Python 3.10+、Cargo、`dbus-run-session` 和 ImageMagick 7（`magick`）。采集还需要 Sway、`swaymsg`、`grim`、Chromium、Pillow 和 Python Playwright，使用 Nix 时可通过项目锁定的 nixpkgs 补齐。双仓运行还需满足 Voiceless 自身的 `just visual-check` 依赖。

默认每次生成新的 `target/visual-check/` 子目录。单仓可用 `just visual-check ./run` 指定目录，两种命令都只接受新目录或空目录。打开终端最后打印的 `index.html` 查看截图、检查结果和日志，自动化可读取同目录的 `result.json`。双仓按顺序执行，一侧失败仍继续另一侧。缺依赖、缺图、旧图、空白图或断言失败均返回非零状态，保留本次输出供排查。

## 许可证

MIT
