//! ActivityWatch's synchronous HTTP API, sourced against aw-server-rust
//! 656f3c97b3b5fb9be96b9e3a60f52c9e5cfdaf67 (ActivityWatch 0.13.2).
//! See aw-query/src/functions.rs, aw-transform/src/{filter_period,period_union}.rs
//! and aw-datastore/src/datastore.rs in that revision. In particular, get_events
//! selects intersecting events and clips BOTH ends; it includes midnight crossers.

use std::collections::{BTreeMap, BinaryHeap, HashMap};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Local, LocalResult, NaiveDate, TimeDelta, TimeZone, Timelike, Utc};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::model::{
    AppUsage, AwHealth, DayUsage, FocusStats, Snapshot, TimelineBlock, TitleUsage, WatcherHealth,
    WebDomainUsage, WebPageUsage, WebSummary,
};

const PAGE_SIZE: usize = 512;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(20);
const NANOS_PER_SECOND: f64 = 1_000_000_000.0;

pub struct Client {
    agent: ureq::Agent,
    base: String,
    host: String,
    window_bucket: String,
    afk_bucket: String,
    local_host_header: bool,
    authorization: Option<String>,
}

#[derive(Deserialize)]
struct Bucket {
    hostname: String,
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

#[derive(Default)]
struct Totals {
    apps: BTreeMap<String, i128>,
    idle: i128,
    observed: bool,
    /// Active nanoseconds per local hour of the requested day.
    hourly: [i128; 24],
    /// First active instant of the day, in epoch seconds.
    since: Option<i64>,
}

impl Client {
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
        })
    }

    fn headers<B>(&self, mut request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        // 0.13.2's DNS-rebinding guard accepts localhost and 127.0.0.1 only.
        // Set this only for an explicitly loopback URL, never for a remote URL.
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

    pub fn health(&self) -> Result<String> {
        #[derive(Deserialize)]
        struct Info {
            version: String,
            hostname: String,
        }
        let info: Info = self.get("/info")?;
        Ok(format!(
            "ActivityWatch {} ({})",
            info.version, info.hostname
        ))
    }

    pub fn snapshot(&self, date: NaiveDate) -> Result<Snapshot> {
        let started = Instant::now();
        let now = Utc::now();
        let (start, day_end) = day_bounds(date)?;
        nanos(start)?;
        nanos(day_end)?;
        let end = day_end.min(now);
        let today = now.with_timezone(&Local).date_naive();
        let buckets: HashMap<String, Bucket> = self.get("/buckets/")?;
        let window_exists = self.bucket_exists(&buckets, &self.window_bucket, "currentwindow")?;
        let afk_exists = self.bucket_exists(&buckets, &self.afk_bucket, "afkstatus")?;
        let mut snapshot = Snapshot {
            date: date.to_string(),
            host: self.host.clone(),
            active_seconds: 0.0,
            idle_seconds: 0.0,
            timeline: [0.0; 24],
            since: None,
            apps: Vec::new(),
            current_app: None,
            current_title: None,
            status: String::new(),
        };
        if !window_exists || !afk_exists {
            snapshot.status = format!(
                "collector offline: missing {} bucket for {}",
                if !window_exists { "window" } else { "AFK" },
                self.host
            );
            return Ok(snapshot);
        }
        let totals = if start < end {
            let summary = self.query_summary(start, end)?;
            if summary.needs_interval_scan()? {
                // The pinned query language has no iteration or data-preserving
                // single-list overlap resolver. Do not double-count imported or
                // briefly conflicting events during an AFK rollback transition.
                let mut pages = 0;
                let windows =
                    self.events_in_range(&self.window_bucket, start, end, started, &mut pages)?;
                let afk =
                    self.events_in_range(&self.afk_bucket, start, end, started, &mut pages)?;
                interval_totals(&windows, &afk, nanos(start)?, nanos(end)?)?
            } else {
                summary.into_totals()?
            }
        } else {
            Totals::default()
        };
        snapshot.timeline = totals.hourly.map(|ns| ns as f64 / NANOS_PER_SECOND);
        snapshot.since = totals.since;
        snapshot.idle_seconds = totals.idle as f64 / NANOS_PER_SECOND;
        snapshot.apps = totals
            .apps
            .into_iter()
            .filter(|(_, ns)| *ns > 0)
            .map(|(app, ns)| AppUsage {
                app,
                seconds: ns as f64 / NANOS_PER_SECOND,
            })
            .collect();
        snapshot.apps.sort_unstable_by(|a, b| {
            b.seconds
                .total_cmp(&a.seconds)
                .then_with(|| a.app.cmp(&b.app))
        });
        // This is deliberately the same sum shown in the application table.
        snapshot.active_seconds = snapshot.apps.iter().map(|app| app.seconds).sum();
        if date != today {
            snapshot.status = if totals.observed {
                format!("history: {date}")
            } else {
                format!("no data yet for {date}")
            };
            return Ok(snapshot);
        }
        ensure!(
            started.elapsed() < SNAPSHOT_TIMEOUT,
            "ActivityWatch snapshot exceeded 20 seconds"
        );
        let window = self.latest(&self.window_bucket, now)?;
        let afk = self.latest(&self.afk_bucket, now)?;
        let (status, current) = live_status(window.as_ref(), afk.as_ref(), now)?;
        snapshot.status = if !totals.observed {
            format!("no data yet for {date}; {status}")
        } else {
            status
        };
        if current {
            snapshot.current_app = window.as_ref().and_then(|event| event.data.app.clone());
            snapshot.current_title = window.as_ref().and_then(|event| event.data.title.clone());
        }
        Ok(snapshot)
    }

    /// Active seconds of the viewed date and the six days before it.
    pub fn week(&self, date: NaiveDate) -> Result<Vec<DayUsage>> {
        let dates: Vec<NaiveDate> = (0..7)
            .rev()
            .filter_map(|ago| date.checked_sub_days(chrono::Days::new(ago)))
            .collect();
        let periods: Vec<String> = dates
            .iter()
            .map(|day| day_bounds(*day))
            .collect::<Result<Vec<_>>>()?
            .iter()
            .map(|(start, end)| format!("{}/{}", start.to_rfc3339(), end.to_rfc3339()))
            .collect();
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
            .collect())
    }

    /// Window titles of one application on the viewed date, longest first.
    pub fn titles(&self, date: NaiveDate, app: &str, limit: usize) -> Result<Vec<TitleUsage>> {
        // The pinned query lexer only unescapes quotes; reject anything else
        // that would need a real JSON string parser.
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
            .map(|result| result.titles)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|event| {
                event
                    .data
                    .title
                    .filter(|title| !title.is_empty())
                    .map(|title| TitleUsage {
                        title,
                        seconds: event.duration,
                    })
            })
            .collect();
        titles.sort_unstable_by(|left, right| {
            right
                .seconds
                .total_cmp(&left.seconds)
                .then_with(|| left.title.cmp(&right.title))
        });
        titles.truncate(limit);
        Ok(titles)
    }

    /// Active seconds of the viewed date and the `days - 1` days before it.
    pub fn recent_days(&self, date: NaiveDate, days: u64) -> Result<Vec<DayUsage>> {
        let count = days.clamp(1, 31);
        let dates: Vec<NaiveDate> = (0..count)
            .rev()
            .filter_map(|ago| date.checked_sub_days(chrono::Days::new(ago)))
            .collect();
        let periods: Vec<String> = dates
            .iter()
            .map(|day| day_bounds(*day))
            .collect::<Result<Vec<_>>>()?
            .iter()
            .map(|(start, end)| format!("{}/{}", start.to_rfc3339(), end.to_rfc3339()))
            .collect();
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
            .collect())
    }

    /// Web browsing summary (domains and pages) from any `web.tab.current` bucket,
    /// intersected with not-afk when the AFK bucket exists.
    pub fn web_summary(&self, date: NaiveDate, limit: usize) -> Result<WebSummary> {
        let buckets: HashMap<String, Bucket> = self.get("/buckets/")?;
        let mut web_buckets: Vec<String> = buckets
            .iter()
            .filter(|(_, bucket)| bucket.kind == "web.tab.current")
            .map(|(id, _)| id.clone())
            .collect();
        web_buckets.sort();
        let Some(web_bucket) = web_buckets.into_iter().next() else {
            return Ok(WebSummary {
                total_seconds: 0.0,
                audible_seconds: 0.0,
                max_tabs: 0,
                domains: Vec::new(),
                pages: Vec::new(),
                bucket: None,
            });
        };

        let started = Instant::now();
        let (start, day_end) = day_bounds(date)?;
        let end = day_end.min(Utc::now());
        if start >= end {
            return Ok(WebSummary {
                total_seconds: 0.0,
                audible_seconds: 0.0,
                max_tabs: 0,
                domains: Vec::new(),
                pages: Vec::new(),
                bucket: Some(web_bucket),
            });
        }

        let mut pages = 0;
        let events = self.events_in_range(&web_bucket, start, end, started, &mut pages)?;
        let start_ns = nanos(start)?;
        let end_ns = nanos(end)?;

        let mut domain_map: HashMap<String, (f64, usize)> = HashMap::new();
        let mut page_map: HashMap<(String, String), (String, f64, usize)> = HashMap::new();
        let mut total_seconds = 0.0_f64;
        let mut audible_seconds = 0.0_f64;
        let mut max_tabs = 0_u32;

        for event in events {
            if let Some(tc) = event.data.tab_count {
                max_tabs = max_tabs.max(tc);
            }
            let Some(url) = event.data.url.as_deref().filter(|u| !u.is_empty()) else {
                continue;
            };
            let ev_start = nanos(event.timestamp)?.max(start_ns);
            let ev_end = nanos(event_end(&event)?)?.min(end_ns);
            if ev_end <= ev_start {
                continue;
            }
            let secs = (ev_end - ev_start) as f64 / NANOS_PER_SECOND;
            if secs <= 0.0 {
                continue;
            }
            let domain = extract_domain(url);
            let title = event
                .data
                .title
                .as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .unwrap_or(url)
                .to_owned();
            total_seconds += secs;
            if event.data.audible == Some(true) {
                audible_seconds += secs;
            }
            let d_entry = domain_map.entry(domain.clone()).or_insert((0.0, 0));
            d_entry.0 += secs;
            d_entry.1 += 1;

            let clean_url = strip_url_fragment(url);
            let p_entry = page_map
                .entry((clean_url.to_owned(), domain))
                .or_insert_with(|| (title.clone(), 0.0, 0));
            if p_entry.0 == clean_url && title != clean_url {
                p_entry.0 = title;
            }
            p_entry.1 += secs;
            p_entry.2 += 1;
        }
        let mut domains: Vec<WebDomainUsage> = domain_map
            .into_iter()
            .map(|(domain, (seconds, visits))| WebDomainUsage {
                domain,
                seconds,
                visits,
            })
            .collect();
        domains.sort_unstable_by(|a, b| {
            b.seconds
                .total_cmp(&a.seconds)
                .then_with(|| a.domain.cmp(&b.domain))
        });
        domains.truncate(limit);

        let mut pages_vec: Vec<WebPageUsage> = page_map
            .into_iter()
            .map(|((url, domain), (title, seconds, visits))| WebPageUsage {
                title,
                url,
                domain,
                seconds,
                visits,
            })
            .collect();
        pages_vec.sort_unstable_by(|a, b| {
            b.seconds
                .total_cmp(&a.seconds)
                .then_with(|| a.url.cmp(&b.url))
        });
        pages_vec.truncate(limit);

        Ok(WebSummary {
            total_seconds,
            audible_seconds,
            max_tabs,
            domains,
            pages: pages_vec,
            bucket: Some(web_bucket),
        })
    }

    /// Inspects ActivityWatch server liveness and every installed watcher/plugin bucket's
    /// last heartbeat age so users can immediately see whether AW and each plugin are alive.
    pub fn aw_health(&self) -> AwHealth {
        #[derive(Deserialize)]
        struct Info {
            version: String,
            hostname: String,
        }
        let info: Result<Info> = self.get("/info");
        let Ok(info) = info else {
            return AwHealth {
                server_online: false,
                server_version: None,
                server_hostname: None,
                error: info.err().map(|e| format!("{e:#}")),
                watchers: Vec::new(),
            };
        };

        let now = Utc::now();
        let buckets: HashMap<String, Bucket> = self.get("/buckets/").unwrap_or_default();
        let mut watchers: Vec<WatcherHealth> = buckets
            .into_iter()
            .map(|(id, b)| {
                let end_ts = b.metadata.and_then(|m| m.end).or_else(|| {
                    self.latest(&id, now)
                        .ok()
                        .flatten()
                        .and_then(|ev| event_end(&ev).ok())
                });
                let age = end_ts.map(|ts| (now - ts).num_seconds().max(0));
                let state = classify_heartbeat_age(age).to_owned();
                WatcherHealth {
                    id,
                    client: if b.client.is_empty() {
                        "unknown".to_owned()
                    } else {
                        b.client
                    },
                    kind: b.kind,
                    hostname: b.hostname,
                    age_seconds: age,
                    state,
                }
            })
            .collect();
        watchers.sort_unstable_by(|a, b| {
            a.age_seconds
                .unwrap_or(i64::MAX)
                .cmp(&b.age_seconds.unwrap_or(i64::MAX))
                .then_with(|| a.id.cmp(&b.id))
        });
        AwHealth {
            server_online: true,
            server_version: Some(info.version),
            server_hostname: Some(info.hostname),
            error: None,
            watchers,
        }
    }

    /// Computes focus depth metrics from timeline blocks: longest continuous streak,
    /// total app switches, and focus session count.
    pub fn compute_focus_stats(blocks: &[TimelineBlock]) -> FocusStats {
        let mut longest = 0.0_f64;
        let mut cur_streak = 0.0_f64;
        let mut prev_end: Option<f64> = None;
        let mut sessions = 0_usize;

        for b in blocks {
            if let Some(pe) = prev_end {
                if b.start_epoch - pe <= 180.0 {
                    cur_streak += b.seconds;
                } else {
                    longest = longest.max(cur_streak);
                    cur_streak = b.seconds;
                    sessions += 1;
                }
            } else {
                cur_streak = b.seconds;
                sessions = 1;
            }
            prev_end = Some(b.end_epoch);
        }
        longest = longest.max(cur_streak);

        FocusStats {
            longest_streak_seconds: longest,
            switch_count: blocks.len().saturating_sub(1),
            sessions,
        }
    }

    /// Chronological activity blocks for the viewed date, merging consecutive
    /// slices of the same app separated by short gaps (< 45s) for clean timeline rendering.
    pub fn timeline_blocks(&self, date: NaiveDate) -> Result<Vec<TimelineBlock>> {
        let started = Instant::now();
        let (start, day_end) = day_bounds(date)?;
        let end = day_end.min(Utc::now());
        if start >= end {
            return Ok(Vec::new());
        }
        let buckets: HashMap<String, Bucket> = self.get("/buckets/")?;
        if !self.bucket_exists(&buckets, &self.window_bucket, "currentwindow")? {
            return Ok(Vec::new());
        }
        let mut pages = 0;
        let mut windows =
            self.events_in_range(&self.window_bucket, start, end, started, &mut pages)?;
        let start_ns = nanos(start)?;
        let end_ns = nanos(end)?;
        windows.sort_unstable_by_key(|ev| ev.timestamp);

        let mut blocks: Vec<TimelineBlock> = Vec::new();
        for ev in windows {
            let Some(app) = ev.data.app.as_deref().filter(|a| !a.is_empty()) else {
                continue;
            };
            let ev_start = nanos(ev.timestamp)?.max(start_ns);
            let ev_end = nanos(event_end(&ev)?)?.min(end_ns);
            if ev_end <= ev_start {
                continue;
            }
            let s = ev_start as f64 / NANOS_PER_SECOND;
            let e = ev_end as f64 / NANOS_PER_SECOND;
            let dur = e - s;
            if dur < 1.0 {
                continue;
            }
            let title = ev.data.title.unwrap_or_default();
            if let Some(last) = blocks.last_mut()
                && last.app == app
                && s - last.end_epoch <= 45.0
            {
                if e > last.end_epoch {
                    last.seconds += e - last.end_epoch.max(s);
                    last.end_epoch = e;
                }
                if !title.is_empty() && dur > 5.0 {
                    last.title = title;
                }
                continue;
            }
            blocks.push(TimelineBlock {
                start_epoch: s,
                end_epoch: e,
                seconds: dur,
                app: app.to_owned(),
                title,
            });
        }
        Ok(blocks)
    }

    fn bucket_exists(
        &self,
        buckets: &HashMap<String, Bucket>,
        id: &str,
        kind: &str,
    ) -> Result<bool> {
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
        // Hostnames are restricted above: the pinned AW lexer is not a JSON
        // string parser (it only unescapes quotes). Never interpolate raw input.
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

    /// Runs one query over each timeperiod and decodes the per-period results.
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
        // LIMIT 1 uses the server's descending timestamp order, without loading
        // history. No lower bound: an old last event must produce OFFLINE.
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
        let mut pending = vec![(start, end)];
        let mut events = Vec::new();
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
                // 0.13.2 has no offset cursor. Partition the TIME interval, not
                // event timestamps: clipping means a timestamp cursor would
                // drop long events and events tied at midnight.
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
                events.extend(page);
            }
        }
        Ok(events)
    }
}

