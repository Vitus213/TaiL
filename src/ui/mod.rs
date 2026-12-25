//! The event loop owns the selected day. Workers send owned results tagged with that day.
mod calendar;
mod canvas;
#[cfg(test)]
mod tests;
mod theme;
mod views;
mod wayland;
mod widgets;

use crate::{
    domain::{
        DashboardBundle, OverviewHeatMode, OverviewHeatRange, OverviewHeatmapSummary, TitleUsage,
        TokenHistorySummary, TokenRange, TokenSummary, format_duration,
        quota::{QuotaIssue, QuotaReport, QuotaWindow},
        rollup_categories,
    },
    infra::{aw::AwClient, categories::CategoryConfig, icons::IconResolver},
    service::{DashboardService, QuotaRequest},
};
use anyhow::Result;
use canvas::{Canvas, FontEngine, IconCache, Image};
use chrono::{DateTime, Local, NaiveDate};
use std::{
    collections::HashMap,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use theme::*;
use wayland::*;
use widgets::*;

#[derive(Default)]
struct TitleCache {
    generation: u64,
    requested: Option<String>,
    rows: HashMap<String, Result<Vec<TitleUsage>, String>>,
}

impl TitleCache {
    fn reset(&mut self) {
        self.generation += 1;
        self.requested = None;
        self.rows.clear();
    }

    fn accept(&mut self, generation: u64, id: String, result: Result<Vec<TitleUsage>>) -> bool {
        if generation != self.generation {
            return false;
        }
        self.rows.insert(id, result.map_err(|e| e.to_string()));
        true
    }
}

struct State {
    view: View,
    date: NaiveDate,
    calendar: Option<NaiveDate>,
    scheme_open: bool,
    selected_app: Option<String>,
    titles: TitleCache,
    quota: Option<Result<QuotaReport, String>>,
    quota_loading: bool,
    timeline_apps: Vec<Option<usize>>,
    group: String,
    config: CategoryConfig,
    category: Option<String>,
    domain: Option<String>,
    scroll: [usize; 2],
    ease: f32,
    loading: bool,
    message: Option<String>,
    token_range: TokenRange,
    token_history: Option<TokenHistorySummary>,
    token_history_loading: bool,
    overview_heat_mode: OverviewHeatMode,
    overview_heat_range: OverviewHeatRange,
}
struct App {
    state: State,
    data: Option<DashboardBundle>,
    fonts: FontEngine,
    icons: IconCache,
    hits: Vec<HitBox>,
    tips: Vec<HoverTip>,
    pointer: (f32, f32),
    overview_heatmap: Option<OverviewHeatmapSummary>,
    overview_heatmap_loading: bool,
}
impl App {
    fn new(date: NaiveDate, icons: Arc<IconResolver>, config: CategoryConfig) -> Self {
        Self {
            state: State {
                view: View::Overview,
                date,
                calendar: None,
                scheme_open: false,
                selected_app: None,
                titles: TitleCache::default(),
                quota: None,
                quota_loading: false,
                timeline_apps: Vec::new(),
                group: config.groups[0].clone(),
                config,
                category: None,
                domain: None,
                scroll: [0; 2],
                ease: 1.,
                loading: true,
                message: None,
                token_range: TokenRange::Day,
                token_history: None,
                token_history_loading: false,
                overview_heat_mode: OverviewHeatMode::Dual,
                overview_heat_range: OverviewHeatRange::Year,
            },
            data: None,
            fonts: FontEngine::load_system(),
            icons: IconCache::with_resolver(icons),
            hits: vec![],
            tips: vec![],
            pointer: (-1., -1.),
            overview_heatmap: None,
            overview_heatmap_loading: false,
        }
    }
    fn accept(&mut self, mut bundle: DashboardBundle) {
        let s = &mut self.state;
        if s.date != bundle.date {
            return;
        }
        if self.data.is_none() {
            s.ease = 0.;
        }
        if let Some(old) = self.data.as_mut() {
            std::mem::swap(&mut old.tokens, &mut bundle.tokens);
        }
        s.titles.reset();
        s.timeline_apps.clear();
        let mut visible = bundle
            .apps
            .iter()
            .filter(|a| s.category.as_ref().is_none_or(|c| c == &a.category));
        if !visible
            .clone()
            .any(|a| Some(&a.app) == s.selected_app.as_ref())
        {
            s.selected_app = visible.next().map(|a| a.app.clone());
            s.scroll[1] = 0;
        }
        s.loading = false;
        self.data = Some(bundle);
    }
    fn render(&mut self, c: &mut Canvas) {
        self.hits.clear();
        self.tips.clear();
        let _palette = use_palette(&self.state.config);
        c.clear_background();
        let mut ctx = RenderCtx {
            c,
            fonts: &mut self.fonts,
            icons: &mut self.icons,
            hits: &mut self.hits,
            tips: &mut self.tips,
            px: self.pointer.0,
            py: self.pointer.1,
            ease: 1. - (1. - self.state.ease).powi(3),
        };
        ctx.draw(
            &mut self.state,
            self.data.as_ref(),
            self.overview_heatmap.as_ref(),
            self.overview_heatmap_loading,
        );
    }
    fn hit_test(&self, x: f32, y: f32) -> Option<HitAction> {
        self.hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(x, y))
            .map(|h| h.action.clone())
    }
    fn hover(&self, (x, y): (f32, f32)) -> (Option<usize>, Option<usize>) {
        (
            self.hits.iter().rposition(|h| h.rect.contains(x, y)),
            self.tips.iter().rposition(|t| t.rect.contains(x, y)),
        )
    }
    fn act(&mut self, action: HitAction) -> Result<()> {
        use HitAction::*;
        let s = &mut self.state;
        s.message = None;
        let old_view = s.view;
        let old_date = s.date;
        if matches!(action, ToggleCalendar | ToggleScheme | BrowseDate(_))
            || s.calendar.is_some()
            || s.scheme_open
        {
            self.hits.clear();
            self.tips.clear();
        }
        match action {
            ToggleScheme => s.scheme_open = !s.scheme_open,
            SchemePanel => {}
            PickScheme(_) | SetLight(_) => {
                let mut cfg = s.config.clone();
                match action {
                    PickScheme(id) => cfg.scheme = id.into(),
                    SetLight(light) => cfg.light = light,
                    _ => unreachable!(),
                }
                if let Err(e) = cfg.save() {
                    s.scheme_open = false;
                    return Err(e);
                }
                s.config = cfg;
            }
            ToggleCalendar => s.calendar = s.calendar.is_none().then_some(s.date),
            SetTokenRange(range) => {
                s.token_range = range;
                s.scroll = [0; 2];
                s.token_history_loading = true;
            }
            SetOverviewHeatMode(mode) => s.overview_heat_mode = mode,
            SetOverviewHeatRange(range) => s.overview_heat_range = range,
            BrowseDate(cursor) => s.calendar = Some(cursor),
            SwitchView(view) => {
                s.view = view;
                s.domain = None;
                s.category = None;
                if view == View::Tokens && s.token_history.is_none() {
                    s.token_history_loading = true;
                }
            }
            PrevDay => s.date = s.date.pred_opt().unwrap_or(s.date),
            NextDay => s.date = s.date.succ_opt().unwrap_or(s.date),
            Today | PickDate(_) => {
                s.calendar = None;
                s.date = if let PickDate(date) = action {
                    date
                } else {
                    Local::now().date_naive()
                };
            }
            SelectApp(id) => {
                s.selected_app = Some(id);
                s.scroll[1] = 0;
            }
            JumpApp(id) => {
                s.category = None;
                s.view = View::Apps;
                s.selected_app = Some(id);
            }
            FilterCategory(filter) => {
                s.view = View::Apps;
                s.category = filter;
                s.selected_app = self
                    .data
                    .as_ref()
                    .and_then(|d| {
                        d.apps
                            .iter()
                            .find(|a| s.category.as_ref().is_none_or(|c| c == &a.category))
                    })
                    .map(|a| a.app.clone());
                s.scroll = [0; 2];
            }
            FilterDomain(filter) => {
                s.domain = filter;
                s.scroll[1] = 0;
            }
            SelectGroup(g) => {
                s.group = g;
                s.scroll[1] = 0;
            }
            ExportCsv => {
                if let Some(d) = &self.data {
                    let path = DashboardService::export_bundle_csv(d)?;
                    s.message = Some(format!("已导出  {}", path.display()));
                }
            }
            ToggleAppGroup { .. } | RecommendCategories | CycleDailyGoal => {
                let mut cfg = s.config.clone();
                let icons = self.icons.resolver();
                match action {
                    ToggleAppGroup { app, group } => cfg.toggle_membership(&app, &group, icons),
                    RecommendCategories => {
                        if let Some(d) = &self.data {
                            cfg.apply_recommendations(d.apps.iter().map(|a| a.app.as_str()), icons);
                        }
                    }
                    _ => cfg.cycle_daily_goal(),
                }
                cfg.save()?;
                s.config = cfg;
                if let Some(d) = &mut self.data {
                    for a in &mut d.apps {
                        a.category = s.config.category_for(&a.app, icons);
                    }
                    d.categories = rollup_categories(&d.apps);
                }
            }
            Refresh | Close => {}
        }
        if s.date != old_date {
            self.data = None;
            s.titles.reset();
            s.timeline_apps.clear();
            s.category = None;
            s.domain = None;
            s.selected_app = None;
            s.token_history = None;
            s.token_history_loading = true;
            s.loading = true;
        }
        if s.view != old_view || s.date != old_date {
            s.quota = None;
            s.quota_loading = false;
            s.scroll = [0; 2];
            s.ease = 0.;
            self.hits.clear();
            self.tips.clear();
        }
        Ok(())
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn scroll_at(&mut self, pointer: (f32, f32), step: isize, width: f32, height: f32) {
        if matches!(self.state.view, View::Tokens) && pointer.1 < token_band_bottom(height) {
            return;
        }
        if self.state.view == View::Overview {
            let body_y = 72.0;
            let b1 = if height - 88.0 >= 600.0 { 74.0 } else { 64.0 };
            let b2 = if height - 88.0 >= 600.0 { 166.0 } else { 130.0 };
            if pointer.1 < body_y + b1 + GAP + b2 + GAP {
                return;
            }
        }
        let col = usize::from(
            pointer.0 > (width + RAIL_W) * 0.5
                && !matches!(self.state.view, View::Timeline | View::Quota),
        );
        self.state.scroll[col] = self.state.scroll[col].saturating_add_signed(step);
    }
}

pub(super) fn token_band_heights(body_h: f32) -> [f32; 3] {
    const MIN_H: f32 = 472.;
    const MAX_H: f32 = 712.;
    const MIN: [f32; 3] = [146., 152., 150.];
    const MAX: [f32; 3] = [190., 214., 284.];
    let available = (body_h - 2. * GAP).max(0.);
    let t = ((body_h - MIN_H) / (MAX_H - MIN_H)).clamp(0., 1.);
    let (b1, b2) = if body_h < MIN_H {
        (
            available * MIN[0] / (MIN_H - 2. * GAP),
            available * MIN[1] / (MIN_H - 2. * GAP),
        )
    } else {
        (
            MIN[0] + (MAX[0] - MIN[0]) * t,
            MIN[1] + (MAX[1] - MIN[1]) * t,
        )
    };
    [b1, b2, (available - b1 - b2).max(0.)]
}

fn token_band_bottom(height: f32) -> f32 {
    let body_h = (height - 88.).max(0.);
    72. + token_band_heights(body_h)[0]
}

// Keep only the latest pending selection when a user pages through history quickly.
fn worker<Q: Send + 'static, T: Send + 'static>(
    load: impl Fn(Q) -> T + Send + 'static,
) -> (mpsc::Sender<Q>, mpsc::Receiver<T>) {
    let (tx, requests) = mpsc::channel();
    let (results, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        while let Ok(first) = requests.recv() {
            let latest = requests.try_iter().last().unwrap_or(first);
            if results.send(load(latest)).is_err() {
                break;
            }
        }
    });
    (tx, rx)
}
impl App {
    fn key(&self, code: u32) -> Option<HitAction> {
        use HitAction::*;
        if self.state.scheme_open {
            use crate::noctalia::SCHEMES;
            return match code {
                KEY_ESC | KEY_ENTER | KEY_P => Some(ToggleScheme),
                KEY_Q => Some(Close),
                KEY_LEFT | KEY_RIGHT => Some(SetLight(code == KEY_RIGHT)),
                KEY_1..=KEY_7 => SCHEMES
                    .get((code - KEY_1) as usize)
                    .copied()
                    .map(PickScheme),
                _ => None,
            };
        }
        if let Some(cursor) = self.state.calendar {
            return calendar::key(cursor, code);
        }
        Some(match code {
            KEY_P => ToggleScheme,
            KEY_C => ToggleCalendar,
            KEY_ESC | KEY_Q => Close,
            KEY_1..=KEY_7 => SwitchView(View::ALL[(code - KEY_1) as usize]),
            KEY_LEFT => PrevDay,
            KEY_RIGHT => NextDay,
            KEY_T => Today,
            KEY_R => Refresh,
            _ => return None,
        })
    }
}

