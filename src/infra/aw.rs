//! ActivityWatch HTTP adapter (sourced against aw-server-rust 0.13.2).
//!
//! Optimized for connection reuse (`ureq::Agent` keep-alive) and single-pass
//! `/buckets/` fetches so a full dashboard refresh avoids 4x redundant round-trips.

use std::collections::{BTreeMap, BinaryHeap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Local, LocalResult, NaiveDate, TimeDelta, TimeZone, Timelike, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::domain::{
    AppUsage, AwHealth, DayUsage, Snapshot, Timeline, TimelineBlock, TitleUsage, WatcherHealth,
    WebDomainUsage, WebPageUsage, WebSummary, classify_heartbeat_age,
};

const PAGE_SIZE: usize = 512;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(20);
const NANOS_PER_SECOND: f64 = 1_000_000_000.0;

fn history_hash(base: &str, window: &str, afk: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in format!("{base}\0{window}\0{afk}").bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn load_aw_history_cache(path: &PathBuf) -> Result<BTreeMap<NaiveDate, f64>> {
    let Ok(bytes) = fs::read(path) else {
        return Ok(BTreeMap::new());
    };
    let raw: BTreeMap<String, f64> =
        serde_json::from_slice(&bytes).context("decoding AW history cache")?;
    Ok(raw
        .into_iter()
        .filter_map(|(date, seconds)| date.parse().ok().map(|date| (date, seconds)))
        .collect())
}

fn write_aw_history_cache(path: &PathBuf, values: &BTreeMap<NaiveDate, f64>) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let raw: BTreeMap<String, f64> = values
        .iter()
        .map(|(date, seconds)| (date.to_string(), *seconds))
        .collect();
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    fs::write(&tmp, serde_json::to_vec(&raw)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(tmp, path)?;
    Ok(())
}

mod day;
use day::DayRead;

type BucketMap = HashMap<String, Bucket>;

#[derive(Deserialize)]
struct Info {
    version: String,
    hostname: String,
}

#[derive(Clone)]
pub struct AwClient {
    agent: ureq::Agent,
    base: String,
    host: String,
    window_bucket: String,
    afk_bucket: String,
    local_host_header: bool,
    authorization: Option<String>,
    overview_cache: Arc<Mutex<Option<OverviewCache>>>,
}

#[derive(Clone)]
struct OverviewCache {
    at: Instant,
    start: NaiveDate,
    end: NaiveDate,
    today: NaiveDate,
    values: BTreeMap<NaiveDate, f64>,
    available: bool,
}

#[derive(Deserialize)]
struct Bucket {
    hostname: String,
    #[serde(default)]
    created: Option<DateTime<Utc>>,
    #[serde(default)]
    client: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    metadata: Option<BucketMetadata>,
}

#[derive(Deserialize)]
struct BucketMetadata {
    #[serde(default)]
    end: Option<DateTime<Utc>>,
    #[serde(default)]
    created: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
struct Event {
    #[serde(default)]
    id: Option<i64>,
    timestamp: DateTime<Utc>,
    duration: f64,
    data: EventData,
}

#[derive(Debug, Default, Deserialize)]
struct EventData {
    #[serde(default)]
    app: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    audible: Option<bool>,
    #[serde(default, rename = "tabCount")]
    tab_count: Option<u32>,
}

#[derive(Deserialize)]
struct QuerySummary {
    apps: Vec<Event>,
    window_groups: Vec<Event>,
    active_periods: Vec<Event>,
    window_periods: Vec<Event>,
    idle_periods: Vec<Event>,
    afk_periods: Vec<Event>,
    conflicts: Vec<Event>,
}

#[derive(Deserialize)]
struct QueryDay {
    seconds: f64,
}

#[derive(Deserialize)]
struct QueryTitles {
    titles: Vec<Event>,
}

#[derive(Default)]
struct Totals {
    apps: BTreeMap<String, i128>,
    idle: i128,
    observed: bool,
    hourly: [i128; 24],
    since: Option<i64>,
}

impl AwClient {
    pub fn new(url: &str, host: &str) -> Result<Self> {
        ensure!(
            !host.is_empty()
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
            "invalid bucket hostname: expected letters, digits, dots, underscores or hyphens"
        );
        let base = url.trim_end_matches('/');
        let uri: ureq::http::Uri = base.parse().context("invalid ActivityWatch URL")?;
        ensure!(
            matches!(uri.scheme_str(), Some("http" | "https")),
            "ActivityWatch URL must use http or https"
        );
        let authority = uri
            .authority()
            .context("ActivityWatch URL needs a hostname")?;
        ensure!(
            !authority.as_str().contains('@'),
            "use AW_API_KEY instead of URL credentials"
        );
        ensure!(
            uri.query().is_none(),
            "ActivityWatch URL must not contain query parameters"
        );
        ensure!(
            matches!(uri.path(), "" | "/" | "/api/0"),
            "ActivityWatch URL must be a server origin or end in /api/0"
        );
        let local_host_header = matches!(
            authority.host(),
            "localhost" | "127.0.0.1" | "[::1]" | "::1"
        );
        let authorization = match std::env::var("AW_API_KEY") {
            Ok(key) if !key.is_empty() => {
                let value = format!("Bearer {key}");
                ureq::http::HeaderValue::from_str(&value)
                    .context("AW_API_KEY is not a valid HTTP header")?;
                Some(value)
            }
            Ok(_) | Err(std::env::VarError::NotPresent) => None,
            Err(error) => return Err(error).context("reading AW_API_KEY"),
        };
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(REQUEST_TIMEOUT))
            .timeout_connect(Some(Duration::from_secs(2)))
            .max_redirects(0)
            .user_agent("tailctl")
            .build()
            .into();
        Ok(Self {
            agent,
            base: if uri.path() == "/api/0" {
                base.to_owned()
            } else {
                format!("{base}/api/0")
            },
            host: host.to_owned(),
            window_bucket: format!("aw-watcher-window_{host}"),
            afk_bucket: format!("aw-watcher-afk_{host}"),
            local_host_header,
            authorization,
            overview_cache: Arc::new(Mutex::new(None)),
        })
    }

    pub fn day(&self, date: NaiveDate) -> Result<DayRead<'_>> {
        let (start, day_end) = day_bounds(date)?;
        nanos(start)?;
        nanos(day_end)?;
        let buckets = self.get("/buckets/")?;
        let now = Utc::now();
        Ok(DayRead {
            client: self,
            date,
            start,
            end: day_end.min(now),
            now,
            buckets,
            live_ends: None,
            windows: None,
        })
    }

    pub fn health(&self) -> Result<String> {
        let info: Info = self.get("/info")?;
        Ok(format!(
            "ActivityWatch {} ({})",
            info.version, info.hostname
        ))
    }

    pub fn earliest_bucket_date(&self) -> Option<NaiveDate> {
        let buckets: BucketMap = self.get("/buckets/").ok()?;
        buckets
            .iter()
            .filter(|(name, bucket)| {
                bucket.hostname == self.host
                    && (name.starts_with("aw-watcher-window_")
                        || name.starts_with("aw-watcher-afk_")
                        || name.starts_with("aw-watcher-web-"))
            })
            .filter_map(|(_, bucket)| {
                bucket
                    .created
                    .or_else(|| bucket.metadata.as_ref().and_then(|meta| meta.created))
            })
            .map(|created| created.with_timezone(&Local).date_naive())
            .min()
    }

    /// Loads daily active seconds for the overview without touching dashboard snapshot state.
    pub fn overview_history(
        &self,
        start: NaiveDate,
        end: NaiveDate,
        force: bool,
    ) -> Result<(BTreeMap<NaiveDate, f64>, bool)> {
        let today = Local::now().date_naive();
        if !force {
            if let Some(cache) = self.overview_cache.lock().unwrap().as_ref()
                && cache.at.elapsed() < Duration::from_secs(60)
                && cache.start == start
                && cache.end == end
                && cache.today == today
            {
                return Ok((cache.values.clone(), cache.available));
            }
        }
        let path = self.history_cache_path();
        let mut values = load_aw_history_cache(&path)?;
        values.retain(|date, _| *date < today);
        let past_end = end.min(today.pred_opt().unwrap_or(today));
        let mut available = false;
        if let Ok(buckets) = self.get::<BucketMap>("/buckets/") {
            let created = buckets
                .get(&self.window_bucket)
                .and_then(|bucket| bucket.created)
                .or_else(|| {
                    buckets
                        .get(&self.window_bucket)
                        .and_then(|bucket| bucket.metadata.as_ref())
                        .and_then(|meta| meta.created)
                })
                .map(|created| created.with_timezone(&Local).date_naive());
            let fetch_start = created.map_or(start, |created| created.max(start));
            let missing: Vec<NaiveDate> = if fetch_start <= past_end {
                let mut dates = Vec::new();
                let mut date = fetch_start;
                while date <= past_end {
                    if !values.contains_key(&date) {
                        dates.push(date);
                    }
                    date = date.succ_opt().unwrap();
                }
                dates
            } else {
                Vec::new()
            };
            if !missing.is_empty() {
                let periods: Vec<String> = missing
                    .iter()
                    .map(|date| {
                        let (left, right) = day_bounds(*date)?;
                        Ok(format!("{}/{}", left.to_rfc3339(), right.to_rfc3339()))
                    })
                    .collect::<Result<_>>()?;
                let query = format!(
                    r#"
                    windows = query_bucket("{}");
                    afk = query_bucket("{}");
                    awake = period_union(filter_keyvals(afk, "status", ["not-afk"]), []);
                    active = filter_period_intersect(filter_keyvals_regex(windows, "app", ".+"), awake);
                    return {{"seconds": sum_durations(active)}};
                "#,
                    self.window_bucket, self.afk_bucket
                );
                let result: Vec<QueryDay> =
                    self.query(&periods, &query, "overview daily active totals")?;
                ensure!(
                    result.len() == missing.len(),
                    "ActivityWatch returned {} of {} daily totals",
                    result.len(),
                    missing.len()
                );
                for (date, day) in missing.into_iter().zip(result) {
                    values.insert(date, day.seconds.max(0.0));
                }
            }
            available = buckets.contains_key(&self.window_bucket);
            if start <= today && today <= end {
                if let Ok(snapshot) = self.snapshot(today) {
                    values.insert(today, snapshot.active_seconds.max(0.0));
                    available = true;
                }
            }
            values.retain(|date, _| *date >= start && *date <= end && *date < today);
            write_aw_history_cache(&path, &values)?;
        }
        available |= !values.is_empty();
        let output: BTreeMap<NaiveDate, f64> = values
            .iter()
            .filter(|(date, _)| **date >= start && **date <= end)
            .map(|(date, seconds)| (*date, *seconds))
            .collect();
        *self.overview_cache.lock().unwrap() = Some(OverviewCache {
            at: Instant::now(),
            start,
            end,
            today,
            values: output.clone(),
            available,
        });
        Ok((output, available))
    }

    fn history_cache_path(&self) -> PathBuf {
        let root = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        root.join("tailctl").join(format!(
            "aw-history-{:016x}.json",
            history_hash(&self.base, &self.window_bucket, &self.afk_bucket)
        ))
    }

    pub fn snapshot(&self, date: NaiveDate) -> Result<Snapshot> {
        self.day(date)?.snapshot()
    }

    /// Only request preceding days. The snapshot already accounts for overlapping windows.
    pub fn recent_days(
        &self,
        date: NaiveDate,
        days: u64,
        active_seconds: f64,
    ) -> Result<Vec<DayUsage>> {
        let count = days.clamp(1, 31);
        let current = DayUsage {
            date,
            seconds: active_seconds,
        };
        let dates: Vec<NaiveDate> = (1..count)
            .rev()
            .filter_map(|ago| date.checked_sub_days(chrono::Days::new(ago)))
            .collect();
        if dates.is_empty() {
            return Ok(vec![current]);
        }
        let periods: Vec<String> = dates
            .iter()
            .map(|day| {
                let (start, end) = day_bounds(*day)?;
                Ok(format!("{}/{}", start.to_rfc3339(), end.to_rfc3339()))
            })
            .collect::<Result<_>>()?;
        let query = format!(
            r#"
            windows = query_bucket("{}");
            afk = query_bucket("{}");
            awake = period_union(filter_keyvals(afk, "status", ["not-afk"]), []);
            active = filter_period_intersect(filter_keyvals_regex(windows, "app", ".+"), awake);
            return {{"seconds": sum_durations(active)}};
        "#,
            self.window_bucket, self.afk_bucket
        );
        let results: Vec<QueryDay> = self.query(&periods, &query, "daily active totals")?;
        ensure!(
            results.len() == dates.len(),
            "ActivityWatch returned {} of {} daily totals",
            results.len(),
            dates.len()
        );
        Ok(dates
            .into_iter()
            .zip(results)
            .map(|(date, day)| DayUsage {
                date,
                seconds: day.seconds,
            })
            .chain([current])
            .collect())
    }

    pub fn titles(&self, date: NaiveDate, app: &str, limit: usize) -> Result<Vec<TitleUsage>> {
        ensure!(
            !app.contains(['\\', '\n']),
            "application name cannot be quoted in a query: {app:?}"
        );
        let (start, day_end) = day_bounds(date)?;
        let end = day_end.min(Utc::now());
        let app = serde_json::to_string(app).context("encoding application name")?;
        let query = format!(
            r#"
            windows = query_bucket("{}");
            afk = query_bucket("{}");
            awake = period_union(filter_keyvals(afk, "status", ["not-afk"]), []);
            active = filter_period_intersect(filter_keyvals(windows, "app", [{}]), awake);
            return {{"titles": merge_events_by_keys(active, ["title"])}};
        "#,
            self.window_bucket, self.afk_bucket, app
        );
        let period = format!("{}/{}", start.to_rfc3339(), end.to_rfc3339());
        let mut results: Vec<QueryTitles> = self.query(&[period], &query, "application titles")?;
        ensure!(
            results.len() <= 1,
            "ActivityWatch returned {} timeperiods, expected one",
            results.len()
        );
        let mut titles: Vec<TitleUsage> = results
            .pop()
            .map(|r| r.titles)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|event| {
                event
                    .data
                    .title
                    .filter(|t| !t.is_empty())
                    .map(|title| TitleUsage {
                        title,
                        seconds: event.duration,
                    })
            })
            .collect();
        titles.sort_unstable_by(|a, b| {
            b.seconds
                .total_cmp(&a.seconds)
                .then_with(|| a.title.cmp(&b.title))
        });
        titles.truncate(limit);
        Ok(titles)
    }

    fn headers<B>(&self, mut request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        if self.local_host_header {
            request = request.header("Host", "localhost");
        }
        if let Some(value) = &self.authorization {
            request = request.header("Authorization", value.as_str());
        }
        request.header("Accept", "application/json")
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let mut response = self
            .headers(self.agent.get(format!("{}{path}", self.base)))
            .call()
            .with_context(|| format!("ActivityWatch GET {path}"))?;
        response
            .body_mut()
            .read_json()
            .with_context(|| format!("decoding ActivityWatch {path}"))
    }

    fn bucket_exists(&self, buckets: &BucketMap, id: &str, kind: &str) -> Result<bool> {
        let Some(bucket) = buckets.get(id) else {
            return Ok(false);
        };
        ensure!(
            bucket.hostname == self.host && bucket.kind == kind,
            "ActivityWatch bucket {id} has unexpected hostname/type (expected {}/{kind})",
            self.host
        );
        Ok(true)
    }

    fn query_summary(&self, start: DateTime<Utc>, end: DateTime<Utc>) -> Result<QuerySummary> {
        let query = format!(
            r#"
            windows = query_bucket("{}");
            afk = query_bucket("{}");
            awake = period_union(filter_keyvals(afk, "status", ["not-afk"]), []);
            idle = period_union(filter_keyvals(afk, "status", ["afk"]), []);
            active = filter_period_intersect(filter_keyvals_regex(windows, "app", ".+"), awake);
            return {{
                "apps": merge_events_by_keys(active, ["app"]),
                "active_periods": period_union(active, []),
                "window_groups": merge_events_by_keys(windows, ["app"]),
                "window_periods": period_union(windows, []),
                "idle_periods": idle,
                "afk_periods": period_union(afk, []),
                "conflicts": filter_period_intersect(awake, idle)
            }};
        "#,
            self.window_bucket, self.afk_bucket
        );
        let mut results: Vec<QuerySummary> = self.query(
            &[format!("{}/{}", start.to_rfc3339(), end.to_rfc3339())],
            &query,
            "AFK intersection and application aggregation",
        )?;
        ensure!(
            results.len() == 1,
            "ActivityWatch query returned {} timeperiods, expected one",
            results.len()
        );
        Ok(results.remove(0))
    }

    fn query<T: DeserializeOwned>(
        &self,
        timeperiods: &[String],
        query: &str,
        what: &str,
    ) -> Result<Vec<T>> {
        let mut response = self
            .headers(self.agent.post(format!("{}/query/", self.base)))
            .send_json(json!({"timeperiods": timeperiods, "query": [query]}))
            .with_context(|| format!("ActivityWatch query ({what})"))?;
        response
            .body_mut()
            .read_json()
            .with_context(|| format!("decoding ActivityWatch {what} result"))
    }

    fn latest(&self, bucket: &str, now: DateTime<Utc>) -> Result<Option<Event>> {
        let mut response = self
            .headers(
                self.agent
                    .get(format!("{}/buckets/{bucket}/events", self.base)),
            )
            .query("end", now.to_rfc3339())
            .query("limit", "1")
            .call()
            .with_context(|| format!("reading last heartbeat from {bucket}"))?;
        let events: Vec<Event> = response
            .body_mut()
            .read_json()
            .context("decoding last heartbeat")?;
        ensure!(events.len() <= 1, "ActivityWatch ignored event limit");
        Ok(events.into_iter().next())
    }

    fn events_in_range(
        &self,
        bucket: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        started: Instant,
        pages: &mut usize,
    ) -> Result<Vec<Event>> {
        let mut events = Vec::new();
        self.scan_pages(bucket, start, end, started, pages, |page| {
            if events.is_empty() {
                events = page;
            } else {
                events.extend(page);
            }
            Ok(())
        })?;
        Ok(events)
    }

    fn scan_pages(
        &self,
        bucket: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        started: Instant,
        pages: &mut usize,
        mut visit: impl FnMut(Vec<Event>) -> Result<()>,
    ) -> Result<()> {
        let mut pending = vec![(start, end)];
        while let Some((left, right)) = pending.pop() {
            ensure!(
                started.elapsed() < SNAPSHOT_TIMEOUT,
                "ActivityWatch interval scan exceeded 20 seconds"
            );
            *pages += 1;
            ensure!(
                *pages <= 4096,
                "ActivityWatch interval scan exceeded 4096 pages"
            );
            let mut response = self
                .headers(
                    self.agent
                        .get(format!("{}/buckets/{bucket}/events", self.base)),
                )
                .query("start", left.to_rfc3339())
                .query("end", right.to_rfc3339())
                .query("limit", PAGE_SIZE.to_string())
                .call()
                .with_context(|| format!("reading events from {bucket}"))?;
            let page: Vec<Event> = response
                .body_mut()
                .read_json()
                .context("decoding event page")?;
            ensure!(page.len() <= PAGE_SIZE, "ActivityWatch ignored page size");
            if page.len() == PAGE_SIZE {
                let width = (right - left)
                    .num_nanoseconds()
                    .context("event range is too large")?;
                ensure!(
                    width > 1,
                    "too many coincident ActivityWatch events to page without loss"
                );
                let middle = left + TimeDelta::nanoseconds(width / 2);
                pending.push((middle, right));
                pending.push((left, middle));
            } else {
                visit(page)?;
            }
        }
        Ok(())
    }
}

