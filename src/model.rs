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
