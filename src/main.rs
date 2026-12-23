//! tailctl — niri 时间采集器 + ActivityWatch 终端看板。

mod domain;
mod infra;
mod noctalia;
mod service;
mod tracker;
mod tui;
mod ui;
mod web;

use domain::format_duration;
use infra::archive;
use infra::{aw::AwClient, icons::IconResolver, update};
use service::{DashboardService, QuotaRequest};
use std::io::{self, Write};
use std::sync::Arc;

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
  tailctl donut --out PATH [--size N] [--no-labels] [--series HEX,...]
                                                          生成今日应用占比环形图 PNG（2x HiDPI；--no-labels 仅输出透明环，--series 覆盖切片颜色）
  tailctl update [--check] [--tag vX.Y.Z]                  从 GitHub Releases 更新到 ~/.local/bin/tailctl
  tailctl serve [--listen HOST:PORT] [--magpie-host HOST]  可选：启动本地 Web/HTTP API 服务
  tailctl [tui] [--date YYYY-MM-DD] [--refresh 秒]         终端看板（默认今天）
  tailctl watch [--idle 秒]                                后台采集器（需 niri 会话）
  tailctl status [--json]                                  一次性摘要（支持 JSON 输出）
  tailctl quota [--json] [--magpie-host HOST]              查询 Antigravity 与 Magpie 各账户额度
    [--date YYYY-MM-DD | --cached | --passive | --refresh-codex] [--rings DIR]
                                                           指定日期或 --cached 纯本地离线读取（可跨午夜回退），预览不启动 agy，生成额度环图时输出 JSON
  tailctl quota --statusline                               从 agy 状态行标准输入记录额度（离线）
  tailctl quota --use-codex-reset TARGET --confirm         消耗所选账号最先到期的 1 张重置卡（不可撤销）
  tailctl export [--date YYYY-MM-DD] [--json]              输出应用 CSV 或完整看板 JSON（默认今天）
  tailctl archive [--dir PATH] [--date YYYY-MM-DD | --days N | --backfill-days N]
                 [--commit] [--push] [--json]               生成个人数据归档与 rollups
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
    Quota {
        request: QuotaRequest,
        magpie_host: Option<String>,
        rings: Option<String>,
        json: bool,
    },
    QuotaStatusLine,
    UseCodexReset {
        target: String,
    },
    Export {
        date: NaiveDate,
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
        opts: ui::DonutOptions,
    },
    Archive {
        dir: Option<String>,
        date: Option<NaiveDate>,
        days: u64,
        backfill_days: Option<u64>,
        commit: bool,
        push: bool,
        json: bool,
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
        let mut tokens = argv.iter().map(String::as_str);
        let mut command = None;
        let mut options = std::collections::HashMap::new();
        while let Some(arg) = tokens.next() {
            let value = match arg {
                "--help" | "-h" => {
                    println!("{USAGE}");
                    std::process::exit(0);
                }
                "--version" | "-V" => {
                    println!("tailctl {}", env!("CARGO_PKG_VERSION"));
                    std::process::exit(0);
                }
                "--json" | "--check" | "--statusline" | "--passive" | "--cached"
                | "--refresh-codex" | "--confirm" | "--no-labels" | "--commit" | "--push" => "",
                "--server" | "--host" | "--date" | "--refresh" | "--idle" | "--listen"
                | "--magpie-host" | "--tag" | "--snapshot" | "--out" | "--size" | "--rings"
                | "--series" | "--use-codex-reset" | "--dir" | "--days" | "--backfill-days" => {
                    tokens
                        .next()
                        .with_context(|| format!("`{arg}` 需要一个值\n\n{USAGE}"))?
                }
                _ if !arg.starts_with('-') && command.is_none() => {
                    command = Some(arg);
                    continue;
                }
                _ => bail!("未知或重复的参数 `{arg}`\n\n{USAGE}"),
            };
            if options.insert(arg, value).is_some()
                && matches!(arg, "--use-codex-reset" | "--confirm")
            {
                bail!("重复的用卡参数 `{arg}`");
            }
        }
        let server = options
            .remove("--server")
            .unwrap_or(DEFAULT_SERVER)
            .to_owned();
        let host = options
            .remove("--host")
            .map_or_else(hostname, str::to_owned);
        let name = command.unwrap_or("tui");
        let mut take = |key: &str| options.remove(key);
        let command = match name {
            "tui" => Command::Tui {
                date: parse_date(take("--date"))?,
                refresh: parse_num::<NonZeroU64>(take("--refresh").unwrap_or("1"), "--refresh")?
                    .get(),
            },
            "gui" => Command::Gui {
                magpie_host: take("--magpie-host").map(str::to_owned),
                snapshot: take("--snapshot").map(str::to_owned),
            },
            "donut" => Command::Donut {
                out: take("--out")
                    .context("`donut` 需要 `--out PATH`")?
                    .to_owned(),
                opts: ui::DonutOptions {
                    size: parse_num::<NonZeroU32>(take("--size").unwrap_or("116"), "--size")?.get(),
                    no_labels: take("--no-labels").is_some(),
                    series: take("--series").map(ui::parse_series_colors).transpose()?,
                },
            },
            "watch" => Command::Watch {
                idle: parse_num::<NonZeroU32>(take("--idle").unwrap_or("180"), "--idle")?.get(),
            },
            "status" => Command::Status {
                json: take("--json").is_some(),
            },
            "quota" if take("--statusline").is_some() => Command::QuotaStatusLine,
            "quota" if take("--confirm").is_some() => {
                let target = take("--use-codex-reset")
                    .filter(|v| v.len() == 16 && v.bytes().all(|b| b.is_ascii_hexdigit()))
                    .context("需要确认有效的 Codex 重置卡")?;
                Command::UseCodexReset {
                    target: target.to_owned(),
                }
            }
            "quota" => Command::Quota {
                request: if let Some(day) = take("--date") {
                    QuotaRequest::History(parse_date(Some(day))?)
                } else if take("--cached").is_some() {
                    QuotaRequest::Cached(today())
                } else if take("--refresh-codex").is_some() {
                    QuotaRequest::RefreshCodex
                } else if take("--passive").is_some() {
                    QuotaRequest::Preview
                } else {
                    QuotaRequest::Live
                },
                magpie_host: take("--magpie-host").map(str::to_owned),
                rings: take("--rings").map(str::to_owned),
                json: take("--json").is_some(),
            },
            "export" => Command::Export {
                date: parse_date(take("--date"))?,
                json: take("--json").is_some(),
            },
            "serve" => Command::Serve {
                listen: take("--listen").unwrap_or(DEFAULT_WEB_LISTEN).to_owned(),
                magpie_host: take("--magpie-host").map(str::to_owned),
            },
            "open" => Command::Open {
                magpie_host: take("--magpie-host").map(str::to_owned),
            },
            "archive" => Command::Archive {
                dir: take("--dir").map(str::to_owned),
                date: take("--date").map(|v| parse_date(Some(v))).transpose()?,
                days: parse_num::<u64>(take("--days").unwrap_or("2"), "--days")?,
                backfill_days: take("--backfill-days")
                    .map(|v| parse_num::<u64>(v, "--backfill-days"))
                    .transpose()?,
                commit: take("--commit").is_some(),
                push: take("--push").is_some(),
                json: take("--json").is_some(),
            },
            "update" => Command::Update {
                check: take("--check").is_some(),
                tag: take("--tag").map(str::to_owned),
            },
            _ => bail!("未知命令 `{name}`\n\n{USAGE}"),
        };
        if let Some(flag) = options.keys().next() {
            bail!("`{name}` 不接受 `{flag}`\n\n{USAGE}");
        }
        Ok(Self {
            command,
            server,
            host,
        })
    }
}

fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

fn parse_date(raw: Option<&str>) -> Result<NaiveDate> {
    match raw {
        Some(raw) => NaiveDate::parse_from_str(raw, "%Y-%m-%d")
            .with_context(|| format!("无效日期 `{raw}`，应为 YYYY-MM-DD")),
        None => Ok(today()),
    }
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

fn print_json(value: &impl serde::Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, value)?;
    Ok(writeln!(out)?)
}

fn status(client: &AwClient) -> Result<()> {
    let snap = client.snapshot(today())?;
    println!("server  {}", client.health()?);
    println!("date    {}", snap.date);
    println!("status  {}", snap.status);
    println!("active  {}", format_duration(snap.active_seconds));
    println!("idle    {}", format_duration(snap.idle_seconds));
    match (snap.current_app, snap.current_title) {
        (Some(app), Some(title)) => println!("focus   {app} — {title}"),
        (Some(app), None) => println!("focus   {app}"),
        _ => println!("focus   -"),
    }
    for app in snap.apps.iter().take(10) {
        println!("{:>9}  {}", format_duration(app.seconds), app.app);
    }
    Ok(())
}

fn print_quota(report: &domain::quota::QuotaReport) {
    for warning in &report.warnings {
        eprintln!("{warning}，仅显示可用快照");
    }
    for (name, day) in [
        ("Antigravity", &report.antigravity),
        ("Magpie", &report.magpie),
    ] {
        let Some(day) = day else { continue };
        println!(
            "{name}  {} – {}  ·  {}",
            day.first_observed_at.format("%Y-%m-%d %H:%M:%S"),
            day.observed_at.format("%H:%M:%S %:z"),
            day.limit_note()
        );
        for w in &day.windows {
            if w.window == "balance" {
                println!("{} · 账户余额 {}", w.group, w.remaining());
            } else {
                println!(
                    "{} · {}   剩余 {}   窗口已用 {}   当日观测消耗 {}   重置 {}",
                    w.group,
                    w.period(),
                    w.remaining(),
                    w.used(),
                    w.observed_usage(),
                    w.reset_label()
                );
            }
        }
    }
    println!("仅统计当日同一窗口内观测到的下降量，— 表示数据不足。各窗口独立。");
}

