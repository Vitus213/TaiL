//! Layer 3: Application Service — single source of truth orchestrating ActivityWatch,
//! Magpie, Antigravity (`agy`), XDG Icons, and Category/Goal configuration across GUI, HTTP API, and CLI.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, bail};
use chrono::{Datelike, Local, NaiveDate};

use crate::domain::quota::{QuotaDay, QuotaReport};
use crate::domain::{
    BarSummary, BarTopApp, DashboardBundle, EnrichedApp, OverviewHeatRange, OverviewHeatmapSummary,
    TimelineBlock, TitleUsage, TokenHistorySummary, TokenRange, TokenSummary, export_csv,
    format_duration, format_tokens, rollup_categories,
};
use crate::infra::agy_tokens::AgyTokenClient;
use crate::infra::antigravity;
use crate::infra::archive;
use crate::infra::aw::AwClient;
use crate::infra::categories::CategoryConfig;
use crate::infra::icons::IconResolver;
use crate::infra::magpie::{MagpieClient, MagpieConfig};
use crate::infra::quota_store::{self, ANTIGRAVITY};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum QuotaRequest {
    History(NaiveDate),
    Cached(NaiveDate),
    Preview,
    RefreshCodex,
    Live,
}

fn mark_expired(day: &mut QuotaDay, now: chrono::DateTime<Local>) {
    for row in &mut day.windows {
        if row.balance.reset_time.is_some_and(|reset| reset <= now) {
            row.expired = true;
            row.balance.remaining_fraction = None;
            row.balance.remaining_amount = None;
        }
    }
}

#[derive(Clone)]
pub struct DashboardService {
    aw: AwClient,
    host: String,
    icons: Arc<IconResolver>,
    magpie: MagpieClient,
    agy_tokens: AgyTokenClient,
}

impl DashboardService {
    pub fn new(
        aw_url: &str,
        host: &str,
        magpie_host: Option<String>,
        icons: Arc<IconResolver>,
    ) -> Result<Self> {
        let aw = AwClient::new(aw_url, host)?;
        let magpie = MagpieClient::new(MagpieConfig::from_env_or_default(magpie_host));
        let agy_tokens = AgyTokenClient::from_env();
        Ok(Self {
            aw,
            host: host.to_owned(),
            icons,
            magpie,
            agy_tokens,
        })
    }

    fn collect_tokens(&self, date: NaiveDate, blocking: bool, force: bool) -> TokenSummary {
        let (magpie, agy) = if blocking {
            std::thread::scope(|scope| {
                let agy_handle = scope.spawn(|| self.agy_tokens.summary(date, force));
                let magpie = self.magpie.summary(date, force);
                let agy = agy_handle.join().expect("agy token worker");
                (magpie, agy)
            })
        } else {
            (
                self.magpie.summary_nonblocking(date),
                self.agy_tokens.summary_nonblocking(date),
            )
        };
        TokenSummary::merge(date, &[magpie, agy])
    }

    /// Only a live request starts agy. Neither data source needs the other one online.
    pub fn quota(&self, request: QuotaRequest) -> Result<QuotaReport> {
        let source = self.magpie.quota_source();
        let mut report = QuotaReport::default();
        if let QuotaRequest::Cached(date) = request {
            let now = Local::now();
            let normalize = |mut day: QuotaDay| {
                mark_expired(&mut day, now);
                day
            };
            report.antigravity = quota_store::latest_history(ANTIGRAVITY, date)?.map(normalize);
            if let Some(id) = source.as_deref() {
                report.magpie = quota_store::latest_history(id, date)?.map(normalize);
            }
            if report.antigravity.is_none() && report.magpie.is_none() {
                bail!("暂无本地额度缓存");
            }
            return Ok(report);
        }
        let date = match request {
            QuotaRequest::History(date) => date,
            _ => Local::now().date_naive(),
        };
        let live = request == QuotaRequest::Live;
        let (ag, mp) = std::thread::scope(|scope| {
            let query = live.then(|| {
                scope.spawn(|| quota_store::record(ANTIGRAVITY, antigravity::query()?, false))
            });
            let mp = source.as_deref().map(|id| match request {
                QuotaRequest::History(_) => quota_store::history(id, date),
                QuotaRequest::RefreshCodex => self.magpie.refresh_codex(id).map(Some),
                _ => self.magpie.quotas(id, date, live).map(Some),
            });
            let ag = match query {
                Some(handle) => handle.join().expect("Antigravity worker").map(Some),
                None => quota_store::history(ANTIGRAVITY, date),
            };
            (ag, mp)
        });
        let mut resolve = |result: Result<Option<QuotaDay>>, id: &str, warning| {
            let mut day = match result {
                Ok(day) => day?,
                Err(_) => {
                    report.warnings.push(warning);
                    quota_store::history(id, date).ok()??
                }
            };
            if day.observed_at.date_naive() != date {
                return None;
            }
            if !matches!(request, QuotaRequest::History(_)) {
                mark_expired(&mut day, Local::now());
            }
            Some(day)
        };
        report.antigravity = resolve(ag, ANTIGRAVITY, "AG 查询失败");
        if let (Some(result), Some(id)) = (mp, source) {
            report.magpie = resolve(result, &id, "Magpie 查询失败");
        }
        if report.antigravity.is_none() && report.magpie.is_none() {
            if !report.warnings.is_empty() {
                bail!("{}", report.warnings.join(" · "));
            }
            bail!("当日暂无额度记录");
        }
        Ok(report)
    }

