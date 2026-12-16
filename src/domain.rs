//! Layer 1: Pure domain models, formatters, and analytics algorithms.
//!
//! Zero IO, zero HTTP, zero UI dependencies. Every frontend (native Wayland GUI,
//! terminal TUI, local HTTP API, CLI) consumes these canonical types.

pub mod quota;

use std::collections::HashMap;
use std::fmt::Write as _;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppMeta {
    pub app_id: String,
    pub display_name: String,
    pub category: String,
    pub has_icon: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppUsage {
    pub app: String,
    pub seconds: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnrichedApp {
    pub app: String,
    pub display_name: String,
    pub category: String,
    pub has_icon: bool,
    pub seconds: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryUsage {
    pub category: String,
    pub seconds: f64,
    pub apps: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub date: String,
    pub host: String,
    pub active_seconds: f64,
    pub idle_seconds: f64,
    /// Active seconds per local hour of `date`.
    pub timeline: [f64; 24],
    /// First active instant of the day, in epoch seconds.
    pub since: Option<i64>,
    pub apps: Vec<AppUsage>,
    pub current_app: Option<String>,
    pub current_title: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TitleUsage {
    pub title: String,
    pub seconds: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DayUsage {
    pub date: NaiveDate,
    pub seconds: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebDomainUsage {
    pub domain: String,
    pub seconds: f64,
    pub visits: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebPageUsage {
    pub title: String,
    pub url: String,
    pub domain: String,
    pub seconds: f64,
    pub visits: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WebSummary {
    pub total_seconds: f64,
    pub audible_seconds: f64,
    pub max_tabs: u32,
    pub domains: Vec<WebDomainUsage>,
    pub pages: Vec<WebPageUsage>,
    pub bucket: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineBlock {
    pub start_epoch: f64,
    pub end_epoch: f64,
    pub seconds: f64,
    pub app: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenModelUsage {
    pub model: String,
    pub provider: String,
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenAgentUsage {
    pub agent: String,
    pub requests: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenDayUsage {
    pub date: String,
    pub requests: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenSummary {
    pub date: String,
    pub source: String,
    pub available: bool,
    pub error: Option<String>,
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub total_tokens: u64,
    pub hourly_tokens: [u64; 24],
    pub models: Vec<TokenModelUsage>,
    pub agents: Vec<TokenAgentUsage>,
    pub recent_days: Vec<TokenDayUsage>,
}

impl TokenSummary {
    pub fn unavailable(date: &str, source: &str, err: &str) -> Self {
        Self {
            date: date.to_owned(),
            source: source.to_owned(),
            available: false,
            error: Some(err.to_owned()),
            requests: 0,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            total_tokens: 0,
            hourly_tokens: [0; 24],
            models: Vec::new(),
            agents: Vec::new(),
            recent_days: Vec::new(),
        }
    }

    pub fn cache_hit_ratio(&self) -> f64 {
        let denom = self.input_tokens + self.cache_read_tokens;
        if denom == 0 {
            0.0
        } else {
            self.cache_read_tokens as f64 / denom as f64
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatcherHealth {
    pub id: String,
    pub client: String,
    pub kind: String,
    pub hostname: String,
    /// Seconds since the last heartbeat/event end; None if bucket has no events.
    pub age_seconds: Option<i64>,
    /// `"online"` (<= 60s), `"stale"` (<= 300s), `"idle"` (<= 3600s), `"offline"` (> 3600s or empty).
    pub state: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AwHealth {
    pub server_online: bool,
    pub server_version: Option<String>,
    pub server_hostname: Option<String>,
    pub error: Option<String>,
    pub watchers: Vec<WatcherHealth>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FocusStats {
    pub longest_streak_seconds: f64,
    pub switch_count: usize,
    pub sessions: usize,
    pub deep_sessions: usize,
    pub focus_score: u32,
}

/// Complete day dashboard aggregate shared by native GUI and HTTP API.
#[derive(Debug, Clone, Serialize)]
pub struct DashboardBundle {
    #[serde(skip_serializing)]
    pub date: NaiveDate,
    pub snapshot: Snapshot,
    pub apps: Vec<EnrichedApp>,
    pub categories: Vec<CategoryUsage>,
    pub week: Vec<DayUsage>,
    pub web: WebSummary,
    pub tokens: TokenSummary,
    pub timeline: Vec<TimelineBlock>,
    pub focus: FocusStats,
    pub aw: AwHealth,
    pub prev_day_seconds: Option<f64>,
    pub current_meta: Option<AppMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BarTopApp {
    pub app: String,
    pub name: String,
    pub seconds: f64,
}

/// Canonical compact bar/CLI summary shared by `tailctl status --json` and `GET /api/bar`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BarSummary {
    pub date: String,
    pub status: String,
    pub active_seconds: f64,
    pub active_text: String,
    pub idle_seconds: f64,
    pub current_app: Option<String>,
    pub current_name: Option<String>,
    pub current_title: Option<String>,
    pub top_app: Option<String>,
    pub top_app_seconds: f64,
    pub top_apps: Vec<BarTopApp>,
    pub tokens_today: u64,
    pub tokens_text: String,
    pub tokens_available: bool,
    pub requests_today: u64,
    pub aw: AwHealth,
}

/// Classifies watcher heartbeat age into `"online"` / `"stale"` / `"idle"` / `"offline"`.
pub fn classify_heartbeat_age(age_seconds: Option<i64>) -> &'static str {
    match age_seconds {
        Some(a) if a <= 60 => "online",
        Some(a) if a <= 300 => "stale",
        Some(a) if a <= 3600 => "idle",
        _ => "offline",
    }
}

/// Feed clipped events in start-time order. Only the display merges short gaps.
#[derive(Default)]
pub struct Timeline {
    pub blocks: Vec<TimelineBlock>,
    covered_until: Option<f64>,
    streak: f64,
    longest: f64,
    sessions: usize,
    deep_sessions: usize,
}

impl Timeline {
    pub fn push(&mut self, block: TimelineBlock) {
        let (start, end) = (block.start_epoch, block.end_epoch);
        if self.covered_until.is_none_or(|t| start - t > 180.) {
            self.streak = 0.;
            self.sessions += 1;
        }
        let previous = self.covered_until.unwrap_or(start);
        let added = (end - start.max(previous)).max(0.);
        self.covered_until = Some(previous.max(end));
        if self.streak < 900. && self.streak + added >= 900. {
            self.deep_sessions += 1;
        }
        self.streak += added;
        self.longest = self.longest.max(self.streak);

        if let Some(last) = self.blocks.last_mut()
            && last.app == block.app
            && start - last.end_epoch <= 45.
        {
            last.seconds += (end - start.max(last.end_epoch)).max(0.);
            last.end_epoch = last.end_epoch.max(end);
            if !block.title.is_empty() && block.seconds > 5. {
                last.title = block.title;
            }
        } else {
            self.blocks.push(block);
        }
    }

    pub fn focus_stats(&self, active_seconds: f64, idle_seconds: f64) -> FocusStats {
        let switch_count = self.blocks.len().saturating_sub(1);

        // Composite Focus Score (0..=100):
        // 45% active ratio (active / (active + idle))
        // 35% deep streak quality (longest streak up to 60m)
        // 20% context-switch steadiness (switches per active hour; <=10/hr = full score)
        let focus_score = if active_seconds <= 1.0 {
            0
        } else {
            let obs = active_seconds + idle_seconds;
            let active_part = if obs > 0.0 {
                (active_seconds / obs).clamp(0.0, 1.0) * 45.0
            } else {
                0.0
            };
            let streak_part = (self.longest / 3600.0).clamp(0.0, 1.0) * 35.0;
            let active_hours = (active_seconds / 3600.0).max(0.25);
            let switches_per_hr = switch_count as f64 / active_hours;
            let steady_part = ((40.0 - switches_per_hr) / 30.0).clamp(0.0, 1.0) * 20.0;
            (active_part + streak_part + steady_part)
                .round()
                .clamp(0.0, 100.0) as u32
        };

        FocusStats {
            longest_streak_seconds: self.longest,
            switch_count,
            sessions: self.sessions,
            deep_sessions: self.deep_sessions,
            focus_score,
        }
    }
}

/// Percentage delta comparing today vs previous day (`+12`, `-8`), or `None` if baseline < 60s.
pub fn day_delta_pct(today_sec: f64, prev_sec: Option<f64>) -> Option<i32> {
    let prev = prev_sec?;
    if prev < 60.0 {
        return None;
    }
    Some((((today_sec - prev) / prev) * 100.0).round() as i32)
}

/// Aggregates enriched apps into category totals sorted descending by duration.
pub fn rollup_categories(apps: &[EnrichedApp]) -> Vec<CategoryUsage> {
    let mut map: HashMap<&str, (f64, usize)> = HashMap::new();
    for a in apps {
        let entry = map.entry(a.category.as_str()).or_insert((0.0, 0));
        entry.0 += a.seconds;
        entry.1 += 1;
    }
    let mut out: Vec<CategoryUsage> = map
        .into_iter()
        .map(|(cat, (seconds, count))| CategoryUsage {
            category: cat.to_owned(),
            seconds,
            apps: count,
        })
        .collect();
    out.sort_unstable_by(|a, b| {
        b.seconds
            .total_cmp(&a.seconds)
            .then_with(|| a.category.cmp(&b.category))
    });
    out
}

/// Exports day application & category usage as RFC 4180 CSV.
pub fn export_csv(snapshot: &Snapshot, apps: &[EnrichedApp]) -> String {
    let mut out = String::from("date,app_id,display_name,category,seconds,duration,share_pct\r\n");
    for app in apps {
        let pct = if snapshot.active_seconds > 0.0 {
            app.seconds / snapshot.active_seconds * 100.0
        } else {
            0.0
        };
        let _ = writeln!(
            out,
            "{},{},{},{},{:.1},{},{:.1}\r",
            snapshot.date,
            csv_escape(&app.app),
            csv_escape(&app.display_name),
            csv_escape(&app.category),
            app.seconds,
            format_duration(app.seconds),
            pct,
        );
    }
    out
}

fn csv_escape(s: &str) -> std::borrow::Cow<'_, str> {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\"")).into()
    } else {
        s.into()
    }
}

/// 紧凑 token 数：`842`、`12.4K`、`3.18M`。
pub fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000_000 {
        format!("{:.2}B", tokens as f64 / 1_000_000_000.0)
    } else if tokens >= 1_000_000 {
        format!("{:.2}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}K", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

/// 紧凑时长：`42s`、`5m03s`、`1h02m`。
pub fn format_duration(seconds: f64) -> String {
    let secs = seconds.floor().max(0.0) as u64;
    let (hours, minutes, secs) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    match (hours, minutes) {
        (0, 0) => format!("{secs}s"),
        (0, minutes) => format!("{minutes}m{secs:02}s"),
        (hours, minutes) => format!("{hours}h{minutes:02}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_windows_do_not_inflate_focus_or_fill_gaps() {
        let mut day = Timeline::default();
        for (app, start, end) in [
            ("edit", 0., 600.),
            ("web", 80., 120.),
            ("web", 585., 650.),
            ("web", 680., 700.),
            ("edit", 880., 1100.),
            ("edit", 1281., 1290.),
        ] {
            day.push(TimelineBlock {
                app: app.into(),
                title: String::new(),
                start_epoch: start,
                end_epoch: end,
                seconds: end - start,
            });
        }
        let stats = day.focus_stats(899., 0.);
        assert_eq!(stats.longest_streak_seconds, 890.);
        assert_eq!((stats.sessions, stats.deep_sessions), (2, 0));
        assert_eq!(day.blocks[2].seconds, 85.);
    }

    #[test]
    fn focus_stats_and_score_capture_deep_sessions_and_fragmentation() {
        let blocks = vec![
            TimelineBlock {
                start_epoch: 1000.0,
                end_epoch: 2800.0,
                seconds: 1800.0,
                app: "zed".into(),
                title: "main.rs".into(),
            },
            TimelineBlock {
                start_epoch: 2860.0,
                end_epoch: 4660.0,
                seconds: 1800.0,
                app: "kitty".into(),
                title: "cargo test".into(),
            },
            // Gap > 180s starts a new session
            TimelineBlock {
                start_epoch: 6000.0,
                end_epoch: 6300.0,
                seconds: 300.0,
                app: "zen".into(),
                title: "docs".into(),
            },
        ];
        let mut timeline = Timeline::default();
        for block in blocks {
            timeline.push(block);
        }
        let stats = timeline.focus_stats(3900.0, 900.0);
        assert_eq!(stats.sessions, 2);
        assert_eq!(stats.deep_sessions, 1);
        assert_eq!(stats.switch_count, 2);
        assert!((stats.longest_streak_seconds - 3600.0).abs() < 0.01);
        assert!(
            stats.focus_score >= 85,
            "strong deep session should score >= 85, got {}",
            stats.focus_score
        );
    }

    #[test]
    fn day_delta_and_category_rollup_are_deterministic() {
        assert_eq!(day_delta_pct(7200.0, Some(3600.0)), Some(100));
        assert_eq!(day_delta_pct(1800.0, Some(3600.0)), Some(-50));
        assert_eq!(day_delta_pct(1800.0, Some(30.0)), None);

        let apps = vec![
            EnrichedApp {
                app: "kitty".into(),
                display_name: "Kitty".into(),
                category: "开发".into(),
                has_icon: true,
                seconds: 1200.0,
            },
            EnrichedApp {
                app: "zed".into(),
                display_name: "Zed".into(),
                category: "开发".into(),
                has_icon: true,
                seconds: 2400.0,
            },
            EnrichedApp {
                app: "zen".into(),
                display_name: "Zen".into(),
                category: "浏览".into(),
                has_icon: true,
                seconds: 600.0,
            },
        ];
        let cats = rollup_categories(&apps);
        assert_eq!(cats.len(), 2);
        assert_eq!(cats[0].category, "开发");
        assert_eq!(cats[0].apps, 2);
        assert!((cats[0].seconds - 3600.0).abs() < 0.01);
    }

    #[test]
    fn csv_export_escapes_commas_and_quotes() {
        let bundle = DashboardBundle {
            date: NaiveDate::from_ymd_opt(2026, 12, 12).unwrap(),
            snapshot: Snapshot {
                date: "2026-12-12".into(),
                host: "apollo".into(),
                active_seconds: 3600.0,
                idle_seconds: 0.0,
                timeline: [0.0; 24],
                since: None,
                apps: vec![],
                current_app: None,
                current_title: None,
                status: "recording".into(),
            },
            apps: vec![EnrichedApp {
                app: "code".into(),
                display_name: "VS Code, \"Insiders\"".into(),
                category: "开发".into(),
                has_icon: false,
                seconds: 3600.0,
            }],
            categories: vec![],
            week: vec![],
            web: WebSummary::default(),
            tokens: TokenSummary::unavailable("2026-12-12", "magpie@j1900", "offline"),
            timeline: vec![],
            focus: FocusStats::default(),
            aw: AwHealth::default(),
            prev_day_seconds: None,
            current_meta: None,
        };
        let csv = export_csv(&bundle.snapshot, &bundle.apps);
        assert!(csv.contains("\"VS Code, \"\"Insiders\"\"\""));
        assert!(csv.contains("1h00m,100.0"));
    }

    #[test]
    fn heartbeat_and_formatters_work() {
        assert_eq!(classify_heartbeat_age(Some(10)), "online");
        assert_eq!(classify_heartbeat_age(Some(120)), "stale");
        assert_eq!(classify_heartbeat_age(Some(1000)), "idle");
        assert_eq!(classify_heartbeat_age(None), "offline");
        assert_eq!(format_duration(3725.0), "1h02m");
        assert_eq!(format_tokens(1_250_000), "1.25M");
    }
}
