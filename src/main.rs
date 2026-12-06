//! tailctl — niri 时间采集器 + ActivityWatch 终端看板。

mod api;
mod categories;
mod gui;
mod icons;
mod magpie;
mod model;
mod tracker;
mod tui;
mod update;
mod web;

use anyhow::{Context, Result, bail};
use chrono::NaiveDate;
use std::num::{NonZeroU32, NonZeroU64};

const DEFAULT_SERVER: &str = "http://127.0.0.1:5600";
const DEFAULT_WEB_LISTEN: &str = "127.0.0.1:5678";
const USAGE: &str = "\
tailctl — niri 时间记录与原生 Rust Wayland 桌面仪表盘

用法：
  tailctl open [--magpie-host HOST]                        一键打开或聚焦原生桌面仪表盘（零浏览器）
  tailctl gui [--magpie-host HOST] [--snapshot PATH]       前台运行原生 Wayland 桌面仪表盘
  tailctl donut --out PATH [--size N]                      生成今日应用占比环形图 PNG（2x HiDPI）
  tailctl update [--check] [--tag vX.Y.Z]                  从 GitHub Releases 更新到 ~/.local/bin/tailctl
  tailctl serve [--listen HOST:PORT] [--magpie-host HOST]  可选：启动本地 Web/HTTP API 服务
  tailctl [tui] [--date YYYY-MM-DD] [--refresh 秒]         终端看板（默认今天）
  tailctl watch [--idle 秒]                                后台采集器（需 niri 会话）
  tailctl status [--json]                                  一次性摘要（支持 JSON 输出）
  tailctl --help | --version
全局选项：
  --server URL   ActivityWatch 服务地址（默认 http://127.0.0.1:5600）
  --host NAME    bucket 主机名（默认本机 hostname）";

#[derive(Debug)]
enum Command {
    Tui {
        date: NaiveDate,
        refresh: u64,
    },
    Gui {
        magpie_host: Option<String>,
        snapshot: Option<String>,
    },
    Watch {
        idle: u32,
    },
    Status {
        json: bool,
    },
    Serve {
        listen: String,
        magpie_host: Option<String>,
    },
    Open {
        magpie_host: Option<String>,
    },
    Update {
        check: bool,
        tag: Option<String>,
    },
    Donut {
        out: String,
        size: u32,
    },
}

#[derive(Debug)]
struct Args {
    command: Command,
    server: String,
    host: String,
}

