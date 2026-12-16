//! A single ActivityWatch refresh shares a time range, bucket metadata and any raw scan.
use super::*;

pub struct DayRead<'a> {
    pub(super) client: &'a AwClient,
    pub(super) date: NaiveDate,
    pub(super) start: DateTime<Utc>,
    pub(super) end: DateTime<Utc>,
    pub(super) now: DateTime<Utc>,
    pub(super) buckets: BucketMap,
    // A successful read can return an empty bucket. Cache that result as well.
    pub(super) live_ends: Option<[Option<DateTime<Utc>>; 2]>,
    pub(super) windows: Option<Vec<Event>>,
}

#[derive(Default)]
pub(super) struct WebStats {
    summary: WebSummary,
    domains: HashMap<String, (f64, usize)>,
    pages: HashMap<String, (String, f64, usize)>,
}

impl WebStats {
    pub(super) fn add_page(
        &mut self,
        events: Vec<Event>,
        start_ns: i64,
        end_ns: i64,
    ) -> Result<()> {
        for event in events {
            if let Some(tc) = event.data.tab_count {
                self.summary.max_tabs = self.summary.max_tabs.max(tc);
            }
            let Some(url) = event.data.url.as_deref().filter(|u| !u.is_empty()) else {
                continue;
            };
            let begin = nanos(event.timestamp)?.max(start_ns);
            let end = nanos(event_end(&event)?)?.min(end_ns);
            if end <= begin {
                continue;
            }
            let secs = (end - begin) as f64 / NANOS_PER_SECOND;
            self.summary.total_seconds += secs;
            if event.data.audible == Some(true) {
                self.summary.audible_seconds += secs;
            }
            let domain = self.domains.entry(extract_domain(url)).or_default();
            domain.0 += secs;
            domain.1 += 1;
            let clean = strip_url_fragment(url);
            let title = event
                .data
                .title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(url);
            if let Some((label, seconds, visits)) = self.pages.get_mut(clean) {
                if label == clean && title != clean {
                    title.clone_into(label);
                }
                *seconds += secs;
                *visits += 1;
            } else {
                self.pages
                    .insert(clean.to_owned(), (title.to_owned(), secs, 1));
            }
        }
        Ok(())
    }

    pub(super) fn finish(mut self, bucket: String, limit: usize) -> WebSummary {
        self.summary.bucket = Some(bucket);
        self.summary.domains = ranked(self.domains, limit, |v| v.0)
            .map(|(domain, (seconds, visits))| WebDomainUsage {
                domain,
                seconds,
                visits,
            })
            .collect();
        self.summary.pages = ranked(self.pages, limit, |v| v.1)
            .map(|(url, (title, seconds, visits))| WebPageUsage {
                domain: extract_domain(&url),
                url,
                title,
                seconds,
                visits,
            })
            .collect();
        self.summary
    }
}

fn ranked<V>(
    map: HashMap<String, V>,
    limit: usize,
    seconds: impl Fn(&V) -> f64,
) -> impl Iterator<Item = (String, V)> {
    let mut entries: Vec<_> = map.into_iter().collect();
    let order = |a: &(String, V), b: &(String, V)| {
        seconds(&b.1)
            .total_cmp(&seconds(&a.1))
            .then_with(|| a.0.cmp(&b.0))
    };
    if entries.len() > limit {
        entries.select_nth_unstable_by(limit, &order);
        entries.truncate(limit);
    }
    entries.sort_unstable_by(order);
    entries.into_iter()
}