impl QuerySummary {
    fn needs_interval_scan(&self) -> Result<bool> {
        let windows = duration_sum(&self.window_groups)?;
        let union = duration_sum(&self.window_periods)?;
        Ok(windows != union || duration_sum(&self.conflicts)? > 0)
    }

    fn into_totals(self) -> Result<Totals> {
        let mut totals = Totals {
            idle: duration_sum(&self.idle_periods)?,
            observed: duration_sum(&self.window_periods)? > 0
                || duration_sum(&self.afk_periods)? > 0,
            ..Totals::default()
        };
        let active = merged_periods(&self.active_periods)?;
        totals.since = active.first().map(|(start, _)| start / 1_000_000_000);
        for (left, right) in active {
            add_interval(&mut totals.hourly, left, right);
        }
        for event in self.apps {
            let ns = duration_nanos(event.duration)? as i128;
            let app = event
                .data
                .app
                .context("aggregated ActivityWatch event has no app")?;
            if !app.is_empty() {
                *totals.apps.entry(app).or_default() += ns;
            }
        }
        Ok(totals)
    }
}

fn nanos(time: DateTime<Utc>) -> Result<i64> {
    time.timestamp_nanos_opt()
        .context("ActivityWatch timestamp is outside its nanosecond range")
}

fn duration_nanos(seconds: f64) -> Result<i64> {
    ensure!(
        seconds.is_finite() && seconds >= 0.0 && seconds * NANOS_PER_SECOND < i64::MAX as f64,
        "ActivityWatch returned invalid duration: {seconds}"
    );
    Ok((seconds * NANOS_PER_SECOND).round() as i64)
}