#[derive(Deserialize)]
struct QueryDay {
    seconds: f64,
}

#[derive(Deserialize)]
struct QueryTitles {
    titles: Vec<Event>,
}

impl QuerySummary {
    fn needs_interval_scan(&self) -> Result<bool> {
        let windows = duration_sum(&self.window_groups)?;
        let union = duration_sum(&self.window_periods)?;
        // Integer nanoseconds avoid sum_durations(), which truncates to
        // milliseconds in the pinned server. Any positive conflict matters.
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
    let window_age = (now - event_end(window)?).max(TimeDelta::zero());
    let afk_age = (now - event_end(afk)?).max(TimeDelta::zero());
    let age = window_age.max(afk_age);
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
    // A few timezones move clocks at midnight. A repeated midnight starts at
    // its earliest occurrence; a skipped midnight starts at the first real
    // instant in that calendar date. Find the transition with second precision.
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
/// No focus explicitly supersedes older applications. Gaps remain unrecorded.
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
    boundaries.sort_unstable_by_key(|boundary| boundary.time);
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
                        awake += 1
                    } else {
                        awake -= 1
                    }
                }
                Kind::Idle => {
                    if boundary.entering {
                        idle += 1
                    } else {
                        idle -= 1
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

/// Sorted, disjoint nanosecond intervals of a period list.
fn merged_periods(events: &[Event]) -> Result<Vec<(i64, i64)>> {
    let mut spans = events
        .iter()
        .map(|event| Ok((nanos(event.timestamp)?, nanos(event_end(event)?)?)))
        .collect::<Result<Vec<_>>>()?;
    spans.retain(|(left, right)| left < right);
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

/// Adds one interval to per-hour active totals, splitting at local hour starts.
fn add_interval(hourly: &mut [i128; 24], from: i64, to: i64) {
    let mut cursor = from;
    while cursor < to {
        let local = DateTime::<Utc>::from_timestamp_nanos(cursor).with_timezone(&Local);
        let next = local
            .with_minute(0)
            .and_then(|start| start.with_second(0))
            .and_then(|start| (start + TimeDelta::hours(1)).timestamp_nanos_opt())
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

pub fn classify_heartbeat_age(age_seconds: Option<i64>) -> &'static str {
    match age_seconds {
        Some(a) if a <= 60 => "online",
        Some(a) if a <= 300 => "stale",
        Some(a) if a <= 3600 => "idle",
        _ => "offline",
    }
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
        let stats = Client::compute_focus_stats(&blocks);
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
            .with_timezone(&Utc);
        let start = start.timestamp_nanos_opt().unwrap();
        let hour = local.hour() as usize;
        let mut hourly = [0_i128; 24];
        add_interval(&mut hourly, start, start + 3_600_000_000_000);
        assert_eq!(hourly[hour], 1_800_000_000_000);
        assert_eq!(hourly[(hour + 1) % 24], 1_800_000_000_000);
        assert_eq!(hourly.iter().sum::<i128>(), 3_600_000_000_000);
        // An interval that ends exactly on the boundary never touches the next hour.
        let mut exact = [0_i128; 24];
        add_interval(
            &mut exact,
            start + 1_800_000_000_000,
            start + 1_800_000_000_000,
        );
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
            .map(|(left, right)| (left / 1_000_000_000, right / 1_000_000_000))
            .collect();
        assert_eq!(spans, vec![(0, 40)]);
    }

    #[test]
    fn interval_path_buckets_active_time_per_hour() {
        let local = Local::now().date_naive().and_hms_opt(23, 30, 0).unwrap();
        let start = Local.from_local_datetime(&local).single().unwrap();
        // Range 23:00→00:30; the window 23:30→00:30 straddles local midnight.
        let base = DateTime::from_timestamp(start.timestamp() - 1_800, 0).unwrap();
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
}