impl DayRead<'_> {
    pub fn snapshot(&mut self) -> Result<Snapshot> {
        let started = Instant::now();
        let (client, date, buckets) = (self.client, self.date, &self.buckets);
        let (start, end, now) = (self.start, self.end, self.now);
        let today = now.with_timezone(&Local).date_naive();
        let window_exists =
            client.bucket_exists(buckets, &client.window_bucket, "currentwindow")?;
        let afk_exists = client.bucket_exists(buckets, &client.afk_bucket, "afkstatus")?;

        let mut snapshot = Snapshot {
            date: date.to_string(),
            host: client.host.clone(),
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
                client.host
            );
            return Ok(snapshot);
        }

        let totals = if start < end {
            let summary = client.query_summary(start, end)?;
            if summary.needs_interval_scan()? {
                drop(summary);
                let mut pages = 0;
                let windows = client.events_in_range(
                    &client.window_bucket,
                    start,
                    end,
                    started,
                    &mut pages,
                )?;
                let afk =
                    client.events_in_range(&client.afk_bucket, start, end, started, &mut pages)?;
                let totals = interval_totals(&windows, &afk, nanos(start)?, nanos(end)?)?;
                self.windows = Some(windows);
                totals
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
        let window = client.latest(&client.window_bucket, now)?;
        let afk = client.latest(&client.afk_bucket, now)?;
        self.live_ends =
            Some([&window, &afk].map(|event| event.as_ref().and_then(|ev| event_end(ev).ok())));
        let (status, current) = live_status(window.as_ref(), afk.as_ref(), now)?;
        snapshot.status = if !totals.observed {
            format!("no data yet for {date}; {status}")
        } else {
            status
        };
        if current && let Some(window) = window {
            snapshot.current_app = window.data.app;
            snapshot.current_title = window.data.title;
        }
        Ok(snapshot)
    }

    pub fn web_summary(&self, limit: usize) -> Result<WebSummary> {
        let Some(web_bucket) = self
            .buckets
            .iter()
            .filter(|(_, b)| b.kind == "web.tab.current")
            .map(|(id, _)| id)
            .min()
            .cloned()
        else {
            return Ok(WebSummary::default());
        };

        let mut stats = WebStats::default();
        if self.start < self.end {
            let (start, end) = (nanos(self.start)?, nanos(self.end)?);
            self.client.scan_pages(
                &web_bucket,
                self.start,
                self.end,
                Instant::now(),
                &mut 0,
                |page| stats.add_page(page, start, end),
            )?;
        }
        Ok(stats.finish(web_bucket, limit))
    }

    pub fn health(&self) -> AwHealth {
        let info: Result<Info> = self.client.get("/info");
        let Ok(info) = info else {
            return AwHealth {
                server_online: false,
                error: info.err().map(|e| format!("{e:#}")),
                ..AwHealth::default()
            };
        };

        let now = self.now;
        let mut watchers: Vec<WatcherHealth> = self
            .buckets
            .iter()
            .map(|(id, b)| {
                let end_ts = b.metadata.as_ref().and_then(|m| m.end).or_else(|| {
                    if let Some([window, afk]) = self.live_ends {
                        if id == &self.client.window_bucket {
                            return window;
                        }
                        if id == &self.client.afk_bucket {
                            return afk;
                        }
                    }
                    self.client
                        .latest(id, now)
                        .ok()
                        .flatten()
                        .and_then(|ev| event_end(&ev).ok())
                });
                let age = end_ts.map(|ts| (now - ts).num_seconds().max(0));
                WatcherHealth {
                    id: id.clone(),
                    client: if b.client.is_empty() {
                        "unknown".to_owned()
                    } else {
                        b.client.clone()
                    },
                    kind: b.kind.clone(),
                    hostname: b.hostname.clone(),
                    age_seconds: age,
                    state: classify_heartbeat_age(age).to_owned(),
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

    pub fn timeline(&mut self) -> Result<Timeline> {
        let (start, end) = (self.start, self.end);
        if start >= end
            || !self.client.bucket_exists(
                &self.buckets,
                &self.client.window_bucket,
                "currentwindow",
            )?
        {
            return Ok(Timeline::default());
        }
        let mut windows = match self.windows.take() {
            Some(events) => events,
            None => self.client.events_in_range(
                &self.client.window_bucket,
                start,
                end,
                Instant::now(),
                &mut 0,
            )?,
        };
        let start_ns = nanos(start)?;
        let end_ns = nanos(end)?;
        windows.sort_unstable_by_key(|ev| ev.timestamp);

        let mut timeline = Timeline::default();
        for ev in windows {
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
            let Some(app) = ev.data.app.filter(|a| !a.is_empty()) else {
                continue;
            };
            timeline.push(TimelineBlock {
                start_epoch: s,
                end_epoch: e,
                seconds: dur,
                app,
                title: ev.data.title.unwrap_or_default(),
            });
        }
        Ok(timeline)
    }
}