fn duration_sum(events: &[Event]) -> Result<i128> {
    events.iter().try_fold(0_i128, |sum, event| {
        Ok(sum + duration_nanos(event.duration)? as i128)
    })
}

fn event_end(event: &Event) -> Result<DateTime<Utc>> {
    event
        .timestamp
        .checked_add_signed(TimeDelta::nanoseconds(duration_nanos(event.duration)?))
        .context("ActivityWatch event end overflows timestamp")
}

fn live_status(
    window: Option<&Event>,
    afk: Option<&Event>,
    now: DateTime<Utc>,
) -> Result<(String, bool)> {
    let Some(window) = window else {
        return Ok(("collector offline: no window heartbeat".into(), false));
    };
    let Some(afk) = afk else {
        return Ok(("collector offline: no AFK heartbeat".into(), false));
    };
    let age = (now - event_end(window)?)
        .max(TimeDelta::zero())
        .max((now - event_end(afk)?).max(TimeDelta::zero()));
    let seconds = age.num_seconds();
    if age > TimeDelta::seconds(120) {
        return Ok((
            format!("collector offline: {seconds}s since last heartbeat"),
            false,
        ));
    }
    if age > TimeDelta::seconds(30) {
        return Ok((
            format!("collector stale: {seconds}s since last heartbeat"),
            false,
        ));
    }
    match afk.data.status.as_deref() {
        Some("afk") => Ok(("idle".into(), false)),
        Some("not-afk") => match window.data.app.as_deref() {
            Some(app) if !app.is_empty() => Ok(("recording".into(), true)),
            _ => Ok(("no focus".into(), false)),
        },
        _ => Ok(("collector offline: unknown AFK status".into(), false)),
    }
}

