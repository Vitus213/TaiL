//! Independent provider windows and account balances. Usage is measured between observations.
use chrono::{DateTime, FixedOffset, Local};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Balance {
    pub remaining_fraction: Option<f64>,
    pub remaining_amount: Option<f64>,
    pub reset_time: Option<DateTime<FixedOffset>>,
    #[serde(default)]
    pub disabled: bool,
}

/// Unix seconds for local formatting by the Noctalia panel. Card IDs stay in Magpie.
#[derive(Debug, Deserialize, Serialize)]
pub struct CodexQuota {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub credits: bool,
    pub subscription_until: Option<i64>,
    pub reset_card_count: Option<u32>,
    pub reset_card_expiries: Vec<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reset_target: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QuotaIssue {
    AuthRequired,
    Unavailable,
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct QuotaWindow {
    pub id: String,
    pub group: String,
    pub window: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codex: Option<Box<CodexQuota>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_at: Option<DateTime<FixedOffset>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub expired: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<QuotaIssue>,
    #[serde(flatten)]
    pub balance: Balance,
    pub observed_used_pp: Option<f64>,
    pub observed_used_amount: Option<f64>,
    // Simultaneous CLI sessions can replay an older, higher balance after a fresh one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passive_floor_fraction: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passive_floor_amount: Option<f64>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct QuotaDay {
    pub first_observed_at: DateTime<FixedOffset>,
    pub observed_at: DateTime<FixedOffset>,
    pub windows: Vec<QuotaWindow>,
}

#[derive(Default, Serialize)]
pub struct QuotaReport {
    // Keep the existing top-level Antigravity JSON fields and history files intact.
    #[serde(flatten)]
    pub antigravity: Option<QuotaDay>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub magpie: Option<QuotaDay>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<&'static str>,
}

impl QuotaReport {
    pub fn windows(&self) -> impl Iterator<Item = &QuotaWindow> {
        self.antigravity
            .iter()
            .chain(&self.magpie)
            .flat_map(|d| &d.windows)
    }

    pub fn stamp(&self) -> String {
        let stamp = |day: &Option<QuotaDay>| {
            day.as_ref().map_or_else(
                || "—".to_owned(),
                |d| d.observed_at.format("%H:%M").to_string(),
            )
        };
        format!(
            "AG {}   ·   Magpie {}",
            stamp(&self.antigravity),
            stamp(&self.magpie)
        )
    }
}

impl QuotaDay {
    pub fn accumulate(&mut self, previous: &Self, passive: bool) {
        if previous.observed_at.date_naive() != self.observed_at.date_naive()
            || previous.observed_at > self.observed_at
        {
            return;
        }
        self.first_observed_at = previous.first_observed_at;
        for row in &mut self.windows {
            let Some(old) = previous.windows.iter().find(|w| w.id == row.id) else {
                continue;
            };
            let (before, now) = (&old.balance, &row.balance);
            // A changed future reset can indicate a different account. Do not carry totals over.
            if before.reset_time != now.reset_time
                && before.reset_time.is_some_and(|t| t > self.observed_at)
                && now.reset_time.is_some()
            {
                continue;
            }
            row.observed_used_pp = old.observed_used_pp;
            row.observed_used_amount = old.observed_used_amount;
            if before.reset_time != now.reset_time
                || now.reset_time.is_none_or(|t| t <= self.observed_at)
            {
                continue;
            }
            // Only an explicit `agy usage` query confirms a rise within the same window.
            let fraction = old.passive_floor_fraction.or(before.remaining_fraction);
            if let (Some(a), Some(b)) = (fraction, now.remaining_fraction) {
                row.passive_floor_fraction = (passive && b > a).then_some(a);
                *row.observed_used_pp.get_or_insert(0.) += (a - b).max(0.) * 100.;
            }
            let amount = old.passive_floor_amount.or(before.remaining_amount);
            if let (Some(a), Some(b)) = (amount, now.remaining_amount) {
                row.passive_floor_amount = (passive && b > a).then_some(a);
                *row.observed_used_amount.get_or_insert(0.) += (a - b).max(0.);
            }
        }
    }

    pub fn limit_note(&self) -> &'static str {
        if self.windows.iter().any(|w| w.window == "daily") {
            "日限额见每日窗口"
        } else {
            "官方未提供固定日限额"
        }
    }
}

fn percent(fraction: f64) -> String {
    if fraction > 0. && fraction < 0.00005 {
        "<0.01%".into()
    } else {
        format!("{:.2}%", fraction * 100.)
    }
}

impl QuotaWindow {
    pub fn credits_available(&self) -> bool {
        self.balance.remaining_fraction == Some(0.)
            && self.codex.as_ref().is_some_and(|info| info.credits)
            && !self.expired
            && !self.balance.disabled
            && self.issue.is_none()
    }