    pub fn quota_statusline(input: &[u8]) -> Result<Option<QuotaDay>> {
        let windows = antigravity::parse_statusline(input)?;
        if windows.is_empty() {
            return Ok(None);
        }
        quota_store::record(ANTIGRAVITY, windows, true).map(Some)
    }

    pub fn load_timeline(&self, date: NaiveDate) -> Result<Vec<TimelineBlock>> {
        Ok(self.aw.day(date)?.timeline()?.blocks)
    }

    pub fn icons(&self) -> &Arc<IconResolver> {
        &self.icons
    }

    fn enrich(&self, snapshot: &crate::domain::Snapshot) -> Vec<EnrichedApp> {
        let config = CategoryConfig::load();
        snapshot
            .apps
            .iter()
            .map(|a| {
                let meta = self.icons.resolve_meta(&a.app);
                EnrichedApp {
                    app: meta.app_id,
                    display_name: meta.display_name,
                    category: config
                        .assignments
                        .get(&a.app)
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or(meta.category),
                    has_icon: meta.has_icon,
                    seconds: a.seconds,
                }
            })
            .collect()
    }

    pub fn load_csv(&self, date: NaiveDate) -> Result<String> {
        let snapshot = self.aw.snapshot(date)?;
        Ok(export_csv(&snapshot, &self.enrich(&snapshot)))
    }

    /// Loads the complete day dashboard using a single `/buckets/` fetch and
    /// pooled HTTP keep-alive connections. Uses non-blocking Magpie lookup by default
    /// so AW data renders immediately without waiting on remote SSH.
    pub fn load_dashboard(
        &self,
        date: NaiveDate,
        days: u64,
        blocking_tokens: bool,
        force_tokens: bool,
    ) -> Result<DashboardBundle> {
        let tokens = self.collect_tokens(date, blocking_tokens, force_tokens);
        self.activity(date, days, tokens)
    }

    pub fn activity(
        &self,
        date: NaiveDate,
        days: u64,
        tokens: TokenSummary,
    ) -> Result<DashboardBundle> {
        let mut day = self.aw.day(date)?;
        let snapshot = day.snapshot()?;
        let timeline = day.timeline().unwrap_or_default();
        let mut week = self
            .aw
            .recent_days(date, days, snapshot.active_seconds)
            .unwrap_or_default();
        week.sort_unstable_by_key(|entry| entry.date);
        let web = day.web_summary(40).unwrap_or_default();
        let focus = timeline.focus_stats(snapshot.active_seconds, snapshot.idle_seconds);
        let aw = day.health();
        let prev_day_seconds = week.iter().rev().find(|d| d.date < date).map(|d| d.seconds);

        let apps = self.enrich(&snapshot);
        let categories = rollup_categories(&apps);

        let current_meta = snapshot
            .current_app
            .as_deref()
            .map(|id| self.icons.resolve_meta(id));

        Ok(DashboardBundle {
            date,
            snapshot,
            apps,
            categories,
            week,
            web,
            tokens,
            timeline: timeline.blocks,
            focus,
            aw,
            prev_day_seconds,
            current_meta,
        })
    }

