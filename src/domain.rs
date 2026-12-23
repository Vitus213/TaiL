//! Layer 1: Pure domain models, formatters, and analytics algorithms.
//!
//! Zero IO, zero HTTP, zero UI dependencies. Every frontend (native Wayland GUI,
//! terminal TUI, local HTTP API, CLI) consumes these canonical types.

pub mod quota;

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use chrono::{Datelike, Days, Months, NaiveDate};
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TokenDayUsage {
    pub date: String,
    pub requests: u64,
    pub total_tokens: u64,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_read_tokens: u64,
    #[serde(default)]
    pub cache_write_tokens: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenRange {
    #[default]
    Day,
    Week,
    Month,
    Year,
}

impl TokenRange {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "day" => Some(Self::Day),
            "week" => Some(Self::Week),
            "month" => Some(Self::Month),
            "year" => Some(Self::Year),
            _ => None,
        }
    }

    #[allow(dead_code)]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }

    #[allow(dead_code)]
    pub fn short_label(&self) -> &'static str {
        match self {
            Self::Day => "1天",
            Self::Week => "7天",
            Self::Month => "1月",
            Self::Year => "1年",
        }
    }

    pub fn date_bounds(&self, anchor: NaiveDate) -> (NaiveDate, NaiveDate) {
        match self {
            Self::Day => (anchor, anchor),
            Self::Week => (anchor - Days::new(6), anchor),
            Self::Month => (month_start(anchor), month_end(anchor)),
            Self::Year => {
                let start_month = anchor.checked_sub_months(Months::new(11)).unwrap();
                (month_start(start_month), anchor)
            }
        }
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverviewHeatMode {
    #[default]
    Dual,
    Screen,
    Tokens,
}

#[allow(dead_code)]
impl OverviewHeatMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "dual" => Some(Self::Dual),
            "screen" => Some(Self::Screen),
            "tokens" => Some(Self::Tokens),
            _ => None,
        }
    }
    pub fn from_str_opt(value: &str) -> Option<Self> {
        Self::parse(value)
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dual => "dual",
            Self::Screen => "screen",
            Self::Tokens => "tokens",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Dual => "双维",
            Self::Screen => "时长",
            Self::Tokens => "Token",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverviewHeatRange {
    #[default]
    Year,
    Month,
}

#[allow(dead_code)]
impl OverviewHeatRange {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "year" => Some(Self::Year),
            "month" => Some(Self::Month),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Year => "year",
            Self::Month => "month",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverviewHeatDay {
    pub date: String,
    pub active_seconds: f64,
    pub token_total: u64,
    pub token_requests: u64,
    pub goal_met: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OverviewHeatmapSummary {
    pub date: String,
    pub range: OverviewHeatRange,
    pub range_start: String,
    pub range_end: String,
    pub days: Vec<OverviewHeatDay>,
    pub total_active_seconds: f64,
    pub screen_active_days: u32,
    pub goal_met_days: u32,
    pub avg_active_seconds: f64,
    pub total_tokens: u64,
    pub token_active_days: u32,
    pub avg_tokens: u64,
    pub synergy_days: u32,
    pub peak_screen_date: Option<String>,
    pub peak_token_date: Option<String>,
    pub source: String,
    pub available: bool,
}

impl OverviewHeatmapSummary {
    pub fn build(
        date: NaiveDate,
        range: OverviewHeatRange,
        goal_seconds: f64,
        active: &BTreeMap<NaiveDate, f64>,
        tokens: &[TokenDayUsage],
        source: impl Into<String>,
        available: bool,
    ) -> Self {
        let today = chrono::Local::now().date_naive();
        let anchor_end = date + Days::new(6 - date.weekday().num_days_from_monday() as u64);
        let grid_start = anchor_end - Days::new(370);
        let (range_start, range_end) = match range {
            OverviewHeatRange::Year => (grid_start, anchor_end.min(today)),
            OverviewHeatRange::Month => (month_start(date), month_end(date)),
        };
        let token_map: BTreeMap<&str, &TokenDayUsage> =
            tokens.iter().map(|day| (day.date.as_str(), day)).collect();
        let mut days = Vec::with_capacity(371);
        let mut cursor = grid_start;
        while cursor <= anchor_end {
            let key = cursor.to_string();
            let token = token_map.get(key.as_str()).copied();
            let seconds = active.get(&cursor).copied().unwrap_or(0.0).max(0.0);
            days.push(OverviewHeatDay {
                date: key,
                active_seconds: seconds,
                token_total: token.map_or(0, |day| day.total_tokens),
                token_requests: token.map_or(0, |day| day.requests),
                goal_met: goal_seconds > 0.0 && seconds >= goal_seconds,
            });
            cursor = cursor.succ_opt().expect("heatmap date has successor");
        }
        let mut total_active_seconds = 0.0;
        let mut screen_active_days = 0;
        let mut goal_met_days = 0;
        let mut total_tokens = 0_u64;
        let mut token_active_days = 0;
        let mut synergy_days = 0;
        let mut peak_screen = (0.0, None);
        let mut peak_token = (0_u64, None);
        for day in days.iter().filter(|day| {
            let parsed = day
                .date
                .parse::<NaiveDate>()
                .expect("heatmap date is valid");
            parsed >= range_start && parsed <= range_end
        }) {
            if day.active_seconds > 0.0 {
                total_active_seconds += day.active_seconds;
                screen_active_days += 1;
                if day.active_seconds > peak_screen.0 {
                    peak_screen = (day.active_seconds, Some(day.date.clone()));
                }
            }
            if day.goal_met {
                goal_met_days += 1;
            }
            if day.token_total > 0 {
                total_tokens = total_tokens.saturating_add(day.token_total);
                token_active_days += 1;
                if day.token_total > peak_token.0 {
                    peak_token = (day.token_total, Some(day.date.clone()));
                }
            }
            if day.active_seconds > 0.0 && day.token_total > 0 {
                synergy_days += 1;
            }
        }
        Self {
            date: date.to_string(),
            range,
            range_start: range_start.to_string(),
            range_end: range_end.to_string(),
            days,
            total_active_seconds,
            screen_active_days,
            goal_met_days,
            avg_active_seconds: if screen_active_days == 0 {
                0.0
            } else {
                total_active_seconds / screen_active_days as f64
            },
            total_tokens,
            token_active_days,
            avg_tokens: if token_active_days == 0 {
                0
            } else {
                total_tokens / token_active_days as u64
            },
            synergy_days,
            peak_screen_date: peak_screen.1,
            peak_token_date: peak_token.1,
            source: source.into(),
            available,
        }
    }
}

#[allow(dead_code)]
pub fn heat_level_f64(values: &[f64]) -> Vec<u8> {
    heat_levels(values.iter().map(|value| *value), values, |value| *value)
}

#[allow(dead_code)]
pub fn heat_level_u64(values: &[u64]) -> Vec<u8> {
    heat_levels(values.iter().map(|value| *value as f64), values, |value| {
        *value as f64
    })
}

#[allow(dead_code)]
fn heat_levels<T>(
    values_f64: impl Iterator<Item = f64>,
    values: &[T],
    value_of: impl Fn(&T) -> f64,
) -> Vec<u8> {
    let mut sorted: Vec<f64> = values_f64.filter(|value| *value > 0.0).collect();
    if sorted.is_empty() {
        return values.iter().map(|_| 0).collect();
    }
    sorted.sort_by(f64::total_cmp);
    let max = *sorted.last().unwrap();
    if sorted.len() <= 4 {
        let step = max / 4.0;
        return values
            .iter()
            .map(|value| {
                let value = value_of(value);
                if value <= 0.0 {
                    0
                } else {
                    (value / step).ceil().clamp(1.0, 4.0) as u8
                }
            })
            .collect();
    }
    let quantile = |fraction: f64| sorted[((sorted.len() - 1) as f64 * fraction).round() as usize];
    let (q1, q2, q3) = (quantile(0.25), quantile(0.50), quantile(0.75));
    values
        .iter()
        .map(|value| {
            let value = value_of(value);
            if value <= 0.0 {
                0
            } else if value <= q1 {
                1
            } else if value <= q2 {
                2
            } else if value <= q3 {
                3
            } else {
                4
            }
        })
        .collect()
}
fn month_start(date: NaiveDate) -> NaiveDate {
    date.with_day(1).expect("every valid date has a first day")
}

fn month_end(date: NaiveDate) -> NaiveDate {
    let next = month_start(date)
        .checked_add_months(Months::new(1))
        .unwrap();
    next.pred_opt().expect("every month has a last day")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StoredDayBucket {
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub total_tokens: u64,
    #[serde(default)]
    pub hourly_tokens: [u64; 24],
    #[serde(default)]
    pub models: Vec<TokenModelUsage>,
    #[serde(default)]
    pub agents: Vec<TokenAgentUsage>,
}

impl StoredDayBucket {
    pub fn add_usage(&mut self, usage: &TokenDayUsage) {
        self.requests = self.requests.saturating_add(usage.requests);
        self.input_tokens = self.input_tokens.saturating_add(usage.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(usage.output_tokens);
        self.cache_read_tokens = self
            .cache_read_tokens
            .saturating_add(usage.cache_read_tokens);
        self.cache_write_tokens = self
            .cache_write_tokens
            .saturating_add(usage.cache_write_tokens);
        self.total_tokens = self.total_tokens.saturating_add(usage.total_tokens);
    }

    pub fn add_event(
        &mut self,
        hour: usize,
        model: &str,
        provider: &str,
        agent: &str,
        input_tokens: u64,
        output_tokens: u64,
        cache_read_tokens: u64,
        cache_write_tokens: u64,
    ) {
        let total_tokens = input_tokens
            .saturating_add(output_tokens)
            .saturating_add(cache_read_tokens)
            .saturating_add(cache_write_tokens);
        self.requests = self.requests.saturating_add(1);
        self.input_tokens = self.input_tokens.saturating_add(input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(output_tokens);
        self.cache_read_tokens = self.cache_read_tokens.saturating_add(cache_read_tokens);
        self.cache_write_tokens = self.cache_write_tokens.saturating_add(cache_write_tokens);
        self.total_tokens = self.total_tokens.saturating_add(total_tokens);
        if hour < 24 {
            self.hourly_tokens[hour] = self.hourly_tokens[hour].saturating_add(total_tokens);
        }
        merge_models(
            &mut self.models,
            &[TokenModelUsage {
                model: model.to_owned(),
                provider: provider.to_owned(),
                requests: 1,
                input_tokens,
                output_tokens,
                cache_read_tokens,
                cache_write_tokens,
                total_tokens,
            }],
        );
        merge_agents(
            &mut self.agents,
            &[TokenAgentUsage {
                agent: agent.to_owned(),
                requests: 1,
                total_tokens,
            }],
        );
    }

    pub fn merge(&mut self, other: &Self) {
        self.requests = self.requests.saturating_add(other.requests);
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
        self.cache_read_tokens = self
            .cache_read_tokens
            .saturating_add(other.cache_read_tokens);
        self.cache_write_tokens = self
            .cache_write_tokens
            .saturating_add(other.cache_write_tokens);
        self.total_tokens = self.total_tokens.saturating_add(other.total_tokens);
        for (dst, src) in self.hourly_tokens.iter_mut().zip(other.hourly_tokens) {
            *dst = dst.saturating_add(src);
        }
        merge_models(&mut self.models, &other.models);
        merge_agents(&mut self.agents, &other.agents);
    }

    fn day_usage(&self, date: &str) -> TokenDayUsage {
        TokenDayUsage {
            date: date.to_owned(),
            requests: self.requests,
            total_tokens: self.total_tokens,
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_write_tokens: self.cache_write_tokens,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenHistorySummary {
    pub date: String,
    pub range: TokenRange,
    pub range_start: String,
    pub range_end: String,
    pub source: String,
    pub available: bool,
    pub error: Option<String>,
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub total_tokens: u64,
    pub active_days: u32,
    pub daily_avg_tokens: u64,
    pub peak_date: Option<String>,
    pub peak_tokens: u64,
    pub heatmap_days: Vec<TokenDayUsage>,
    pub trend: Vec<TokenDayUsage>,
    pub models: Vec<TokenModelUsage>,
    pub agents: Vec<TokenAgentUsage>,
    pub hourly_tokens: [u64; 24],
    pub day_total_tokens: u64,
    pub day_requests: u64,
}

impl TokenHistorySummary {
    #[allow(dead_code)]
    pub fn cache_hit_ratio(&self) -> f64 {
        let denominator = self.input_tokens.saturating_add(self.cache_read_tokens);
        if denominator == 0 {
            0.0
        } else {
            self.cache_read_tokens as f64 / denominator as f64
        }
    }

    pub fn from_day_buckets(
        date: NaiveDate,
        range: TokenRange,
        source: impl Into<String>,
        available: bool,
        error: Option<String>,
        days: &BTreeMap<String, StoredDayBucket>,
    ) -> Self {
        let (range_start, range_end) = range.date_bounds(date);
        let source = source.into();
        let mut total = StoredDayBucket::default();
        let mut peak_date = None;
        let mut peak_tokens = 0;
        let mut active_days = 0;
        let mut cursor = range_start;
        while cursor <= range_end {
            let key = cursor.to_string();
            if let Some(bucket) = days.get(&key) {
                total.merge(bucket);
                if bucket.total_tokens > 0 {
                    active_days += 1;
                    if bucket.total_tokens > peak_tokens {
                        peak_tokens = bucket.total_tokens;
                        peak_date = Some(key.clone());
                    }
                }
            }
            cursor = cursor.succ_opt().unwrap();
        }
        let heatmap_end = date + Days::new(6 - date.weekday().num_days_from_monday() as u64);
        let heatmap_start = heatmap_end - Days::new(370);
        let heatmap_days = collect_daily(days, heatmap_start, heatmap_end);
        let mut trend = match range {
            TokenRange::Day | TokenRange::Week => collect_daily(days, date - Days::new(6), date),
            TokenRange::Month => collect_daily(days, range_start, range_end),
            TokenRange::Year => {
                let mut months = Vec::with_capacity(12);
                let mut month = month_start(range_start);
                for _ in 0..12 {
                    let end = month_end(month).min(range_end);
                    let bucket = sum_days(days, month, end);
                    months.push(bucket.day_usage(&format!(
                        "{}-{:02}",
                        month.year(),
                        month.month()
                    )));
                    month = month.checked_add_months(Months::new(1)).unwrap();
                }
                months
            }
        };
        trend.sort_unstable_by(|left, right| left.date.cmp(&right.date));
        let selected = days.get(&date.to_string()).cloned().unwrap_or_default();
        Self {
            date: date.to_string(),
            range,
            range_start: range_start.to_string(),
            range_end: range_end.to_string(),
            source,
            available,
            error,
            requests: total.requests,
            input_tokens: total.input_tokens,
            output_tokens: total.output_tokens,
            cache_read_tokens: total.cache_read_tokens,
            cache_write_tokens: total.cache_write_tokens,
            total_tokens: total.total_tokens,
            active_days,
            daily_avg_tokens: if total.total_tokens == 0 {
                0
            } else {
                total.total_tokens / active_days.max(1) as u64
            },
            peak_date,
            peak_tokens,
            heatmap_days,
            trend,
            models: sorted_models(total.models),
            agents: sorted_agents(total.agents),
            hourly_tokens: selected.hourly_tokens,
            day_total_tokens: selected.total_tokens,
            day_requests: selected.requests,
        }
    }

    pub fn merge(date: NaiveDate, range: TokenRange, parts: &[TokenHistorySummary]) -> Self {
        let available: Vec<&TokenHistorySummary> =
            parts.iter().filter(|part| part.available).collect();
        if available.is_empty() {
            let source = parts
                .iter()
                .map(|part| part.source.trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" + ");
            let error = parts
                .iter()
                .filter_map(|part| part.error.as_deref())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            return Self::from_day_buckets(
                date,
                range,
                if source.is_empty() { "Token" } else { &source },
                false,
                if error.is_empty() {
                    Some("无可用数据源".into())
                } else {
                    Some(error)
                },
                &BTreeMap::new(),
            );
        }
        let mut days = BTreeMap::new();
        let mut sources = Vec::new();
        for part in &available {
            if !part.source.trim().is_empty() && !sources.contains(&part.source) {
                sources.push(part.source.clone());
            }
            for day in &part.heatmap_days {
                days.entry(day.date.clone())
                    .or_insert_with(StoredDayBucket::default)
                    .add_usage(day);
            }
            if part.heatmap_days.is_empty() {
                let day = days
                    .entry(part.date.clone())
                    .or_insert_with(StoredDayBucket::default);
                day.requests = day.requests.saturating_add(part.day_requests);
                day.total_tokens = day.total_tokens.saturating_add(part.day_total_tokens);
                day.hourly_tokens = part.hourly_tokens;
            }
        }
        let mut result =
            Self::from_day_buckets(date, range, sources.join(" + "), true, None, &days);
        let mut hourly_tokens = [0u64; 24];
        for part in &available {
            for (dst, src) in hourly_tokens.iter_mut().zip(part.hourly_tokens) {
                *dst = (*dst).saturating_add(src);
            }
        }
        result.hourly_tokens = hourly_tokens;
        let mut direct_models = Vec::new();
        let mut direct_agents = Vec::new();
        for part in &available {
            merge_models(&mut direct_models, &part.models);
            merge_agents(&mut direct_agents, &part.agents);
        }
        if !direct_models.is_empty() {
            result.models = sorted_models(direct_models);
        }
        if !direct_agents.is_empty() {
            result.agents = sorted_agents(direct_agents);
        }
        if parts.iter().all(|part| part.heatmap_days.is_empty()) {
            result.requests = available.iter().map(|part| part.requests).sum();
            result.input_tokens = available.iter().map(|part| part.input_tokens).sum();
            result.output_tokens = available.iter().map(|part| part.output_tokens).sum();
            result.cache_read_tokens = available.iter().map(|part| part.cache_read_tokens).sum();
            result.cache_write_tokens = available.iter().map(|part| part.cache_write_tokens).sum();
            result.total_tokens = available.iter().map(|part| part.total_tokens).sum();
            result.daily_avg_tokens = if result.total_tokens == 0 {
                0
            } else {
                result.total_tokens / result.active_days.max(1) as u64
            };
        }
        result
    }

    #[cfg(test)]
    pub fn from_test_parts(
        date: NaiveDate,
        range: TokenRange,
        source: &str,
        days: Vec<TokenDayUsage>,
        hourly_tokens: [u64; 24],
        day_total_tokens: u64,
        day_requests: u64,
    ) -> Self {
        let mut buckets = BTreeMap::new();
        for day in days {
            buckets
                .entry(day.date.clone())
                .or_insert_with(StoredDayBucket::default)
                .add_usage(&day);
        }
        let mut result = Self::from_day_buckets(date, range, source, true, None, &buckets);
        result.hourly_tokens = hourly_tokens;
        result.day_total_tokens = day_total_tokens;
        result.day_requests = day_requests;
        result
    }
}

fn collect_daily(
    days: &BTreeMap<String, StoredDayBucket>,
    start: NaiveDate,
    end: NaiveDate,
) -> Vec<TokenDayUsage> {
    let mut result = Vec::new();
    let mut date = start;
    while date <= end {
        let key = date.to_string();
        result.push(days.get(&key).map_or_else(
            || StoredDayBucket::default().day_usage(&key),
            |bucket| bucket.day_usage(&key),
        ));
        date = date.succ_opt().unwrap();
    }
    result
}

fn sum_days(
    days: &BTreeMap<String, StoredDayBucket>,
    start: NaiveDate,
    end: NaiveDate,
) -> StoredDayBucket {
    let mut result = StoredDayBucket::default();
    let mut date = start;
    while date <= end {
        if let Some(bucket) = days.get(&date.to_string()) {
            result.merge(bucket);
        }
        date = date.succ_opt().unwrap();
    }
    result
}

fn merge_models(target: &mut Vec<TokenModelUsage>, values: &[TokenModelUsage]) {
    for value in values {
        let Some(existing) = target
            .iter_mut()
            .find(|item| item.model == value.model && item.provider == value.provider)
        else {
            target.push(value.clone());
            continue;
        };
        existing.requests = existing.requests.saturating_add(value.requests);
        existing.input_tokens = existing.input_tokens.saturating_add(value.input_tokens);
        existing.output_tokens = existing.output_tokens.saturating_add(value.output_tokens);
        existing.cache_read_tokens = existing
            .cache_read_tokens
            .saturating_add(value.cache_read_tokens);
        existing.cache_write_tokens = existing
            .cache_write_tokens
            .saturating_add(value.cache_write_tokens);
        existing.total_tokens = existing.total_tokens.saturating_add(value.total_tokens);
    }
}

fn merge_agents(target: &mut Vec<TokenAgentUsage>, values: &[TokenAgentUsage]) {
    for value in values {
        let Some(existing) = target.iter_mut().find(|item| item.agent == value.agent) else {
            target.push(value.clone());
            continue;
        };
        existing.requests = existing.requests.saturating_add(value.requests);
        existing.total_tokens = existing.total_tokens.saturating_add(value.total_tokens);
    }
}

fn sorted_models(mut values: Vec<TokenModelUsage>) -> Vec<TokenModelUsage> {
    values.sort_unstable_by(|a, b| {
        b.total_tokens
            .cmp(&a.total_tokens)
            .then_with(|| b.requests.cmp(&a.requests))
            .then_with(|| a.model.cmp(&b.model))
            .then_with(|| a.provider.cmp(&b.provider))
    });
    values.truncate(20);
    values
}

fn sorted_agents(mut values: Vec<TokenAgentUsage>) -> Vec<TokenAgentUsage> {
    values.sort_unstable_by(|a, b| {
        b.total_tokens
            .cmp(&a.total_tokens)
            .then_with(|| b.requests.cmp(&a.requests))
            .then_with(|| a.agent.cmp(&b.agent))
    });
    values.truncate(12);
    values
}

#[allow(dead_code)]
pub fn compute_heat_levels(totals: &[u64]) -> Vec<u8> {
    let nonzero: Vec<u64> = totals.iter().copied().filter(|value| *value > 0).collect();
    if nonzero.is_empty() {
        return totals.iter().map(|_| 0).collect();
    }
    let mut sorted = nonzero.clone();
    sorted.sort_unstable();
    let max = *sorted.last().unwrap();
    let level_for = |value: u64| {
        if value == 0 {
            return 0;
        }
        if sorted.len() <= 4 {
            let ratio = value as f64 / max as f64;
            if ratio <= 0.25 {
                1
            } else if ratio <= 0.50 {
                2
            } else if ratio <= 0.75 {
                3
            } else {
                4
            }
        } else {
            let quantile =
                |fraction: f64| sorted[((sorted.len() - 1) as f64 * fraction).round() as usize];
            let (q1, q2, q3) = (quantile(0.25), quantile(0.50), quantile(0.75));
            if value <= q1 {
                1
            } else if value <= q2 {
                2
            } else if value <= q3 {
                3
            } else {
                4
            }
        }
    };
    totals.iter().map(|value| level_for(*value)).collect()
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

    #[allow(dead_code)]
    pub fn cache_hit_ratio(&self) -> f64 {
        let denom = self.input_tokens + self.cache_read_tokens;
        if denom == 0 {
            0.0
        } else {
            self.cache_read_tokens as f64 / denom as f64
        }
    }

    pub fn merge(date: NaiveDate, summaries: &[TokenSummary]) -> Self {
        let date_str = date.to_string();
        let available: Vec<&TokenSummary> = summaries.iter().filter(|s| s.available).collect();
        if available.is_empty() {
            let mut sources: Vec<&str> = Vec::new();
            let mut errors: Vec<String> = Vec::new();
            for s in summaries {
                let label = s.source.trim();
                if !label.is_empty() && !sources.contains(&label) {
                    sources.push(label);
                }
                if let Some(err) = s.error.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
                    if summaries.len() > 1 && !label.is_empty() {
                        errors.push(format!("{label}: {err}"));
                    } else {
                        errors.push(err.to_owned());
                    }
                }
            }
            let joined_sources = if sources.is_empty() {
                "Token".to_owned()
            } else {
                sources.join(" + ")
            };
            let joined_errors = if errors.is_empty() {
                "无可用数据源".to_owned()
            } else {
                errors.join(" · ")
            };
            return Self::unavailable(&date_str, &joined_sources, &joined_errors);
        }

        let mut sources: Vec<&str> = Vec::new();
        let mut requests = 0u64;
        let mut input_tokens = 0u64;
        let mut output_tokens = 0u64;
        let mut cache_read_tokens = 0u64;
        let mut cache_write_tokens = 0u64;
        let mut total_tokens = 0u64;
        let mut hourly_tokens = [0u64; 24];
        let mut model_map: HashMap<(&str, &str), TokenModelUsage> = HashMap::new();
        let mut agent_map: HashMap<&str, TokenAgentUsage> = HashMap::new();

        let mut recent_days: Vec<TokenDayUsage> = (0..7)
            .rev()
            .filter_map(|ago| date.checked_sub_days(chrono::Days::new(ago)))
            .map(|d| TokenDayUsage {
                date: d.to_string(),
                requests: 0,
                total_tokens: 0,
                ..Default::default()
            })
            .collect();
        let day_index: HashMap<String, usize> = recent_days
            .iter()
            .enumerate()
            .map(|(i, d)| (d.date.clone(), i))
            .collect();

        for s in &available {
            let label = s.source.trim();
            if !label.is_empty() && !sources.contains(&label) {
                sources.push(label);
            }
            requests = requests.saturating_add(s.requests);
            input_tokens = input_tokens.saturating_add(s.input_tokens);
            output_tokens = output_tokens.saturating_add(s.output_tokens);
            cache_read_tokens = cache_read_tokens.saturating_add(s.cache_read_tokens);
            cache_write_tokens = cache_write_tokens.saturating_add(s.cache_write_tokens);
            total_tokens = total_tokens.saturating_add(s.total_tokens);
            for (slot, value) in hourly_tokens.iter_mut().zip(s.hourly_tokens) {
                *slot = slot.saturating_add(value);
            }
            for m in &s.models {
                let entry = model_map
                    .entry((m.model.as_str(), m.provider.as_str()))
                    .or_insert_with(|| TokenModelUsage {
                        model: m.model.clone(),
                        provider: m.provider.clone(),
                        requests: 0,
                        input_tokens: 0,
                        output_tokens: 0,
                        cache_read_tokens: 0,
                        cache_write_tokens: 0,
                        total_tokens: 0,
                    });
                entry.requests = entry.requests.saturating_add(m.requests);
                entry.input_tokens = entry.input_tokens.saturating_add(m.input_tokens);
                entry.output_tokens = entry.output_tokens.saturating_add(m.output_tokens);
                entry.cache_read_tokens =
                    entry.cache_read_tokens.saturating_add(m.cache_read_tokens);
                entry.cache_write_tokens = entry
                    .cache_write_tokens
                    .saturating_add(m.cache_write_tokens);
                entry.total_tokens = entry.total_tokens.saturating_add(m.total_tokens);
            }
            for a in &s.agents {
                let entry = agent_map
                    .entry(a.agent.as_str())
                    .or_insert_with(|| TokenAgentUsage {
                        agent: a.agent.clone(),
                        requests: 0,
                        total_tokens: 0,
                    });
                entry.requests = entry.requests.saturating_add(a.requests);
                entry.total_tokens = entry.total_tokens.saturating_add(a.total_tokens);
            }
            for d in &s.recent_days {
                if let Some(&idx) = day_index.get(&d.date) {
                    recent_days[idx].requests =
                        recent_days[idx].requests.saturating_add(d.requests);
                    recent_days[idx].total_tokens =
                        recent_days[idx].total_tokens.saturating_add(d.total_tokens);
                }
            }
        }

        let mut models: Vec<TokenModelUsage> = model_map.into_values().collect();
        models.sort_unstable_by(|a, b| {
            b.total_tokens
                .cmp(&a.total_tokens)
                .then_with(|| b.requests.cmp(&a.requests))
                .then_with(|| a.model.cmp(&b.model))
                .then_with(|| a.provider.cmp(&b.provider))
        });
        models.truncate(20);

        let mut agents: Vec<TokenAgentUsage> = agent_map.into_values().collect();
        agents.sort_unstable_by(|a, b| {
            b.total_tokens
                .cmp(&a.total_tokens)
                .then_with(|| b.requests.cmp(&a.requests))
                .then_with(|| a.agent.cmp(&b.agent))
        });
        agents.truncate(12);

        Self {
            date: date_str,
            source: sources.join(" + "),
            available: true,
            error: None,
            requests,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_write_tokens,
            total_tokens,
            hourly_tokens,
            models,
            agents,
            recent_days,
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

    #[test]
    fn token_summary_merge_both_available_sums_everything_and_cache_ratio() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let mut magpie_hours = [0u64; 24];
        magpie_hours[10] = 300;
        magpie_hours[14] = 700;
        let magpie = TokenSummary {
            date: date.to_string(),
            source: "magpie@j1900".into(),
            available: true,
            error: None,
            requests: 10,
            input_tokens: 200,
            output_tokens: 100,
            cache_read_tokens: 600,
            cache_write_tokens: 100,
            total_tokens: 1_000,
            hourly_tokens: magpie_hours,
            models: vec![
                TokenModelUsage {
                    model: "gpt-6.3-astra".into(),
                    provider: "codex".into(),
                    requests: 6,
                    input_tokens: 120,
                    output_tokens: 60,
                    cache_read_tokens: 400,
                    cache_write_tokens: 20,
                    total_tokens: 600,
                },
                TokenModelUsage {
                    model: "shared-model".into(),
                    provider: "shared-provider".into(),
                    requests: 4,
                    input_tokens: 80,
                    output_tokens: 40,
                    cache_read_tokens: 200,
                    cache_write_tokens: 80,
                    total_tokens: 400,
                },
            ],
            agents: vec![
                TokenAgentUsage {
                    agent: "omp".into(),
                    requests: 7,
                    total_tokens: 700,
                },
                TokenAgentUsage {
                    agent: "shared-agent".into(),
                    requests: 3,
                    total_tokens: 300,
                },
            ],
            recent_days: vec![
                TokenDayUsage {
                    date: "2026-12-15".into(), // out of 7-day window; ignored
                    requests: 99,
                    total_tokens: 99_999,
                    ..Default::default()
                },
                TokenDayUsage {
                    date: "2026-12-21".into(),
                    requests: 5,
                    total_tokens: 500,
                    ..Default::default()
                },
                TokenDayUsage {
                    date: "2026-12-22".into(),
                    requests: 10,
                    total_tokens: 1_000,
                    ..Default::default()
                },
            ],
        };

        let mut agy_hours = [0u64; 24];
        agy_hours[10] = 500;
        agy_hours[15] = 1_500;
        let agy = TokenSummary {
            date: date.to_string(),
            source: "agy".into(),
            available: true,
            error: None,
            requests: 20,
            input_tokens: 300,
            output_tokens: 300,
            cache_read_tokens: 1_400,
            cache_write_tokens: 0,
            total_tokens: 2_000,
            hourly_tokens: agy_hours,
            models: vec![
                TokenModelUsage {
                    model: "gemini-4-neon-high".into(),
                    provider: "antigravity".into(),
                    requests: 15,
                    input_tokens: 250,
                    output_tokens: 250,
                    cache_read_tokens: 1_200,
                    cache_write_tokens: 0,
                    total_tokens: 1_700,
                },
                TokenModelUsage {
                    model: "shared-model".into(),
                    provider: "shared-provider".into(),
                    requests: 5,
                    input_tokens: 50,
                    output_tokens: 50,
                    cache_read_tokens: 200,
                    cache_write_tokens: 0,
                    total_tokens: 300,
                },
            ],
            agents: vec![
                TokenAgentUsage {
                    agent: "agy".into(),
                    requests: 16,
                    total_tokens: 1_600,
                },
                TokenAgentUsage {
                    agent: "shared-agent".into(),
                    requests: 4,
                    total_tokens: 400,
                },
            ],
            recent_days: vec![
                TokenDayUsage {
                    date: "2026-12-19".into(),
                    requests: 8,
                    total_tokens: 800,
                    ..Default::default()
                },
                TokenDayUsage {
                    date: "2026-12-21".into(),
                    requests: 12,
                    total_tokens: 1_200,
                    ..Default::default()
                },
                TokenDayUsage {
                    date: "2026-12-22".into(),
                    requests: 20,
                    total_tokens: 2_000,
                    ..Default::default()
                },
            ],
        };

        let merged = TokenSummary::merge(date, &[magpie, agy]);
        assert_eq!(merged.date, "2026-12-22");
        assert_eq!(merged.source, "magpie@j1900 + agy");
        assert!(merged.available);
        assert!(merged.error.is_none());
        assert_eq!(merged.requests, 30);
        assert_eq!(merged.input_tokens, 500);
        assert_eq!(merged.output_tokens, 400);
        assert_eq!(merged.cache_read_tokens, 2_000);
        assert_eq!(merged.cache_write_tokens, 100);
        assert_eq!(merged.total_tokens, 3_000);
        assert_eq!(merged.hourly_tokens[10], 800);
        assert_eq!(merged.hourly_tokens[14], 700);
        assert_eq!(merged.hourly_tokens[15], 1_500);
        assert_eq!(merged.hourly_tokens[0], 0);

        // cache_hit_ratio = 2000 / (500 + 2000) = 0.8
        assert!((merged.cache_hit_ratio() - 0.8).abs() < 1e-9);

        // Models unioned & sorted desc by total_tokens: gemini-4-neon-high (1700), shared-model (700), gpt-6.3-astra (600)
        assert_eq!(merged.models.len(), 3);
        assert_eq!(merged.models[0].model, "gemini-4-neon-high");
        assert_eq!(merged.models[0].provider, "antigravity");
        assert_eq!(merged.models[1].model, "shared-model");
        assert_eq!(merged.models[1].requests, 9);
        assert_eq!(merged.models[1].input_tokens, 130);
        assert_eq!(merged.models[1].output_tokens, 90);
        assert_eq!(merged.models[1].cache_read_tokens, 400);
        assert_eq!(merged.models[1].cache_write_tokens, 80);
        assert_eq!(merged.models[1].total_tokens, 700);
        assert_eq!(merged.models[2].model, "gpt-6.3-astra");

        // Agents unioned & sorted desc by (total_tokens, requests): agy (1600), omp (700, 7 req), shared-agent (700, 7 req) -> omp before shared-agent
        assert_eq!(merged.agents.len(), 3);
        assert_eq!(merged.agents[0].agent, "agy");
        assert_eq!(merged.agents[0].total_tokens, 1_600);
        assert_eq!(merged.agents[1].agent, "omp");
        assert_eq!(merged.agents[2].agent, "shared-agent");
        assert_eq!(merged.agents[2].requests, 7);
        assert_eq!(merged.agents[2].total_tokens, 700);

        // 7-day ascending window [2026-12-16 ..= 2026-12-22]
        let expected_days = [
            ("2026-12-16", 0, 0),
            ("2026-12-17", 0, 0),
            ("2026-12-18", 0, 0),
            ("2026-12-19", 8, 800),
            ("2026-12-20", 0, 0),
            ("2026-12-21", 17, 1_700),
            ("2026-12-22", 30, 3_000),
        ];
        assert_eq!(merged.recent_days.len(), 7);
        for (actual, (d, req, tok)) in merged.recent_days.iter().zip(expected_days) {
            assert_eq!(
                (actual.date.as_str(), actual.requests, actual.total_tokens),
                (d, req, tok)
            );
        }
    }

    #[test]
    fn token_summary_merge_single_available_and_all_unavailable() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let magpie_ok = TokenSummary {
            date: date.to_string(),
            source: "magpie@j1900".into(),
            available: true,
            error: None,
            requests: 4,
            input_tokens: 100,
            output_tokens: 50,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            total_tokens: 150,
            hourly_tokens: [0; 24],
            models: vec![],
            agents: vec![],
            recent_days: vec![],
        };
        let agy_off = TokenSummary::unavailable(&date.to_string(), "agy", "未找到 agy 数据");
        let only_magpie = TokenSummary::merge(date, &[magpie_ok, agy_off.clone()]);
        assert!(only_magpie.available);
        assert!(only_magpie.error.is_none());
        assert_eq!(only_magpie.source, "magpie@j1900");
        assert_eq!(only_magpie.total_tokens, 150);

        let magpie_off =
            TokenSummary::unavailable(&date.to_string(), "magpie@j1900", "ssh timeout");
        let agy_ok = TokenSummary {
            date: date.to_string(),
            source: "agy".into(),
            available: true,
            error: None,
            requests: 9,
            input_tokens: 400,
            output_tokens: 100,
            cache_read_tokens: 500,
            cache_write_tokens: 0,
            total_tokens: 1_000,
            hourly_tokens: [0; 24],
            models: vec![],
            agents: vec![],
            recent_days: vec![],
        };
        let only_agy = TokenSummary::merge(date, &[magpie_off.clone(), agy_ok]);
        assert!(only_agy.available);
        assert!(only_agy.error.is_none());
        assert_eq!(only_agy.source, "agy");
        assert_eq!(only_agy.total_tokens, 1_000);

        let both_off = TokenSummary::merge(date, &[magpie_off, agy_off]);
        assert!(!both_off.available);
        assert_eq!(both_off.source, "magpie@j1900 + agy");
        let err = both_off.error.as_deref().unwrap_or("");
        assert!(err.contains("ssh timeout"), "missing magpie error: {err}");
        assert!(err.contains("未找到 agy 数据"), "missing agy error: {err}");
        assert_eq!(both_off.total_tokens, 0);

        let empty = TokenSummary::merge(date, &[]);
        assert!(!empty.available);
        assert_eq!(empty.source, "Token");
        assert!(empty.error.is_some());
    }

    #[test]
    fn token_summary_merge_keeps_same_model_with_distinct_providers_separate() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let make = |source: &str, provider: &str, req: u64, tok: u64| TokenSummary {
            date: date.to_string(),
            source: source.into(),
            available: true,
            error: None,
            requests: req,
            input_tokens: tok,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            total_tokens: tok,
            hourly_tokens: [0; 24],
            models: vec![TokenModelUsage {
                model: "claude-sonnet".into(),
                provider: provider.into(),
                requests: req,
                input_tokens: tok,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                total_tokens: tok,
            }],
            agents: vec![],
            recent_days: vec![],
        };
        let merged = TokenSummary::merge(
            date,
            &[
                make("magpie@j1900", "anthropic", 3, 500),
                make("agy", "antigravity", 7, 500),
            ],
        );
        assert_eq!(merged.models.len(), 2);
        // Same total_tokens (500): higher requests (7 > 3) sorts first.
        assert_eq!(merged.models[0].provider, "antigravity");
        assert_eq!(merged.models[0].requests, 7);
        assert_eq!(merged.models[1].provider, "anthropic");
        assert_eq!(merged.models[1].requests, 3);
    }

    #[test]
    fn token_summary_merge_caps_models_at_20_and_agents_at_12() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let models: Vec<TokenModelUsage> = (0..25)
            .map(|i| TokenModelUsage {
                model: format!("model-{i:02}"),
                provider: "p".into(),
                requests: (i + 1) as u64,
                input_tokens: (i as u64 + 1) * 10,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                total_tokens: (i as u64 + 1) * 10,
            })
            .collect();
        let agents: Vec<TokenAgentUsage> = (0..16)
            .map(|i| TokenAgentUsage {
                agent: format!("agent-{i:02}"),
                requests: (i + 1) as u64,
                total_tokens: (i as u64 + 1) * 100,
            })
            .collect();
        let src = TokenSummary {
            date: date.to_string(),
            source: "agy".into(),
            available: true,
            error: None,
            requests: 1,
            input_tokens: 1,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            total_tokens: 1,
            hourly_tokens: [0; 24],
            models,
            agents,
            recent_days: vec![],
        };
        let merged = TokenSummary::merge(date, &[src]);
        assert_eq!(merged.models.len(), 20);
        assert_eq!(merged.models[0].model, "model-24");
        assert_eq!(merged.models[19].model, "model-05");
        assert_eq!(merged.agents.len(), 12);
        assert_eq!(merged.agents[0].agent, "agent-15");
        assert_eq!(merged.agents[11].agent, "agent-04");
    }
}

#[cfg(test)]
mod history_tests {
    use super::*;

    #[test]
    fn token_range_parses_labels_and_handles_month_and_leap_year_bounds() {
        let leap_day = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
        assert_eq!(TokenRange::parse("day"), Some(TokenRange::Day));
        assert_eq!(TokenRange::parse("week"), Some(TokenRange::Week));
        assert_eq!(TokenRange::parse("month"), Some(TokenRange::Month));
        assert_eq!(TokenRange::parse("year"), Some(TokenRange::Year));
        assert_eq!(TokenRange::parse("MONTH"), None);
        assert_eq!(TokenRange::Day.short_label(), "1天");
        assert_eq!(TokenRange::Day.as_str(), "day");
        assert_eq!(TokenRange::Week.short_label(), "7天");
        assert_eq!(TokenRange::Month.short_label(), "1月");
        assert_eq!(TokenRange::Year.short_label(), "1年");
        assert_eq!(
            TokenRange::Week.date_bounds(leap_day),
            (NaiveDate::from_ymd_opt(2024, 2, 23).unwrap(), leap_day)
        );
        assert_eq!(
            TokenRange::Month.date_bounds(leap_day),
            (NaiveDate::from_ymd_opt(2024, 2, 1).unwrap(), leap_day)
        );
        assert_eq!(
            TokenRange::Year.date_bounds(leap_day),
            (NaiveDate::from_ymd_opt(2023, 3, 1).unwrap(), leap_day)
        );
    }

    #[test]
    fn token_day_usage_deserializes_old_json_with_zeroed_counters() {
        let day: TokenDayUsage =
            serde_json::from_str(r#"{"date":"2026-12-22","requests":2,"total_tokens":30}"#)
                .unwrap();
        assert_eq!(day.input_tokens, 0);
        assert_eq!(day.output_tokens, 0);
        assert_eq!(day.cache_read_tokens, 0);
        assert_eq!(day.cache_write_tokens, 0);
    }

    #[test]
    fn token_history_merge_recomputes_range_metrics_breakdowns_and_trends() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let mut first_hours = [0; 24];
        first_hours[3] = 40;
        let mut second_hours = [0; 24];
        second_hours[4] = 60;
        let day = |date: &str, requests: u64, total: u64, input: u64| TokenDayUsage {
            date: date.into(),
            requests,
            total_tokens: total,
            input_tokens: input,
            output_tokens: 0,
            cache_read_tokens: total.saturating_sub(input),
            cache_write_tokens: 0,
        };
        let a = TokenHistorySummary::from_test_parts(
            date,
            TokenRange::Week,
            "magpie",
            vec![day("2026-12-21", 2, 40, 10)],
            first_hours,
            40,
            2,
        );
        let b = TokenHistorySummary::from_test_parts(
            date,
            TokenRange::Week,
            "agy",
            vec![day("2026-12-22", 3, 60, 20)],
            second_hours,
            60,
            3,
        );
        let merged = TokenHistorySummary::merge(date, TokenRange::Week, &[a, b]);
        assert_eq!(merged.total_tokens, 100);
        assert_eq!(merged.requests, 5);
        assert_eq!(merged.active_days, 2);
        assert_eq!(merged.daily_avg_tokens, 50);
        assert_eq!(merged.peak_date.as_deref(), Some("2026-12-22"));
        assert_eq!(merged.peak_tokens, 60);
        assert_eq!(merged.hourly_tokens[3], 40);
        assert_eq!(merged.hourly_tokens[4], 60);
        assert_eq!(merged.day_total_tokens, 60);
        assert_eq!(merged.day_requests, 3);
        assert_eq!(merged.trend.len(), 7);
        assert_eq!(merged.source, "magpie + agy");
        assert!((merged.cache_hit_ratio() - 0.7).abs() < 1e-9);
        for (range, expected) in [
            (TokenRange::Day, 7),
            (TokenRange::Week, 7),
            (TokenRange::Month, 31),
            (TokenRange::Year, 12),
        ] {
            let sample = TokenHistorySummary::from_test_parts(
                date,
                range,
                "sample",
                vec![TokenDayUsage {
                    date: date.to_string(),
                    requests: 1,
                    total_tokens: 1,
                    ..Default::default()
                }],
                [0; 24],
                1,
                1,
            );
            assert_eq!(sample.trend.len(), expected);
            assert!(
                sample
                    .trend
                    .windows(2)
                    .all(|window| window[0].date < window[1].date)
            );
        }
    }

    #[test]
    fn token_history_trends_are_ascending_for_every_range() {
        let anchor = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        for range in [
            TokenRange::Day,
            TokenRange::Week,
            TokenRange::Month,
            TokenRange::Year,
        ] {
            let history = TokenHistorySummary::from_test_parts(
                anchor,
                range,
                "sample",
                vec![TokenDayUsage {
                    date: anchor.to_string(),
                    total_tokens: 1,
                    ..Default::default()
                }],
                [0; 24],
                1,
                1,
            );
            assert!(
                history
                    .trend
                    .windows(2)
                    .all(|window| window[0].date < window[1].date),
                "{range:?}"
            );
        }
    }

    #[test]
    fn token_history_merge_caps_direct_model_and_agent_breakdowns() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let mut sample = TokenHistorySummary::from_test_parts(
            date,
            TokenRange::Day,
            "sample",
            vec![TokenDayUsage {
                date: date.to_string(),
                requests: 1,
                total_tokens: 1,
                ..Default::default()
            }],
            [0; 24],
            1,
            1,
        );
        sample.models = (0..25)
            .map(|index| TokenModelUsage {
                model: format!("m{index}"),
                provider: "p".into(),
                requests: 1,
                input_tokens: 0,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                total_tokens: index + 1,
            })
            .collect();
        sample.agents = (0..16)
            .map(|index| TokenAgentUsage {
                agent: format!("a{index}"),
                requests: 1,
                total_tokens: index + 1,
            })
            .collect();
        let merged = TokenHistorySummary::merge(date, TokenRange::Day, &[sample]);
        assert_eq!(merged.models.len(), 20);
        assert_eq!(merged.models[0].model, "m24");
        assert_eq!(merged.agents.len(), 12);
        assert_eq!(merged.agents[0].agent, "a15");
    }

    #[test]
    fn heat_levels_cover_empty_sparse_dense_and_spike_distributions() {
        assert_eq!(compute_heat_levels(&[]), Vec::<u8>::new());
        assert_eq!(compute_heat_levels(&[0, 0]), vec![0, 0]);
        assert_eq!(compute_heat_levels(&[1, 2, 3, 4]), vec![1, 2, 3, 4]);
        let dense = compute_heat_levels(&[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(dense[0], 0);
        for level in 1..=4 {
            assert!(dense.contains(&level));
        }
        let spike = compute_heat_levels(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 100]);
        for level in 1..=4 {
            assert!(spike.contains(&level));
        }
    }

    #[test]
    fn overview_heatmap_builds_ascending_grid_and_period_aggregates() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let mut active = BTreeMap::new();
        active.insert(date, 7200.0);
        active.insert(date.pred_opt().unwrap(), 3600.0);
        let tokens = vec![TokenDayUsage {
            date: date.to_string(),
            requests: 3,
            total_tokens: 900,
            ..Default::default()
        }];
        let summary = OverviewHeatmapSummary::build(
            date,
            OverviewHeatRange::Month,
            3600.0,
            &active,
            &tokens,
            "both",
            true,
        );
        assert_eq!(summary.days.len(), 371);
        assert!(
            summary
                .days
                .windows(2)
                .all(|days| days[0].date < days[1].date)
        );
        assert_eq!(summary.screen_active_days, 2);
        assert_eq!(summary.goal_met_days, 2);
        assert_eq!(summary.avg_active_seconds, 5400.0);
        assert_eq!(summary.total_tokens, 900);
        assert_eq!(summary.avg_tokens, 900);
        assert_eq!(summary.synergy_days, 1);
        assert_eq!(summary.peak_screen_date.as_deref(), Some("2026-12-22"));
        assert_eq!(summary.peak_token_date.as_deref(), Some("2026-12-22"));
    }

    #[test]
    fn overview_heat_modes_ranges_serde_and_levels_are_stable() {
        assert_eq!(
            serde_json::to_string(&OverviewHeatMode::Dual).unwrap(),
            "\"dual\""
        );
        assert_eq!(
            serde_json::from_str::<OverviewHeatRange>("\"month\"").unwrap(),
            OverviewHeatRange::Month
        );
        assert_eq!(
            OverviewHeatMode::parse("screen"),
            Some(OverviewHeatMode::Screen)
        );
        assert_eq!(
            OverviewHeatRange::parse("year"),
            Some(OverviewHeatRange::Year)
        );
        assert_eq!(heat_level_f64(&[0.0, 1.0, 2.0, 3.0]), vec![0, 2, 3, 4]);
        assert_eq!(heat_level_u64(&[0, 0]), vec![0, 0]);
        assert!(heat_level_u64(&[1, 2, 3, 4, 5, 6, 7, 8]).contains(&4));
    }
}
