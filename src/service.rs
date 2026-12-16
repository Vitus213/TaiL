//! Layer 3: Application Service — single source of truth orchestrating ActivityWatch,
//! Magpie, XDG Icons, and Category/Goal configuration across GUI, HTTP API, and CLI.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, bail};
use chrono::{Local, NaiveDate};

use crate::domain::quota::{QuotaDay, QuotaReport};
use crate::domain::{
    BarSummary, BarTopApp, DashboardBundle, EnrichedApp, TimelineBlock, TitleUsage, TokenSummary,
    export_csv, format_duration, format_tokens, rollup_categories,
};
use crate::infra::antigravity;
use crate::infra::aw::AwClient;
use crate::infra::categories::CategoryConfig;
use crate::infra::icons::IconResolver;
use crate::infra::magpie::{MagpieClient, MagpieConfig};
use crate::infra::quota_store::{self, ANTIGRAVITY};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum QuotaRequest {
    History(NaiveDate),
    Preview,
    Live,
}

#[derive(Clone)]
pub struct DashboardService {
    aw: AwClient,
    icons: Arc<IconResolver>,
    magpie: MagpieClient,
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
        Ok(Self { aw, icons, magpie })
    }

    /// Only a live request starts agy. Neither data source needs the other one online.
    pub fn quota(&self, request: QuotaRequest) -> Result<QuotaReport> {
        let date = match request {
            QuotaRequest::History(date) => date,
            _ => Local::now().date_naive(),
        };
        let source = self.magpie.quota_source();
        let mut report = QuotaReport::default();
        let live = request == QuotaRequest::Live;
        let (ag, mp) = std::thread::scope(|scope| {
            let query = live.then(|| {
                scope.spawn(|| quota_store::record(ANTIGRAVITY, antigravity::query()?, false))
            });
            let mp = source.as_deref().map(|id| match request {
                QuotaRequest::History(_) => quota_store::history(id, date),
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
                let now = Local::now();
                for row in &mut day.windows {
                    if row.balance.reset_time.is_some_and(|reset| reset <= now) {
                        row.expired = true;
                        row.balance.remaining_fraction = None;
                        row.balance.remaining_amount = None;
                    }
                }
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
        let tokens = if blocking_tokens {
            self.magpie.summary(date, force_tokens)
        } else {
            self.magpie.summary_nonblocking(date)
        };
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
        let week = self
            .aw
            .recent_days(date, days, snapshot.active_seconds)
            .unwrap_or_default();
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
        let tokens = if blocking_tokens {
            self.magpie.summary(date, false)
        } else {
            self.magpie.summary_nonblocking(date)
        };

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

    pub fn load_tokens(&self, date: NaiveDate, force: bool) -> TokenSummary {
        self.magpie.summary(date, force)
    }

    /// Writes a CSV report of the bundle to `~/.local/share/tailctl/exports/tailctl-YYYY-MM-DD.csv`.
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
