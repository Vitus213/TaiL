//! Magpie quota snapshots and explicitly confirmed Codex resets. Logins stay in Magpie.
mod reset;
use super::{MagpieClient, cache_key};
use crate::domain::quota::{Balance, CodexQuota, QuotaDay, QuotaIssue, QuotaWindow};
use crate::infra::quota_store;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, Local, NaiveDate};
use serde::Deserialize;
use std::process::{Command, Stdio};

#[derive(Deserialize)]
struct Card {
    provider: String,
    #[serde(default)]
    kind: String,
    error: Option<String>,
    plan: Option<String>,
    until: Option<String>,
    resets: Option<Resets>,
    #[serde(default)]
    user: String,
    #[serde(default)]
    windows: Vec<Window>,
    balance: Option<String>,
    #[serde(rename = "readAt")]
    read_at: Option<DateTime<FixedOffset>>,
}

#[derive(Deserialize)]
struct Resets {
    count: Option<u32>,
    until: Option<String>,
    each: Option<Vec<ResetCard>>,
}

#[derive(Deserialize)]
struct ResetCard {
    id: Option<String>,
    until: Option<String>,
}

fn timestamp(raw: Option<&str>) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw?)
        .ok()
        .map(|t| t.timestamp())
}

fn classify_error(error: Option<&str>) -> Option<QuotaIssue> {
    let message = error?.trim();
    if message.is_empty() {
        return None;
    }
    let lower = message.to_ascii_lowercase();
    let auth = [
        "signed out",
        "sign in",
        "sign-in",
        "revoked",
        "unauthorized",
        "reauth",
        "token refresh",
        "expired token",
        "401",
        "login",
    ]
    .iter()
    .any(|needle| lower.contains(needle));
    Some(if auth {
        QuotaIssue::AuthRequired
    } else {
        QuotaIssue::Unavailable
    })
}

impl Card {
    fn codex_quota(&self, credits: bool) -> CodexQuota {
        let mut expiries = Vec::new();
        if let Some(resets) = &self.resets {
            if let Some(cards) = &resets.each {
                expiries.extend(cards.iter().filter_map(|c| timestamp(c.until.as_deref())));
            }
            // The summary is the soonest expiry, not an additional card.
            if let Some(first) = timestamp(resets.until.as_deref())
                && !expiries.contains(&first)
            {
                expiries.push(first);
            }
            expiries.sort_unstable();
        }
        CodexQuota {
            credits,
            subscription_until: timestamp(self.until.as_deref()),
            reset_card_count: self.resets.as_ref().and_then(|r| r.count),
            reset_card_expiries: expiries,
            reset_target: self.reset_target(Local::now().timestamp()),
        }
    }
}

#[derive(Deserialize, PartialEq)]
struct Window {
    name: String,
    remaining: Option<f64>,
    used: Option<f64>,
    #[serde(default)]
    credits: bool,
    #[serde(rename = "resetsAt")]
    reset: Option<DateTime<FixedOffset>>,
}

// Magpie can report the same plan under an unlabelled GLM route and a named
// Zhipu account. Keep the named account and its balance. A percentage alone
// cannot identify a plan, especially when every exhausted account reads 0%.
fn duplicates_zhipu_plan(card: &Card, cards: &[Card]) -> bool {
    if card.provider != "glm"
        || card.kind != "plan"
        || !card.user.is_empty()
        || card.balance.is_some()
        || card.plan.as_deref().is_none_or(str::is_empty)
        || card.until.as_deref().is_none_or(str::is_empty)
        || !card
            .windows
            .iter()
            .any(|w| w.name == "7 days" && w.reset.is_some())
        || card
            .windows
            .iter()
            .any(|w| w.remaining.is_none() && w.used.is_none())
    {
        return false;
    }
    cards
        .iter()
        .filter(|other| {
            other.provider == "zhipu"
                && other.kind == "plan"
                && !other.user.is_empty()
                && other.plan == card.plan
                && other.until == card.until
                && other.windows.len() == card.windows.len()
                && card.windows.iter().all(|w| other.windows.contains(w))
        })
        .take(2)
        .count()
        == 1
}

#[derive(Deserialize)]
struct Gateway {
    data: Vec<Card>,
}