pub fn run(service: DashboardService) -> Result<()> {
    let mut window =
        WaylandWindow::open("TaiL", "tail-dashboard", WINDOW_W as u32, WINDOW_H as u32)?;
    let mut app = App::new(
        Local::now().date_naive(),
        service.icons().clone(),
        CategoryConfig::load(),
    );
    let aw = service.clone();
    let token_service = service.clone();
    let (refresh, days) = worker(move |date: NaiveDate| {
        (
            date,
            aw.activity(
                date,
                7,
                TokenSummary::unavailable(&date.to_string(), "Token", "同步中"),
            ),
        )
    });
    let (sync, tokens) =
        worker(move |(date, force)| (date, token_service.load_tokens(date, force)));
    let history_service = service.clone();
    let (history, histories) = worker(move |(date, range, force)| {
        (
            date,
            range,
            history_service.load_token_history(date, range, force),
        )
    });
    let overview_service = service.clone();
    let (overview_load, overview_results) = worker(
        move |(date, range, force, goal): (NaiveDate, OverviewHeatRange, bool, f64)| {
            (
                date,
                range,
                overview_service.load_overview_heatmap(date, range, goal, force),
            )
        },
    );
    let quota_service = service.clone();
    let (select, titles) = worker(move |(generation, date, id): (u64, NaiveDate, String)| {
        let result = service.load_titles(date, &id, 30);
        (generation, id, result)
    });
    let (load_quota, quotas) = worker(move |(date, live): (NaiveDate, bool)| {
        let request = if date != Local::now().date_naive() {
            QuotaRequest::History(date)
        } else if live {
            QuotaRequest::Live
        } else {
            QuotaRequest::Preview
        };
        let result = quota_service.quota(request);
        (date, result.map_err(|e| e.to_string()))
    });
    let mut query_quota = false;
    let mut pending_tokens = None;
    let mut history_request = None;
    let mut overview_request = None;
    let mut dirty = true;
    let mut request = Some(false);
    let mut last = Instant::now();
    let mut tick = last;
    while !window.is_closed() {
        let date = app.state.date;
        if date == Local::now().date_naive()
            && !app.state.loading
            && last.elapsed() >= Duration::from_secs(20)
        {
            request.get_or_insert(false);
        }
        for (day, result) in quotas.try_iter() {
            if day == date && app.state.view == View::Quota {
                app.state.quota_loading = false;
                app.state.quota = Some(result);
                dirty = true;
            }
        }
        if app.state.view == View::Quota
            && !app.state.quota_loading
            && (query_quota || app.state.quota.is_none() || request.is_some())
        {
            load_quota.send((date, query_quota && date == Local::now().date_naive()))?;
            app.state.quota_loading = true;
            dirty = true;
        }
        query_quota = false;
        if let Some(force) = request.take() {
            refresh.send(date)?;
            sync.send((date, force))?;
            pending_tokens = None;
            app.state.loading = true;
            app.state.message = None;
            if app.state.view == View::Tokens || app.state.token_history.is_some() {
                history_request = Some((date, app.state.token_range, force));
            }
            if app.state.view == View::Overview || app.overview_heatmap.is_some() {
                overview_request = Some((date, app.state.overview_heat_range, force));
                app.overview_heatmap_loading = true;
            }
            dirty = true;
        }
        for (day, result) in days.try_iter() {
            if day != date {
                continue;
            }
            last = Instant::now();
            dirty = true;
            app.state.loading = false;
            match result {
                Ok(data) => app.accept(data),
                Err(e) => app.state.message = Some(format!("更新失败  {e}")),
            }
        }
        for (day, t) in tokens.try_iter() {
            if day == date {
                pending_tokens = Some(t);
            }
        }
        for (day, range, summary) in histories.try_iter() {
            if day == date && range == app.state.token_range {
                app.state.token_history = Some(summary);
                app.state.token_history_loading = false;
                dirty = true;
            }
        }
        for (day, range, summary) in overview_results.try_iter() {
            if day == date && range == app.state.overview_heat_range {
                app.overview_heatmap = Some(summary);
                app.overview_heatmap_loading = false;
                dirty = true;
            }
        }
        if let Some(d) = &mut app.data
            && let Some(t) = pending_tokens.take()
        {
            d.tokens = t;
            dirty = true;
        }
        let cache = &mut app.state.titles;
        for (generation, id, result) in titles.try_iter() {
            dirty |= cache.accept(generation, id, result);
        }
        if let Some((history_date, range, force)) = history_request.take() {
            history.send((history_date, range, force))?;
            app.state.token_history_loading = true;
        }
        if let Some((overview_date, range, force)) = overview_request.take() {
            overview_load.send((
                overview_date,
                range,
                force,
                app.state.config.daily_goal_seconds(),
            ))?;
            app.overview_heatmap_loading = true;
        }
        if app.state.view == View::Apps
            && let Some(id) = &app.state.selected_app
            && !cache.rows.contains_key(id)
            && cache.requested.as_ref() != Some(id)
        {
            select.send((cache.generation, date, id.clone()))?;
            cache.requested = Some(id.clone());
        }
        let dt = tick.elapsed().as_secs_f32();
        tick = Instant::now();
        if app.state.ease < 1. {
            app.state.ease = (app.state.ease + dt.min(0.05) * 4.).min(1.);
            dirty = true;
        }
        if dirty && window.frame_ready() {
            window.present(app.state.ease < 1., |canvas| app.render(canvas))?;
            dirty = false;
        }
        let timeout = if app.state.ease < 1. {
            16
        } else if app.state.loading {
            50
        } else {
            250
        };
        for event in window.poll_events(timeout)? {
            let action = match event {
                InputEvent::Close => return Ok(()),
                InputEvent::Resize => {
                    dirty = true;
                    None
                }
                InputEvent::PointerMove { x, y } => {
                    dirty |= app.hover(app.pointer) != app.hover((x, y));
                    app.pointer = (x, y);
                    None
                }
                InputEvent::PointerDown {
                    x,
                    y,
                    button: BTN_LEFT,
                } => app.hit_test(x, y),
                InputEvent::Key { keycode }
                    if app.state.calendar.is_some() || app.state.scheme_open =>
                {
                    app.key(keycode)
                }
                InputEvent::Scroll { .. }
                    if app.state.calendar.is_some() || app.state.scheme_open =>
                {
                    None
                }
                InputEvent::Scroll { .. }
                | InputEvent::Key {
                    keycode: KEY_J | KEY_K | KEY_UP | KEY_DOWN,
                } => {
                    let step = match event {
                        InputEvent::Scroll { dy } => dy.signum() as isize,
                        InputEvent::Key {
                            keycode: KEY_J | KEY_DOWN,
                        } => 1,
                        _ => -1,
                    };
                    let before = app.state.scroll;
                    app.scroll_at(app.pointer, step, window.width() as f32, WINDOW_H as f32);
                    dirty |= before != app.state.scroll;
                    None
                }
                InputEvent::Key { keycode } => app.key(keycode),
                _ => None,
            };
            if let Some(action) = action {
                if action == HitAction::Close {
                    return Ok(());
                }
                let force = action == HitAction::Refresh;
                let open_tokens = matches!(action, HitAction::SwitchView(View::Tokens));
                let open_overview = matches!(action, HitAction::SwitchView(View::Overview));
                let set_range = match &action {
                    HitAction::SetTokenRange(range) => Some(*range),
                    _ => None,
                };
                let set_overview_range = match &action {
                    HitAction::SetOverviewHeatRange(range) => Some(*range),
                    _ => None,
                };
                if let Err(e) = app.act(action) {
                    app.state.message = Some(e.to_string());
                }
                if let Some(range) = set_range {
                    history_request = Some((app.state.date, range, false));
                } else if open_tokens {
                    history_request = Some((app.state.date, app.state.token_range, false));
                }
                if let Some(range) = set_overview_range {
                    overview_request = Some((app.state.date, range, false));
                } else if open_overview && app.overview_heatmap.is_none() {
                    overview_request = Some((app.state.date, app.state.overview_heat_range, false));
                }
                if force && app.state.view == View::Quota {
                    query_quota = true;
                } else if force || app.state.date != date {
                    request = Some(force);
                }
                dirty = true;
            }
        }
    }
    Ok(())
}