fn quota_statusline() -> Result<()> {
    let input = io::read_to_string(io::stdin().lock())?;
    if let Some(day) = DashboardService::quota_statusline(input.as_bytes())? {
        let mut out = io::stdout().lock();
        for (i, w) in day.windows.iter().enumerate() {
            if i > 0 {
                write!(out, "  ·  ")?;
            }
            write!(out, "{} {}", w.id, w.remaining())?;
        }
        writeln!(out)?;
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
    let client = || AwClient::new(&args.server, &args.host);
    let service = |magpie_host| {
        DashboardService::new(
            &args.server,
            &args.host,
            magpie_host,
            Arc::new(IconResolver::new()),
        )
    };
    match args.command {
        Command::Watch { idle } => tracker::run(&args.server, &args.host, idle),
        Command::Tui { date, refresh } => tui::run(client()?, date, refresh),
        Command::Gui {
            magpie_host,
            snapshot,
        } => match snapshot {
            Some(path) => ui::render_snapshot_png(service(magpie_host)?, &path),
            None => ui::run(service(magpie_host)?),
        },
        Command::QuotaStatusLine => quota_statusline(),
        Command::UseCodexReset { target } => {
            use infra::magpie::{MagpieClient, MagpieConfig};
            MagpieClient::new(MagpieConfig::from_env_or_default(None)).use_codex_reset(&target)?;
            println!("已使用 1 张重置卡");
            Ok(())
        }
        Command::Quota {
            request,
            magpie_host,
            rings,
            json,
        } => {
            let report = service(magpie_host)?.quota(request)?;
            if let Some(dir) = &rings {
                let mut preview = serde_json::to_value(&report)?;
                let rendered = ui::render_quota_rings(&report, dir)?;
                preview["ring_tips"] = rendered.tips.into();
                preview["ring_resets"] = rendered.resets.into();
                print_json(&preview)
            } else if json {
                print_json(&report)
            } else {
                print_quota(&report);
                Ok(())
            }
        }
        Command::Status { json: false } => status(&client()?),
        Command::Status { json: true } => {
            print_json(&service(None)?.load_bar_summary(today(), true)?)
        }
        Command::Export { date, json: true } => {
            print_json(&service(None)?.load_dashboard(date, 7, true, false)?)
        }
        Command::Export { date, json: false } => {
            let csv = service(None)?.load_csv(date)?;
            Ok(io::stdout().lock().write_all(csv.as_bytes())?)
        }
        Command::Serve {
            listen,
            magpie_host,
        } => web::run(listen, service(magpie_host)?),
        Command::Open { magpie_host } => {
            open_dashboard(&args.server, &args.host, magpie_host.as_deref())
        }
        Command::Update { check, tag } => update::run(check, tag.as_deref()),
        Command::Donut { out, opts } => ui::render_donut_png(&client()?, &out, &opts),
        Command::Archive {
            dir,
            date,
            days,
            backfill_days,
            commit,
            push,
            json,
        } => {
            let root = archive::resolve_archive_dir(dir.as_deref());
            let end = today();
            let dates = if let Some(date) = date {
                vec![date]
            } else {
                let start = if let Some(n) = backfill_days {
                    archive::clamp_backfill_start(n, end, service(None)?.earliest_data_date(end))
                } else {
                    end.checked_sub_days(chrono::Days::new(days.saturating_sub(1)))
                        .unwrap_or(end)
                };
                let mut dates = Vec::new();
                let mut current = start;
                while current <= end {
                    dates.push(current);
                    current = current.succ_opt().context("日期范围溢出")?;
                }
                dates
            };
            let mut summary = service(None)?.archive_dates(&dates, &root, 8.0)?;
            let (committed, pushed) = archive::git_archive(&root, commit, push, end)?;
            summary.committed = committed;
            summary.pushed = pushed;
            if json {
                print_json(&summary)
            } else {
                println!(
                    "已归档 {} 天，写入 {} 个文件，更新 {} 个 rollup",
                    summary.dates_archived.len(),
                    summary.files_written,
                    summary.rollups_updated.len()
                );
                Ok(())
            }
        }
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
    fn export_accepts_historical_dates_and_rejects_unrelated_flags() {
        let date = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
        assert!(
            matches!(parse(&["--date", "2024-02-29", "export", "--json"]), Ok(Command::Export { date: d, json: true }) if d == date)
        );
        assert!(matches!(
            parse(&["export"]),
            Ok(Command::Export { json: false, .. })
        ));
        assert!(parse(&["export", "--refresh", "1"]).is_err());
        assert!(parse(&["export", "--date", "2025-02-29"]).is_err());
    }

    #[test]
    fn archive_accepts_all_flags_and_parses_ranges() {
        let command = parse(&[
            "archive",
            "--dir",
            "/tmp/archive",
            "--date",
            "2026-12-22",
            "--days",
            "4",
            "--backfill-days",
            "365",
            "--commit",
            "--push",
            "--json",
        ])
        .unwrap();
        assert!(
            matches!(command, Command::Archive { dir: Some(dir), date: Some(date), days: 4, backfill_days: Some(365), commit: true, push: true, json: true } if dir == "/tmp/archive" && date == NaiveDate::from_ymd_opt(2026, 12, 22).unwrap())
        );
    }

    #[test]
    fn archive_directory_resolution_prefers_cli_path() {
        assert_eq!(
            archive::resolve_archive_dir(Some("/tmp/tail-archive")),
            std::path::PathBuf::from("/tmp/tail-archive")
        );
    }

    #[test]
    fn quota_distinguishes_live_history_and_passive_input() {
        assert!(matches!(
            parse(&["quota", "--json"]),
            Ok(Command::Quota {
                request: QuotaRequest::Live,
                json: true,
                ..
            })
        ));
        assert!(matches!(
            parse(&["quota", "--date", "2024-02-29"]),
            Ok(Command::Quota {
                request: QuotaRequest::History(_),
                ..
            })
        ));
        assert!(matches!(
            parse(&["quota", "--statusline"]),
            Ok(Command::QuotaStatusLine)
        ));
        assert!(parse(&["quota", "--date", "2025-02-29"]).is_err());
        assert!(parse(&["quota", "--statusline", "--date", "2024-02-29"]).is_err());
        assert!(matches!(
            parse(&["quota", "--magpie-host", "remote", "--rings", "dir", "--passive"]),
            Ok(Command::Quota { request: QuotaRequest::Preview, magpie_host: Some(h), rings: Some(_), .. }) if h == "remote"
        ));
        assert!(parse(&["quota", "--statusline", "--magpie-host", "remote"]).is_err());
        assert!(parse(&["quota", "--refresh-codex", "--rings", "dir"]).is_ok());
        assert!(parse(&["quota", "--refresh-codex", "--passive"]).is_err());
        assert!(parse(&["quota", "--refresh-codex", "--date", "2026-12-15"]).is_err());
        assert!(parse(&["quota", "--date", "2026-12-15", "--passive"]).is_err());
        assert!(parse(&["status", "--statusline"]).is_err());
    }

    #[test]
    fn quota_cached_flag_maps_to_cached_request_and_rejects_conflicts() {
        assert!(matches!(
            parse(&["quota", "--cached"]),
            Ok(Command::Quota {
                request: QuotaRequest::Cached(d),
                rings: None,
                json: false,
                ..
            }) if d == today()
        ));
        assert!(matches!(
            parse(&[
                "quota",
                "--cached",
                "--rings",
                "/tmp/rings",
                "--json",
                "--magpie-host",
                "remote"
            ]),
            Ok(Command::Quota {
                request: QuotaRequest::Cached(d),
                magpie_host: Some(h),
                rings: Some(r),
                json: true,
            }) if d == today() && h == "remote" && r == "/tmp/rings"
        ));
        assert!(parse(&["quota", "--cached", "--date", "2026-12-15"]).is_err());
        assert!(parse(&["quota", "--cached", "--passive"]).is_err());
        assert!(parse(&["quota", "--cached", "--refresh-codex"]).is_err());
        assert!(parse(&["quota", "--cached", "--statusline"]).is_err());
        assert!(parse(&["status", "--cached"]).is_err());
    }

    #[test]
    fn quota_redemption_needs_a_target_and_explicit_confirmation() {
        let target = "abcde01234567890";
        assert!(matches!(
            parse(&["quota", "--use-codex-reset", target, "--confirm"]),
            Ok(Command::UseCodexReset { .. })
        ));
        assert!(parse(&["quota", "--use-codex-reset", target]).is_err());
        assert!(parse(&["quota", "--confirm"]).is_err());
        assert!(parse(&["quota", "--use-codex-reset", "codex", "--confirm"]).is_err());
        for flag in ["--statusline", "--passive", "--cached", "--json"] {
            assert!(parse(&["quota", "--use-codex-reset", target, "--confirm", flag]).is_err());
        }
    }

    fn donut(tokens: &[&str]) -> Result<Command> {
        let mut argv = ["donut", "--out", "/tmp/x.png"].to_vec();
        argv.extend_from_slice(tokens);
        parse(&argv)
    }

    #[test]
    fn donut_defaults_to_size_116_with_labels_and_no_series() {
        let Command::Donut { opts, .. } = donut(&[]).unwrap() else {
            panic!("donut")
        };
        assert_eq!(opts.size, 116);
        assert!(!opts.no_labels);
        assert!(opts.series.is_none());
        let Command::Donut { opts, .. } = donut(&["--size", "200", "--no-labels"]).unwrap() else {
            panic!()
        };
        assert_eq!(opts.size, 200);
        assert!(opts.no_labels);
        let Command::Donut { opts, .. } = donut(&[
            "--series",
            "#4ECDC4,#67B8E3,#9A98EB,#68CFA5,#E8BC72,#E289AE",
        ])
        .unwrap() else {
            panic!()
        };
        assert_eq!(opts.series.unwrap().len(), 6);
        assert_eq!(opts.size, 116);
    }

    #[test]
    fn donut_rejects_invalid_size_and_series() {
        assert!(donut(&["--size", "0"]).is_err());
        assert!(donut(&["--series", ""]).is_err());
        for bad in ["#4ECDC4,", ",", "#4ECDC", "#4ECDC4G", "4ECDC4"] {
            assert!(donut(&["--series", bad]).is_err(), "{bad}");
        }
        assert!(donut(&["--series"]).is_err());
        assert!(donut(&["--size", "abc"]).is_err());
    }

    #[test]
    fn donut_only_flags_are_rejected_by_other_subcommands() {
        assert!(parse(&["status", "--no-labels"]).is_err());
        assert!(parse(&["status", "--series", "#4ECDC4"]).is_err());
        assert!(parse(&["gui", "--series", "#4ECDC4"]).is_err());
        assert!(parse(&["gui", "--no-labels"]).is_err());
        assert!(parse(&["open", "--no-labels"]).is_err());
    }

    #[test]
    fn zero_and_malformed_numbers_are_rejected() {
        assert!(parse(&["watch", "--idle", "0"]).is_err());
        assert!(parse(&["--refresh", "fast"]).is_err());
        assert!(parse(&["--date", "2026-13-40"]).is_err());
    }
}