fn parse(input: &[u8]) -> Result<Vec<QuotaWindow>> {
    parse_cards(gateway_cards(input)?)
}

fn gateway_cards(input: &[u8]) -> Result<Vec<Card>> {
    Ok(serde_json::from_slice::<Gateway>(input)
        .ok()
        .context("Magpie 网关额度格式无效")?
        .data)
}

fn merge_codex(gateway: &[u8], fresh: &[u8]) -> Result<Vec<QuotaWindow>> {
    let mut cards = gateway_cards(gateway)?;
    let refreshed: Vec<Card> = serde_json::from_slice(fresh)
        .ok()
        .context("Codex 刷新格式无效")?;
    ensure!(
        !refreshed.is_empty()
            && refreshed.iter().all(|c| {
                c.provider == "codex"
                    && c.error.as_deref().unwrap_or_default().is_empty()
                    && c.read_at.is_some()
                    && !c.windows.is_empty()
            }),
        "Codex 刷新失败"
    );
    // A partial result must not renumber accounts or restore an older reading.
    ensure!(
        cards.iter().filter(|c| c.provider == "codex").all(|old| {
            refreshed.iter().any(|new| {
                (old.user.is_empty() || new.user == old.user) && new.read_at >= old.read_at
            })
        }),
        "Codex 账号或采样时间不匹配"
    );
    cards.retain(|c| c.provider != "codex");
    cards.extend(refreshed);
    parse_cards(cards)
}

fn parse_cards(mut cards: Vec<Card>) -> Result<Vec<QuotaWindow>> {
    // Provider order changes with activity. Match a plan and its credit by the same user,
    // but only expose the provider ID and a local ordinal, never a login, alias or error.
    cards.retain(|card| {
        !card.provider.is_empty()
            && card
                .provider
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    });
    cards.sort_by(|a, b| a.provider.cmp(&b.provider).then(a.user.cmp(&b.user)));
    let mut rows = Vec::new();
    for provider in cards.chunk_by(|a, b| a.provider == b.provider) {
        let accounts = provider.chunk_by(|a, b| a.user == b.user);
        let multiple = provider[0].user != provider[provider.len() - 1].user;
        for (index, account) in accounts.enumerate() {
            let group = if multiple {
                format!("{} #{}", account[0].provider, index + 1)
            } else {
                account[0].provider.clone()
            };
            for card in account {
                if duplicates_zhipu_plan(card, &cards) {
                    continue;
                }
                let row = |period: &str, credits: bool| QuotaWindow {
                    id: format!("{group}/{period}"),
                    group: group.clone(),
                    window: period.to_owned(),
                    read_at: card.read_at,
                    codex: (card.provider == "codex").then(|| Box::new(card.codex_quota(credits))),
                    ..Default::default()
                };
                for window in &card.windows {
                    let period = match window.name.as_str() {
                        "5 hours" | "5h" => "5h",
                        "7 days" | "week" | "weekly" => "weekly",
                        "24 hours" | "day" | "daily" => "daily",
                        value if value.contains('@') || value.chars().any(char::is_control) => {
                            "unknown"
                        }
                        other => other,
                    };
                    // Magpie reports percentages, even 1 means one percent.
                    let remaining_fraction = window
                        .remaining
                        .or_else(|| window.used.map(|n| 100. - n))
                        .filter(|n| (0.0..=100.0).contains(n))
                        .map(|n| n / 100.);
                    rows.push(QuotaWindow {
                        balance: Balance {
                            remaining_fraction,
                            reset_time: match window.reset {
                                Some(t) if card.provider == "codex" => {
                                    Some(t.with_timezone(&Local).fixed_offset())
                                }
                                other => other,
                            },
                            ..Default::default()
                        },
                        ..row(period, window.credits)
                    });
                }
                if let Some(balance) = card.balance.as_deref().filter(|s| {
                    !s.is_empty() && !s.contains('@') && !s.chars().any(char::is_control)
                }) {
                    rows.push(QuotaWindow {
                        credit: Some(balance.to_owned()),
                        ..row("balance", false)
                    });
                } else if card.windows.is_empty() {
                    rows.push(QuotaWindow {
                        issue: classify_error(card.error.as_deref()),
                        ..row(
                            if card.kind == "balance" {
                                "balance"
                            } else {
                                "unknown"
                            },
                            false,
                        )
                    });
                }
            }
        }
    }
    ensure!(!rows.is_empty(), "Magpie 未提供额度");
    Ok(rows)
}