    /// Loads compact bar/CLI summary shared identically by `tailctl status --json` and `GET /api/bar`.
    pub fn load_bar_summary(&self, date: NaiveDate, blocking_tokens: bool) -> Result<BarSummary> {
        let mut day = self.aw.day(date)?;
        let snapshot = day.snapshot()?;
        let aw = day.health();
        let tokens = self.collect_tokens(date, blocking_tokens, false);

        let current_name = snapshot
            .current_app
            .as_deref()
            .map(|id| self.icons.resolve_meta(id).display_name);
        let top_apps: Vec<BarTopApp> = snapshot
            .apps
            .iter()
            .take(30)
            .map(|a| BarTopApp {
                app: a.app.clone(),
                name: self.icons.resolve_meta(&a.app).display_name,
                seconds: a.seconds,
            })
            .collect();
        let (top_app, top_app_seconds) = top_apps
            .first()
            .map(|a| (Some(a.name.clone()), a.seconds))
            .unwrap_or((None, 0.0));

        Ok(BarSummary {
            date: snapshot.date,
            status: snapshot.status,
            active_seconds: snapshot.active_seconds,
            active_text: format_duration(snapshot.active_seconds),
            idle_seconds: snapshot.idle_seconds,
            current_app: snapshot.current_app,
            current_name,
            current_title: snapshot.current_title,
            top_app,
            top_app_seconds,
            top_apps,
            tokens_today: tokens.total_tokens,
            tokens_text: format_tokens(tokens.total_tokens),
            tokens_available: tokens.available,
            requests_today: tokens.requests,
            aw,
        })
    }

    pub fn load_titles(&self, date: NaiveDate, app: &str, limit: usize) -> Result<Vec<TitleUsage>> {
        self.aw.titles(date, app, limit)
    }

    pub fn earliest_data_date(&self, end: NaiveDate) -> Option<NaiveDate> {
        let aw = self.aw.earliest_bucket_date();
        let magpie = self
            .magpie
            .history(end, TokenRange::Year, false)
            .heatmap_days
            .into_iter()
            .filter(|day| day.total_tokens > 0)
            .filter_map(|day| NaiveDate::parse_from_str(&day.date, "%Y-%m-%d").ok())
            .min();
        let agy = self
            .agy_tokens
            .history(end, TokenRange::Year, false)
            .heatmap_days
            .into_iter()
            .filter(|day| day.total_tokens > 0)
            .filter_map(|day| NaiveDate::parse_from_str(&day.date, "%Y-%m-%d").ok())
            .min();
        [aw, magpie, agy].into_iter().flatten().min()
    }

    pub fn load_tokens(&self, date: NaiveDate, force: bool) -> TokenSummary {
        self.collect_tokens(date, true, force)
    }

    pub fn load_token_history(
        &self,
        date: NaiveDate,
        range: TokenRange,
        force: bool,
    ) -> TokenHistorySummary {
        let live_magpie = self.magpie.history(date, range, force);
        let live_agy = self.agy_tokens.history(date, range, force);
        let live =
            TokenHistorySummary::merge(date, range, &[live_magpie.clone(), live_agy.clone()]);
        let Some(root) = archive::archive_dir_from_env().filter(|p| p.is_dir()) else {
            return live;
        };
        let dates = |summary: &TokenHistorySummary| {
            summary
                .heatmap_days
                .iter()
                .filter(|day| day.total_tokens > 0)
                .filter_map(|day| NaiveDate::parse_from_str(&day.date, "%Y-%m-%d").ok())
                .collect::<BTreeSet<_>>()
        };
        let (start, end) = range.date_bounds(date);
        let fallback = archive::archived_token_days_for_merge(
            &root,
            &self.host,
            &dates(&live_magpie),
            &dates(&live_agy),
            start,
            end,
        );
        if fallback.is_empty() {
            return live;
        }
        let archive_summary =
            TokenHistorySummary::from_day_buckets(date, range, "archive", true, None, &fallback);
        TokenHistorySummary::merge(date, range, &[live, archive_summary])
    }