pub fn render_snapshot_png(service: DashboardService, out_path: &str) -> Result<()> {
    let date = Local::now().date_naive();
    let mut app = App::new(date, service.icons().clone(), CategoryConfig::load());
    app.accept(service.load_dashboard(date, 7, true, false)?);
    app.state.ease = 1.;
    let mut image = Image::new(WINDOW_W as u32, WINDOW_H as u32, 1.25);
    app.render(&mut image.canvas());
    image.save_png(out_path)
}
pub struct RingPreview {
    pub tips: Vec<String>,
    pub resets: Vec<String>,
}

fn ring_status(
    row: &QuotaWindow,
    source: &[QuotaWindow],
    now: DateTime<Local>,
) -> (&'static str, String, String) {
    let with_reset = |mut text: String, window: &QuotaWindow| {
        if window.balance.reset_time.is_some() {
            text.push_str(&format!(" · {} 重置", window.reset_label()));
        }
        text
    };
    let compact = |window: &QuotaWindow| window.compact_reset_label(now).unwrap_or_default();
    if row.expired {
        return ("过期", with_reset("已过期".into(), row), String::new());
    }
    if row.balance.disabled {
        if row.window == "5h"
            && let Some(week) = source.iter().find(|w| {
                w.group == row.group
                    && w.window == "weekly"
                    && !w.expired
                    && !w.balance.disabled
                    && w.balance.remaining_fraction.or(w.balance.remaining_amount) == Some(0.)
            })
        {
            return (
                "周耗尽",
                with_reset("周额度耗尽".into(), week),
                compact(week),
            );
        }
        return ("停用", with_reset("上游停用".into(), row), compact(row));
    }
    if let Some(issue) = row.issue {
        return match issue {
            QuotaIssue::AuthRequired => ("需重登", "登录已失效，请重新登录".into(), String::new()),
            QuotaIssue::Unavailable => ("异常", "上游查询失败，请稍后刷新".into(), String::new()),
        };
    }
    if row.credits_available() {
        let period = if row.window == "weekly" {
            "周"
        } else {
            row.period()
        };
        return (
            "Credits",
            with_reset(format!("{period}额度已用尽，可使用额外额度"), row),
            compact(row),
        );
    }
    let tip = if row.balance.remaining_fraction.is_some() || row.balance.remaining_amount.is_some()
    {
        format!("剩余 {}", row.remaining())
    } else {
        "额度未知".into()
    };
    ("—", with_reset(tip, row), compact(row))
}