impl Args {
    fn parse(argv: &[String]) -> Result<Self> {
        let mut rest = argv;
        let mut command: Option<&str> = None;
        let mut server = DEFAULT_SERVER.to_string();
        let mut host = hostname();
        let mut date = None;
        let mut refresh = None;
        let mut idle = None;
        let mut listen = None;
        let mut magpie_host = None;
        let mut json = false;
        let mut check = false;
        let mut tag = None;
        let mut snapshot = None;
        let mut out = None;
        let mut size = None;

        while let Some((token, tail)) = rest.split_first() {
            rest = tail;
            match token.as_str() {
                "--help" | "-h" => {
                    println!("{USAGE}");
                    std::process::exit(0);
                }
                "--version" | "-V" => {
                    println!("tailctl {}", env!("CARGO_PKG_VERSION"));
                    std::process::exit(0);
                }
                "--server" => server = take_value(&mut rest, token)?,
                "--host" => host = take_value(&mut rest, token)?,
                "--date" => {
                    let raw = take_value(&mut rest, token)?;
                    date = Some(
                        NaiveDate::parse_from_str(&raw, "%Y-%m-%d")
                            .with_context(|| format!("无效日期 `{raw}`，应为 YYYY-MM-DD"))?,
                    );
                }
                "--refresh" => {
                    refresh =
                        Some(parse_num::<NonZeroU64>(&take_value(&mut rest, token)?, token)?.get())
                }
                "--idle" => {
                    idle =
                        Some(parse_num::<NonZeroU32>(&take_value(&mut rest, token)?, token)?.get())
                }
                "--listen" => listen = Some(take_value(&mut rest, token)?),
                "--magpie-host" => magpie_host = Some(take_value(&mut rest, token)?),
                "--json" => json = true,
                "--check" => check = true,
                "--tag" => tag = Some(take_value(&mut rest, token)?),
                "--snapshot" => snapshot = Some(take_value(&mut rest, token)?),
                "--out" => out = Some(take_value(&mut rest, token)?),
                "--size" => {
                    size =
                        Some(parse_num::<NonZeroU32>(&take_value(&mut rest, token)?, token)?.get())
                }
                "tui" | "gui" | "donut" | "watch" | "status" | "serve" | "open" | "update"
                    if command.is_none() =>
                {
                    command = Some(token.as_str())
                }
                other => bail!("未知或重复的参数 `{other}`\n\n{USAGE}"),
            }
        }

        let command = match (
            command.unwrap_or("tui"),
            date,
            refresh,
            idle,
            listen,
            magpie_host,
            json,
            check,
            tag,
            snapshot,
            out,
            size,
        ) {
            ("tui", date, refresh, None, None, None, false, false, None, None, None, None) => {
                Command::Tui {
                    date: date.unwrap_or_else(|| chrono::Local::now().date_naive()),
                    refresh: refresh.unwrap_or(1),
                }
            }
            ("tui", ..) => bail!("`tui` 只接受 `--date` 与 `--refresh`\n\n{USAGE}"),
            (
                "gui",
                None,
                None,
                None,
                None,
                magpie_host,
                false,
                false,
                None,
                snapshot,
                None,
                None,
            ) => Command::Gui {
                magpie_host,
                snapshot,
            },
            ("gui", ..) => bail!("`gui` 只接受 `--magpie-host` 与 `--snapshot`\n\n{USAGE}"),
            ("donut", None, None, None, None, None, false, false, None, None, Some(out), size) => {
                Command::Donut {
                    out,
                    size: size.unwrap_or(160),
                }
            }
            ("donut", ..) => bail!("`donut` 需要 `--out PATH`，可选 `--size N`\n\n{USAGE}"),
            ("watch", None, None, Some(idle), None, None, false, false, None, None, None, None) => {
                Command::Watch { idle }
            }
            ("watch", None, None, None, None, None, false, false, None, None, None, None) => {
                Command::Watch { idle: 180 }
            }
            ("watch", ..) => bail!("`watch` 只接受 `--idle`\n\n{USAGE}"),
            ("status", None, None, None, None, None, json, false, None, None, None, None) => {
                Command::Status { json }
            }
            ("status", ..) => bail!("`status` 只接受 `--json`\n\n{USAGE}"),
            (
                "serve",
                None,
                None,
                None,
                listen,
                magpie_host,
                false,
                false,
                None,
                None,
                None,
                None,
            ) => Command::Serve {
                listen: listen.unwrap_or_else(|| DEFAULT_WEB_LISTEN.to_owned()),
                magpie_host,
            },
            ("serve", ..) => bail!("`serve` 只接受 `--listen` 与 `--magpie-host`\n\n{USAGE}"),
            ("open", None, None, None, None, magpie_host, false, false, None, None, None, None) => {
                Command::Open { magpie_host }
            }
            ("open", ..) => bail!("`open` 只接受 `--magpie-host`\n\n{USAGE}"),
            ("update", None, None, None, None, None, false, check, tag, None, None, None) => {
                Command::Update { check, tag }
            }
            ("update", ..) => bail!("`update` 只接受 `--check` 与 `--tag`\n\n{USAGE}"),
            _ => unreachable!("子命令已由模式限定"),
        };
        Ok(Self {
            command,
            server,
            host,
        })
    }
}

fn take_value(rest: &mut &[String], flag: &str) -> Result<String> {
    let Some((value, tail)) = rest.split_first() else {
        bail!("`{flag}` 需要一个值\n\n{USAGE}")
    };
    *rest = tail;
    Ok(value.clone())
}

fn parse_num<T: std::str::FromStr>(raw: &str, flag: &str) -> Result<T>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    raw.parse::<T>()
        .with_context(|| format!("`{flag}` 的值无效 `{raw}`，应为正整数"))
}