fn day_bounds(date: NaiveDate) -> Result<(DateTime<Utc>, DateTime<Utc>)> {
    let next = date.succ_opt().context("date has no following day")?;
    Ok((local_day_start(date)?, local_day_start(next)?))
}

fn local_day_start(date: NaiveDate) -> Result<DateTime<Utc>> {
    let midnight = date.and_hms_opt(0, 0, 0).context("invalid midnight")?;
    match Local.from_local_datetime(&midnight) {
        LocalResult::Single(time) => return Ok(time.with_timezone(&Utc)),
        LocalResult::Ambiguous(a, b) => return Ok(a.min(b).with_timezone(&Utc)),
        LocalResult::None => {}
    }
    for minute in 1..=1440 {
        let candidate = midnight + TimeDelta::minutes(minute);
        let Some(time) = Local.from_local_datetime(&candidate).earliest() else {
            continue;
        };
        ensure!(
            candidate.date() == date,
            "local calendar date {date} does not exist in this timezone"
        );
        let before = candidate - TimeDelta::minutes(1);
        for second in 1..=60 {
            if let Some(first) = Local
                .from_local_datetime(&(before + TimeDelta::seconds(second)))
                .earliest()
            {
                return Ok(first.with_timezone(&Utc));
            }
        }
        return Ok(time.with_timezone(&Utc));
    }
    bail!("cannot resolve local start of {date}")
}

