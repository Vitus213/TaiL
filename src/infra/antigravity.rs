//! Only the official CLI talks to Google. The optional status line only reads stdin.
use crate::domain::quota::{Balance, QuotaWindow};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::process::{Command, Stdio};

fn window(id: String, group: String, period: String, mut balance: Balance) -> Result<QuotaWindow> {
    ensure!(
        !id.is_empty()
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_ .".contains(&b))
            && !group.chars().chain(period.chars()).any(char::is_control)
            && balance
                .remaining_fraction
                .is_none_or(|f| (0.0..=1.0).contains(&f))
            && balance.remaining_amount.is_none_or(|n| n >= 0.),
        "Antigravity 额度字段无效"
    );
    if balance.disabled {
        balance.remaining_fraction = None;
        balance.remaining_amount = None;
    }
    Ok(QuotaWindow {
        id,
        group,
        window: period,
        balance,
        ..Default::default()
    })
}

fn parse_usage(input: &[u8]) -> Result<Vec<QuotaWindow>> {
    #[derive(Deserialize)]
    struct Usage {
        status: String,
        command: UsageCommand,
    }
    #[derive(Deserialize)]
    struct UsageCommand {
        name: String,
        data: Groups,
    }
    #[derive(Deserialize)]
    struct Groups {
        groups: Vec<Group>,
    }
    #[derive(Deserialize)]
    struct Group {
        name: String,
        #[serde(default)]
        buckets: Vec<Bucket>,
    }
    #[derive(Deserialize)]
    struct Bucket {
        id: String,
        window: String,
        #[serde(flatten)]
        balance: Balance,
    }

    let usage: Usage = serde_json::from_slice(input)
        .ok()
        .context("无法解析 agy usage 额度")?;
    ensure!(
        usage.status == "SUCCESS" && usage.command.name == "usage",
        "agy 未返回额度"
    );
    let mut windows = Vec::new();
    for group in usage.command.data.groups {
        for b in group.buckets {
            windows.push(window(b.id, group.name.clone(), b.window, b.balance)?);
        }
    }
    ensure!(!windows.is_empty(), "当前登录方式未提供额度窗口");
    Ok(windows)
}

pub fn parse_statusline(input: &[u8]) -> Result<Vec<QuotaWindow>> {
    // Ignore the rest of the session payload, including email, paths and conversation IDs.
    #[derive(Deserialize)]
    struct StatusLine {
        quota: Option<BTreeMap<String, Balance>>,
    }
    let status: StatusLine = serde_json::from_slice(input)
        .ok()
        .context("无效的 agy 状态行")?;
    let mut windows = Vec::new();
    for (id, balance) in status.quota.unwrap_or_default() {
        let (group, period) = id.rsplit_once('-').unwrap_or((&id, ""));
        let group = match group {
            "gemini" => "Gemini Models",
            "3p" => "Claude and GPT models",
            other => other,
        };
        let (group, period) = (group.to_owned(), period.to_owned());
        windows.push(window(id, group, period, balance)?);
    }
    Ok(windows)
}

pub fn query() -> Result<Vec<QuotaWindow>> {
    let result = Command::new("timeout")
        .args(["-k", "2s", "20s", "agy", "usage", "--json"])
        .current_dir("/")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .context("无法运行 coreutils timeout")?;
    match result.status.code() {
        Some(0) => parse_usage(&result.stdout),
        Some(124 | 137) => bail!("agy 查询超时"),
        Some(127) => bail!("未找到官方 Antigravity CLI (agy)"),
        _ => bail!("查询失败，请检查官方 agy usage 命令及登录状态"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_full_balance_is_not_spendable_and_zero_is_real() {
        let windows = parse_usage(
            br#"{
          "status":"SUCCESS", "usage":{"total_tokens":1234},
          "command":{"name":"usage","data":{"groups":[{"name":"Claude and GPT models","buckets":[
            {"id":"3p-weekly","window":"weekly","remaining_fraction":0},
            {"id":"3p-5h","window":"5h","disabled":true,"remaining_fraction":1},
            {"id":"other","window":"weekly"}
          ]}]}}
        }"#,
        )
        .unwrap();
        assert_eq!(windows[0].remaining(), "0.00%");
        assert_eq!(windows[1].remaining(), "已停用");
        assert!(windows[1].balance.remaining_fraction.is_none());
        assert_eq!(windows[2].remaining(), "未知");
        assert_eq!(windows[2].used(), "—");
    }

    #[test]
    fn passive_input_retains_only_quota_and_supports_counts() {
        let rows = parse_statusline(
            br#"{
            "email":"private@example.com", "transcript_path":"/private", "session_id":"private",
            "quota":{"gemini-weekly":{"remaining_amount":42,"extra":"private"}}
        }"#,
        )
        .unwrap();
        let raw = serde_json::to_string(&rows).unwrap();
        assert!(!raw.contains("private"));
        assert_eq!(rows[0].remaining(), "42");
        assert_eq!(rows[0].used(), "—");
        assert!(parse_statusline(b"{}").unwrap().is_empty());
    }

    #[test]
    fn malformed_input_cannot_overwrite_quota_or_leak_raw_errors() {
        for json in [
            r#"{"quota":{"gemini-5h":{"remaining_fraction":-0.01}}}"#,
            r#"{"quota":{"gemini-5h":{"remaining_fraction":1.001}}}"#,
            r#"{"quota":{"gemini-5h":{"remaining_fraction":"private"}}}"#,
            r#"{"quota":{"invalid\u001b":{"remaining_amount":42}}}"#,
        ] {
            let error = parse_statusline(json.as_bytes()).unwrap_err();
            assert!(!format!("{error:#}").contains("private"));
        }
        assert!(parse_usage(br#"{"status":"ERROR","response":"private"}"#).is_err());
    }
}
