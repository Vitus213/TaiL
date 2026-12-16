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
        DashboardBundle, TitleUsage, TokenSummary, format_duration,
        quota::{QuotaReport, QuotaWindow},
        rollup_categories,
    },
    infra::{aw::AwClient, categories::CategoryConfig, icons::IconResolver},
    service::{DashboardService, QuotaRequest},
};
use anyhow::Result;
use canvas::{Canvas, FontEngine, IconCache, Image};
use chrono::{Local, NaiveDate};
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
}
struct App {
    state: State,
    data: Option<DashboardBundle>,
    fonts: FontEngine,
    icons: IconCache,
    hits: Vec<HitBox>,
    tips: Vec<HoverTip>,
    pointer: (f32, f32),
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
            },
            data: None,
            fonts: FontEngine::load_system(),
            icons: IconCache::with_resolver(icons),
            hits: vec![],
            tips: vec![],
            pointer: (-1., -1.),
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
        ctx.draw(&mut self.state, self.data.as_ref());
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
            BrowseDate(cursor) => s.calendar = Some(cursor),
            SwitchView(view) => {
                s.view = view;
                s.domain = None;
                s.category = None;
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
    let magpie = service.clone();
    let (refresh, days) = worker(move |date: NaiveDate| {
        (
            date,
            aw.activity(
                date,
                7,
                TokenSummary::unavailable(&date.to_string(), "Magpie", "同步中"),
            ),
        )
    });
    let (sync, tokens) = worker(move |(date, force)| (date, magpie.load_tokens(date, force)));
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
                    let col = usize::from(
                        app.pointer.0 > (window.width() as f32 + RAIL_W) * 0.5
                            && !matches!(app.state.view, View::Timeline | View::Quota),
                    );
                    let value = &mut app.state.scroll[col];
                    *value = value.saturating_add_signed(step);
                    dirty = true;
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
                if let Err(e) = app.act(action) {
                    app.state.message = Some(e.to_string());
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
fn quota_ring(row: &QuotaWindow, fonts: &mut FontEngine) -> Image {
    let mut image = Image::new(52, 52, 2.0);
    let mut c = image.canvas();
    let f = row.balance.remaining_fraction;
    let color = match f {
        Some(v) if v <= 0.1 => rose(),
        Some(v) if v <= 0.25 => amber(),
        Some(_) if row.window == "weekly" => cyan(),
        Some(_) => accent(),
        None => fg_3(),
    };
    c.stroke_circle(26., 26., 22., 4., tint(current_palette().edge, 54));
    let label = match f {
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
        None if row.expired => "过期".into(),
        None if row.balance.disabled => "停用".into(),
        None if row.balance.remaining_amount.is_some() => row.remaining(),
        None => "—".into(),
    };
    let px = 13.0_f32.min(36. / fonts.measure(&label, 13., true).max(1.) * 13.);
    c.draw_text_centered(fonts, &label, (26., 26. - px * 0.54), px, true, color);
    image
}

pub fn render_quota_rings(report: &QuotaReport, dir: &str) -> Result<()> {
    let _palette = use_palette(&CategoryConfig::load());
    std::fs::create_dir_all(dir)?;
    let mut fonts = FontEngine::load_system();
    for (i, row) in report.windows().enumerate() {
        if row.window != "balance" {
            let path = format!("{dir}/tail-quota-{}.png", i + 1);
            publish_png(quota_ring(row, &mut fonts), &path)?;
        }
    }
    Ok(())
}

pub fn render_donut_png(client: &AwClient, out_path: &str, size: u32) -> Result<()> {
    let today = Local::now().date_naive();

    let snap = client.snapshot(today)?;
    let slices: Vec<f32> = snap.apps.iter().take(6).map(|a| a.seconds as f32).collect();
    let _palette = use_palette(&CategoryConfig::load());
    render_donut_slices_png(&slices, snap.active_seconds, out_path, size)
}

fn render_donut_slices_png(
    slices: &[f32],
    active_seconds: f64,
    out_path: &str,
    size: u32,
) -> Result<()> {
    let logical = size.clamp(96, 360);
    let mut image = Image::new(logical, logical, 2.0);
    let mut c = image.canvas();
    let mut fonts = FontEngine::load_system();
    let cx = logical as f32 * 0.5;
    let cy = logical as f32 * 0.5;
    let ring_w = (logical as f32 * 0.115).clamp(10.0, 20.0);
    let radius = (logical as f32 * 0.5) - ring_w * 0.65 - 4.0;

    // Track ring
    c.stroke_circle(cx, cy, radius, ring_w, tint(current_palette().edge, 32));

    let total: f32 = slices.iter().copied().filter(|v| *v > 0.0).sum();
    if total > 0.0 {
        let mut angle = -std::f32::consts::FRAC_PI_2;
        let gap = if slices.len() > 1 { 0.09 } else { 0.0 };
        for (i, &v) in slices.iter().take(6).enumerate() {
            if v <= 0.0 {
                continue;
            }
            let frac = v / total;
            let sweep = (frac * std::f32::consts::TAU - gap).max(0.03);
            c.stroke_arc((cx, cy), radius, angle, sweep, ring_w, cat_color(i));
            angle += frac * std::f32::consts::TAU;
        }
    }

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

    publish_png(image, out_path)
}

fn publish_png(image: Image, out_path: &str) -> Result<()> {
    // Write atomically via temp sibling so Noctalia ui.image never reads a half-written PNG.
    let tmp = format!("{out_path}.tmp.{}", std::process::id());
    image.save_png(&tmp)?;
    std::fs::rename(&tmp, out_path)?;
    Ok(())
}