#[derive(Clone, Copy)]
enum Kind {
    Window(usize),
    Awake,
    Idle,
}

#[derive(Clone, Copy)]
struct Boundary {
    time: i64,
    kind: Kind,
    entering: bool,
}

/// Sweep half-open intervals once. AFK wins contradictory AFK records; among
/// overlapping windows, the newest start (then event id) owns each instant.
fn interval_totals(windows: &[Event], afk: &[Event], start: i64, end: i64) -> Result<Totals> {
    let mut boundaries = Vec::with_capacity((windows.len() + afk.len()) * 2);
    let mut totals = Totals::default();
    let mut add = |event: &Event, kind: Kind| -> Result<()> {
        let left = nanos(event.timestamp)?.max(start);
        let right = nanos(event_end(event)?)?.min(end);
        if left < right {
            boundaries.push(Boundary {
                time: left,
                kind,
                entering: true,
            });
            boundaries.push(Boundary {
                time: right,
                kind,
                entering: false,
            });
            totals.observed = true;
        }
        Ok(())
    };
    for (index, event) in windows.iter().enumerate() {
        add(event, Kind::Window(index))?;
    }
    for event in afk {
        match event.data.status.as_deref() {
            Some("not-afk") => add(event, Kind::Awake)?,
            Some("afk") => add(event, Kind::Idle)?,
            _ => bail!("ActivityWatch AFK event has unknown status"),
        }
    }
    boundaries.sort_unstable_by_key(|b| b.time);
    let mut heap = BinaryHeap::<(i64, i64, usize)>::new();
    let mut present = vec![false; windows.len()];
    let (mut awake, mut idle) = (0_usize, 0_usize);
    let mut previous = start;
    let mut index = 0;
    while index < boundaries.len() {
        let time = boundaries[index].time;
        let elapsed = (time - previous) as i128;
        if idle > 0 {
            totals.idle += elapsed;
        } else if awake > 0
            && let Some(&(_, _, current)) = heap.peek()
            && let Some(app) = windows[current]
                .data
                .app
                .as_deref()
                .filter(|app| !app.is_empty())
        {
            if let Some(total) = totals.apps.get_mut(app) {
                *total += elapsed;
            } else {
                totals.apps.insert(app.to_owned(), elapsed);
            }
            add_interval(&mut totals.hourly, previous, time);
            totals.since.get_or_insert(previous / 1_000_000_000);
        }
        while index < boundaries.len() && boundaries[index].time == time {
            let boundary = boundaries[index];
            match boundary.kind {
                Kind::Window(current) => {
                    present[current] = boundary.entering;
                    if boundary.entering {
                        heap.push((
                            nanos(windows[current].timestamp)?,
                            windows[current].id.unwrap_or(0),
                            current,
                        ));
                    }
                }
                Kind::Awake => {
                    if boundary.entering {
                        awake += 1;
                    } else {
                        awake -= 1;
                    }
                }
                Kind::Idle => {
                    if boundary.entering {
                        idle += 1;
                    } else {
                        idle -= 1;
                    }
                }
            }
            index += 1;
        }
        while heap
            .peek()
            .is_some_and(|&(_, _, current)| !present[current])
        {
            heap.pop();
        }
        previous = time;
    }
    Ok(totals)
}