    pub fn period(&self) -> &str {
        match self.window.as_str() {
            "weekly" => "每周",
            "5h" => "5 小时",
            "daily" => "每日",
            "balance" => "账户余额",
            "unknown" => "暂无数据",
            other => other,
        }
    }

    pub fn remaining(&self) -> String {
        if self.expired {
            "已过期".into()
        } else if self.balance.disabled {
            "已停用".into()
        } else if let Some(issue) = self.issue {
            match issue {
                QuotaIssue::AuthRequired => "需重登".into(),
                QuotaIssue::Unavailable => "获取失败".into(),
            }
        } else if let Some(text) = &self.credit {
            text.clone()
        } else if let Some(fraction) = self.balance.remaining_fraction {
            percent(fraction)
        } else if let Some(amount) = self.balance.remaining_amount {
            amount.to_string()
        } else {
            "未知".into()
        }
    }

    pub fn used(&self) -> String {
        self.balance
            .remaining_fraction
            .map_or_else(|| "—".into(), |f| percent(1. - f))
    }

    pub fn observed_usage(&self) -> String {
        if let Some(pp) = self.observed_used_pp {
            format!("{pp:.2} 个百分点")
        } else if let Some(n) = self.observed_used_amount {
            n.to_string()
        } else {
            "—".into()
        }
    }

    pub fn reset_label(&self) -> String {
        self.balance.reset_time.map_or_else(
            || "—".into(),
            |time| time.with_timezone(&Local).format("%m-%d %H:%M").to_string(),
        )
    }

