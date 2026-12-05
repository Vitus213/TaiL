# tailctl（TaiL v2）

> niri 桌面的时间记录：事件驱动采集器 + ActivityWatch 存储 + 纯 Rust 原生 Wayland 桌面仪表盘（零浏览器、零 Electron）+ Noctalia 顶部状态栏绿松石入口 + GitHub Releases 自更新。

原生 GUI 直接基于 `wayland-client` + `tiny-skia` + `fontdue` + `resvg` 自绘（无外部 C GUI 依赖，动态库仅 libc/libm/libgcc_s），支持 24 小时活跃图、分类环形图、应用排行与原生图标、网页站点/页面记录、每日时间轨迹，以及 `j1900` Magpie Token 用量分析；同时保留可选本地 Web 服务（`tailctl serve`）与终端看板（`tailctl tui`）。
## 架构

```mermaid
flowchart LR
  niri["niri event-stream<br/>(NIRI_SOCKET)"] -->|焦点 / 标题 / 窗口变化| watch["tailctl watch"]
  idle["ext-idle-notify v2<br/>(Wayland)"] -->|Idled / Resumed| watch
  watch -->|"/api/0/buckets/<br/>aw-watcher-{window,afk}_<host>/events<br/>显式 ID upsert"| aw["aw-server-rust<br/>127.0.0.1:5600"]
  tui["tailctl（TUI / status）"] -->|REST 查询 + AFK 交集| aw
  web["aw-webui / 其他 ActivityWatch 客户端"] --> aw
```

- **采集**：直接连 niri IPC socket 订阅 `EventStream`（无子进程、无轮询），用
  `ext-idle-notify-v1` v2 的 `get_input_idle_notification` 判断空闲；单线程 `poll`
  同时等待 niri、Wayland 与信号，一个轻量线程负责 HTTP 写入。
- **存储**：ActivityWatch 兼容的两个 bucket：`aw-watcher-window_<host>`（`app`/`title`）
  与 `aw-watcher-afk_<host>`（`status`）。aw-webui、aw-sync 等生态工具可直接读取。
- **看板**：ratatui 终端界面，只通过 REST 读取，不做本地缓存或数据库。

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

其他发行版：`nix run github:Vitus213/TaiL`，或自行运行 `aw-server-rust` 后执行
`tailctl watch --server http://127.0.0.1:5600`。

## 使用

```
tailctl open              # 一键打开或聚焦纯 Rust 原生 Wayland 仪表盘（零浏览器）
tailctl gui               # 前台启动原生 Wayland 仪表盘
tailctl update            # 从 GitHub Releases 更新到 ~/.local/bin/tailctl（不依赖 Nix 重建）
tailctl update --check    # 仅检查最新版本
tailctl status --json     # JSON 摘要（含今日活跃时长、Top 应用、Magpie Token）
tailctl serve             # 可选：启动本地 Web/HTTP API 服务（127.0.0.1:5678）
tailctl tui               # 终端看板（默认今天）
tailctl watch --idle 180  # 采集器（由 systemd 用户服务启动）
```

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

需要 Rust 1.85+（edition 2024）。没有 tokio、reqwest、数据库或图形依赖。

## 许可证

MIT