    pub fn load_overview_heatmap(
        &self,
        date: NaiveDate,
        range: OverviewHeatRange,
        goal_seconds: f64,
        force: bool,
    ) -> OverviewHeatmapSummary {
        let anchor_end = date + chrono::Days::new(6 - date.weekday().num_days_from_monday() as u64);
        let grid_start = anchor_end - chrono::Days::new(370);
        let (aw_result, tokens) = std::thread::scope(|scope| {
            let aw = scope.spawn(|| self.aw.overview_history(grid_start, anchor_end, force));
            let tokens = self.load_token_history(date, TokenRange::Year, force);
            let aw = aw.join().expect("ActivityWatch overview worker");
            (aw, tokens)
        });
        let (mut active, mut aw_available) = aw_result.unwrap_or_default();
        if let Some(root) = archive::archive_dir_from_env().filter(|p| p.is_dir()) {
            let live_dates: BTreeSet<_> = active.keys().copied().collect();
            for (day, seconds) in
                archive::archived_active_days_except(&root, &self.host, &live_dates)
            {
                if day >= grid_start && day <= anchor_end && seconds > 0.0 {
                    *active.entry(day).or_insert(0.0) += seconds;
                    aw_available = true;
                }
            }
        }
        let token_available =
            tokens.available || tokens.heatmap_days.iter().any(|day| day.total_tokens > 0);
        let source = match (aw_available, token_available) {
            (true, true) => "activitywatch+tokens",
            (true, false) => "activitywatch",
            (false, true) => "tokens",
            (false, false) => "none",
        };
        OverviewHeatmapSummary::build(
            date,
            range,
            goal_seconds,
            &active,
            &tokens.heatmap_days,
            source,
            aw_available || token_available,
        )
    }

    pub fn archive_dates(
        &self,
        dates: &[NaiveDate],
        root: &std::path::Path,
        goal_hours: f64,
    ) -> Result<archive::ArchiveRunSummary> {
        let mut summary = archive::ArchiveRunSummary {
            dates_archived: dates.iter().map(ToString::to_string).collect(),
            ..Default::default()
        };
        for date in dates {
            let bundle = self.load_dashboard(*date, 7, true, true)?;
            let quota = self.quota(QuotaRequest::History(*date)).unwrap_or_default();
            let agy = self.agy_tokens.summary(*date, true);
            let magpie = self.magpie.summary(*date, true);
            let mut host =
                archive::host_archive(*date, &self.host, &bundle, &agy, goal_hours, &quota);
            let host_path = root
                .join("daily/hosts")
                .join(&self.host)
                .join(date.format("%Y").to_string())
                .join(format!("{date}.json"));
            if *date < Local::now().date_naive()
                && let Ok(bytes) = fs::read(&host_path)
                && let Ok(previous) = serde_json::from_slice::<archive::HostDailyArchive>(&bytes)
            {
                host.quota_eod = previous.quota_eod;
            }
            summary.files_written += archive::write_json_if_changed(&host_path, &host)? as u32;
            let mut shared = archive::magpie_archive(*date, &magpie, &quota);
            let shared_path = root
                .join("daily/shared/magpie")
                .join(date.format("%Y").to_string())
                .join(format!("{date}.json"));
            if *date < Local::now().date_naive()
                && let Ok(bytes) = fs::read(&shared_path)
                && let Ok(previous) = serde_json::from_slice::<archive::MagpieDailyArchive>(&bytes)
            {
                shared.quota_eod = previous.quota_eod;
            }
            summary.files_written += archive::write_json_if_changed(&shared_path, &shared)? as u32;
        }
        summary.files_written += archive::update_schema(root, &self.host)? as u32;
        summary.rollups_updated = archive::rebuild_rollups(root)?;
        Ok(summary)
    }