    pub fn compact_reset_label(&self, now: DateTime<Local>) -> Option<String> {
        let local = self.balance.reset_time?.with_timezone(&Local);
        let today = now.date_naive();
        let reset_date = local.date_naive();
        let formatted = if reset_date == today {
            local.format("%H:%M").to_string()
        } else if today.succ_opt() == Some(reset_date) {
            local.format("明%H:%M").to_string()
        } else {
            local.format("%m-%d").to_string()
        };
        Some(formatted)
    }
}

#[cfg(test)]
impl QuotaDay {
    pub fn sample() -> Self {
        let now = "2026-12-16T01:00:00+08:00".parse().unwrap();
        Self {
            first_observed_at: now,
            observed_at: now,
            windows: vec![QuotaWindow {
                id: "gemini-weekly".into(),
                group: "Gemini Models".into(),
                window: "weekly".into(),
                balance: Balance {
                    remaining_fraction: Some(0.85),
                    reset_time: Some("2026-12-19T01:37:20+08:00".parse().unwrap()),
                    ..Default::default()
                },
                ..Default::default()
            }],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_window_drop_is_in_points_not_percent_of_first_balance() {
        let first = QuotaDay::sample();
        let mut next = QuotaDay::sample();
        next.observed_at += chrono::Duration::minutes(15);
        next.windows[0].balance.remaining_fraction = Some(0.60);
        next.accumulate(&first, false);
        assert_eq!(next.windows[0].observed_used_pp, Some(25.0));
        assert_eq!(next.windows[0].remaining(), "60.00%");
        assert_eq!(next.windows[0].used(), "40.00%");
        assert_eq!(next.first_observed_at, first.observed_at);
        assert!(next.limit_note().contains("未提供"));
    }

    #[test]
    fn no_attribution_across_midnight_different_windows_or_missing_reset() {
        let first = QuotaDay::sample();
        for change in 0..4 {
            let mut next = QuotaDay::sample();
            next.windows[0].balance.remaining_fraction = Some(0.25);
            match change {
                0 => next.observed_at += chrono::Duration::days(1),
                1 => next.windows[0].id = "3p-weekly".into(),
                2 => next.windows[0].balance.reset_time = None,
                _ => next.windows[0].balance.reset_time = Some(next.observed_at),
            }
            next.accumulate(&first, false);
            assert_eq!(next.windows[0].observed_used_pp, None);
        }
    }

    #[test]
    fn replay_from_a_second_session_cannot_charge_the_same_drop_twice() {
        let mut previous = QuotaDay::sample();
        for balance in [0.6, 0.85, 0.6] {
            let mut next = QuotaDay::sample();
            next.observed_at = previous.observed_at + chrono::Duration::minutes(1);
            next.windows[0].balance.remaining_fraction = Some(balance);
            next.accumulate(&previous, true);
            previous = next;
        }
        assert_eq!(previous.windows[0].observed_used_pp, Some(25.0));
    }

    #[test]
    fn confirmed_replenishment_allows_further_usage_before_the_same_reset() {
        let mut previous = QuotaDay::sample();
        for balance in [0.0, 0.0022, 0.0] {
            let mut next = QuotaDay::sample();
            next.observed_at = previous.observed_at + chrono::Duration::minutes(1);
            next.windows[0].balance.remaining_fraction = Some(balance);
            next.accumulate(&previous, false);
            previous = next;
        }
        assert_eq!(previous.windows[0].observed_usage(), "85.22 个百分点");
    }

    #[test]
    fn reset_does_not_erase_observed_use_or_count_unseen_interval() {
        let mut first = QuotaDay::sample();
        first.windows[0].balance.reset_time = Some(first.observed_at + chrono::Duration::hours(1));
        first.windows[0].observed_used_pp = Some(12.0);
        let mut after = QuotaDay::sample();
        after.observed_at += chrono::Duration::hours(2);
        after.windows[0].balance.remaining_fraction = Some(0.10);
        after.accumulate(&first, false);
        assert_eq!(after.windows[0].observed_used_pp, Some(12.0));
    }

    #[test]
    fn compact_reset_label_formats_same_day_tomorrow_other_day_and_none() {
        use chrono::TimeZone;
        let now = Local
            .with_ymd_and_hms(2026, 12, 21, 19, 30, 0)
            .single()
            .unwrap();
        let make = |y, m, d, hh, mm| QuotaWindow {
            balance: Balance {
                reset_time: Some(
                    Local
                        .with_ymd_and_hms(y, m, d, hh, mm, 0)
                        .single()
                        .unwrap()
                        .fixed_offset(),
                ),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            make(2026, 12, 21, 20, 36)
                .compact_reset_label(now)
                .as_deref(),
            Some("20:36")
        );
        assert_eq!(
            make(2026, 12, 22, 1, 20)
                .compact_reset_label(now)
                .as_deref(),
            Some("明01:20")
        );
        assert_eq!(
            make(2026, 12, 26, 1, 37)
                .compact_reset_label(now)
                .as_deref(),
            Some("12-26")
        );
        assert_eq!(
            make(2026, 12, 20, 12, 0)
                .compact_reset_label(now)
                .as_deref(),
            Some("12-20")
        );
        assert_eq!(QuotaWindow::default().compact_reset_label(now), None);
    }

    #[test]
    fn issue_labels_and_backward_compatible_json() {
        let auth = QuotaWindow {
            id: "codex/unknown".into(),
            group: "codex".into(),
            window: "unknown".into(),
            issue: Some(QuotaIssue::AuthRequired),
            ..Default::default()
        };
        assert_eq!(auth.remaining(), "需重登");
        let auth_json = serde_json::to_string(&auth).unwrap();
        assert!(auth_json.contains(r#""issue":"auth_required""#));

        let unavailable = QuotaWindow {
            issue: Some(QuotaIssue::Unavailable),
            ..Default::default()
        };
        assert_eq!(unavailable.remaining(), "获取失败");
        let unavailable_json = serde_json::to_string(&unavailable).unwrap();
        assert!(unavailable_json.contains(r#""issue":"unavailable""#));

        let plain = QuotaWindow::default();
        assert_eq!(plain.remaining(), "未知");
        let plain_json = serde_json::to_string(&plain).unwrap();
        assert!(!plain_json.contains("issue"));

        // Existing cached YYYY-MM-DD.json without `issue` must still deserialize cleanly.
        let legacy: QuotaWindow = serde_json::from_str(
            r#"{"id":"codex/unknown","group":"codex","window":"unknown","remaining_fraction":null,"remaining_amount":null,"reset_time":null,"disabled":false,"observed_used_pp":null,"observed_used_amount":null}"#,
        )
        .unwrap();
        assert_eq!(legacy.issue, None);
    }
}