fn merged_periods(events: &[Event]) -> Result<Vec<(i64, i64)>> {
    let mut spans = events
        .iter()
        .map(|ev| Ok((nanos(ev.timestamp)?, nanos(event_end(ev)?)?)))
        .collect::<Result<Vec<_>>>()?;
    spans.retain(|(l, r)| l < r);
    spans.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::with_capacity(spans.len());
    for (left, right) in spans {
        match merged.last_mut() {
            Some((_, end)) if left <= *end => *end = (*end).max(right),
            _ => merged.push((left, right)),
        }
    }
    Ok(merged)
}

fn add_interval(hourly: &mut [i128; 24], from: i64, to: i64) {
    let mut cursor = from;
    while cursor < to {
        let local = DateTime::<Utc>::from_timestamp_nanos(cursor).with_timezone(&Local);
        let next = local
            .with_minute(0)
            .and_then(|s| s.with_second(0))
            .and_then(|s| (s + TimeDelta::hours(1)).timestamp_nanos_opt())
            .unwrap_or(to);
        let end = next.max(cursor + 1).min(to);
        hourly[local.hour() as usize] += (end - cursor) as i128;
        cursor = end;
    }
}

fn extract_domain(url: &str) -> String {
    let without_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let authority = without_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.split(']').next())
        .unwrap_or_else(|| host.split(':').next().unwrap_or(host));
    let host = host.trim().to_ascii_lowercase();
    if host.is_empty() {
        "local".to_owned()
    } else {
        host.strip_prefix("www.").unwrap_or(&host).to_owned()
    }
}