impl MagpieClient {
    pub fn quota_source(&self) -> Option<String> {
        self.config
            .enabled
            .then(|| format!("magpie-{:016x}", cache_key(&self.config)))
    }

    pub fn quotas(&self, source: &str, date: NaiveDate, force: bool) -> Result<QuotaDay> {
        if !force
            && let Some(day) = quota_store::history(source, date)?
            && (0..60).contains(&(Local::now().fixed_offset() - day.observed_at).num_seconds())
        {
            return Ok(day);
        }
        quota_store::record(source, parse(&self.gateway_quotas()?)?, false)
    }

    pub fn refresh_codex(&self, source: &str) -> Result<QuotaDay> {
        let gateway = self.gateway_quotas()?;
        let mut command = self.host_command("20s");
        // Non-interactive SSH may otherwise pick an older CLI that drops window credits.
        if self.remote_host().is_some() {
            command.arg(r#"PATH="$HOME/.local/bin:$PATH""#);
        }
        let output = command
            .args(["magpie", "quota", "refresh", "codex", "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()?;
        ensure!(output.status.success(), "Codex 刷新失败");
        quota_store::record(source, merge_codex(&gateway, &output.stdout)?, false)
    }

    fn remote_host(&self) -> Option<&str> {
        self.config
            .host
            .as_deref()
            .filter(|h| !matches!(*h, "local" | "localhost"))
    }

    fn host_command(&self, deadline: &str) -> Command {
        let mut cmd = Command::new("timeout");
        cmd.args(["-k", "1s", deadline]);
        if let Some(host) = self.remote_host() {
            cmd.args([
                "ssh",
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=3",
                "--",
                host,
            ]);
        }
        cmd
    }

    fn gateway_quotas(&self) -> Result<Vec<u8>> {
        // Always contact loopback on the configured host. No redirects, curlrc or proxy.
        let output = self
            .host_command("12s")
            .args([
                "curl",
                "-q",
                "--noproxy",
                "127.0.0.1",
                "--max-time",
                "10",
                "-fsS",
                "http://127.0.0.1:3425/v1/magpie/quotas",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()?;
        ensure!(output.status.success(), "Magpie 额度查询失败");
        Ok(output.stdout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_codex_replaces_old_inventory_and_keeps_other_providers() {
        let old = br#"{"data":[{"provider":"codex","resets":{"count":1},"windows":[{"name":"7 days","remaining":0}]},{"provider":"zhipu","windows":[{"name":"5h","remaining":42}]}]}"#;
        let fresh = br#"[{"provider":"codex","user":"private","readAt":"2026-12-17T14:02:11+08:00","windows":[{"name":"7 days","remaining":100}]}]"#;
        let rows = merge_codex(old, fresh).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].remaining(), "100.00%");
        assert_eq!(rows[0].codex.as_ref().unwrap().reset_card_count, None);
        assert_eq!(rows[1].remaining(), "42.00%");
        assert!(!serde_json::to_string(&rows).unwrap().contains("private"));
        for bad in [
            "[]",
            r#"[{"provider":"codex","error":"private"}]"#,
            r#"[{"provider":"other"}]"#,
        ] {
            assert!(merge_codex(old, bad.as_bytes()).is_err());
        }
    }

    #[test]
    fn codex_credits_follow_the_refreshed_window_through_cache() {
        let gateway = br#"{"data":[{"provider":"codex","windows":[
            {"name":"5 hours","remaining":0,"credits":true}]}]}"#;
        let fresh = br#"[{"provider":"codex","readAt":"2026-12-25T02:43:23Z","windows":[
            {"name":"5 hours","remaining":0,"holdsWhy":"credits"},
            {"name":"7 days","used":100,"credits":true}]}]"#;
        assert!(parse(gateway).unwrap()[0].credits_available());
        let rows = merge_codex(gateway, fresh).unwrap();
        let saved = serde_json::to_vec(&rows).unwrap();
        let cached: Vec<QuotaWindow> = serde_json::from_slice(&saved).unwrap();
        assert!(!cached[0].credits_available());
        assert!(cached[1].credits_available());
        assert_eq!(cached[1].remaining(), "0.00%");
    }

    #[test]
    fn gateway_includes_subscription_only_accounts_and_unavailable_balances() {
        let input = br#"{"object":"list","data":[
            {"provider":"codex","kind":"subscription","pin":"private-id","user":"private-login",
             "windows":[{"name":"7 days","remaining":98,"used":2}]},
            {"provider":"newapi","kind":"balance","windows":[],"error":"private-error"}
        ]}"#;
        let rows = parse(input).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].window, "weekly");
        assert_eq!(rows[0].remaining(), "98.00%");
        assert_eq!(rows[1].window, "balance");
        assert_eq!(rows[1].remaining(), "获取失败");
        assert_eq!(
            rows[1].issue,
            Some(crate::domain::quota::QuotaIssue::Unavailable)
        );
        assert!(!serde_json::to_string(&rows).unwrap().contains("private"));
    }

    #[test]
    fn reset_selection_requires_the_same_account_credit_and_windows() {
        let mut raw = serde_json::json!({
            "provider":"codex", "kind":"subscription", "user":"one@example.org",
            "resets":{"count":2, "each":[{"id":"private-first","until":"2030-01-01T00:01:00Z"},
                {"id":"private-second","until":"2030-01-05T00:01:00Z"}]},
            "windows":[{"name":"7 days","remaining":15,"resetsAt":"2030-01-02T00:00:00Z"}]
        });
        let target = |v, time| {
            serde_json::from_value::<Card>(v)
                .unwrap()
                .reset_target(time)
        };
        let now = 1893456000;
        let initial = target(raw.clone(), now).unwrap();
        assert!(!initial.contains("private") && !initial.contains('@'));
        assert!(target(raw.clone(), now + 60).is_none());
        for (key, value) in [
            ("/user", serde_json::json!("other@example.org")),
            ("/resets/each/0/id", serde_json::json!("other-card")),
            ("/windows/0/remaining", serde_json::json!(100)),
            ("/resets/count", serde_json::json!(0)),
        ] {
            let mut changed = raw.clone();
            *changed.pointer_mut(key).unwrap() = value;
            assert_ne!(target(changed, now).as_deref(), Some(initial.as_str()));
        }
        let mut stale = raw.clone();
        stale["error"] = serde_json::json!("usage unavailable");
        assert!(target(stale, now).is_none());
        let mut unsorted = raw.clone();
        unsorted["resets"]["each"][1]["until"] = serde_json::json!("2030-01-01T00:00:30Z");
        assert!(target(unsorted, now).is_none());
        raw["resets"]["each"][0]["id"] = serde_json::json!(null);
        assert!(target(raw, now).is_none());
    }

    #[test]
    fn codex_cards_stay_with_their_account_and_survive_private_history() {
        let rows = parse(
            br#"{"data":[
            {"provider":"codex","user":"private-b","resets":{"count":0},
             "windows":[{"name":"7 days","remaining":4}]},
            {"provider":"codex","user":"private-a","until":"2027-08-14T05:06:28Z",
             "resets":{"count":2,"until":"2026-12-26T06:09:04.864154Z","each":[
                {"id":"private-card-2","until":"2027-01-01T08:00:00+08:00"},
                {"id":"private-card-1","until":"2026-12-26T06:09:04.864154Z"}]},
             "windows":[{"name":"5 hours","remaining":88},
                {"name":"7 days","remaining":90,"resetsAt":"2026-12-23T10:13:45+08:00"}]},
            {"provider":"glm","until":"2027-01-01T00:00:00Z","windows":[{"name":"5 hours"}]}
        ]}"#,
        )
        .unwrap();
        let json = serde_json::to_string(&rows).unwrap();
        assert!(!json.contains("private"));
        let saved: Vec<QuotaWindow> = serde_json::from_str(&json).unwrap();
        for window in &saved[..2] {
            assert_eq!(window.group, "codex #1");
            let info = window.codex.as_ref().unwrap();
            assert_eq!(info.reset_card_count, Some(2));
            assert_eq!(
                info.reset_card_expiries,
                [
                    "2026-12-26T14:09:04+08:00"
                        .parse::<DateTime<FixedOffset>>()
                        .unwrap()
                        .timestamp(),
                    1798761600,
                ]
            );
            assert_eq!(
                info.subscription_until,
                Some(
                    "2027-08-14T13:06:28+08:00"
                        .parse::<DateTime<FixedOffset>>()
                        .unwrap()
                        .timestamp()
                )
            );
        }
        assert_eq!(
            saved[1].balance.reset_time.unwrap(),
            "2026-12-23T10:13:45+08:00"
                .parse::<DateTime<FixedOffset>>()
                .unwrap()
        );
        assert_eq!(saved[2].group, "codex #2");
        assert_eq!(saved[2].codex.as_ref().unwrap().reset_card_count, Some(0));
        assert!(saved[3].codex.is_none());
    }

    #[test]
    fn codex_distinguishes_missing_cards_from_a_summary_or_an_undated_card() {
        let rows = parse(
            br#"{"data":[
            {"provider":"codex","user":"a","windows":[{"name":"7 days"}]},
            {"provider":"codex","user":"b","resets":{"count":1,"until":"2020-01-01T00:00:00Z"}},
            {"provider":"codex","user":"c","resets":{"count":1,"each":[{"id":"hidden"}]}}
        ]}"#,
        )
        .unwrap();
        let info = |i: usize| rows[i].codex.as_ref().unwrap();
        assert_eq!(info(0).reset_card_count, None);
        assert_eq!(info(0).subscription_until, None);
        assert_eq!(info(1).reset_card_expiries, [1577836800]);
        assert_eq!(info(2).reset_card_count, Some(1));
        assert!(info(2).reset_card_expiries.is_empty());
    }

    #[test]
    fn separates_accounts_without_persisting_users_or_provider_diagnostics() {
        let data = br#"{"data":[
          {"provider":"zhipu","kind":"plan","user":"b@example.org","windows":[{"name":"5 hours","remaining":99,"used":1},{"name":"7 days","remaining":83,"resetsAt":"2026-12-21T19:04:17+08:00"}]},
          {"provider":"zhipu","kind":"balance","user":"b@example.org","balance":"$-12.75","windows":[]},
          {"provider":"zhipu","kind":"plan","user":"a@example.org","windows":[{"name":"7 days","used":100}]},
          {"provider":"glm","kind":"plan","error":"private session details","windows":[]}
        ]}"#;
        let rows = parse(data).unwrap();
        let json = serde_json::to_string(&rows).unwrap();
        assert!(!json.contains("example.org") && !json.contains("private"));
        let find = |account: &str, period: &str| {
            rows.iter()
                .find(|w| w.group == account && w.window == period)
                .unwrap()
        };
        let first = find("zhipu #1", "weekly");
        let second = find("zhipu #2", "weekly");
        assert_ne!(first.id, second.id);
        assert_eq!(first.remaining(), "0.00%");
        assert_eq!(second.remaining(), "83.00%");
        assert_eq!(second.balance.reset_time.unwrap().timestamp(), 1797851057);
        assert_eq!(find("zhipu #2", "5h").remaining(), "99.00%");
        let money = find("zhipu #2", "balance");
        assert_eq!(money.remaining(), "$-12.75");
        assert_eq!(money.used(), "—");
        assert_eq!(find("glm", "unknown").remaining(), "获取失败");
        assert_eq!(
            find("glm", "unknown").issue,
            Some(crate::domain::quota::QuotaIssue::Unavailable)
        );
    }

    #[test]
    fn classifies_upstream_errors_without_persisting_raw_text_or_logins() {
        use crate::domain::quota::QuotaIssue;

        let input = serde_json::json!({"data": [
            {"provider": "codex", "kind": "subscription", "user": "alice@example.com", "windows": [],
             "error": "Codex is signed out (token refresh failed); sign in to this account again"},
            {"provider": "claude", "kind": "subscription", "user": "bob@example.com", "windows": [],
             "error": "bob@example.com's sign-in was revoked; sign in again"},
            {"provider": "auth-http", "kind": "subscription", "windows": [], "error": "HTTP 401 Unauthorized"},
            {"provider": "auth-reauth", "kind": "subscription", "windows": [], "error": "REAUTH needed: expired token"},
            {"provider": "auth-login", "kind": "subscription", "windows": [], "error": "Please login again"},
            {"provider": "flaky", "kind": "plan", "user": "carol@example.com", "windows": [],
             "error": "upstream gateway timeout for carol@example.com"},
            {"provider": "blank", "kind": "plan", "windows": [], "error": "   "},
            {"provider": "noerr", "kind": "plan", "windows": []}
        ]});
        let rows = parse(&serde_json::to_vec(&input).unwrap()).unwrap();
        let find = |group: &str| rows.iter().find(|w| w.group == group).unwrap();

        for group in ["codex", "claude", "auth-http", "auth-reauth", "auth-login"] {
            let row = find(group);
            assert_eq!(row.issue, Some(QuotaIssue::AuthRequired), "{group}");
            assert_eq!(row.remaining(), "需重登", "{group}");
        }
        assert_eq!(find("flaky").issue, Some(QuotaIssue::Unavailable));
        assert_eq!(find("flaky").remaining(), "获取失败");
        assert_eq!(find("blank").issue, None);
        assert_eq!(find("blank").remaining(), "未知");
        assert_eq!(find("noerr").issue, None);
        assert_eq!(find("noerr").remaining(), "未知");

        let json = serde_json::to_string(&rows).unwrap();
        for forbidden in [
            "signed out",
            "token refresh",
            "revoked",
            "alice",
            "bob",
            "carol",
            "example.com",
            "401",
            "Unauthorized",
            "timeout",
            "REAUTH",
        ] {
            assert!(!json.contains(forbidden), "leaked {forbidden} in {json}");
        }
    }

    #[test]
    fn unlabelled_glm_plan_merges_only_with_one_matching_zhipu_account() {
        use serde_json::json;

        let glm = json!({
            "provider":"glm", "kind":"plan", "plan":"max", "until":"2027-03-10T00:00:00+08:00",
            "windows":[{"name":"5 hours","remaining":100},
                       {"name":"7 days","remaining":0,"resetsAt":"2026-12-17T19:58:22.998+08:00"}]
        });
        let mut second = glm.clone();
        second["provider"] = json!("zhipu");
        second["user"] = json!("b");
        second["windows"].as_array_mut().unwrap().reverse();
        let mut first = second.clone();
        first["user"] = json!("a");
        first["windows"][0]["resetsAt"] = json!("2026-12-21T19:04:17.983+08:00");
        let rows = |alias, other| {
            let input = json!({"data":[second, alias, other,
                {"provider":"zhipu","kind":"balance","user":"b","balance":"¥9.25"}]});
            parse(&serde_json::to_vec(&input).unwrap()).unwrap()
        };
        let merged = rows(glm.clone(), first.clone());
        assert_eq!(
            merged.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            [
                "zhipu #1/weekly",
                "zhipu #1/5h",
                "zhipu #2/weekly",
                "zhipu #2/5h",
                "zhipu #2/balance"
            ]
        );
        assert_eq!(merged[4].remaining(), "¥9.25");

        let keeps_glm = |alias, other| rows(alias, other).iter().any(|row| row.id == "glm/weekly");
        for (pointer, value) in [
            ("/until", json!(null)),
            ("/plan", json!("pro")),
            ("/windows/0/remaining", json!(99)),
            ("/windows/1/resetsAt", json!(null)),
        ] {
            let mut different = glm.clone();
            *different.pointer_mut(pointer).unwrap() = value;
            assert!(keeps_glm(different, first.clone()), "{pointer}");
        }
        let mut named = glm.clone();
        named["user"] = json!("another account");
        assert!(keeps_glm(named, first.clone()));
        first["windows"] = second["windows"].clone();
        assert!(keeps_glm(glm, first));
    }

    #[test]
    fn preserves_zero_one_and_missing_or_impossible_percentages() {
        let rows = parse(
            br#"{"data":[{"provider":"codex","windows":[
            {"name":"5 hours","remaining":1}, {"name":"7 days","remaining":0},
            {"name":"monthly"},{"name":"daily","remaining":105}
        ]}]}"#,
        )
        .unwrap();
        assert_eq!(rows[0].remaining(), "1.00%");
        assert_eq!(rows[1].remaining(), "0.00%");
        assert_eq!(rows[2].remaining(), "未知");
        assert_eq!(rows[3].remaining(), "未知");
        assert!(
            parse(br#"{"data":[{"provider":"user@example.com","balance":"secret"}]}"#).is_err()
        );
        assert!(parse(b"not json").is_err());
    }
}
