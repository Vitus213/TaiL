//! tailctl — niri 时间采集器 + ActivityWatch 终端看板。

mod api;
mod model;
mod tracker;
mod tui;

use anyhow::{Context, Result, bail};
use chrono::NaiveDate;
use std::num::{NonZeroU32, NonZeroU64};

const DEFAULT_SERVER: &str = "http://127.0.0.1:5600";
const USAGE: &str = "\
tailctl — niri 时间记录与 ActivityWatch 终端看板

用法：
  tailctl [tui] [--date YYYY-MM-DD] [--refresh 秒]   终端看板（默认今天）
  tailctl watch [--idle 秒]                          后台采集器（需 niri 会话）
  tailctl status                                      一次性文本摘要
  tailctl --help | --version

全局选项：
  --server URL   ActivityWatch 服务地址（默认 http://127.0.0.1:5600）
  --host NAME    bucket 主机名（默认本机 hostname）";

#[derive(Debug)]
enum Command {
    Tui { date: NaiveDate, refresh: u64 },
    Watch { idle: u32 },
    Status,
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
                "tui" | "watch" | "status" if command.is_none() => command = Some(token.as_str()),
                other => bail!("未知或重复的参数 `{other}`\n\n{USAGE}"),
            }
        }

        let command = match (command.unwrap_or("tui"), date, refresh, idle) {
            ("tui", date, refresh, None) => Command::Tui {
                date: date.unwrap_or_else(|| chrono::Local::now().date_naive()),
                refresh: refresh.unwrap_or(1),
            },
            ("tui", _, _, Some(_)) => bail!("`tui` 只接受 `--date` 与 `--refresh`\n\n{USAGE}"),
            ("watch", None, None, Some(idle)) => Command::Watch { idle },
            ("watch", _, _, _) => bail!("`watch` 只接受 `--idle`\n\n{USAGE}"),
            ("status", None, None, None) => Command::Status,
            ("status", _, _, _) => bail!("`status` 不接受额外选项\n\n{USAGE}"),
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

fn status(client: &api::Client) -> Result<()> {
    let snap = client.snapshot(chrono::Local::now().date_naive())?;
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

fn run(args: Args) -> Result<()> {
    match args.command {
        Command::Watch { idle } => tracker::run(&args.server, &args.host, idle),
        Command::Tui { date, refresh } => {
            let client = api::Client::new(&args.server, &args.host)?;
            tui::run(client, date, refresh)
        }
        Command::Status => {
            let client = api::Client::new(&args.server, &args.host)?;
            status(&client)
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
    fn zero_and_malformed_numbers_are_rejected() {
        assert!(parse(&["watch", "--idle", "0"]).is_err());
        assert!(parse(&["--refresh", "fast"]).is_err());
        assert!(parse(&["--date", "2026-13-40"]).is_err());
    }
}