/// 与 ActivityWatch 原生 watcher 的 bucket 命名保持一致（`<watcher>_<hostname>`）。
fn hostname() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: 缓冲区长度有效且以 NUL 结尾，gethostname 不持有该指针。
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
    if rc != 0 {
        return "unknown".to_string();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

fn status(client: &api::Client, json_output: bool) -> Result<()> {
    let today = chrono::Local::now().date_naive();
    let snap = client.snapshot(today)?;
    if json_output {
        let icons = icons::IconResolver::new();
        let aw = client.aw_health();
        let magpie = magpie::MagpieClient::new(magpie::MagpieConfig::from_env_or_default(None));
        let tokens = magpie.summary(today, false);
        let top_apps: Vec<serde_json::Value> = snap
            .apps
            .iter()
            .take(6)
            .map(|a| {
                let meta = icons.resolve_meta(&a.app);
                serde_json::json!({
                    "app": a.app,
                    "name": meta.display_name,
                    "seconds": a.seconds,
                })
            })
            .collect();
        let top_name = snap
            .apps
            .first()
            .map(|a| icons.resolve_meta(&a.app).display_name);
        let payload = serde_json::json!({
            "date": snap.date,
            "status": snap.status,
            "active_seconds": snap.active_seconds,
            "active_text": model::format_duration(snap.active_seconds),
            "idle_seconds": snap.idle_seconds,
            "current_app": snap.current_app,
            "current_title": snap.current_title,
            "top_app": top_name,
            "top_app_seconds": snap.apps.first().map(|a| a.seconds).unwrap_or(0.0),
            "top_apps": top_apps,
            "aw": aw,
            "tokens_today": tokens.total_tokens,
            "tokens_text": model::format_tokens(tokens.total_tokens),
            "tokens_available": tokens.available,
            "requests_today": tokens.requests,
        });
        println!("{}", serde_json::to_string(&payload)?);
        return Ok(());
    }
    println!("server  {}", client.health()?);
    println!("date    {}", snap.date);
    println!("status  {}", snap.status);
    println!("active  {}", model::format_duration(snap.active_seconds));
    println!("idle    {}", model::format_duration(snap.idle_seconds));
    let focus = match (&snap.current_app, &snap.current_title) {
        (Some(app), Some(title)) => format!("{app} — {title}"),
        (Some(app), None) => app.clone(),
        _ => "-".to_string(),
    };
    println!("focus   {focus}");
    for app in snap.apps.iter().take(10) {
        println!("{:>9}  {}", model::format_duration(app.seconds), app.app);
    }
    Ok(())
}

fn try_focus_existing_window() -> bool {
    use std::process::Command as Proc;
    let Ok(out) = Proc::new("niri").args(["msg", "-j", "windows"]).output() else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let Ok(windows) = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout) else {
        return false;
    };
    for w in windows {
        if w.get("app_id").and_then(|v| v.as_str()) == Some("tail-dashboard")
            && let Some(id) = w.get("id").and_then(|v| v.as_u64())
        {
            let ok = Proc::new("niri")
                .args(["msg", "action", "focus-window", "--id", &id.to_string()])
                .status()
                .is_ok_and(|s| s.success());
            if ok {
                return true;
            }
        }
    }
    false
}

fn open_dashboard(server: &str, host: &str, magpie_host: Option<&str>) -> Result<()> {
    use std::process::{Command as Proc, Stdio};

    if try_focus_existing_window() {
        return Ok(());
    }

    let exe = std::env::current_exe().context("无法获取 tailctl 可执行文件路径")?;
    let mut cmd = Proc::new(exe);
    cmd.args(["gui", "--server", server, "--host", host]);
    if let Some(mh) = magpie_host {
        cmd.args(["--magpie-host", mh]);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("启动原生 Wayland 仪表盘失败")?;
    Ok(())
}

fn run(args: Args) -> Result<()> {
    match args.command {
        Command::Watch { idle } => tracker::run(&args.server, &args.host, idle),
        Command::Tui { date, refresh } => {
            let client = api::Client::new(&args.server, &args.host)?;
            tui::run(client, date, refresh)
        }
        Command::Gui {
            magpie_host,
            snapshot,
        } => {
            if let Some(path) = snapshot {
                gui::render_snapshot_png(&args.server, &args.host, magpie_host, &path)
            } else {
                gui::run(args.server, args.host, magpie_host)
            }
        }
        Command::Status { json } => {
            let client = api::Client::new(&args.server, &args.host)?;
            status(&client, json)
        }
        Command::Serve {
            listen,
            magpie_host,
        } => web::run(web::ServerConfig {
            listen,
            aw_url: args.server,
            host: args.host,
            magpie: magpie::MagpieConfig::from_env_or_default(magpie_host),
        }),
        Command::Open { magpie_host } => {
            open_dashboard(&args.server, &args.host, magpie_host.as_deref())
        }
        Command::Update { check, tag } => update::run(check, tag.as_deref()),
        Command::Donut { out, size } => gui::render_donut_png(&args.server, &args.host, &out, size),
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match Args::parse(&argv) {
        Ok(args) => args,
        Err(err) => {
            eprintln!("tailctl: {err:#}");
            std::process::exit(2);
        }
    };
    if let Err(err) = run(args) {
        eprintln!("tailctl: {err:#}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(tokens: &[&str]) -> Result<Command> {
        let argv: Vec<String> = tokens.iter().map(|t| t.to_string()).collect();
        Ok(Args::parse(&argv)?.command)
    }

    #[test]
    fn bare_invocation_opens_today() {
        let Command::Tui { refresh, .. } = parse(&[]).unwrap() else {
            panic!("默认应为 tui");
        };
        assert_eq!(refresh, 1);
    }

    #[test]
    fn subcommand_options_do_not_leak() {
        assert!(parse(&["watch", "--refresh", "3"]).is_err());
        assert!(parse(&["status", "--date", "2026-01-01"]).is_err());
        assert!(parse(&["tui", "--idle", "5"]).is_err());
        assert!(parse(&["tui", "status"]).is_err());
    }

    #[test]
    fn zero_and_malformed_numbers_are_rejected() {
        assert!(parse(&["watch", "--idle", "0"]).is_err());
        assert!(parse(&["--refresh", "fast"]).is_err());
        assert!(parse(&["--date", "2026-13-40"]).is_err());
    }
}