    /// Writes a CSV report
    pub fn export_bundle_csv(bundle: &DashboardBundle) -> Result<PathBuf> {
        let base = std::env::var("XDG_DATA_HOME")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|h| PathBuf::from(h).join(".local/share"))
            })
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        let dir = base.join("tailctl/exports");
        fs::create_dir_all(&dir)?;
        let path = dir.join(format!("tailctl-{}.csv", bundle.snapshot.date));
        fs::write(&path, export_csv(&bundle.snapshot, &bundle.apps))?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, LocalResult, TimeZone, Utc};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn spawn_mock_aw_server() -> (String, Arc<AtomicBool>, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let handle = std::thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                        let mut buf = [0u8; 4096];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let target = req
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("/");
                        let body = if target.starts_with("/api/0/info") {
                            r#"{"version":"0.13.2","hostname":"mock"}"#
                        } else {
                            "{}"
                        };
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        (format!("http://{addr}"), stop, handle)
    }

    fn utc_ts_today(date: NaiveDate, hour: u32) -> String {
        let naive = date.and_hms_opt(hour, 15, 0).unwrap();
        let dt: DateTime<Local> = match Local.from_local_datetime(&naive) {
            LocalResult::Single(dt) => dt,
            LocalResult::Ambiguous(dt, _) => dt,
            LocalResult::None => Local
                .from_local_datetime(&date.and_hms_opt((hour + 1) % 24, 15, 0).unwrap())
                .earliest()
                .unwrap(),
        };
        dt.with_timezone(&Utc).to_rfc3339()
    }

    #[test]
    fn agy_tokens_integrate_into_service_when_magpie_disabled() {
        if std::env::var_os("TAIL_TEST_SERVICE_AGY_CHILD").is_none() {
            let today = Local::now().date_naive();
            let root =
                std::env::temp_dir().join(format!("tailctl-service-agy-{}", std::process::id()));
            let logs = root
                .join("brain")
                .join("conv-service-test")
                .join(".system_generated")
                .join("logs");
            fs::create_dir_all(&logs).unwrap();
            let ts = utc_ts_today(today, 10);
            let transcript = [
                format!(
                    r#"{{"type":"PLANNER_RESPONSE","status":"DONE","created_at":"{ts}","model":"gemini-4-neon-high","input_tokens":1000,"output_tokens":200,"cache_read_tokens":4000}}"#
                ),
                format!(
                    r#"{{"type":"CHECKPOINT","status":"DONE","created_at":"{ts}","input_tokens":100,"output_tokens":50,"cache_read_tokens":650}}"#
                ),
                format!(
                    r#"{{"type":"PLANNER_RESPONSE","status":"DONE","created_at":"{ts}","model":"codex/gpt-6.3-astra","input_tokens":9000,"output_tokens":1000,"cache_read_tokens":50000}}"#
                ),
            ]
            .join("\n");
            fs::write(logs.join("transcript.jsonl"), transcript).unwrap();

            let (aw_url, stop, handle) = spawn_mock_aw_server();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "service::tests::agy_tokens_integrate_into_service_when_magpie_disabled",
                ])
                .env("TAIL_TEST_SERVICE_AGY_CHILD", "1")
                .env("TAIL_TEST_AW_URL", &aw_url)
                .env("TAILCTL_MAGPIE_DISABLE", "1")
                .env("TAILCTL_AGY_DIR", &root)
                .env_remove("TAILCTL_AGY_DISABLE")
                .status()
                .unwrap();
            stop.store(true, Ordering::Relaxed);
            let _ = handle.join();
            let _ = fs::remove_dir_all(&root);
            assert!(status.success(), "child service integration test failed");
            return;
        }

        let today = Local::now().date_naive();
        let aw_url = std::env::var("TAIL_TEST_AW_URL").unwrap();
        let service =
            DashboardService::new(&aw_url, "mock", None, Arc::new(IconResolver::new())).unwrap();

        let tokens = service.load_tokens(today, true);
        assert!(
            tokens.available,
            "expected agy tokens available: {tokens:?}"
        );
        assert_eq!(tokens.source, "agy");
        assert_eq!(tokens.requests, 2);
        assert_eq!(tokens.input_tokens, 1_100);
        assert_eq!(tokens.output_tokens, 250);
        assert_eq!(tokens.cache_read_tokens, 4_650);
        assert_eq!(tokens.total_tokens, 6_000);
        assert_eq!(tokens.models.len(), 1);
        assert_eq!(tokens.models[0].model, "gemini-4-neon-high");
        assert_eq!(tokens.models[0].provider, "antigravity");
        assert_eq!(tokens.agents.len(), 1);
        assert_eq!(tokens.agents[0].agent, "agy");

        let bar_nb = service.load_bar_summary(today, false).unwrap();
        assert!(bar_nb.tokens_available);
        assert_eq!(bar_nb.tokens_today, 6_000);
        assert_eq!(bar_nb.requests_today, 2);
        assert_eq!(bar_nb.tokens_text, "6.0K");

        let bar_sync = service.load_bar_summary(today, true).unwrap();
        assert!(bar_sync.tokens_available);
        assert_eq!(bar_sync.tokens_today, 6_000);
        assert_eq!(bar_sync.requests_today, 2);

        let dash = service.load_dashboard(today, 7, true, false).unwrap();
        assert!(dash.tokens.available);
        assert_eq!(dash.tokens.source, "agy");
        assert_eq!(dash.tokens.total_tokens, 6_000);
    }

    #[test]
    fn quota_cached_is_offline_falls_back_across_midnight_marks_expired_and_errors_when_empty() {
        if std::env::var_os("TAIL_TEST_SERVICE_CACHED_QUOTA_CHILD").is_none() {
            let root = std::env::temp_dir().join(format!(
                "tailctl-service-cached-quota-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "service::tests::quota_cached_is_offline_falls_back_across_midnight_marks_expired_and_errors_when_empty",
                ])
                .env("TAIL_TEST_SERVICE_CACHED_QUOTA_CHILD", "1")
                .env("XDG_STATE_HOME", &root)
                .env("PATH", "")
                .env_remove("TAILCTL_MAGPIE_DISABLE")
                .status()
                .unwrap();
            let _ = fs::remove_dir_all(&root);
            assert!(status.success(), "child cached quota test failed");
            return;
        }

        use crate::domain::quota::{Balance, QuotaWindow};
        let state_root = PathBuf::from(std::env::var("XDG_STATE_HOME").unwrap());
        let service = DashboardService::new(
            "http://127.0.0.1:9",
            "mock",
            Some("offline-host".into()),
            Arc::new(IconResolver::new()),
        )
        .unwrap();

        let now = Local::now().fixed_offset();
        let today = now.date_naive();
        let yesterday = today.pred_opt().unwrap();

        // 1. Empty cache -> clean error
        let Err(err) = service.quota(QuotaRequest::Cached(today)) else {
            panic!("expected error when cache is empty");
        };
        assert!(
            err.to_string().contains("暂无本地额度缓存"),
            "unexpected error: {err:#}"
        );

        // 2. Write yesterday snapshots for both Antigravity and Magpie (zero today files)
        let yesterday_ts = now - chrono::Duration::days(1);
        let past_reset = now - chrono::Duration::minutes(10);
        let future_reset = now + chrono::Duration::hours(6);

        let ag_day = QuotaDay {
            first_observed_at: yesterday_ts,
            observed_at: yesterday_ts,
            windows: vec![
                QuotaWindow {
                    id: "ag-5h".into(),
                    group: "Gemini".into(),
                    window: "5h".into(),
                    balance: Balance {
                        remaining_fraction: Some(0.45),
                        remaining_amount: Some(45.0),
                        reset_time: Some(past_reset),
                        disabled: false,
                    },
                    ..Default::default()
                },
                QuotaWindow {
                    id: "ag-weekly".into(),
                    group: "Gemini".into(),
                    window: "weekly".into(),
                    balance: Balance {
                        remaining_fraction: Some(0.75),
                        reset_time: Some(future_reset),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            ],
        };
        let ag_dir = state_root.join("tailctl").join(ANTIGRAVITY);
        fs::create_dir_all(&ag_dir).unwrap();
        fs::write(
            ag_dir.join(format!("{yesterday}.json")),
            serde_json::to_vec(&ag_day).unwrap(),
        )
        .unwrap();

        let mp_source = service.magpie.quota_source().expect("magpie source");
        let mp_day = QuotaDay {
            first_observed_at: yesterday_ts,
            observed_at: yesterday_ts,
            windows: vec![QuotaWindow {
                id: "codex/5h".into(),
                group: "codex".into(),
                window: "5h".into(),
                balance: Balance {
                    remaining_fraction: Some(0.88),
                    reset_time: Some(future_reset),
                    ..Default::default()
                },
                ..Default::default()
            }],
        };
        let mp_dir = state_root.join("tailctl").join(&mp_source);
        fs::create_dir_all(&mp_dir).unwrap();
        fs::write(
            mp_dir.join(format!("{yesterday}.json")),
            serde_json::to_vec(&mp_day).unwrap(),
        )
        .unwrap();

        // 3. Cached query succeeds offline (PATH="", unreachable AW/Magpie), falls back to yesterday,
        // and marks past reset_time as expired while keeping future windows intact.
        let report = service.quota(QuotaRequest::Cached(today)).unwrap();
        assert!(report.warnings.is_empty());

        let ag = report.antigravity.expect("expected antigravity fallback");
        assert_eq!(ag.observed_at.date_naive(), yesterday);
        assert!(ag.windows[0].expired);
        assert_eq!(ag.windows[0].balance.remaining_fraction, None);
        assert_eq!(ag.windows[0].balance.remaining_amount, None);
        assert!(!ag.windows[1].expired);
        assert_eq!(ag.windows[1].balance.remaining_fraction, Some(0.75));

        let mp = report.magpie.expect("expected magpie fallback");
        assert_eq!(mp.observed_at.date_naive(), yesterday);
        assert!(!mp.windows[0].expired);
        assert_eq!(mp.windows[0].balance.remaining_fraction, Some(0.88));
    }
}