fn quota_ring(row: &QuotaWindow, status: &str, fonts: &mut FontEngine) -> Image {
    let mut image = Image::new(52, 52, 2.0);
    let mut c = image.canvas();
    let f = row
        .balance
        .remaining_fraction
        .filter(|_| !row.balance.disabled && !row.expired && row.issue.is_none());
    let credits = row.credits_available();
    let color = match f {
        _ if credits => amber(),
        Some(v) if v <= 0.1 => rose(),
        Some(v) if v <= 0.25 => amber(),
        Some(_) if row.window == "weekly" => cyan(),
        Some(_) => accent(),
        None if row.issue.is_some() => amber(),
        None => fg_3(),
    };
    let track = if f.is_none() && row.issue.is_some() {
        tint(current_palette().amber, 110)
    } else {
        tint(current_palette().edge, 54)
    };
    c.stroke_circle(26., 26., 22., 4., track);
    let label = match f {
        _ if credits => status.into(),
        Some(v) => {
            if v > 0. {
                c.stroke_arc(
                    (26., 26.),
                    22.,
                    -std::f32::consts::FRAC_PI_2,
                    v as f32 * std::f32::consts::TAU,
                    4.,
                    color,
                );
            }
            match v * 100. {
                p if p > 0. && p < 1. => "<1%".into(),
                p if p > 99. && p < 100. => ">99%".into(),
                p => format!("{p:.0}%"),
            }
        }
        None if row.balance.remaining_amount.is_some()
            && !row.balance.disabled
            && !row.expired
            && row.issue.is_none() =>
        {
            row.remaining()
        }
        None => status.into(),
    };
    let px = 13.0_f32.min(36. / fonts.measure(&label, 13., true).max(1.) * 13.);
    c.draw_text_centered(fonts, &label, (26., 26. - px * 0.54), px, true, color);
    image
}

