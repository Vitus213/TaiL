//! Versioned, privacy-filtered personal data archive.
use anyhow::{Result, bail};
use chrono::{Datelike, Local, Months, NaiveDate, Weekday};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::domain::quota::QuotaReport;
use crate::domain::{DashboardBundle, TokenAgentUsage, TokenModelUsage, TokenSummary};

pub const SCHEMA_VERSION: u32 = 1;
const MAX_APPS: usize = 50;
const MAX_DOMAINS: usize = 50;
const MAX_MODELS: usize = 30;
const MAX_AGENTS: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArchiveNamedSeconds {
    pub name: String,
    pub seconds: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ArchiveTokenModel {
    pub provider: String,
    pub model: String,
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub total_tokens: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ArchiveTokenAgent {
    pub agent: String,
    pub requests: u64,
    pub total_tokens: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ArchiveTokenDay {
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub total_tokens: u64,
    pub hourly_tokens: [u64; 24],
    pub models: Vec<ArchiveTokenModel>,
    pub agents: Vec<ArchiveTokenAgent>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArchiveQuotaWindow {
    pub source: String,
    pub group: String,
    pub window: String,
    pub remaining_fraction: Option<f64>,
    pub exhausted: bool,
    pub disabled: bool,
    pub issue: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArchiveScreen {
    pub active_seconds: f64,
    pub idle_seconds: f64,
    pub goal_hours: f64,
    pub goal_met: bool,
    pub first_active_at: Option<String>,
    pub last_active_at: Option<String>,
    pub longest_streak_seconds: f64,
    pub deep_work_seconds: f64,
    pub context_switches: u32,
    pub focus_score: u32,
    pub hourly_seconds: [u32; 24],
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HostDailyArchive {
    pub schema_version: u32,
    pub date: String,
    pub host: String,
    pub finalized: bool,
    pub screen: ArchiveScreen,
    pub categories: Vec<ArchiveNamedSeconds>,
    pub apps: Vec<ArchiveNamedSeconds>,
    pub apps_other_seconds: f64,
    pub web_total_seconds: f64,
    pub web_domains: Vec<ArchiveNamedSeconds>,
    pub web_other_seconds: f64,
    pub agy_tokens: Option<ArchiveTokenDay>,
    pub quota_eod: Vec<ArchiveQuotaWindow>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MagpieDailyArchive {
    pub schema_version: u32,
    pub date: String,
    pub finalized: bool,
    pub tokens: ArchiveTokenDay,
    pub quota_eod: Vec<ArchiveQuotaWindow>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArchiveSchema {
    pub schema_version: u32,
    pub top_apps: usize,
    pub top_domains: usize,
    pub top_models: usize,
    pub top_agents: usize,
    pub hosts: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ArchiveRunSummary {
    pub dates_archived: Vec<String>,
    pub files_written: u32,
    pub rollups_updated: Vec<String>,
    pub committed: bool,
    pub pushed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct RollupDay {
    date: String,
    host: String,
    active: f64,
    idle: f64,
    goal: bool,
    hourly: [u32; 24],
    tokens: ArchiveTokenDay,
    apps: Vec<ArchiveNamedSeconds>,
    apps_other: f64,
    categories: Vec<ArchiveNamedSeconds>,
    domains: Vec<ArchiveNamedSeconds>,
    web_total: f64,
    quota: Vec<ArchiveQuotaWindow>,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MonthlyRollup {
    pub year_month: String,
    pub active_seconds: f64,
    pub idle_seconds: f64,
    pub total_tokens: u64,
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub active_days: u32,
    pub goal_days: u32,
    pub synergy_days: u32,
    pub mom_delta: Option<MonthDelta>,
    pub hourly_screen_sum_seconds: [u64; 24],
    pub hourly_screen_avg_seconds: [f64; 24],
    pub hourly_tokens_sum: [u64; 24],
    pub hourly_tokens_avg: [f64; 24],
    pub screen_hour_tokens: u64,
    pub offscreen_agent_tokens: u64,
    pub screen_hour_token_pct: f64,
    pub offscreen_agent_token_pct: f64,
    pub top_apps: Vec<RollupNamedSeconds>,
    pub top_categories: Vec<RollupNamedSeconds>,
    pub top_domains: Vec<RollupNamedSeconds>,
    pub top_models: Vec<RollupTokenModel>,
    pub top_agents: Vec<RollupTokenAgent>,
    pub hosts: BTreeMap<String, HostRollup>,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MonthDelta {
    pub screen_seconds: f64,
    pub screen_pct: Option<f64>,
    pub tokens: i64,
    pub tokens_pct: Option<f64>,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HostRollup {
    pub active_seconds: f64,
    pub days: u32,
    pub agy_tokens: u64,
    pub share_pct: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AnnualRollup {
    pub year: i32,
    pub total_active_seconds: f64,
    pub total_tokens: u64,
    pub active_days: u32,
    pub goal_days: u32,
    pub synergy_days: u32,
    pub screen_hour_tokens: u64,
    pub offscreen_agent_tokens: u64,
    pub screen_hour_token_pct: f64,
    pub offscreen_agent_token_pct: f64,
    pub monthly: Vec<MonthlyRollup>,
    pub weekday: DayPart,
    pub weekend: DayPart,
    pub busiest_screen_days: Vec<DailyPeak>,
    pub busiest_token_days: Vec<DailyPeak>,
    pub top_apps: Vec<RollupNamedSeconds>,
    pub top_categories: Vec<RollupNamedSeconds>,
    pub top_domains: Vec<RollupNamedSeconds>,
    pub top_models: Vec<RollupTokenModel>,
    pub top_agents: Vec<RollupTokenAgent>,
    pub quota_exhaustion_counts: BTreeMap<String, u32>,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DayPart {
    pub avg_active_seconds: f64,
    pub avg_tokens: f64,
    pub days: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DailyPeak {
    pub date: String,
    pub value: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct RollupNamedSeconds {
    pub name: String,
    pub seconds: f64,
    pub pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct RollupTokenModel {
    pub provider: String,
    pub model: String,
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub total_tokens: u64,
    pub pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct RollupTokenAgent {
    pub agent: String,
    pub requests: u64,
    pub total_tokens: u64,
    pub pct: f64,
}

pub fn default_archive_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("work/VitusData/tail"))
}
pub fn archive_dir_from_env() -> Option<PathBuf> {
    std::env::var_os("TAILCTL_ARCHIVE_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| default_archive_dir().filter(|p| p.is_dir()))
}

pub fn resolve_archive_dir(cli_dir: Option<&str>) -> PathBuf {
    cli_dir
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("TAILCTL_ARCHIVE_DIR")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .or_else(default_archive_dir)
        .unwrap_or_else(|| PathBuf::from("work/VitusData/tail"))
}

fn sorted_seconds(
    mut values: Vec<ArchiveNamedSeconds>,
    limit: usize,
) -> (Vec<ArchiveNamedSeconds>, f64) {
    values.retain(|v| v.seconds.is_finite() && v.seconds >= 0.0 && !v.name.is_empty());
    values.sort_by(|a, b| {
        b.seconds
            .total_cmp(&a.seconds)
            .then_with(|| a.name.cmp(&b.name))
    });
    let other = values.iter().skip(limit).map(|v| v.seconds).sum();
    values.truncate(limit);
    (values, other)
}
fn domain_only(raw: &str) -> String {
    let mut value = raw.trim();
    if let Some((_, rest)) = value.split_once("://") {
        value = rest;
    }
    value = value.split(['/', '?', '#']).next().unwrap_or(value);
    value = value.rsplit_once('@').map_or(value, |(_, host)| host);
    value = value
        .trim_start_matches('[')
        .split(']')
        .next()
        .unwrap_or(value);
    if let Some((host, port)) = value.rsplit_once(':')
        && port.bytes().all(|b| b.is_ascii_digit())
    {
        value = host;
    }
    let value = value.trim().to_ascii_lowercase();
    value.strip_prefix("www.").unwrap_or(&value).to_owned()
}
fn ignored_domain(domain: &str) -> bool {
    std::env::var("TAILCTL_ARCHIVE_IGNORE_DOMAINS")
        .ok()
        .into_iter()
        .flat_map(|v| v.split(',').map(str::to_owned).collect::<Vec<_>>())
        .map(|v| domain_only(&v))
        .any(|ignore| {
            !ignore.is_empty() && (domain == ignore || domain.ends_with(&format!(".{ignore}")))
        })
}
fn token_day(s: &TokenSummary) -> ArchiveTokenDay {
    ArchiveTokenDay {
        requests: s.requests,
        input_tokens: s.input_tokens,
        output_tokens: s.output_tokens,
        cache_read_tokens: s.cache_read_tokens,
        cache_write_tokens: s.cache_write_tokens,
        total_tokens: s.total_tokens,
        hourly_tokens: s.hourly_tokens,
        models: top_models(&s.models),
        agents: top_agents(&s.agents),
    }
}
fn top_models(values: &[TokenModelUsage]) -> Vec<ArchiveTokenModel> {
    let mut merged: BTreeMap<(String, String), ArchiveTokenModel> = BTreeMap::new();
    for v in values {
        let key = (clean_label(&v.provider), clean_label(&v.model));
        let row = merged
            .entry(key.clone())
            .or_insert_with(|| ArchiveTokenModel {
                provider: key.0.clone(),
                model: key.1.clone(),
                requests: 0,
                input_tokens: 0,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                total_tokens: 0,
            });
        row.requests = row.requests.saturating_add(v.requests);
        row.input_tokens = row.input_tokens.saturating_add(v.input_tokens);
        row.output_tokens = row.output_tokens.saturating_add(v.output_tokens);
        row.cache_read_tokens = row.cache_read_tokens.saturating_add(v.cache_read_tokens);
        row.cache_write_tokens = row.cache_write_tokens.saturating_add(v.cache_write_tokens);
        row.total_tokens = row.total_tokens.saturating_add(v.total_tokens);
    }
    let mut out: Vec<_> = merged.into_values().collect();
    out.sort_by(|a, b| {
        b.total_tokens
            .cmp(&a.total_tokens)
            .then_with(|| a.provider.cmp(&b.provider))
            .then_with(|| a.model.cmp(&b.model))
    });
    out.truncate(MAX_MODELS);
    out
}
fn top_agents(values: &[TokenAgentUsage]) -> Vec<ArchiveTokenAgent> {
    let mut merged: BTreeMap<String, ArchiveTokenAgent> = BTreeMap::new();
    for v in values {
        let key = clean_label(&v.agent);
        let row = merged
            .entry(key.clone())
            .or_insert_with(|| ArchiveTokenAgent {
                agent: key,
                requests: 0,
                total_tokens: 0,
            });
        row.requests = row.requests.saturating_add(v.requests);
        row.total_tokens = row.total_tokens.saturating_add(v.total_tokens);
    }
    let mut out: Vec<_> = merged.into_values().collect();
    out.sort_by(|a, b| {
        b.total_tokens
            .cmp(&a.total_tokens)
            .then_with(|| a.agent.cmp(&b.agent))
    });
    out.truncate(MAX_AGENTS);
    out
}
fn clean_label(value: &str) -> String {
    let mut value = value.to_owned();
    for scheme in ["http://", "https://"] {
        value = value.replace(scheme, "");
    }
    value
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '?' | '@'))
        .collect::<String>()
        .trim()
        .to_owned()
}
fn quotas(report: &QuotaReport, source: &str) -> Vec<ArchiveQuotaWindow> {
    report
        .windows()
        .filter(|w| (source == "antigravity") == w.id.starts_with("agy"))
        .map(|w| ArchiveQuotaWindow {
            source: clean_label(source),
            group: clean_label(&w.group),
            window: clean_label(&w.window),
            remaining_fraction: w.balance.remaining_fraction,
            exhausted: w.balance.remaining_fraction.is_some_and(|v| v <= 0.0),
            disabled: w.balance.disabled,
            issue: w
                .issue
                .map(|v| clean_label(&format!("{v:?}").to_ascii_lowercase())),
        })
        .collect()
}

pub fn host_archive(
    date: NaiveDate,
    host: &str,
    bundle: &DashboardBundle,
    tokens: &TokenSummary,
    goal_hours: f64,
    quota: &QuotaReport,
) -> HostDailyArchive {
    let mut app_totals = BTreeMap::new();
    for app in &bundle.apps {
        *app_totals.entry(clean_label(&app.app)).or_insert(0.0) += app.seconds.max(0.0);
    }
    let (apps, apps_other_seconds) = sorted_seconds(
        app_totals
            .into_iter()
            .map(|(name, seconds)| ArchiveNamedSeconds { name, seconds })
            .collect(),
        MAX_APPS,
    );
    let mut category_totals = BTreeMap::new();
    for category in &bundle.categories {
        *category_totals
            .entry(clean_label(&category.category))
            .or_insert(0.0) += category.seconds.max(0.0);
    }
    let cats = sorted_seconds(
        category_totals
            .into_iter()
            .map(|(name, seconds)| ArchiveNamedSeconds { name, seconds })
            .collect(),
        usize::MAX,
    )
    .0;
    let mut domain_totals = BTreeMap::new();
    let mut web_other_seconds = 0.0;
    for domain in &bundle.web.domains {
        let name = domain_only(&domain.domain);
        if name.is_empty() || ignored_domain(&name) {
            web_other_seconds += domain.seconds.max(0.0);
        } else {
            *domain_totals.entry(name).or_insert(0.0) += domain.seconds.max(0.0);
        }
    }
    let (web_domains, top_other) = sorted_seconds(
        domain_totals
            .into_iter()
            .map(|(name, seconds)| ArchiveNamedSeconds { name, seconds })
            .collect(),
        MAX_DOMAINS,
    );
    web_other_seconds += top_other;
    let web_total_seconds = bundle.web.total_seconds.max(0.0);
    let domain_sum = web_domains.iter().map(|v| v.seconds).sum::<f64>();
    web_other_seconds += (web_total_seconds - domain_sum - web_other_seconds).max(0.0);
    let web_total_seconds = web_total_seconds.max(domain_sum + web_other_seconds);
    let first = bundle
        .timeline
        .first()
        .and_then(|b| chrono::DateTime::from_timestamp(b.start_epoch as i64, 0))
        .map(|d| d.with_timezone(&Local).format("%H:%M").to_string());
    let last = bundle
        .timeline
        .last()
        .and_then(|b| chrono::DateTime::from_timestamp(b.end_epoch as i64, 0))
        .map(|d| d.with_timezone(&Local).format("%H:%M").to_string());
    let mut spans: Vec<(f64, f64)> = bundle
        .timeline
        .iter()
        .filter_map(|block| {
            let start = block.start_epoch;
            let end = block.end_epoch.max(start + block.seconds.max(0.0));
            (end > start).then_some((start, end))
        })
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (start, end) in spans {
        if let Some((_, last_end)) = merged.last_mut()
            && start <= *last_end + 180.0
        {
            *last_end = (*last_end).max(end);
        } else {
            merged.push((start, end));
        }
    }
    let deep = merged
        .iter()
        .map(|(start, end)| end - start)
        .filter(|seconds| *seconds >= 1500.0)
        .sum();
    let mut hourly = [0u32; 24];
    for (i, v) in bundle.snapshot.timeline.iter().enumerate() {
        hourly[i] = v.max(0.0).round() as u32;
    }
    HostDailyArchive {
        schema_version: SCHEMA_VERSION,
        date: date.to_string(),
        host: clean_label(host),
        finalized: date < Local::now().date_naive(),
        screen: ArchiveScreen {
            active_seconds: bundle.snapshot.active_seconds,
            idle_seconds: bundle.snapshot.idle_seconds,
            goal_hours,
            goal_met: goal_hours > 0.0 && bundle.snapshot.active_seconds >= goal_hours * 3600.0,
            first_active_at: first,
            last_active_at: last,
            longest_streak_seconds: bundle.focus.longest_streak_seconds,
            deep_work_seconds: deep,
            context_switches: bundle.focus.switch_count as u32,
            focus_score: bundle.focus.focus_score,
            hourly_seconds: hourly,
        },
        categories: sorted_seconds(cats, usize::MAX).0,
        apps,
        apps_other_seconds,
        web_total_seconds,
        web_domains,
        web_other_seconds,
        agy_tokens: Some(token_day(tokens)),
        quota_eod: quotas(quota, "antigravity"),
    }
}
pub fn magpie_archive(
    date: NaiveDate,
    summary: &TokenSummary,
    quota: &QuotaReport,
) -> MagpieDailyArchive {
    MagpieDailyArchive {
        schema_version: SCHEMA_VERSION,
        date: date.to_string(),
        finalized: date < Local::now().date_naive(),
        tokens: token_day(summary),
        quota_eod: quotas(quota, "magpie"),
    }
}

pub fn write_json_if_changed(path: &Path, value: &impl Serialize) -> Result<bool> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    if fs::read(path).ok().as_deref() == Some(&bytes) {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_file_name(format!(
        ".{}.tmp.{}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("archive"),
        std::process::id()
    ));
    fs::write(&tmp, &bytes)?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(true)
}
fn read_json<T: for<'a> Deserialize<'a>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}
fn host_files(root: &Path) -> Vec<(PathBuf, HostDailyArchive)> {
    let mut out = Vec::new();
    for host in fs::read_dir(root.join("daily/hosts"))
        .ok()
        .into_iter()
        .flatten()
        .flatten()
    {
        for year in fs::read_dir(host.path())
            .ok()
            .into_iter()
            .flatten()
            .flatten()
        {
            for file in fs::read_dir(year.path())
                .ok()
                .into_iter()
                .flatten()
                .flatten()
            {
                if file.path().extension().and_then(|s| s.to_str()) == Some("json")
                    && let Some(value) = read_json(&file.path())
                {
                    out.push((file.path(), value));
                }
            }
        }
    }
    out
}
fn shared_files(root: &Path) -> Vec<(PathBuf, MagpieDailyArchive)> {
    let mut out = Vec::new();
    for year in fs::read_dir(root.join("daily/shared/magpie"))
        .ok()
        .into_iter()
        .flatten()
        .flatten()
    {
        for file in fs::read_dir(year.path())
            .ok()
            .into_iter()
            .flatten()
            .flatten()
        {
            if file.path().extension().and_then(|s| s.to_str()) == Some("json")
                && let Some(value) = read_json(&file.path())
            {
                out.push((file.path(), value));
            }
        }
    }
    out
}
#[derive(Default)]
struct RollupAggregate {
    active: f64,
    idle: f64,
    goal: bool,
    hourly: [u64; 24],
    tokens: ArchiveTokenDay,
    apps: BTreeMap<String, f64>,
    categories: BTreeMap<String, f64>,
    domains: BTreeMap<String, f64>,
    web_total: f64,
    apps_other: f64,
    quotas: Vec<ArchiveQuotaWindow>,
    hosts: BTreeMap<String, (f64, u32, u64)>,
}

fn aggregate_days<'a>(
    days: impl IntoIterator<Item = &'a RollupDay>,
) -> BTreeMap<String, RollupAggregate> {
    let mut out: BTreeMap<String, RollupAggregate> = BTreeMap::new();
    for day in days {
        let entry = out.entry(day.date.clone()).or_default();
        entry.active += day.active;
        entry.idle += day.idle;
        entry.goal |= day.goal;
        for i in 0..24 {
            entry.hourly[i] += u64::from(day.hourly[i]);
            entry.tokens.hourly_tokens[i] =
                entry.tokens.hourly_tokens[i].saturating_add(day.tokens.hourly_tokens[i]);
        }
        entry.tokens.requests = entry.tokens.requests.saturating_add(day.tokens.requests);
        entry.tokens.input_tokens = entry
            .tokens
            .input_tokens
            .saturating_add(day.tokens.input_tokens);
        entry.tokens.output_tokens = entry
            .tokens
            .output_tokens
            .saturating_add(day.tokens.output_tokens);
        entry.tokens.cache_read_tokens = entry
            .tokens
            .cache_read_tokens
            .saturating_add(day.tokens.cache_read_tokens);
        entry.tokens.cache_write_tokens = entry
            .tokens
            .cache_write_tokens
            .saturating_add(day.tokens.cache_write_tokens);
        entry.tokens.total_tokens = entry
            .tokens
            .total_tokens
            .saturating_add(day.tokens.total_tokens);
        for model in &day.tokens.models {
            let key = format!("{}\0{}", model.provider, model.model);
            let row = entry
                .tokens
                .models
                .iter_mut()
                .find(|m| format!("{}\0{}", m.provider, m.model) == key);
            if let Some(row) = row {
                row.requests += model.requests;
                row.input_tokens += model.input_tokens;
                row.output_tokens += model.output_tokens;
                row.cache_read_tokens += model.cache_read_tokens;
                row.cache_write_tokens += model.cache_write_tokens;
                row.total_tokens += model.total_tokens;
            } else {
                entry.tokens.models.push(model.clone());
            }
        }
        for agent in &day.tokens.agents {
            if let Some(row) = entry
                .tokens
                .agents
                .iter_mut()
                .find(|a| a.agent == agent.agent)
            {
                row.requests += agent.requests;
                row.total_tokens += agent.total_tokens;
            } else {
                entry.tokens.agents.push(agent.clone());
            }
        }
        for item in &day.apps {
            *entry.apps.entry(item.name.clone()).or_insert(0.0) += item.seconds;
        }
        entry.apps_other += day.apps_other;
        for item in &day.categories {
            *entry.categories.entry(item.name.clone()).or_insert(0.0) += item.seconds;
        }
        for item in &day.domains {
            *entry.domains.entry(item.name.clone()).or_insert(0.0) += item.seconds;
        }
        entry.web_total += day.web_total;
        entry.quotas.extend(day.quota.clone());
        if day.host != "shared" {
            let host = entry.hosts.entry(day.host.clone()).or_default();
            host.0 += day.active;
            host.1 += 1;
            host.2 += day.tokens.total_tokens;
        }
    }
    out
}

fn named_rollup(
    values: BTreeMap<String, f64>,
    total: f64,
    limit: usize,
) -> Vec<RollupNamedSeconds> {
    let mut values: Vec<_> = values
        .into_iter()
        .map(|(name, seconds)| RollupNamedSeconds {
            name,
            seconds,
            pct: if total > 0.0 {
                seconds / total * 100.0
            } else {
                0.0
            },
        })
        .collect();
    values.sort_by(|a, b| {
        b.seconds
            .total_cmp(&a.seconds)
            .then_with(|| a.name.cmp(&b.name))
    });
    values.truncate(limit);
    values
}

fn rollup_month(_root: &Path, year_month: &str, all: &[RollupDay]) -> MonthlyRollup {
    let selected: Vec<_> = all
        .iter()
        .filter(|d| d.date.starts_with(year_month))
        .collect();
    let grouped = aggregate_days(selected.iter().copied());
    let mut r = MonthlyRollup {
        year_month: year_month.to_owned(),
        ..Default::default()
    };
    let days = grouped.len() as f64;
    let mut apps = BTreeMap::new();
    let mut categories = BTreeMap::new();
    let mut domains = BTreeMap::new();
    let mut app_total = 0.0;
    let mut category_total = 0.0;
    let mut web_total = 0.0;
    for (date, day) in &grouped {
        r.active_seconds += day.active;
        r.idle_seconds += day.idle;
        r.total_tokens += day.tokens.total_tokens;
        r.requests += day.tokens.requests;
        r.input_tokens += day.tokens.input_tokens;
        r.output_tokens += day.tokens.output_tokens;
        r.cache_read_tokens += day.tokens.cache_read_tokens;
        r.cache_write_tokens += day.tokens.cache_write_tokens;
        r.active_days += (day.active > 0.0) as u32;
        r.goal_days += (day.goal || day.active >= 8.0 * 3600.0) as u32;
        r.synergy_days += (day.active > 0.0 && day.tokens.total_tokens > 0) as u32;
        for i in 0..24 {
            r.hourly_screen_sum_seconds[i] += day.hourly[i];
            r.hourly_tokens_sum[i] += day.tokens.hourly_tokens[i];
            if day.hourly[i] > 0 {
                r.screen_hour_tokens += day.tokens.hourly_tokens[i];
            } else {
                r.offscreen_agent_tokens += day.tokens.hourly_tokens[i];
            }
        }
        for (name, seconds) in &day.apps {
            *apps.entry(name.clone()).or_insert(0.0) += seconds;
            app_total += seconds;
        }
        app_total += day.apps_other;
        for (name, seconds) in &day.categories {
            *categories.entry(name.clone()).or_insert(0.0) += seconds;
            category_total += seconds;
        }
        for (name, seconds) in &day.domains {
            *domains.entry(name.clone()).or_insert(0.0) += seconds;
        }
        web_total += day.web_total;
        for (host, (active, count, tokens)) in &day.hosts {
            let row = r.hosts.entry(host.clone()).or_default();
            row.active_seconds += active;
            row.days += *count;
            row.agy_tokens += tokens;
        }
        let _ = date;
    }
    for i in 0..24 {
        r.hourly_screen_avg_seconds[i] = r.hourly_screen_sum_seconds[i] as f64 / days.max(1.0);
        r.hourly_tokens_avg[i] = r.hourly_tokens_sum[i] as f64 / days.max(1.0);
    }
    let split = (r.screen_hour_tokens + r.offscreen_agent_tokens) as f64;
    r.screen_hour_token_pct = if split > 0.0 {
        r.screen_hour_tokens as f64 / split * 100.0
    } else {
        0.0
    };
    r.offscreen_agent_token_pct = if split > 0.0 {
        r.offscreen_agent_tokens as f64 / split * 100.0
    } else {
        0.0
    };
    r.top_apps = named_rollup(apps, app_total, MAX_APPS);
    r.top_categories = named_rollup(categories, category_total, usize::MAX);
    r.top_domains = named_rollup(domains, web_total, MAX_DOMAINS);
    let token_total = r.total_tokens as f64;
    let mut models = BTreeMap::new();
    let mut agents = BTreeMap::new();
    for day in grouped.values() {
        for m in &day.tokens.models {
            let row = models
                .entry((m.provider.clone(), m.model.clone()))
                .or_insert_with(|| ArchiveTokenModel {
                    provider: m.provider.clone(),
                    model: m.model.clone(),
                    ..Default::default()
                });
            row.requests += m.requests;
            row.input_tokens += m.input_tokens;
            row.output_tokens += m.output_tokens;
            row.cache_read_tokens += m.cache_read_tokens;
            row.cache_write_tokens += m.cache_write_tokens;
            row.total_tokens += m.total_tokens;
        }
        for a in &day.tokens.agents {
            let row = agents
                .entry(a.agent.clone())
                .or_insert_with(|| ArchiveTokenAgent {
                    agent: a.agent.clone(),
                    ..Default::default()
                });
            row.requests += a.requests;
            row.total_tokens += a.total_tokens;
        }
    }
    let mut model_rows: Vec<_> = models
        .into_values()
        .map(|m| RollupTokenModel {
            pct: if token_total > 0.0 {
                m.total_tokens as f64 / token_total * 100.0
            } else {
                0.0
            },
            provider: m.provider,
            model: m.model,
            requests: m.requests,
            input_tokens: m.input_tokens,
            output_tokens: m.output_tokens,
            cache_read_tokens: m.cache_read_tokens,
            cache_write_tokens: m.cache_write_tokens,
            total_tokens: m.total_tokens,
        })
        .collect();
    model_rows.sort_by(|a, b| {
        b.total_tokens
            .cmp(&a.total_tokens)
            .then_with(|| a.provider.cmp(&b.provider))
            .then_with(|| a.model.cmp(&b.model))
    });
    model_rows.truncate(MAX_MODELS);
    r.top_models = model_rows;
    let mut agent_rows: Vec<_> = agents
        .into_values()
        .map(|a| RollupTokenAgent {
            pct: if token_total > 0.0 {
                a.total_tokens as f64 / token_total * 100.0
            } else {
                0.0
            },
            agent: a.agent,
            requests: a.requests,
            total_tokens: a.total_tokens,
        })
        .collect();
    agent_rows.sort_by(|a, b| {
        b.total_tokens
            .cmp(&a.total_tokens)
            .then_with(|| a.agent.cmp(&b.agent))
    });
    agent_rows.truncate(MAX_AGENTS);
    r.top_agents = agent_rows;
    let screen_total = r.active_seconds;
    for host in r.hosts.values_mut() {
        host.share_pct = if screen_total > 0.0 {
            host.active_seconds / screen_total * 100.0
        } else {
            0.0
        };
    }
    r
}

fn annual_markdown(r: &AnnualRollup) -> String {
    let mut s = format!(
        "# TaiL archive {}\n\n## Yearly Overview\n\n| Metric | Value |\n|---|---:|\n| Active seconds | {:.2} |\n| Tokens | {} |\n| Active days | {} |\n| Goal days | {} |\n| Synergy days | {} |\n| Screen-hour tokens | {} ({:.2}%) |\n| Offscreen-agent tokens | {} ({:.2}%) |\n| Weekday days | {} |\n| Weekend days | {} |\n\n## Monthly Series\n\n| Month | Active seconds | Tokens | Active days | Goal days | Synergy days | MoM delta |\n|---|---:|---:|---:|---:|---:|---:|\n",
        r.year,
        r.total_active_seconds,
        r.total_tokens,
        r.active_days,
        r.goal_days,
        r.synergy_days,
        r.screen_hour_tokens,
        r.screen_hour_token_pct,
        r.offscreen_agent_tokens,
        r.offscreen_agent_token_pct,
        r.weekday.days,
        r.weekend.days
    );
    for m in &r.monthly {
        s.push_str(&format!(
            "| {} | {:.2} | {} | {} | {} | {} | {} |\n",
            m.year_month,
            m.active_seconds,
            m.total_tokens,
            m.active_days,
            m.goal_days,
            m.synergy_days,
            m.mom_delta
                .as_ref()
                .map_or_else(|| "-".into(), |d| format!("{:.2}", d.screen_seconds))
        ));
    }
    s.push_str("\n## Weekday vs Weekend\n\n| Part | Days | Avg active seconds | Avg tokens |\n|---|---:|---:|---:|\n");
    for (name, part) in [("Weekday", &r.weekday), ("Weekend", &r.weekend)] {
        s.push_str(&format!(
            "| {name} | {} | {:.2} | {:.2} |\n",
            part.days, part.avg_active_seconds, part.avg_tokens
        ));
    }
    s.push_str("\n## Host Breakdown\n\n| Host | Active seconds | Days | agy tokens | Share |\n|---|---:|---:|---:|---:|\n");
    let mut host_rows = r.monthly.iter().flat_map(|m| m.hosts.iter()).fold(
        BTreeMap::new(),
        |mut acc, (host, value)| {
            let row = acc.entry(host).or_insert(HostRollup::default());
            row.active_seconds += value.active_seconds;
            row.days += value.days;
            row.agy_tokens += value.agy_tokens;
            acc
        },
    );
    let total_host_seconds: f64 = host_rows.values().map(|row| row.active_seconds).sum();
    for value in host_rows.values_mut() {
        value.share_pct = if total_host_seconds > 0.0 {
            value.active_seconds / total_host_seconds * 100.0
        } else {
            0.0
        };
    }
    for (host, value) in host_rows.into_iter() {
        s.push_str(&format!(
            "| {host} | {:.2} | {} | {} | {:.2}% |\n",
            value.active_seconds, value.days, value.agy_tokens, value.share_pct
        ));
    }
    for (title, rows) in [
        (
            "Top Apps",
            r.monthly
                .iter()
                .flat_map(|m| m.top_apps.iter())
                .collect::<Vec<_>>(),
        ),
        (
            "Top Categories",
            r.monthly
                .iter()
                .flat_map(|m| m.top_categories.iter())
                .collect(),
        ),
        (
            "Top Domains",
            r.monthly
                .iter()
                .flat_map(|m| m.top_domains.iter())
                .collect(),
        ),
    ] {
        s.push_str(&format!(
            "\n## {title}\n\n| Name | Seconds | Percent |\n|---|---:|---:|\n"
        ));
        for row in rows {
            s.push_str(&format!(
                "| {} | {:.2} | {:.2}% |\n",
                row.name, row.seconds, row.pct
            ));
        }
    }
    s.push_str("\n## Top Models\n\n| Provider | Model | Tokens | Percent |\n|---|---|---:|---:|\n");
    for row in &r.top_models {
        s.push_str(&format!(
            "| {} | {} | {} | {:.2}% |\n",
            row.provider, row.model, row.total_tokens, row.pct
        ));
    }
    s.push_str("\n## Top Agents\n\n| Agent | Tokens | Percent |\n|---|---:|---:|\n");
    for row in &r.top_agents {
        s.push_str(&format!(
            "| {} | {} | {:.2}% |\n",
            row.agent, row.total_tokens, row.pct
        ));
    }
    s.push_str("\n## Top 5 Busiest Screen Days\n\n");
    for row in &r.busiest_screen_days {
        s.push_str(&format!("- {}: {:.2}\n", row.date, row.value));
    }
    s.push_str("\n## Top 5 Busiest Token Days\n\n");
    for row in &r.busiest_token_days {
        s.push_str(&format!("- {}: {:.2}\n", row.date, row.value));
    }
    if !r.quota_exhaustion_counts.is_empty() {
        s.push_str("\n## Quota Exhaustion Counts\n\n");
        for (key, count) in &r.quota_exhaustion_counts {
            s.push_str(&format!("- {key}: {count}\n"));
        }
    }
    s
}

pub fn rebuild_rollups(root: &Path) -> Result<Vec<String>> {
    let mut days = Vec::new();
    for (_, h) in host_files(root) {
        days.push(RollupDay {
            date: h.date,
            host: h.host,
            active: h.screen.active_seconds,
            idle: h.screen.idle_seconds,
            goal: h.screen.goal_met,
            hourly: h.screen.hourly_seconds,
            tokens: h.agy_tokens.unwrap_or_default(),
            apps: h.apps,
            apps_other: h.apps_other_seconds,
            categories: h.categories,
            domains: h.web_domains,
            web_total: h.web_total_seconds,
            quota: h.quota_eod,
        });
    }
    for (_, m) in shared_files(root) {
        days.push(RollupDay {
            date: m.date,
            host: "shared".into(),
            active: 0.0,
            idle: 0.0,
            goal: false,
            hourly: [0; 24],
            tokens: m.tokens,
            apps: vec![],
            apps_other: 0.0,
            categories: vec![],
            domains: vec![],
            web_total: 0.0,
            quota: m.quota_eod,
        });
    }
    days.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.host.cmp(&b.host)));
    let months: BTreeSet<_> = days
        .iter()
        .filter_map(|d| d.date.get(..7).map(str::to_owned))
        .collect();
    let mut updated = Vec::new();
    for ym in months {
        let mut rollup = rollup_month(root, &ym, &days);
        if let Ok(month) = NaiveDate::parse_from_str(&format!("{ym}-01"), "%Y-%m-%d")
            && let Some(previous) = month.checked_sub_months(Months::new(1))
        {
            let prior = rollup_month(root, &previous.format("%Y-%m").to_string(), &days);
            if prior.active_seconds > 0.0 || prior.total_tokens > 0 {
                rollup.mom_delta = Some(MonthDelta {
                    screen_seconds: rollup.active_seconds - prior.active_seconds,
                    screen_pct: (prior.active_seconds > 0.0).then(|| {
                        (rollup.active_seconds - prior.active_seconds) / prior.active_seconds
                            * 100.0
                    }),
                    tokens: rollup.total_tokens as i64 - prior.total_tokens as i64,
                    tokens_pct: (prior.total_tokens > 0).then(|| {
                        (rollup.total_tokens as f64 - prior.total_tokens as f64)
                            / prior.total_tokens as f64
                            * 100.0
                    }),
                });
            }
        }
        let path = root.join("rollups").join(format!("{ym}.json"));
        if write_json_if_changed(&path, &rollup)? {
            updated.push(path.to_string_lossy().into_owned());
        }
    }
    let years: BTreeSet<_> = days
        .iter()
        .filter_map(|d| d.date.get(..4).and_then(|s| s.parse::<i32>().ok()))
        .collect();
    for year in years {
        let monthly = (1..=12)
            .filter_map(|month| {
                let ym = format!("{year}-{month:02}");
                days.iter()
                    .any(|d| d.date.starts_with(&ym))
                    .then(|| rollup_month(root, &ym, &days))
            })
            .collect::<Vec<_>>();
        let grouped = aggregate_days(
            days.iter()
                .filter(|d| d.date.starts_with(&year.to_string())),
        );
        let mut annual = AnnualRollup {
            year,
            total_active_seconds: grouped.values().map(|d| d.active).sum(),
            total_tokens: grouped.values().map(|d| d.tokens.total_tokens).sum(),
            active_days: grouped.values().filter(|d| d.active > 0.0).count() as u32,
            goal_days: grouped
                .values()
                .filter(|d| d.goal || d.active >= 8.0 * 3600.0)
                .count() as u32,
            synergy_days: grouped
                .values()
                .filter(|d| d.active > 0.0 && d.tokens.total_tokens > 0)
                .count() as u32,
            screen_hour_tokens: grouped
                .values()
                .flat_map(|d| d.hourly.iter().zip(d.tokens.hourly_tokens.iter()))
                .filter(|(screen, _)| **screen > 0)
                .map(|(_, tokens)| *tokens)
                .sum(),
            offscreen_agent_tokens: grouped
                .values()
                .flat_map(|d| d.hourly.iter().zip(d.tokens.hourly_tokens.iter()))
                .filter(|(screen, _)| **screen == 0)
                .map(|(_, tokens)| *tokens)
                .sum(),
            monthly,
            ..Default::default()
        };
        let mut apps = BTreeMap::new();
        let mut categories = BTreeMap::new();
        let mut domains = BTreeMap::new();
        let mut app_total = 0.0;
        let mut category_total = 0.0;
        let mut web_total = 0.0;
        let mut models = BTreeMap::new();
        let mut agents = BTreeMap::new();
        for (date, day) in &grouped {
            let parsed = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok();
            let part = if parsed.is_some_and(|d| matches!(d.weekday(), Weekday::Sat | Weekday::Sun))
            {
                &mut annual.weekend
            } else {
                &mut annual.weekday
            };
            part.days += 1;
            part.avg_active_seconds += day.active;
            part.avg_tokens += day.tokens.total_tokens as f64;
            annual.busiest_screen_days.push(DailyPeak {
                date: date.clone(),
                value: day.active,
            });
            annual.busiest_token_days.push(DailyPeak {
                date: date.clone(),
                value: day.tokens.total_tokens as f64,
            });
            for (name, seconds) in &day.apps {
                *apps.entry(name.clone()).or_insert(0.0) += seconds;
                app_total += seconds;
            }
            app_total += day.apps_other;
            for (name, seconds) in &day.categories {
                *categories.entry(name.clone()).or_insert(0.0) += seconds;
                category_total += seconds;
            }
            for (name, seconds) in &day.domains {
                *domains.entry(name.clone()).or_insert(0.0) += seconds;
            }
            web_total += day.web_total;
            for model in &day.tokens.models {
                let row = models
                    .entry((model.provider.clone(), model.model.clone()))
                    .or_insert_with(|| ArchiveTokenModel {
                        provider: model.provider.clone(),
                        model: model.model.clone(),
                        ..Default::default()
                    });
                row.requests += model.requests;
                row.input_tokens += model.input_tokens;
                row.output_tokens += model.output_tokens;
                row.cache_read_tokens += model.cache_read_tokens;
                row.cache_write_tokens += model.cache_write_tokens;
                row.total_tokens += model.total_tokens;
            }
            for agent in &day.tokens.agents {
                let row = agents
                    .entry(agent.agent.clone())
                    .or_insert_with(|| ArchiveTokenAgent {
                        agent: agent.agent.clone(),
                        ..Default::default()
                    });
                row.requests += agent.requests;
                row.total_tokens += agent.total_tokens;
            }
            for quota in &day.quotas {
                if quota.exhausted {
                    *annual
                        .quota_exhaustion_counts
                        .entry(format!("{}:{}:{}", quota.source, quota.group, quota.window))
                        .or_default() += 1;
                }
            }
        }
        if annual.weekday.days > 0 {
            annual.weekday.avg_active_seconds /= annual.weekday.days as f64;
            annual.weekday.avg_tokens /= annual.weekday.days as f64;
        }
        if annual.weekend.days > 0 {
            annual.weekend.avg_active_seconds /= annual.weekend.days as f64;
            annual.weekend.avg_tokens /= annual.weekend.days as f64;
        }
        annual.busiest_screen_days.sort_by(|a, b| {
            b.value
                .total_cmp(&a.value)
                .then_with(|| a.date.cmp(&b.date))
        });
        annual.busiest_screen_days.truncate(5);
        annual.busiest_token_days.sort_by(|a, b| {
            b.value
                .total_cmp(&a.value)
                .then_with(|| a.date.cmp(&b.date))
        });
        annual.busiest_token_days.truncate(5);
        annual.top_apps = named_rollup(apps, app_total, MAX_APPS);
        annual.top_categories = named_rollup(categories, category_total, usize::MAX);
        annual.top_domains = named_rollup(domains, web_total, MAX_DOMAINS);
        let total = annual.total_tokens as f64;
        let split = (annual.screen_hour_tokens + annual.offscreen_agent_tokens) as f64;
        annual.screen_hour_token_pct = if split > 0.0 {
            annual.screen_hour_tokens as f64 / split * 100.0
        } else {
            0.0
        };
        annual.offscreen_agent_token_pct = if split > 0.0 {
            annual.offscreen_agent_tokens as f64 / split * 100.0
        } else {
            0.0
        };
        annual.top_models = models
            .into_values()
            .map(|m| RollupTokenModel {
                provider: m.provider,
                model: m.model,
                requests: m.requests,
                input_tokens: m.input_tokens,
                output_tokens: m.output_tokens,
                cache_read_tokens: m.cache_read_tokens,
                cache_write_tokens: m.cache_write_tokens,
                total_tokens: m.total_tokens,
                pct: if total > 0.0 {
                    m.total_tokens as f64 / total * 100.0
                } else {
                    0.0
                },
            })
            .collect();
        annual.top_models.sort_by(|a, b| {
            b.total_tokens
                .cmp(&a.total_tokens)
                .then_with(|| a.provider.cmp(&b.provider))
                .then_with(|| a.model.cmp(&b.model))
        });
        annual.top_models.truncate(MAX_MODELS);
        annual.top_agents = agents
            .into_values()
            .map(|a| RollupTokenAgent {
                agent: a.agent,
                requests: a.requests,
                total_tokens: a.total_tokens,
                pct: if total > 0.0 {
                    a.total_tokens as f64 / total * 100.0
                } else {
                    0.0
                },
            })
            .collect();
        annual.top_agents.sort_by(|a, b| {
            b.total_tokens
                .cmp(&a.total_tokens)
                .then_with(|| a.agent.cmp(&b.agent))
        });
        annual.top_agents.truncate(MAX_AGENTS);
        let path = root.join("rollups").join(format!("{year}.json"));
        if write_json_if_changed(&path, &annual)? {
            updated.push(path.to_string_lossy().into_owned());
        }
        let markdown = annual_markdown(&annual);
        let path = root.join("rollups").join(format!("{year}.md"));
        if fs::read(&path).ok().as_deref() != Some(markdown.as_bytes()) {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let tmp = path.with_file_name(format!(
                ".{}.tmp.{}",
                path.file_name().unwrap().to_string_lossy(),
                std::process::id()
            ));
            fs::write(&tmp, markdown.as_bytes())?;
            fs::rename(&tmp, &path)?;
            updated.push(path.to_string_lossy().into_owned());
        }
    }
    Ok(updated)
}

pub fn archived_token_days_for_merge(
    root: &Path,
    local_host: &str,
    live_magpie_dates: &BTreeSet<NaiveDate>,
    live_agy_dates: &BTreeSet<NaiveDate>,
    start: NaiveDate,
    end: NaiveDate,
) -> BTreeMap<String, crate::domain::StoredDayBucket> {
    let mut out = BTreeMap::new();
    let mut add = |date: &str, bucket: &crate::domain::StoredDayBucket| {
        let Ok(day) = NaiveDate::parse_from_str(date, "%Y-%m-%d") else {
            return;
        };
        if day < start || day > end {
            return;
        }
        out.entry(date.to_owned())
            .or_insert_with(crate::domain::StoredDayBucket::default)
            .merge(bucket);
    };
    for (_, archive) in shared_files(root) {
        if let Ok(day) = NaiveDate::parse_from_str(&archive.date, "%Y-%m-%d")
            && !live_magpie_dates.contains(&day)
        {
            add(&archive.date, &stored_day(&archive.tokens));
        }
    }
    for (_, archive) in host_files(root) {
        let Ok(day) = NaiveDate::parse_from_str(&archive.date, "%Y-%m-%d") else {
            continue;
        };
        if archive.host == local_host && live_agy_dates.contains(&day) {
            continue;
        }
        if let Some(tokens) = archive.agy_tokens {
            add(&archive.date, &stored_day(&tokens));
        }
    }
    out
}

fn stored_day(tokens: &ArchiveTokenDay) -> crate::domain::StoredDayBucket {
    crate::domain::StoredDayBucket {
        requests: tokens.requests,
        input_tokens: tokens.input_tokens,
        output_tokens: tokens.output_tokens,
        cache_read_tokens: tokens.cache_read_tokens,
        cache_write_tokens: tokens.cache_write_tokens,
        total_tokens: tokens.total_tokens,
        hourly_tokens: tokens.hourly_tokens,
        models: tokens
            .models
            .iter()
            .map(|m| crate::domain::TokenModelUsage {
                provider: m.provider.clone(),
                model: m.model.clone(),
                requests: m.requests,
                input_tokens: m.input_tokens,
                output_tokens: m.output_tokens,
                cache_read_tokens: m.cache_read_tokens,
                cache_write_tokens: m.cache_write_tokens,
                total_tokens: m.total_tokens,
            })
            .collect(),
        agents: tokens
            .agents
            .iter()
            .map(|a| crate::domain::TokenAgentUsage {
                agent: a.agent.clone(),
                requests: a.requests,
                total_tokens: a.total_tokens,
            })
            .collect(),
    }
}
pub fn archived_active_days_except(
    root: &Path,
    local_host: &str,
    skip_dates: &BTreeSet<NaiveDate>,
) -> BTreeMap<NaiveDate, f64> {
    let mut out = BTreeMap::new();
    for (_, h) in host_files(root) {
        let Ok(date) = NaiveDate::parse_from_str(&h.date, "%Y-%m-%d") else {
            continue;
        };
        if h.host == local_host && skip_dates.contains(&date) {
            continue;
        }
        *out.entry(date).or_default() += h.screen.active_seconds;
    }
    out
}
pub fn clamp_backfill_start(
    requested_days: u64,
    today: NaiveDate,
    earliest: Option<NaiveDate>,
) -> NaiveDate {
    let start = today
        .checked_sub_days(chrono::Days::new(requested_days.saturating_sub(1)))
        .unwrap_or(today);
    earliest.map_or(start, |day| start.max(day))
}
pub fn update_schema(root: &Path, current_host: &str) -> Result<bool> {
    let mut hosts = BTreeSet::new();
    hosts.insert(clean_label(current_host));
    for (_, h) in host_files(root) {
        hosts.insert(h.host);
    }
    let schema = ArchiveSchema {
        schema_version: SCHEMA_VERSION,
        top_apps: MAX_APPS,
        top_domains: MAX_DOMAINS,
        top_models: MAX_MODELS,
        top_agents: MAX_AGENTS,
        hosts: hosts.into_iter().collect(),
    };
    write_json_if_changed(&root.join("schema.json"), &schema)
}
pub fn git_archive(root: &Path, commit: bool, push: bool, end: NaiveDate) -> Result<(bool, bool)> {
    let mut committed = false;
    let mut pushed = false;
    if commit {
        let status = Command::new("git")
            .args([
                "-C",
                root.to_str().unwrap_or("."),
                "status",
                "--porcelain",
                "--",
                ".",
            ])
            .output()?;
        if !status.stdout.is_empty() {
            let ok = Command::new("git")
                .args(["-C", root.to_str().unwrap_or("."), "add", "--", "."])
                .status()?
                .success();
            if !ok {
                bail!("git add failed");
            }
            committed = Command::new("git")
                .args([
                    "-C",
                    root.to_str().unwrap_or("."),
                    "commit",
                    "-m",
                    &format!("chore(tail): archive {end}"),
                ])
                .status()?
                .success();
        }
    }
    if push {
        let up = Command::new("git")
            .args([
                "-C",
                root.to_str().unwrap_or("."),
                "rev-parse",
                "--abbrev-ref",
                "--symbolic-full-name",
                "@{u}",
            ])
            .output()?;
        if up.status.success() {
            let pull = Command::new("git")
                .args([
                    "-C",
                    root.to_str().unwrap_or("."),
                    "pull",
                    "--rebase",
                    "--autostash",
                ])
                .status()?
                .success();
            pushed = pull
                && Command::new("git")
                    .args(["-C", root.to_str().unwrap_or("."), "push"])
                    .status()?
                    .success();
        }
    }
    Ok((committed, pushed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "tail-{name}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }
    #[test]
    fn top_k_remainder_is_exact() {
        let (values, other) = sorted_seconds(
            (0..55)
                .map(|i| ArchiveNamedSeconds {
                    name: format!("a{i}"),
                    seconds: i as f64,
                })
                .collect(),
            50,
        );
        assert_eq!(values.len(), 50);
        assert_eq!(
            values.iter().map(|v| v.seconds).sum::<f64>() + other,
            1485.0
        );
    }
    #[test]
    fn domains_are_sanitized() {
        assert_eq!(
            domain_only("https://User:pw@WWW.Example.test:443/a?q=1"),
            "example.test"
        );
    }
    #[test]
    fn unchanged_json_is_not_rewritten() {
        let root = temp_root("archive-test");
        let path = root.join("daily.json");
        let value = ArchiveSchema {
            schema_version: 1,
            top_apps: 50,
            top_domains: 50,
            top_models: 30,
            top_agents: 20,
            hosts: vec!["host".into()],
        };
        assert!(write_json_if_changed(&path, &value).unwrap());
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert!(!write_json_if_changed(&path, &value).unwrap());
        assert_eq!(
            before,
            std::fs::metadata(&path).unwrap().modified().unwrap()
        );
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn generated_archive_text_has_no_url_or_title_markers() {
        let root = temp_root("archive-privacy");
        let day = HostDailyArchive {
            schema_version: 1,
            date: "2026-12-22".into(),
            host: "host".into(),
            finalized: true,
            screen: ArchiveScreen {
                active_seconds: 1.0,
                idle_seconds: 0.0,
                goal_hours: 8.0,
                goal_met: false,
                first_active_at: None,
                last_active_at: None,
                longest_streak_seconds: 0.0,
                deep_work_seconds: 0.0,
                context_switches: 0,
                focus_score: 0,
                hourly_seconds: [0; 24],
            },
            categories: vec![],
            apps: vec![],
            apps_other_seconds: 0.0,
            web_total_seconds: 1.0,
            web_domains: vec![ArchiveNamedSeconds {
                name: domain_only("https://user@example.com/a?title=secret"),
                seconds: 1.0,
            }],
            web_other_seconds: 0.0,
            agy_tokens: None,
            quota_eod: vec![],
        };
        let path = root.join("daily/hosts/h/2026/2026-12-22.json");
        write_json_if_changed(&path, &day).unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        assert!(
            !text.contains("http://")
                && !text.contains("https://")
                && !text.contains('?')
                && !text.contains('@')
                && !text.contains("secret")
        );
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn clamp_uses_earliest_data() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        assert_eq!(
            clamp_backfill_start(365, today, Some(today - chrono::Days::new(2))),
            today - chrono::Days::new(2)
        );
    }

    #[test]
    fn git_archive_commits_only_owned_archive_changes_and_is_idempotent() {
        let root = temp_root("git");
        std::fs::create_dir_all(&root).unwrap();
        let run = |args: &[&str]| {
            assert!(
                Command::new("git")
                    .args(args)
                    .current_dir(&root)
                    .status()
                    .unwrap()
                    .success()
            )
        };
        run(&["init", "-q"]);
        run(&["config", "user.name", "tail-test"]);
        run(&["config", "user.email", "tail-test@example.test"]);
        std::fs::write(root.join("daily.json"), "{}\n").unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let (committed, pushed) = git_archive(&root, true, false, end).unwrap();
        assert!(committed);
        assert!(!pushed);
        let message = String::from_utf8(
            Command::new("git")
                .args(["log", "-1", "--pretty=%s"])
                .current_dir(&root)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        assert_eq!(message.trim(), "chore(tail): archive 2026-12-23");
        assert!(!git_archive(&root, true, false, end).unwrap().0);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn duplicate_domains_merge_and_clean_labels() {
        assert_eq!(
            domain_only("https://user:pw@Example.test/p?token=1"),
            "example.test"
        );
        assert_eq!(
            clean_label("https://alice@corp.test?prompt\n"),
            "alicecorp.testprompt"
        );
        let (top, other) = sorted_seconds(
            vec![
                ArchiveNamedSeconds {
                    name: "example.test".into(),
                    seconds: 3.0,
                },
                ArchiveNamedSeconds {
                    name: "example.test".into(),
                    seconds: 2.0,
                },
                ArchiveNamedSeconds {
                    name: "other.test".into(),
                    seconds: 1.0,
                },
            ],
            50,
        );
        assert_eq!(top.iter().map(|v| v.seconds).sum::<f64>() + other, 6.0);
    }

    #[test]
    fn multi_host_rollups_and_fallback_merge_are_exact_and_idempotent() {
        let root = temp_root("rollup-multi-host");
        let make_host = |date: &str,
                         host: &str,
                         active: f64,
                         hour: usize,
                         app: &str,
                         app_s: f64,
                         apps_other: f64,
                         agy_tok: u64,
                         agy_hour: usize| {
            let mut hourly_s = [0u32; 24];
            hourly_s[hour] = active as u32;
            let mut hourly_t = [0u64; 24];
            hourly_t[agy_hour] = agy_tok;
            HostDailyArchive {
                schema_version: 1,
                date: date.into(),
                host: host.into(),
                finalized: true,
                screen: ArchiveScreen {
                    active_seconds: active,
                    idle_seconds: 60.0,
                    goal_hours: 8.0,
                    goal_met: active >= 28800.0,
                    first_active_at: Some("09:00".into()),
                    last_active_at: Some("18:00".into()),
                    longest_streak_seconds: 3600.0,
                    deep_work_seconds: 3600.0,
                    context_switches: 4,
                    focus_score: 85,
                    hourly_seconds: hourly_s,
                },
                categories: vec![ArchiveNamedSeconds {
                    name: "Coding".into(),
                    seconds: active,
                }],
                apps: vec![ArchiveNamedSeconds {
                    name: app.into(),
                    seconds: app_s,
                }],
                apps_other_seconds: apps_other,
                web_total_seconds: 100.0,
                web_domains: vec![ArchiveNamedSeconds {
                    name: "github.com".into(),
                    seconds: 75.0,
                }],
                web_other_seconds: 25.0,
                agy_tokens: (agy_tok > 0).then(|| ArchiveTokenDay {
                    requests: 2,
                    total_tokens: agy_tok,
                    hourly_tokens: hourly_t,
                    models: vec![ArchiveTokenModel {
                        provider: "antigravity".into(),
                        model: "gemini-4-neon".into(),
                        requests: 2,
                        total_tokens: agy_tok,
                        ..Default::default()
                    }],
                    agents: vec![ArchiveTokenAgent {
                        agent: "agy".into(),
                        requests: 2,
                        total_tokens: agy_tok,
                    }],
                    ..Default::default()
                }),
                quota_eod: vec![ArchiveQuotaWindow {
                    source: "antigravity".into(),
                    group: "Gemini".into(),
                    window: "5h".into(),
                    remaining_fraction: Some(0.0),
                    exhausted: true,
                    disabled: false,
                    issue: None,
                }],
            }
        };

        // Month 1 (2026-11-30 Monday): host-a active at hour 10 + shared magpie tokens at hour 2 (offscreen)
        let h1 = make_host(
            "2026-11-30",
            "host-a",
            1000.0,
            10,
            "zed",
            600.0,
            400.0,
            0,
            10,
        );
        write_json_if_changed(&root.join("daily/hosts/host-a/2026/2026-11-30.json"), &h1).unwrap();
        let mut mp_hourly = [0u64; 24];
        mp_hourly[2] = 500;
        let mp1 = MagpieDailyArchive {
            schema_version: 1,
            date: "2026-11-30".into(),
            finalized: true,
            tokens: ArchiveTokenDay {
                requests: 5,
                total_tokens: 500,
                hourly_tokens: mp_hourly,
                models: vec![ArchiveTokenModel {
                    provider: "codex".into(),
                    model: "gpt-6.3-astra".into(),
                    requests: 5,
                    total_tokens: 500,
                    ..Default::default()
                }],
                agents: vec![ArchiveTokenAgent {
                    agent: "omp".into(),
                    requests: 5,
                    total_tokens: 500,
                }],
                ..Default::default()
            },
            quota_eod: vec![],
        };
        write_json_if_changed(&root.join("daily/shared/magpie/2026/2026-11-30.json"), &mp1)
            .unwrap();

        // Month 2 (2026-12-05 Saturday): host-a + host-b on same calendar date
        let h2a = make_host(
            "2026-12-05",
            "host-a",
            2000.0,
            10,
            "zed",
            1500.0,
            500.0,
            300,
            10,
        );
        let h2b = make_host(
            "2026-12-05",
            "host-b",
            1000.0,
            14,
            "ghostty",
            1000.0,
            0.0,
            700,
            23,
        );
        write_json_if_changed(&root.join("daily/hosts/host-a/2026/2026-12-05.json"), &h2a).unwrap();
        write_json_if_changed(&root.join("daily/hosts/host-b/2026/2026-12-05.json"), &h2b).unwrap();

        let updated = rebuild_rollups(&root).unwrap();
        assert_eq!(updated.len(), 4);
        assert!(rebuild_rollups(&root).unwrap().is_empty());

        let nov: MonthlyRollup = read_json(&root.join("rollups/2026-11.json")).unwrap();
        assert_eq!(nov.active_days, 1);
        assert_eq!(nov.synergy_days, 1);
        assert_eq!(nov.screen_hour_tokens, 0);
        assert_eq!(nov.offscreen_agent_tokens, 500);
        assert!((nov.top_apps[0].pct - 60.0).abs() < 1e-6);
        assert!((nov.top_domains[0].pct - 75.0).abs() < 1e-6);
        assert!(!nov.hosts.contains_key("shared"));

        let dec: MonthlyRollup = read_json(&root.join("rollups/2026-12.json")).unwrap();
        assert_eq!(dec.active_days, 1);
        assert_eq!(dec.total_tokens, 1000);
        assert_eq!(dec.screen_hour_tokens, 300);
        assert_eq!(dec.offscreen_agent_tokens, 700);
        assert!(dec.mom_delta.is_some());
        assert_eq!(dec.hosts.len(), 2);

        let annual: AnnualRollup = read_json(&root.join("rollups/2026.json")).unwrap();
        assert_eq!(annual.weekday.days, 1);
        assert_eq!(annual.weekend.days, 1);
        assert_eq!(annual.busiest_screen_days.len(), 2);
        assert_eq!(annual.busiest_screen_days[0].date, "2026-12-05");
        assert_eq!(annual.busiest_screen_days[0].value, 3000.0);
        assert_eq!(
            annual.quota_exhaustion_counts.get("antigravity:Gemini:5h"),
            Some(&3)
        );
        assert!(!annual.top_models.is_empty());
        assert!(!annual.top_agents.is_empty());

        let md = fs::read_to_string(root.join("rollups/2026.md")).unwrap();
        assert!(md.contains("2026-11") && md.contains("2026-12") && md.contains("host-b"));
        assert!(!md.contains("http://") && !md.contains("https://") && !md.contains('@'));

        // Multi-host fallback merge: local host-a has live agy on 2026-12-05, must still pull host-b!
        let d_nov = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let d_dec = NaiveDate::from_ymd_opt(2026, 12, 5).unwrap();
        let merged = archived_token_days_for_merge(
            &root,
            "host-a",
            &BTreeSet::new(),
            &BTreeSet::from([d_dec]),
            d_nov,
            d_dec,
        );
        assert_eq!(merged["2026-11-30"].total_tokens, 500);
        assert_eq!(merged["2026-12-05"].total_tokens, 700);

        let extra_screen = archived_active_days_except(&root, "host-a", &BTreeSet::from([d_dec]));
        assert_eq!(extra_screen.get(&d_nov), Some(&1000.0));
        assert_eq!(extra_screen.get(&d_dec), Some(&1000.0));

        let _ = fs::remove_dir_all(root);
    }
}