fn strip_url_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(start: i64, duration: i64, app: Option<&str>, status: Option<&str>) -> Event {
        Event {
            id: Some(start),
            timestamp: DateTime::from_timestamp(start, 0).unwrap(),
            duration: duration as f64,
            data: EventData {
                app: app.map(str::to_owned),
                title: None,
                status: status.map(str::to_owned),
                url: None,
                audible: None,
                tab_count: None,
            },
        }
    }

    #[test]
    fn web_visits_merge_across_pages_before_ranking_and_clip_to_day() {
        let visit = |start, duration, url: &str, title: &str| {
            let mut e = event(start, duration, None, None);
            e.data.url = Some(url.into());
            e.data.title = Some(title.into());
            e.data.audible = Some(true);
            e.data.tab_count = Some(8);
            e
        };
        let mut stats = day::WebStats::default();
        stats
            .add_page(
                vec![
                    visit(-5, 10, "https://www.a.test/a", ""),
                    visit(5, 9, "https://b.test/", "other"),
                ],
                0,
                20_000_000_000,
            )
            .unwrap();
        stats
            .add_page(
                vec![visit(14, 8, "https://www.a.test/a#part", " 新标题 ")],
                0,
                20_000_000_000,
            )
            .unwrap();
        let summary = stats.finish("browser".into(), 1);
        assert_eq!(
            (
                summary.total_seconds,
                summary.audible_seconds,
                summary.max_tabs
            ),
            (20., 20., 8)
        );
        assert_eq!((summary.pages.len(), summary.domains.len()), (1, 1));
        assert_eq!(summary.domains[0].domain, "a.test");
        let page = &summary.pages[0];
        assert_eq!(
            (
                page.visits,
                page.seconds,
                page.title.as_str(),
                page.url.as_str()
            ),
            (2, 11., "新标题", "https://www.a.test/a")
        );
    }

    #[test]
    fn a_single_day_trend_uses_the_corrected_snapshot_total() {
        let client = AwClient::new("http://127.0.0.1:0", "test").unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let days = client.recent_days(date, 1, 123.5).unwrap();
        assert_eq!(days.len(), 1);
        assert_eq!((days[0].date, days[0].seconds), (date, 123.5));
    }

    #[test]
    fn timeline_reuses_the_interval_scan_in_chronological_order() {
        let client = AwClient::new("http://127.0.0.1:0", "test").unwrap();
        let start = DateTime::from_timestamp(0, 0).unwrap();
        let end = start + TimeDelta::seconds(100);
        let mut day = DayRead {
            client: &client,
            date: start.date_naive(),
            start,
            end,
            now: end,
            buckets: serde_json::from_value(
                json!({"aw-watcher-window_test": {"hostname":"test", "type":"currentwindow"}}),
            )
            .unwrap(),
            live_ends: None,
            windows: Some(vec![
                event(80, 40, Some("web"), None),
                event(15, 10, Some("edit"), None),
                event(-2, 12, Some("edit"), None),
            ]),
        };
        let blocks = day.timeline().unwrap().blocks;
        assert_eq!(blocks.len(), 2);
        assert_eq!((&*blocks[0].app, blocks[0].seconds), ("edit", 20.));
        assert_eq!((&*blocks[1].app, blocks[1].end_epoch), ("web", 100.));
    }

    fn totals(windows: &[Event], afk: &[Event], start: i64, end: i64) -> Totals {
        interval_totals(windows, afk, start * 1_000_000_000, end * 1_000_000_000).unwrap()
    }

    fn seconds(value: i128) -> i128 {
        value / 1_000_000_000
    }

    #[test]
    fn afk_intersection_preserves_gaps_and_half_open_boundaries() {
        let windows = [event(0, 20, Some("editor"), None)];
        let afk = [
            event(2, 3, None, Some("not-afk")),
            event(7, 2, None, Some("not-afk")),
            event(9, 4, None, Some("afk")),
        ];
        let totals = totals(&windows, &afk, 0, 20);
        assert_eq!(seconds(totals.apps["editor"]), 5);
        assert_eq!(seconds(totals.idle), 4);
    }

    #[test]
    fn heartbeat_age_classification_and_focus_stats_work() {
        assert_eq!(classify_heartbeat_age(Some(5)), "online");
        assert_eq!(classify_heartbeat_age(Some(120)), "stale");
        assert_eq!(classify_heartbeat_age(Some(900)), "idle");
        assert_eq!(classify_heartbeat_age(Some(7200)), "offline");
        assert_eq!(classify_heartbeat_age(None), "offline");

        let blocks = vec![
            TimelineBlock {
                start_epoch: 0.0,
                end_epoch: 600.0,
                seconds: 600.0,
                app: "tern".into(),
                title: String::new(),
            },
            TimelineBlock {
                start_epoch: 620.0,
                end_epoch: 1220.0,
                seconds: 600.0,
                app: "zen".into(),
                title: String::new(),
            },
            TimelineBlock {
                start_epoch: 2000.0,
                end_epoch: 2300.0,
                seconds: 300.0,
                app: "slack".into(),
                title: String::new(),
            },
        ];
        let mut timeline = Timeline::default();
        for block in blocks {
            timeline.push(block);
        }
        let stats = timeline.focus_stats(1500.0, 0.0);
        assert_eq!(stats.sessions, 2);
        assert_eq!(stats.switch_count, 2);
        assert!((stats.longest_streak_seconds - 1200.0).abs() < 0.1);
    }

    #[test]
    fn midnight_crossers_and_future_ends_are_clipped() {
        let windows = [event(86_390, 40, Some("editor"), None)];
        let afk = [event(86_380, 80, None, Some("not-afk"))];
        let totals = totals(&windows, &afk, 86_400, 86_420);
        assert_eq!(seconds(totals.apps["editor"]), 20);
        assert_eq!(totals.idle, 0);
    }

    #[test]
    fn overlapping_windows_and_afk_never_double_count() {
        let windows = [
            event(0, 20, Some("editor"), None),
            event(5, 10, Some("browser"), None),
        ];
        let afk = [
            event(0, 20, None, Some("not-afk")),
            event(3, 15, None, Some("not-afk")),
            event(10, 2, None, Some("afk")),
        ];
        let totals = totals(&windows, &afk, 0, 20);
        assert_eq!(seconds(totals.apps["editor"]), 10);
        assert_eq!(seconds(totals.apps["browser"]), 8);
        assert_eq!(seconds(totals.idle), 2);
        assert_eq!(
            seconds(totals.apps.values().sum::<i128>() + totals.idle),
            20
        );
    }

    #[test]
    fn no_focus_overrides_old_window_without_filling_gaps() {
        let windows = [
            event(0, 10, Some("editor"), None),
            event(3, 4, Some(""), None),
            event(15, 2, Some("terminal"), None),
        ];
        let afk = [event(0, 20, None, Some("not-afk"))];
        let totals = totals(&windows, &afk, 0, 20);
        assert_eq!(seconds(totals.apps["editor"]), 6);
        assert_eq!(seconds(totals.apps["terminal"]), 2);
        assert_eq!(totals.idle, 0);
    }

    #[test]
    fn old_final_event_is_not_live_and_afk_must_also_be_recent() {
        let now = DateTime::from_timestamp(500, 0).unwrap();
        let old = event(0, 20, Some("editor"), None);
        let fresh = event(490, 10, Some("editor"), None);
        let afk = event(0, 20, None, Some("not-afk"));
        let (status, current) = live_status(Some(&old), Some(&afk), now).unwrap();
        assert!(status.starts_with("collector offline:"));
        assert!(!current);
        assert!(!live_status(Some(&fresh), Some(&afk), now).unwrap().1);
        let afk = event(490, 10, None, Some("afk"));
        assert_eq!(
            live_status(Some(&fresh), Some(&afk), now).unwrap(),
            ("idle".into(), false)
        );
        let awake = event(490, 10, None, Some("not-afk"));
        let just_stale = now + TimeDelta::milliseconds(30_001);
        assert!(
            live_status(Some(&fresh), Some(&awake), just_stale)
                .unwrap()
                .0
                .starts_with("collector stale:")
        );
    }

    #[test]
    fn hourly_totals_split_at_local_hour_boundaries() {
        let local = Local::now().date_naive().and_hms_opt(10, 30, 0).unwrap();
        let start = Local
            .from_local_datetime(&local)
            .single()
            .unwrap()
            .with_timezone(&Utc)
            .timestamp_nanos_opt()
            .unwrap();
        let hour = local.hour() as usize;
        let mut hourly = [0_i128; 24];
        add_interval(&mut hourly, start, start + 3_600_000_000_000);
        assert_eq!(hourly[hour], 1_800_000_000_000);
        assert_eq!(hourly[(hour + 1) % 24], 1_800_000_000_000);
        assert_eq!(hourly.iter().sum::<i128>(), 3_600_000_000_000);
        let mut exact = [0_i128; 24];
        let boundary = start + 1_800_000_000_000;
        add_interval(&mut exact, boundary, boundary);
        assert_eq!(exact.iter().sum::<i128>(), 0);
    }

    #[test]
    fn merged_periods_sort_and_join_overlaps() {
        let events = [
            event(30, 10, Some("editor"), None),
            event(0, 15, Some("editor"), None),
            event(10, 25, Some("editor"), None),
        ];
        let spans: Vec<(i64, i64)> = merged_periods(&events)
            .unwrap()
            .into_iter()
            .map(|(l, r)| (l / 1_000_000_000, r / 1_000_000_000))
            .collect();
        assert_eq!(spans, vec![(0, 40)]);
    }

    #[test]
    fn interval_path_buckets_active_time_per_hour() {
        let local = Local
            .from_local_datetime(&Local::now().date_naive().and_hms_opt(23, 30, 0).unwrap())
            .single()
            .unwrap();
        let base = DateTime::from_timestamp(local.timestamp() - 1_800, 0).unwrap();
        let windows = [event(base.timestamp() + 1_800, 3_600, Some("editor"), None)];
        let afk = [event(
            base.timestamp() + 1_800,
            3_600,
            None,
            Some("not-afk"),
        )];
        let base = base.timestamp_nanos_opt().unwrap();
        let totals = interval_totals(&windows, &afk, base, base + 5_400 * 1_000_000_000).unwrap();
        assert_eq!(seconds(totals.hourly[23]), 1_800);
        assert_eq!(seconds(totals.hourly[0]), 1_800);
        assert_eq!(seconds(totals.apps["editor"]), 3_600);
    }

    #[test]
    fn aw_history_cache_is_private_and_atomic() {
        let root = std::env::temp_dir().join(format!("tail-aw-history-{}", std::process::id()));
        let path = root.join("aw-history-test.json");
        let mut values = BTreeMap::new();
        values.insert(NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(), 42.5);
        write_aw_history_cache(&path, &values).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions();
        #[cfg(unix)]
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777,
            0o600
        );
        let contents = fs::read_to_string(&path).unwrap();
        assert!(contents.contains("2026-12-01"));
        assert!(!contents.contains("window") && !contents.contains("title"));
        assert_eq!(load_aw_history_cache(&path).unwrap(), values);
        assert!(!root.join("aw-history-test.json.tmp").exists());
        let _ = fs::remove_dir_all(root);
    }
}
