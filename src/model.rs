use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppUsage {
    pub app: String,
    pub seconds: f64,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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