pub fn render_quota_rings(report: &QuotaReport, dir: &str) -> Result<RingPreview> {
    let _palette = use_palette(&CategoryConfig::load());
    std::fs::create_dir_all(dir)?;
    let mut fonts = FontEngine::load_system();
    let now = Local::now();
    // Keep tooltip, compact reset and PNG indices aligned, including non-rendered balance rows.
    let mut tips = Vec::new();
    let mut resets = Vec::new();
    for source in report.antigravity.iter().chain(&report.magpie) {
        for row in &source.windows {
            if row.window == "balance" {
                tips.push(String::new());
                resets.push(String::new());
                continue;
            }
            let (status, tip, reset) = ring_status(row, &source.windows, now);
            tips.push(tip);
            resets.push(reset);
            let path = format!("{dir}/tail-quota-{}.png", tips.len());
            publish_png(quota_ring(row, status, &mut fonts), &path)?;
        }
    }
    Ok(RingPreview { tips, resets })
}

/// Shared ring spec (aligned with Noctalia's Voiceless widget):
/// `ring_w = (logical * 0.115).clamp(10.0, 20.0)`,
/// `radius = (logical * 0.5 - ring_w * 0.65 - 4.0).max(ring_w * 0.5 + 2.0)`,
/// centered `0.09 rad` gap at 12 o'clock and between slices, `LineCap::Butt`,
/// size clamp `64..=512`, default `116`.
#[derive(Debug)]
pub struct DonutOptions {
    pub size: u32,
    /// Render only the transparent ring; Noctalia overlays its own `ui.label`.
    pub no_labels: bool,
    /// `#RRGGBB` slice colors, indexed by original top-6 app position.
    pub series: Option<Vec<tiny_skia::Color>>,
}

const DONUT_GAP: f32 = 0.09;
const DONUT_MIN_FRAC: f32 = 0.005;

/// One ring slice; `frac` is its share of the full circle (all slices sum to 1.0).
#[derive(Debug, PartialEq)]
pub(crate) struct DonutSegment {
    pub frac: f32,
    pub color: tiny_skia::Color,
}

pub fn parse_series_colors(csv: &str) -> Result<Vec<tiny_skia::Color>> {
    let colors = csv
        .split(',')
        .map(str::trim)
        .map(|hex| {
            let invalid =
                || anyhow::anyhow!("`--series` 需要逗号分隔的 `#RRGGBB` 颜色，收到 `{hex}`");
            let bytes = hex.as_bytes();
            if bytes.len() != 7 || bytes[0] != b'#' || !bytes[1..].iter().all(u8::is_ascii_hexdigit)
            {
                return Err(invalid());
            }
            let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
            Ok(color(
                (channel(1) as u32) << 24
                    | (channel(3) as u32) << 16
                    | (channel(5) as u32) << 8
                    | 0xff,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    if colors.is_empty() {
        anyhow::bail!("`--series` 需要逗号分隔的 `#RRGGBB` 颜色，不能为空");
    }
    Ok(colors)
}

/// Top-6 app seconds -> ring segments, normalized against `active_seconds`
/// (or the top-6 sum when it is larger). Slices below 0.5% are not drawn on
/// their own: their time lands in the muted `"其他"` remainder, which is
/// omitted (and kept slices renormalized) when it is mere rounding dust.
pub(crate) fn build_donut_segments(
    slices: &[f32],
    active_seconds: f64,
    series: Option<&[tiny_skia::Color]>,
) -> Vec<DonutSegment> {
    let top6_sum: f32 = slices
        .iter()
        .take(6)
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .sum();
    let total = if active_seconds.is_finite() && active_seconds > 0.0 {
        active_seconds as f32
    } else {
        0.0
    };
    let total = top6_sum.max(total);
    let other_color = tint(current_palette().muted, 112);
    if total <= 0.0 {
        return Vec::new();
    }
    let series = series.filter(|s| !s.is_empty());
    let mut kept: Vec<DonutSegment> = slices
        .iter()
        .take(6)
        .enumerate()
        .filter(|(_, v)| v.is_finite() && **v > 0.0 && **v / total >= DONUT_MIN_FRAC)
        .map(|(i, v)| DonutSegment {
            frac: v / total,
            color: series.map_or_else(|| cat_color(i), |s| s[i % s.len()]),
        })
        .collect();
    let kept_sum: f32 = kept.iter().map(|s| s.frac).sum();
    let other = (1.0 - kept_sum).max(0.0);
    if kept.is_empty() {
        return vec![DonutSegment {
            frac: 1.0,
            color: other_color,
        }];
    }
    if other >= DONUT_MIN_FRAC {
        kept.push(DonutSegment {
            frac: other,
            color: other_color,
        });
    } else if other > 0.0 {
        for s in &mut kept {
            s.frac /= kept_sum;
        }
    }
    kept
}

pub fn render_donut_png(client: &AwClient, out_path: &str, opts: &DonutOptions) -> Result<()> {
    let today = Local::now().date_naive();

    let snap = client.snapshot(today)?;
    let slices: Vec<f32> = snap.apps.iter().take(6).map(|a| a.seconds as f32).collect();
    let _palette = use_palette(&CategoryConfig::load());
    render_donut_slices_png(&slices, snap.active_seconds, out_path, opts)
}

fn render_donut_slices_png(
    slices: &[f32],
    active_seconds: f64,
    out_path: &str,
    opts: &DonutOptions,
) -> Result<()> {
    let logical = opts.size.clamp(64, 512);
    let mut image = Image::new(logical, logical, 2.0);
    let mut c = image.canvas();
    let cx = logical as f32 * 0.5;
    let cy = logical as f32 * 0.5;
    let ring_w = (logical as f32 * 0.115).clamp(10.0, 20.0);
    let radius = (logical as f32 * 0.5 - ring_w * 0.65 - 4.0).max(ring_w * 0.5 + 2.0);

    let segments = build_donut_segments(slices, active_seconds, opts.series.as_deref());
    if segments.is_empty() {
        // Empty state only: a non-empty ring keeps its gap pixels fully transparent.
        c.stroke_circle(cx, cy, radius, ring_w, tint(current_palette().edge, 32));
    } else if let [only] = segments.as_slice() {
        c.stroke_circle(cx, cy, radius, ring_w, only.color);
    } else {
        let mut angle = -std::f32::consts::FRAC_PI_2;
        for segment in &segments {
            let slot = segment.frac * std::f32::consts::TAU;
            // Narrow slots shrink to a thin centered arc instead of spilling over neighbours.
            let (start, sweep) = if slot > DONUT_GAP + 0.012 {
                (angle + DONUT_GAP * 0.5, slot - DONUT_GAP)
            } else {
                let sweep = (slot * 0.35).max(0.01);
                (angle + (slot - sweep) * 0.5, sweep)
            };
            c.stroke_arc_butt((cx, cy), radius, start, sweep, ring_w, segment.color);
            angle += slot;
        }
    }

    if !opts.no_labels {
        let mut fonts = FontEngine::load_system();
        let center_txt = format_duration(active_seconds);
        let main_px = (logical as f32 * 0.155).clamp(14.0, 24.0);
        let sub_px = (logical as f32 * 0.085).clamp(10.0, 13.0);
        c.draw_text_centered(
            &mut fonts,
            &center_txt,
            (cx, cy - main_px * 0.78),
            main_px,
            true,
            fg(),
        );
        c.draw_text_centered(
            &mut fonts,
            "今日活跃",
            (cx, cy + main_px * 0.35),
            sub_px,
            false,
            fg_3(),
        );
    }

    publish_png(image, out_path)
}

fn publish_png(image: Image, out_path: &str) -> Result<()> {
    // Write atomically via temp sibling so Noctalia ui.image never reads a half-written PNG.
    let tmp = format!("{out_path}.tmp.{}", std::process::id());
    image.save_png(&tmp)?;
    if let Err(err) = std::fs::rename(&tmp, out_path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
}
