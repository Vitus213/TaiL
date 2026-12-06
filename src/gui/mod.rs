//! Self-owned pure-Rust native Wayland desktop dashboard for TaiL.
//!
//! Zero browser, zero Electron, zero WebView, zero C GUI dependencies.
//! Renders directly via `tiny-skia` + `fontdue` + `resvg` into a Wayland SHM surface
//! with smooth spring transitions, Tai-inspired rounded bento cards, icon-first rail,
//! native app icons, interactive 24h / 7d / donut charts, and j1900 Magpie Token analytics.

pub mod canvas;
pub mod wayland;

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::{Local, NaiveDate, Timelike};

use crate::api::Client;
use crate::categories::CategoryConfig;
use crate::gui::canvas::{
    Canvas, FontEngine, IconCache, Rect, amber, border, border_hi, cat_color, cyan, emerald, fg,
    fg_2, fg_3, indigo, rgba, rose, surface_hover, turq, turq_bright, turq_deep, turq_soft,
};
use crate::gui::wayland::{
    BTN_LEFT, InputEvent, KEY_1, KEY_2, KEY_3, KEY_4, KEY_5, KEY_6, KEY_ESC, KEY_LEFT, KEY_Q,
    KEY_R, KEY_RIGHT, KEY_T, WaylandWindow,
};
use crate::icons::AppMeta;
use crate::magpie::{MagpieClient, MagpieConfig};
use crate::model::{
    AwHealth, DayUsage, FocusStats, Snapshot, TimelineBlock, TitleUsage, TokenSummary, WebSummary,
    format_duration, format_tokens,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Overview,
    Apps,
    Pages,
    Tokens,
    Timeline,
    Manage,
}
#[derive(Clone)]
struct EnrichedApp {
    app: String,
    display_name: String,
    _category: String,
    seconds: f64,
}

#[derive(Clone)]
struct CategoryUsage {
    category: String,
    seconds: f32,
}

#[derive(Clone)]
struct DashboardData {
    date: NaiveDate,
    snapshot: Snapshot,
    apps: Vec<EnrichedApp>,
    categories: Vec<CategoryUsage>,
    week: Vec<DayUsage>,
    web: WebSummary,
    tokens: TokenSummary,
    timeline: Vec<TimelineBlock>,
    focus: FocusStats,
    aw: AwHealth,
    titles: HashMap<String, Vec<TitleUsage>>,
    current_meta: Option<AppMeta>,
}
enum LoadReq {
    FetchAll { date: NaiveDate, force_tokens: bool },
    FetchTitles { date: NaiveDate, app: String },
}

enum LoadResp {
    All(Box<DashboardData>),
    Titles {
        date: NaiveDate,
        app: String,
        titles: Vec<TitleUsage>,
    },
    Error(String),
}

#[derive(Clone)]
enum HitAction {
    SwitchView(View),
    PrevDay,
    NextDay,
    Today,
    Refresh,
    SelectApp(String),
    JumpApp(String),
    PickDate(NaiveDate),
    SelectGroup(String),
    ToggleAppGroup { app: String, group: String },
    RecommendCategories,
    Close,
}
struct HitBox {
    rect: Rect,
    action: HitAction,
}

struct HoverTip {
    rect: Rect,
    text: String,
}

struct GuiApp {
    view: View,
    date: NaiveDate,
    data: Option<DashboardData>,
    selected_app: Option<String>,
    selected_group: String,
    cat_config: CategoryConfig,
    loading: bool,
    error: Option<String>,
    scroll_y: f32,
    scroll_target: f32,
    pointer_x: f32,
    pointer_y: f32,
    anim_t: f32,
    spin_angle: f32,
    last_tick: Instant,
    last_refresh: Instant,
    hits: Vec<HitBox>,
    tips: Vec<HoverTip>,
    fonts: FontEngine,
    icons: IconCache,
    req_tx: Sender<LoadReq>,
    resp_rx: Receiver<LoadResp>,
}
pub fn run(aw_url: String, host: String, magpie_host: Option<String>) -> Result<()> {
    let mut window = WaylandWindow::open("TaiL", "tail-dashboard", 1220, 800)?;
    let (w, h) = window.size();
    let mut canvas = Canvas::new_scaled(w, h, window.scale());

    let (req_tx, req_rx) = mpsc::channel::<LoadReq>();
    let (resp_tx, resp_rx) = mpsc::channel::<LoadResp>();
    spawn_worker(aw_url, host, magpie_host, req_rx, resp_tx);

    let today = Local::now().date_naive();
    let cat_config = CategoryConfig::load();
    let selected_group = cat_config
        .groups
        .first()
        .cloned()
        .unwrap_or_else(|| "开发".to_owned());
    let mut app = GuiApp {
        view: View::Overview,
        date: today,
        data: None,
        selected_app: None,
        selected_group,
        cat_config,
        loading: true,
        error: None,
        scroll_y: 0.0,
        scroll_target: 0.0,
        pointer_x: -1.0,
        pointer_y: -1.0,
        anim_t: 0.0,
        spin_angle: 0.0,
        last_tick: Instant::now(),
        last_refresh: Instant::now(),
        hits: Vec::new(),
        tips: Vec::new(),
        fonts: FontEngine::load_system(),
        icons: IconCache::new(),
        req_tx,
        resp_rx,
    };
    app.request_all(false);

    let mut dirty = true;
    let mut running = true;

    while running && !window.is_closed() {
        let now = Instant::now();
        let dt = (now - app.last_tick).as_secs_f32().clamp(0.001, 0.05);
        app.last_tick = now;

        // Drain background worker responses
        while let Ok(msg) = app.resp_rx.try_recv() {
            match msg {
                LoadResp::All(data) => {
                    if data.date == app.date {
                        if app.selected_app.is_none()
                            || !data
                                .apps
                                .iter()
                                .any(|a| Some(&a.app) == app.selected_app.as_ref())
                        {
                            app.selected_app = data.apps.first().map(|a| a.app.clone());
                        }
                        let need_titles = app.selected_app.clone();
                        app.data = Some(*data);
                        app.loading = false;
                        app.error = None;
                        app.anim_t = 0.0;
                        if let Some(a) = need_titles {
                            let _ = app.req_tx.send(LoadReq::FetchTitles {
                                date: app.date,
                                app: a,
                            });
                        }
                        dirty = true;
                    }
                }
                LoadResp::Titles {
                    date,
                    app: a,
                    titles,
                } => {
                    if let Some(d) = app.data.as_mut()
                        && d.date == date
                    {
                        d.titles.insert(a, titles);
                        dirty = true;
                    }
                }
                LoadResp::Error(e) => {
                    app.loading = false;
                    app.error = Some(e);
                    dirty = true;
                }
            }
        }

        // Auto-refresh today every 20s
        if app.date == Local::now().date_naive()
            && !app.loading
            && app.last_refresh.elapsed() >= Duration::from_secs(20)
        {
            app.request_all(false);
        }

        // Smooth animation step
        let mut animating = false;
        if app.anim_t < 1.0 {
            app.anim_t = (app.anim_t + dt * 2.6).min(1.0);
            animating = true;
            dirty = true;
        }
        if app.loading {
            app.spin_angle = (app.spin_angle + dt * 6.5) % (std::f32::consts::TAU);
            animating = true;
            dirty = true;
        }
        if (app.scroll_y - app.scroll_target).abs() > 0.4 {
            app.scroll_y += (app.scroll_target - app.scroll_y) * (dt * 14.0).min(1.0);
            animating = true;
            dirty = true;
        } else {
            app.scroll_y = app.scroll_target;
        }

        let timeout_ms = if animating { 14 } else { 80 };
        let events = window.poll_events(timeout_ms)?;
        for ev in events {
            match ev {
                InputEvent::Close => running = false,
                InputEvent::Resize {
                    width,
                    height,
                    scale,
                } => {
                    canvas.resize_scaled(width, height, scale);
                    dirty = true;
                }
                InputEvent::PointerMove { x, y } => {
                    app.pointer_x = x;
                    app.pointer_y = y;
                    dirty = true;
                }
                InputEvent::PointerDown { x, y, button } if button == BTN_LEFT => {
                    if let Some(action) = app.hit_test(x, y) {
                        if !app.handle_action(action) {
                            running = false;
                        }
                        dirty = true;
                    }
                }
                InputEvent::Scroll { dy } => {
                    app.scroll_target = (app.scroll_target + dy * 3.2).max(0.0);
                    dirty = true;
                }
                InputEvent::Key { keycode } => {
                    match keycode {
                        KEY_ESC | KEY_Q => running = false,
                        KEY_1 => app.switch_view(View::Overview),
                        KEY_2 => app.switch_view(View::Apps),
                        KEY_3 => app.switch_view(View::Pages),
                        KEY_4 => app.switch_view(View::Tokens),
                        KEY_5 => app.switch_view(View::Timeline),
                        KEY_6 => app.switch_view(View::Manage),
                        KEY_LEFT => app.shift_date(-1),
                        KEY_RIGHT => app.shift_date(1),
                        KEY_T => {
                            app.date = Local::now().date_naive();
                            app.request_all(false);
                        }
                        KEY_R => app.request_all(true),
                        _ => {}
                    }
                    dirty = true;
                }
                _ => {}
            }
        }

        if dirty && window.frame_ready() {
            app.render(&mut canvas);
            window.present(&canvas, animating)?;
            dirty = false;
        }
    }

    Ok(())
}

/// Renders one frame offscreen to a PNG file (for automated visual/smoke verification).
pub fn render_snapshot_png(
    aw_url: &str,
    host: &str,
    magpie_host: Option<String>,
    out_path: &str,
) -> Result<()> {
    let today = Local::now().date_naive();
    let icons = IconCache::new();
    let magpie = MagpieClient::new(MagpieConfig::from_env_or_default(magpie_host));
    let data = fetch_dashboard_data(aw_url, host, today, icons.resolver(), &magpie, false)?;

    let (req_tx, _req_rx) = mpsc::channel();
    let (_resp_tx, resp_rx) = mpsc::channel();
    let cat_config = CategoryConfig::load();
    let selected_group = cat_config
        .groups
        .first()
        .cloned()
        .unwrap_or_else(|| "开发".to_owned());
    let mut app = GuiApp {
        view: View::Overview,
        date: today,
        selected_app: data.apps.first().map(|a| a.app.clone()),
        selected_group,
        cat_config,
        data: Some(data),
        loading: false,
        error: None,
        scroll_y: 0.0,
        scroll_target: 0.0,
        pointer_x: -1.0,
        pointer_y: -1.0,
        anim_t: 1.0,
        spin_angle: 0.0,
        last_tick: Instant::now(),
        last_refresh: Instant::now(),
        hits: Vec::new(),
        tips: Vec::new(),
        fonts: FontEngine::load_system(),
        icons,
        req_tx,
        resp_rx,
    };
    let mut canvas = Canvas::new_scaled(1220, 800, 1.25);
    app.render(&mut canvas);
    canvas.pixmap.save_png(out_path)?;
    Ok(())
}

/// Renders a crisp 2x HiDPI transparent donut/pie thumbnail PNG of today's top apps
/// for the Noctalia popup panel (with total active duration centered inside the ring).
pub fn render_donut_png(aw_url: &str, host: &str, out_path: &str, size: u32) -> Result<()> {
    let today = Local::now().date_naive();
    let client = Client::new(aw_url, host)?;
    let snap = client.snapshot(today)?;
    let slices: Vec<f32> = snap.apps.iter().take(6).map(|a| a.seconds as f32).collect();
    render_donut_slices_png(&slices, snap.active_seconds, out_path, size)
}

pub fn render_donut_slices_png(
    slices: &[f32],
    active_seconds: f64,
    out_path: &str,
    size: u32,
) -> Result<()> {
    let logical = size.clamp(96, 360);
    let mut c = Canvas::new_scaled(logical, logical, 2.0);
    let mut fonts = FontEngine::load_system();
    let cx = logical as f32 * 0.5;
    let cy = logical as f32 * 0.5;
    let ring_w = (logical as f32 * 0.115).clamp(10.0, 20.0);
    let radius = (logical as f32 * 0.5) - ring_w * 0.65 - 4.0;

    // Track ring
    c.stroke_circle(cx, cy, radius, ring_w, rgba(148, 168, 190, 32));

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
            c.stroke_arc(cx, cy, radius, angle, sweep, ring_w, cat_color(i));
            angle += frac * std::f32::consts::TAU;
        }
    }

    let center_txt = format_duration(active_seconds);
    let main_px = (logical as f32 * 0.155).clamp(14.0, 24.0);
    let sub_px = (logical as f32 * 0.085).clamp(10.0, 13.0);
    c.draw_text_centered(
        &mut fonts,
        &center_txt,
        cx,
        cy - main_px * 0.78,
        main_px,
        true,
        fg(),
    );
    c.draw_text_centered(
        &mut fonts,
        "今日活跃",
        cx,
        cy + main_px * 0.35,
        sub_px,
        false,
        fg_3(),
    );

    // Write atomically via temp sibling so Noctalia ui.image never reads a half-written PNG.
    let tmp = format!("{out_path}.tmp.{}", std::process::id());
    c.pixmap.save_png(&tmp)?;
    std::fs::rename(&tmp, out_path)?;
    Ok(())
}

fn spawn_worker(
    aw_url: String,
    host: String,
    magpie_host: Option<String>,
    req_rx: Receiver<LoadReq>,
    resp_tx: Sender<LoadResp>,
) {
    thread::spawn(move || {
        let icons = crate::icons::IconResolver::new();
        let magpie = MagpieClient::new(MagpieConfig::from_env_or_default(magpie_host));
        while let Ok(req) = req_rx.recv() {
            match req {
                LoadReq::FetchAll { date, force_tokens } => {
                    match fetch_dashboard_data(&aw_url, &host, date, &icons, &magpie, force_tokens)
                    {
                        Ok(data) => {
                            let _ = resp_tx.send(LoadResp::All(Box::new(data)));
                        }
                        Err(err) => {
                            let _ = resp_tx.send(LoadResp::Error(format!("{err:#}")));
                        }
                    }
                }
                LoadReq::FetchTitles { date, app } => {
                    if let Ok(client) = Client::new(&aw_url, &host)
                        && let Ok(titles) = client.titles(date, &app, 30)
                    {
                        let _ = resp_tx.send(LoadResp::Titles { date, app, titles });
                    }
                }
            }
        }
    });
}

fn fetch_dashboard_data(
    aw_url: &str,
    host: &str,
    date: NaiveDate,
    icons: &crate::icons::IconResolver,
    magpie: &MagpieClient,
    force_tokens: bool,
) -> Result<DashboardData> {
    let client = Client::new(aw_url, host)?;
    let snapshot = client.snapshot(date)?;
    let week = client.recent_days(date, 7).unwrap_or_default();
    let web = client.web_summary(date, 30).unwrap_or(WebSummary {
        total_seconds: 0.0,
        audible_seconds: 0.0,
        max_tabs: 0,
        domains: Vec::new(),
        pages: Vec::new(),
        bucket: None,
    });
    let timeline = client.timeline_blocks(date).unwrap_or_default();
    let focus = Client::compute_focus_stats(&timeline);
    let aw = client.aw_health();
    let tokens = magpie.summary(date, force_tokens);
    let cat_cfg = CategoryConfig::load();

    let mut cat_map: HashMap<String, f32> = HashMap::new();
    let apps: Vec<EnrichedApp> = snapshot
        .apps
        .iter()
        .map(|a| {
            let meta = icons.resolve_meta(&a.app);
            let cat = cat_cfg.category_for(&a.app, icons);
            *cat_map.entry(cat.clone()).or_default() += a.seconds as f32;
            EnrichedApp {
                app: a.app.clone(),
                display_name: meta.display_name,
                _category: cat,
                seconds: a.seconds,
            }
        })
        .collect();

    let mut categories: Vec<CategoryUsage> = cat_map
        .into_iter()
        .map(|(category, seconds)| CategoryUsage { category, seconds })
        .collect();
    categories.sort_unstable_by(|a, b| b.seconds.total_cmp(&a.seconds));

    let current_meta = snapshot
        .current_app
        .as_deref()
        .map(|id| icons.resolve_meta(id));

    let mut titles = HashMap::new();
    if let Some(first) = apps.first()
        && let Ok(t) = client.titles(date, &first.app, 30)
    {
        titles.insert(first.app.clone(), t);
    }

    Ok(DashboardData {
        date,
        snapshot,
        apps,
        categories,
        week,
        web,
        tokens,
        timeline,
        focus,
        aw,
        titles,
        current_meta,
    })
}

impl GuiApp {
    fn request_all(&mut self, force_tokens: bool) {
        self.loading = true;
        self.last_refresh = Instant::now();
        let _ = self.req_tx.send(LoadReq::FetchAll {
            date: self.date,
            force_tokens,
        });
    }

    fn switch_view(&mut self, view: View) {
        if self.view != view {
            self.view = view;
            self.scroll_y = 0.0;
            self.scroll_target = 0.0;
            self.anim_t = 0.0;
        }
    }

    fn shift_date(&mut self, days: i64) {
        let next = if days < 0 {
            self.date
                .checked_sub_days(chrono::Days::new((-days) as u64))
        } else {
            self.date.checked_add_days(chrono::Days::new(days as u64))
        };
        if let Some(d) = next {
            self.date = d;
            self.scroll_y = 0.0;
            self.scroll_target = 0.0;
            self.request_all(false);
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> Option<HitAction> {
        for h in self.hits.iter().rev() {
            if h.rect.contains(x, y) {
                return Some(h.action.clone());
            }
        }
        None
    }

    fn handle_action(&mut self, action: HitAction) -> bool {
        match action {
            HitAction::SwitchView(v) => self.switch_view(v),
            HitAction::PrevDay => self.shift_date(-1),
            HitAction::NextDay => self.shift_date(1),
            HitAction::Today => {
                self.date = Local::now().date_naive();
                self.request_all(false);
            }
            HitAction::Refresh => self.request_all(true),
            HitAction::SelectApp(a) => {
                self.selected_app = Some(a.clone());
                let need_fetch = self
                    .data
                    .as_ref()
                    .map(|d| !d.titles.contains_key(&a))
                    .unwrap_or(true);
                if need_fetch {
                    let _ = self.req_tx.send(LoadReq::FetchTitles {
                        date: self.date,
                        app: a,
                    });
                }
            }
            HitAction::JumpApp(a) => {
                self.selected_app = Some(a.clone());
                self.switch_view(View::Apps);
                let _ = self.req_tx.send(LoadReq::FetchTitles {
                    date: self.date,
                    app: a,
                });
            }
            HitAction::PickDate(d) => {
                if d != self.date {
                    self.date = d;
                    self.request_all(false);
                }
            }
            HitAction::SelectGroup(g) => {
                self.selected_group = g;
            }
            HitAction::ToggleAppGroup { app, group } => {
                self.cat_config
                    .toggle_membership(&app, &group, self.icons.resolver());
                let _ = self.cat_config.save();
                self.recompute_categories();
            }
            HitAction::RecommendCategories => {
                if let Some(data) = &self.data {
                    let ids: Vec<String> = data.apps.iter().map(|a| a.app.clone()).collect();
                    self.cat_config
                        .apply_recommendations(&ids, self.icons.resolver());
                    let _ = self.cat_config.save();
                    self.recompute_categories();
                }
            }
            HitAction::Close => return false,
        }
        true
    }

    fn recompute_categories(&mut self) {
        let Some(data) = self.data.as_mut() else {
            return;
        };
        let mut cat_map: HashMap<String, f32> = HashMap::new();
        for a in &mut data.apps {
            let cat = self.cat_config.category_for(&a.app, self.icons.resolver());
            *cat_map.entry(cat.clone()).or_default() += a.seconds as f32;
            a._category = cat;
        }
        let mut categories: Vec<CategoryUsage> = cat_map
            .into_iter()
            .map(|(category, seconds)| CategoryUsage { category, seconds })
            .collect();
        categories.sort_unstable_by(|a, b| b.seconds.total_cmp(&a.seconds));
        data.categories = categories;
    }
    fn ease_out(&self) -> f32 {
        let t = self.anim_t.clamp(0.0, 1.0);
        1.0 - (1.0 - t).powi(3)
    }

    fn render(&mut self, c: &mut Canvas) {
        self.hits.clear();
        self.tips.clear();
        c.clear_background();

        let w = c.width as f32;
        let h = c.height as f32;
        let pad = 16.0_f32;
        let rail_w = 72.0_f32;

        // 1. Left Icon Rail
        let rail = Rect::new(pad, pad, rail_w, h - pad * 2.0);
        self.draw_rail(c, rail);

        // 2. Top Bar
        let main_x = rail.x + rail.w + 16.0;
        let main_w = (w - main_x - pad).max(400.0);
        let topbar = Rect::new(main_x, pad, main_w, 56.0);
        self.draw_topbar(c, topbar);

        // 3. Content Stage
        let stage = Rect::new(
            main_x,
            topbar.y + topbar.h + 14.0,
            main_w,
            (h - (topbar.y + topbar.h + 14.0) - pad).max(200.0),
        );

        match self.view {
            View::Overview => self.draw_overview(c, stage),
            View::Apps => self.draw_apps_view(c, stage),
            View::Pages => self.draw_pages_view(c, stage),
            View::Tokens => self.draw_tokens_view(c, stage),
            View::Timeline => self.draw_timeline_view(c, stage),
            View::Manage => self.draw_manage_view(c, stage),
        }
        // 4. Floating Hover Tooltip (if cursor is over a chart bar)
        for tip in &self.tips {
            if tip.rect.contains(self.pointer_x, self.pointer_y) {
                let tw = self.fonts.measure(&tip.text, 12.5, true) + 22.0;
                let th = 28.0;
                let tx = (self.pointer_x - tw * 0.5).clamp(pad, w - tw - pad);
                let ty = (tip.rect.y - th - 8.0).max(pad);
                let box_r = Rect::new(tx, ty, tw, th);
                c.fill_rrect(box_r, 14.0, rgba(9, 15, 25, 242));
                c.stroke_rrect(box_r, 14.0, 1.0, border_hi());
                c.draw_text_centered(
                    &mut self.fonts,
                    &tip.text,
                    tx + tw * 0.5,
                    ty + 6.0,
                    12.5,
                    true,
                    turq_bright(),
                );
                break;
            }
        }
    }

    fn draw_rail(&mut self, c: &mut Canvas, rail: Rect) {
        c.draw_card(rail, 24.0, false);

        // Brand emblem (turquoise clock)
        let brand = Rect::new(rail.x + 14.0, rail.y + 16.0, 44.0, 44.0);
        c.fill_rrect_vgrad(brand, 16.0, rgba(45, 212, 191, 68), rgba(13, 148, 136, 26));
        c.stroke_rrect(brand, 16.0, 1.0, border_hi());
        c.draw_icon_clock(brand.x + 22.0, brand.y + 22.0, 10.5, turq_bright());

        let nav_items = [
            View::Overview,
            View::Apps,
            View::Pages,
            View::Tokens,
            View::Timeline,
            View::Manage,
        ];
        for (i, view) in nav_items.into_iter().enumerate() {
            let btn = Rect::new(rail.x + 12.0, rail.y + 82.0 + i as f32 * 56.0, 48.0, 48.0);
            let active = self.view == view;
            let hovered = btn.contains(self.pointer_x, self.pointer_y);
            if active {
                c.fill_rrect(btn, 16.0, turq_soft());
                c.stroke_rrect(btn, 16.0, 1.0, border_hi());
                c.fill_rrect(Rect::new(rail.x, btn.y + 14.0, 4.0, 20.0), 2.0, turq());
            } else if hovered {
                c.fill_rrect(btn, 16.0, rgba(148, 163, 184, 24));
            }

            let ic = if active {
                turq_bright()
            } else if hovered {
                fg()
            } else {
                fg_2()
            };
            let cx = btn.x + 24.0;
            let cy = btn.y + 24.0;
            match view {
                View::Overview => c.draw_icon_grid(cx, cy, 17.0, ic),
                View::Apps => c.draw_icon_bars(cx, cy, 17.0, ic),
                View::Pages => c.draw_icon_globe(cx, cy, 8.8, ic),
                View::Tokens => c.draw_icon_spark(cx, cy, 9.5, ic),
                View::Timeline => c.draw_icon_timeline(cx, cy, 9.5, ic),
                View::Manage => c.draw_icon_pulse(cx, cy, 9.5, ic),
            }
            self.hits.push(HitBox {
                rect: btn,
                action: HitAction::SwitchView(view),
            });
        }

        // Bottom live status dot
        let dot_color = match self.data.as_ref().map(|d| d.snapshot.status.as_str()) {
            Some(s) if s.contains("recording") => turq(),
            Some(s) if s.contains("idle") => cyan(),
            _ => fg_3(),
        };
        c.fill_circle(
            rail.x + rail.w * 0.5,
            rail.y + rail.h - 24.0,
            5.0,
            dot_color,
        );
        c.stroke_circle(
            rail.x + rail.w * 0.5,
            rail.y + rail.h - 24.0,
            9.0,
            1.2,
            rgba(45, 212, 191, 55),
        );
    }

    fn draw_topbar(&mut self, c: &mut Canvas, bar: Rect) {
        c.draw_card(bar, 22.0, false);

        let cy = bar.y + bar.h * 0.5;
        let prev = Rect::new(bar.x + 12.0, cy - 18.0, 36.0, 36.0);
        let prev_hov = prev.contains(self.pointer_x, self.pointer_y);
        c.fill_rrect(
            prev,
            18.0,
            if prev_hov {
                turq_soft()
            } else {
                rgba(148, 163, 184, 16)
            },
        );
        c.stroke_rrect(
            prev,
            18.0,
            1.0,
            if prev_hov { border_hi() } else { border() },
        );
        c.draw_icon_chevron(
            prev.x + 18.0,
            prev.y + 18.0,
            7.0,
            true,
            if prev_hov { turq_bright() } else { fg_2() },
        );
        self.hits.push(HitBox {
            rect: prev,
            action: HitAction::PrevDay,
        });

        let is_today = self.date == Local::now().date_naive();
        let date_str = if is_today {
            format!("{} · 今日", self.date)
        } else {
            self.date.to_string()
        };
        let dw = (self.fonts.measure(&date_str, 13.5, true) + 32.0).max(132.0);
        let date_pill = Rect::new(prev.x + prev.w + 8.0, cy - 18.0, dw, 36.0);
        let date_hov = date_pill.contains(self.pointer_x, self.pointer_y);
        c.fill_rrect(
            date_pill,
            18.0,
            if date_hov {
                turq_soft()
            } else {
                rgba(148, 163, 184, 16)
            },
        );
        c.stroke_rrect(
            date_pill,
            18.0,
            1.0,
            if is_today || date_hov {
                border_hi()
            } else {
                border()
            },
        );
        c.draw_text_centered(
            &mut self.fonts,
            &date_str,
            date_pill.x + date_pill.w * 0.5,
            cy - 8.5,
            13.5,
            true,
            fg(),
        );
        self.hits.push(HitBox {
            rect: date_pill,
            action: HitAction::Today,
        });

        let next = Rect::new(date_pill.x + date_pill.w + 8.0, cy - 18.0, 36.0, 36.0);
        let next_hov = next.contains(self.pointer_x, self.pointer_y);
        c.fill_rrect(
            next,
            18.0,
            if next_hov {
                turq_soft()
            } else {
                rgba(148, 163, 184, 16)
            },
        );
        c.stroke_rrect(
            next,
            18.0,
            1.0,
            if next_hov { border_hi() } else { border() },
        );
        c.draw_icon_chevron(
            next.x + 18.0,
            next.y + 18.0,
            7.0,
            false,
            if next_hov { turq_bright() } else { fg_2() },
        );
        self.hits.push(HitBox {
            rect: next,
            action: HitAction::NextDay,
        });

        // Right-side refresh + close buttons
        let close = Rect::new(bar.x + bar.w - 48.0, cy - 18.0, 36.0, 36.0);
        let close_hov = close.contains(self.pointer_x, self.pointer_y);
        c.fill_rrect(
            close,
            18.0,
            if close_hov {
                rgba(244, 114, 182, 42)
            } else {
                rgba(148, 163, 184, 16)
            },
        );
        c.stroke_rrect(
            close,
            18.0,
            1.0,
            if close_hov {
                rgba(244, 114, 182, 110)
            } else {
                border()
            },
        );
        c.draw_icon_close(
            close.x + 18.0,
            close.y + 18.0,
            5.5,
            if close_hov { fg() } else { fg_2() },
        );
        self.hits.push(HitBox {
            rect: close,
            action: HitAction::Close,
        });

        let refresh = Rect::new(close.x - 44.0, cy - 18.0, 36.0, 36.0);
        let ref_hov = refresh.contains(self.pointer_x, self.pointer_y);
        c.fill_rrect(
            refresh,
            18.0,
            if ref_hov {
                turq_soft()
            } else {
                rgba(148, 163, 184, 16)
            },
        );
        c.stroke_rrect(
            refresh,
            18.0,
            1.0,
            if ref_hov { border_hi() } else { border() },
        );
        c.draw_icon_refresh(
            refresh.x + 18.0,
            refresh.y + 18.0,
            7.2,
            self.spin_angle,
            if ref_hov || self.loading {
                turq_bright()
            } else {
                fg_2()
            },
        );
        self.hits.push(HitBox {
            rect: refresh,
            action: HitAction::Refresh,
        });

        // Center current focus pill
        let focus_info = self.data.as_ref().and_then(|d| {
            d.snapshot.current_app.as_ref().map(|app| {
                let name = d
                    .current_meta
                    .as_ref()
                    .map(|m| m.display_name.clone())
                    .unwrap_or_else(|| app.clone());
                let title = d.snapshot.current_title.clone().unwrap_or_default();
                (app.clone(), name, title)
            })
        });
        if let Some((app_id, name, title)) = focus_info {
            let max_pill_w = (refresh.x - (next.x + next.w) - 32.0).clamp(0.0, 420.0);
            if max_pill_w > 140.0 {
                let pill_x = next.x + next.w + 16.0;
                let pill = Rect::new(pill_x, cy - 18.0, max_pill_w, 36.0);
                c.fill_rrect(pill, 18.0, rgba(148, 163, 184, 14));
                c.stroke_rrect(pill, 18.0, 1.0, border());
                let ico_px = (22.0 * c.scale).round().max(16.0) as u32;
                if let Some(pm) = self.icons.get_pixmap(&app_id, ico_px) {
                    c.draw_pixmap(pm, pill.x + 8.0, pill.y + 7.0);
                } else {
                    c.fill_circle(pill.x + 19.0, cy, 8.0, turq_soft());
                }
                let text = if title.is_empty() {
                    name
                } else {
                    format!("{name}  ·  {title}")
                };
                let clipped = self
                    .fonts
                    .truncate_to_width(&text, 12.5, false, max_pill_w - 46.0);
                c.draw_text(
                    &mut self.fonts,
                    &clipped,
                    pill.x + 36.0,
                    cy - 7.5,
                    12.5,
                    false,
                    fg_2(),
                );
            }
        }
    }

    fn draw_overview(&mut self, c: &mut Canvas, stage: Rect) {
        let Some(data) = self.data.clone() else {
            self.draw_empty(
                c,
                stage,
                if self.loading {
                    "加载中..."
                } else {
                    "暂无数据"
                },
            );
            return;
        };

        let gap = 14.0_f32;
        let ease = self.ease_out();

        // Row 1: 4 KPI Cards
        let kpi_h = 84.0_f32;
        let kpi_w = (stage.w - gap * 3.0) / 4.0;
        let top_app = data.apps.first();
        let active_txt = format_duration(data.snapshot.active_seconds);
        let idle_txt = format!("空闲 {}", format_duration(data.snapshot.idle_seconds));
        let top_val = top_app
            .map(|a| a.display_name.clone())
            .unwrap_or_else(|| "—".into());
        let top_sub = top_app
            .map(|a| {
                let pct = if data.snapshot.active_seconds > 0.0 {
                    ((a.seconds / data.snapshot.active_seconds) * 100.0).round() as u32
                } else {
                    0
                };
                format!("{} · {}%", format_duration(a.seconds), pct)
            })
            .unwrap_or_else(|| "暂无".into());
        let tok_val = if data.tokens.available {
            format_tokens(data.tokens.total_tokens)
        } else {
            "—".into()
        };
        let tok_sub = if data.tokens.available {
            format!("{} req · {}", data.tokens.requests, data.tokens.source)
        } else {
            "Magpie 离线".into()
        };
        let web_val = format_duration(data.web.total_seconds);
        let web_sub = data
            .web
            .domains
            .first()
            .map(|d| format!("{} 站点 · {}", data.web.domains.len(), d.domain))
            .unwrap_or_else(|| "暂无网页".into());

        let kpis = [
            (
                active_txt,
                idle_txt,
                turq_bright(),
                rgba(45, 212, 191, 38),
                View::Timeline,
                0,
            ),
            (
                top_val,
                top_sub,
                cyan(),
                rgba(56, 189, 248, 38),
                View::Apps,
                1,
            ),
            (
                tok_val,
                tok_sub,
                indigo(),
                rgba(129, 140, 248, 38),
                View::Tokens,
                2,
            ),
            (
                web_val,
                web_sub,
                emerald(),
                rgba(52, 211, 153, 38),
                View::Pages,
                3,
            ),
        ];

        for (i, (val, sub, fg_c, bg_c, target, icon_kind)) in kpis.into_iter().enumerate() {
            let r = Rect::new(stage.x + i as f32 * (kpi_w + gap), stage.y, kpi_w, kpi_h);
            let hov = r.contains(self.pointer_x, self.pointer_y);
            c.draw_card(r, 22.0, hov);
            let ico_r = Rect::new(r.x + 14.0, r.y + 19.0, 46.0, 46.0);
            c.fill_rrect(ico_r, 15.0, bg_c);
            let icx = ico_r.x + 23.0;
            let icy = ico_r.y + 23.0;
            match icon_kind {
                0 => c.draw_icon_clock(icx, icy, 10.0, fg_c),
                1 => c.draw_icon_bars(icx, icy, 16.0, fg_c),
                2 => c.draw_icon_spark(icx, icy, 10.0, fg_c),
                _ => c.draw_icon_globe(icx, icy, 9.5, fg_c),
            }
            let tx = ico_r.x + ico_r.w + 12.0;
            let max_tw = (r.x + r.w - tx - 12.0).max(40.0);
            let v_clip = self.fonts.truncate_to_width(&val, 22.0, true, max_tw);
            let s_clip = self.fonts.truncate_to_width(&sub, 12.0, false, max_tw);
            c.draw_text(&mut self.fonts, &v_clip, tx, r.y + 18.0, 22.0, true, fg());
            c.draw_text(
                &mut self.fonts,
                &s_clip,
                tx,
                r.y + 49.0,
                12.0,
                false,
                fg_2(),
            );
            self.hits.push(HitBox {
                rect: r,
                action: HitAction::SwitchView(target),
            });
        }

        // Row 2: 24h Hourly Bar Chart (left 62%) + Category Donut (right 38%)
        let row2_y = stage.y + kpi_h + gap;
        let row2_h = 216.0_f32;
        let left_w = (stage.w - gap) * 0.62;
        let right_w = stage.w - gap - left_w;

        let hourly_card = Rect::new(stage.x, row2_y, left_w, row2_h);
        c.draw_card(hourly_card, 24.0, false);
        let is_today = data.date == Local::now().date_naive();
        let now_hr = if is_today {
            Some(Local::now().hour() as usize)
        } else {
            None
        };
        let (peak_hr, peak_val) = data
            .snapshot
            .timeline
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(h, &v)| (h, v))
            .unwrap_or((0, 0.0));
        let peak_chip = if peak_val > 0.0 {
            format!("{peak_hr:02}:00 · {}", format_duration(peak_val))
        } else {
            "—".into()
        };
        self.draw_card_header(c, hourly_card, "24h", &peak_chip, true, 0);
        self.draw_hourly_bars(
            c,
            Rect::new(
                hourly_card.x + 16.0,
                hourly_card.y + 46.0,
                hourly_card.w - 32.0,
                hourly_card.h - 58.0,
            ),
            &data.snapshot.timeline,
            now_hr,
            ease,
            false,
        );

        let donut_card = Rect::new(stage.x + left_w + gap, row2_y, right_w, row2_h);
        c.draw_card(donut_card, 24.0, false);
        let cat_chip = format!("{} 类", data.categories.len());
        self.draw_card_header(c, donut_card, "分布", &cat_chip, false, 1);
        self.draw_category_donut(c, donut_card, &data, ease);

        // Row 3: Top Apps (left 56%) + 7-Day Trend (right 44%)
        let row3_y = row2_y + row2_h + gap;
        let row3_h = (stage.y + stage.h - row3_y).max(220.0);
        let apps_w = (stage.w - gap) * 0.56;
        let week_w = stage.w - gap - apps_w;

        let apps_card = Rect::new(stage.x, row3_y, apps_w, row3_h);
        c.draw_card(apps_card, 24.0, false);
        let app_chip = format!("{} 应用", data.apps.len());
        self.draw_card_header(c, apps_card, "Top", &app_chip, false, 2);
        let max_rows = (((apps_card.h - 56.0) / 52.0).floor() as usize).clamp(3, 6);
        self.draw_app_rows(
            c,
            Rect::new(
                apps_card.x + 14.0,
                apps_card.y + 46.0,
                apps_card.w - 28.0,
                apps_card.h - 56.0,
            ),
            &data.apps[..data.apps.len().min(max_rows)],
            data.snapshot.active_seconds,
            ease,
            true,
        );

        let week_card = Rect::new(stage.x + apps_w + gap, row3_y, week_w, row3_h);
        c.draw_card(week_card, 24.0, false);
        let week_sum: f64 = data.week.iter().map(|d| d.seconds).sum();
        self.draw_card_header(c, week_card, "7d", &format_duration(week_sum), true, 3);
        self.draw_trend_chart(
            c,
            Rect::new(
                week_card.x + 16.0,
                week_card.y + 52.0,
                week_card.w - 32.0,
                week_card.h - 70.0,
            ),
            &data
                .week
                .iter()
                .map(|d| (d.date, d.seconds))
                .collect::<Vec<_>>(),
            data.date,
            ease,
            false,
        );
    }

    fn draw_apps_view(&mut self, c: &mut Canvas, stage: Rect) {
        let Some(data) = self.data.clone() else {
            self.draw_empty(c, stage, "加载中...");
            return;
        };
        let gap = 14.0;
        let left_w = (stage.w - gap) * 0.54;
        let right_w = stage.w - gap - left_w;
        let ease = self.ease_out();

        let left = Rect::new(stage.x, stage.y, left_w, stage.h);
        c.draw_card(left, 24.0, false);
        self.draw_card_header(c, left, "应用", &format!("{} 项", data.apps.len()), true, 2);
        self.draw_app_rows(
            c,
            Rect::new(left.x + 14.0, left.y + 48.0, left.w - 28.0, left.h - 60.0),
            &data.apps,
            data.snapshot.active_seconds,
            ease,
            false,
        );

        let right = Rect::new(stage.x + left_w + gap, stage.y, right_w, stage.h);
        c.draw_card(right, 24.0, false);
        let sel_id = self
            .selected_app
            .clone()
            .or_else(|| data.apps.first().map(|a| a.app.clone()));
        let sel_app = sel_id
            .as_deref()
            .and_then(|id| data.apps.iter().find(|a| a.app == id));
        let title_hdr = sel_app.map(|a| a.display_name.as_str()).unwrap_or("窗口");
        let dur_chip = sel_app
            .map(|a| format_duration(a.seconds))
            .unwrap_or_else(|| "—".into());
        self.draw_card_header(c, right, title_hdr, &dur_chip, true, 0);

        let list_r = Rect::new(
            right.x + 14.0,
            right.y + 50.0,
            right.w - 28.0,
            right.h - 62.0,
        );
        if let Some(id) = sel_id
            && let Some(titles) = data.titles.get(&id)
            && !titles.is_empty()
        {
            let row_h = 44.0_f32;
            let max_vis = (list_r.h / (row_h + 6.0)).floor() as usize;
            for (i, t) in titles.iter().take(max_vis).enumerate() {
                let rr = Rect::new(
                    list_r.x,
                    list_r.y + i as f32 * (row_h + 6.0),
                    list_r.w,
                    row_h,
                );
                let hov = rr.contains(self.pointer_x, self.pointer_y);
                c.fill_rrect(
                    rr,
                    14.0,
                    if hov {
                        surface_hover()
                    } else {
                        rgba(148, 163, 184, 12)
                    },
                );
                let dur = format_duration(t.seconds);
                let dur_w = self.fonts.measure(&dur, 12.5, true) + 20.0;
                let clipped = self.fonts.truncate_to_width(
                    &t.title,
                    12.5,
                    false,
                    (rr.w - dur_w - 22.0).max(40.0),
                );
                c.draw_text(
                    &mut self.fonts,
                    &clipped,
                    rr.x + 12.0,
                    rr.y + 14.0,
                    12.5,
                    false,
                    fg(),
                );
                c.draw_text_right(
                    &mut self.fonts,
                    &dur,
                    rr.x + rr.w - 12.0,
                    rr.y + 14.0,
                    12.5,
                    true,
                    turq_bright(),
                );
            }
        } else {
            self.draw_empty(c, list_r, "暂无窗口标题");
        }
    }

    fn draw_pages_view(&mut self, c: &mut Canvas, stage: Rect) {
        let Some(data) = self.data.clone() else {
            self.draw_empty(c, stage, "加载中...");
            return;
        };
        let gap = 14.0;
        let left_w = (stage.w - gap) * 0.46;
        let right_w = stage.w - gap - left_w;
        let ease = self.ease_out();

        let left = Rect::new(stage.x, stage.y, left_w, stage.h);
        c.draw_card(left, 24.0, false);
        self.draw_card_header(
            c,
            left,
            "站点",
            &format_duration(data.web.total_seconds),
            true,
            1,
        );

        let d_area = Rect::new(left.x + 14.0, left.y + 50.0, left.w - 28.0, left.h - 62.0);
        if data.web.domains.is_empty() {
            self.draw_empty(c, d_area, "暂无站点记录");
        } else {
            let max_s = data
                .web
                .domains
                .iter()
                .map(|d| d.seconds)
                .fold(1.0_f64, f64::max);
            let row_h = 50.0_f32;
            let max_vis = (d_area.h / (row_h + 8.0)).floor() as usize;
            for (i, dm) in data.web.domains.iter().take(max_vis).enumerate() {
                let rr = Rect::new(
                    d_area.x,
                    d_area.y + i as f32 * (row_h + 8.0),
                    d_area.w,
                    row_h,
                );
                c.fill_rrect(rr, 15.0, rgba(148, 163, 184, 12));
                let badge = Rect::new(rr.x + 10.0, rr.y + 9.0, 32.0, 32.0);
                c.fill_rrect(badge, 10.0, turq_soft());
                let ch = dm
                    .domain
                    .chars()
                    .next()
                    .unwrap_or('W')
                    .to_ascii_uppercase()
                    .to_string();
                c.draw_text_centered(
                    &mut self.fonts,
                    &ch,
                    badge.x + 16.0,
                    badge.y + 7.5,
                    14.0,
                    true,
                    turq_bright(),
                );

                let tx = badge.x + badge.w + 12.0;
                let dur = format_duration(dm.seconds);
                let dur_w = self.fonts.measure(&dur, 12.5, true) + 18.0;
                let name = self.fonts.truncate_to_width(
                    &dm.domain,
                    13.0,
                    true,
                    (rr.x + rr.w - tx - dur_w - 12.0).max(40.0),
                );
                c.draw_text(&mut self.fonts, &name, tx, rr.y + 9.0, 13.0, true, fg());
                c.draw_text_right(
                    &mut self.fonts,
                    &dur,
                    rr.x + rr.w - 12.0,
                    rr.y + 9.0,
                    12.5,
                    true,
                    turq_bright(),
                );

                let bar_w = (rr.x + rr.w - tx - 14.0).max(40.0);
                let track = Rect::new(tx, rr.y + 33.0, bar_w, 6.0);
                c.fill_rrect(track, 3.0, rgba(148, 163, 184, 24));
                let fill_w = ((dm.seconds / max_s) as f32 * bar_w * ease).max(6.0);
                c.fill_rrect_hgrad(
                    Rect::new(track.x, track.y, fill_w, track.h),
                    3.0,
                    turq(),
                    cyan(),
                );
            }
        }

        let right = Rect::new(stage.x + left_w + gap, stage.y, right_w, stage.h);
        c.draw_card(right, 24.0, false);
        self.draw_card_header(
            c,
            right,
            "页面",
            &format!("{} 页", data.web.pages.len()),
            false,
            0,
        );
        let p_area = Rect::new(
            right.x + 14.0,
            right.y + 50.0,
            right.w - 28.0,
            right.h - 62.0,
        );
        if data.web.pages.is_empty() {
            self.draw_empty(c, p_area, "暂无页面记录");
        } else {
            let row_h = 52.0_f32;
            let max_vis = (p_area.h / (row_h + 7.0)).floor() as usize;
            for (i, p) in data.web.pages.iter().take(max_vis).enumerate() {
                let rr = Rect::new(
                    p_area.x,
                    p_area.y + i as f32 * (row_h + 7.0),
                    p_area.w,
                    row_h,
                );
                c.fill_rrect(rr, 14.0, rgba(148, 163, 184, 12));
                let dur = format_duration(p.seconds);
                let dur_w = self.fonts.measure(&dur, 12.5, true) + 18.0;
                let max_w = (rr.w - dur_w - 24.0).max(60.0);
                let title = self.fonts.truncate_to_width(&p.title, 13.0, true, max_w);
                let meta = self.fonts.truncate_to_width(
                    &format!("{} · {}", p.domain, p.url),
                    11.5,
                    false,
                    max_w,
                );
                c.draw_text(
                    &mut self.fonts,
                    &title,
                    rr.x + 12.0,
                    rr.y + 8.0,
                    13.0,
                    true,
                    fg(),
                );
                c.draw_text(
                    &mut self.fonts,
                    &meta,
                    rr.x + 12.0,
                    rr.y + 29.0,
                    11.5,
                    false,
                    fg_3(),
                );
                c.draw_text_right(
                    &mut self.fonts,
                    &dur,
                    rr.x + rr.w - 12.0,
                    rr.y + 16.0,
                    12.5,
                    true,
                    turq_bright(),
                );
            }
        }
    }

    fn draw_tokens_view(&mut self, c: &mut Canvas, stage: Rect) {
        let Some(data) = self.data.clone() else {
            self.draw_empty(c, stage, "加载中...");
            return;
        };
        let tok = &data.tokens;
        let gap = 14.0;
        let ease = self.ease_out();

        // 4 Token KPI cards
        let kpi_h = 80.0;
        let kpi_w = (stage.w - gap * 3.0) / 4.0;
        let cards = [
            (
                format_tokens(tok.total_tokens),
                format!("{} req", tok.requests),
                turq_bright(),
                rgba(45, 212, 191, 38),
            ),
            (
                format_tokens(tok.input_tokens),
                "Input".into(),
                cyan(),
                rgba(56, 189, 248, 38),
            ),
            (
                format_tokens(tok.output_tokens),
                "Output".into(),
                indigo(),
                rgba(129, 140, 248, 38),
            ),
            (
                format_tokens(tok.cache_read_tokens + tok.cache_write_tokens),
                tok.source.clone(),
                emerald(),
                rgba(52, 211, 153, 38),
            ),
        ];
        for (i, (val, sub, fg_c, bg_c)) in cards.into_iter().enumerate() {
            let r = Rect::new(stage.x + i as f32 * (kpi_w + gap), stage.y, kpi_w, kpi_h);
            c.draw_card(r, 22.0, false);
            let ico = Rect::new(r.x + 14.0, r.y + 18.0, 44.0, 44.0);
            c.fill_rrect(ico, 14.0, bg_c);
            c.draw_icon_spark(ico.x + 22.0, ico.y + 22.0, 9.0, fg_c);
            c.draw_text(
                &mut self.fonts,
                &val,
                ico.x + 56.0,
                r.y + 16.0,
                21.0,
                true,
                fg(),
            );
            c.draw_text(
                &mut self.fonts,
                &sub,
                ico.x + 56.0,
                r.y + 46.0,
                12.0,
                false,
                fg_2(),
            );
        }

        // Row 2: 24h Token chart + 7d Token trend
        let row2_y = stage.y + kpi_h + gap;
        let row2_h = 200.0;
        let left_w = (stage.w - gap) * 0.60;
        let right_w = stage.w - gap - left_w;

        let h_card = Rect::new(stage.x, row2_y, left_w, row2_h);
        c.draw_card(h_card, 24.0, false);
        let hourly_f64: [f64; 24] = tok.hourly_tokens.map(|v| v as f64);
        let now_hr = if data.date == Local::now().date_naive() {
            Some(Local::now().hour() as usize)
        } else {
            None
        };
        let (p_hr, p_val) = hourly_f64
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(h, &v)| (h, v))
            .unwrap_or((0, 0.0));
        let p_chip = if p_val > 0.0 {
            format!("{p_hr:02}:00 · {}", format_tokens(p_val as u64))
        } else {
            "—".into()
        };
        self.draw_card_header(c, h_card, "24h", &p_chip, true, 0);
        self.draw_hourly_bars(
            c,
            Rect::new(
                h_card.x + 16.0,
                h_card.y + 46.0,
                h_card.w - 32.0,
                h_card.h - 58.0,
            ),
            &hourly_f64,
            now_hr,
            ease,
            true,
        );

        let w_card = Rect::new(stage.x + left_w + gap, row2_y, right_w, row2_h);
        c.draw_card(w_card, 24.0, false);
        let w_sum: u64 = tok.recent_days.iter().map(|d| d.total_tokens).sum();
        self.draw_card_header(c, w_card, "7d", &format_tokens(w_sum), true, 3);
        let trend_pts: Vec<(NaiveDate, f64)> = tok
            .recent_days
            .iter()
            .filter_map(|d| {
                NaiveDate::parse_from_str(&d.date, "%Y-%m-%d")
                    .ok()
                    .map(|nd| (nd, d.total_tokens as f64))
            })
            .collect();
        self.draw_trend_chart(
            c,
            Rect::new(
                w_card.x + 16.0,
                w_card.y + 50.0,
                w_card.w - 32.0,
                w_card.h - 66.0,
            ),
            &trend_pts,
            data.date,
            ease,
            true,
        );

        // Row 3: Models + Agents
        let row3_y = row2_y + row2_h + gap;
        let row3_h = (stage.y + stage.h - row3_y).max(180.0);
        let m_w = (stage.w - gap) * 0.62;
        let a_w = stage.w - gap - m_w;

        let m_card = Rect::new(stage.x, row3_y, m_w, row3_h);
        c.draw_card(m_card, 24.0, false);
        self.draw_card_header(
            c,
            m_card,
            "模型",
            &format!("{} 个", tok.models.len()),
            false,
            2,
        );
        let m_area = Rect::new(
            m_card.x + 14.0,
            m_card.y + 48.0,
            m_card.w - 28.0,
            m_card.h - 58.0,
        );
        let m_vis = (m_area.h / 54.0).floor() as usize;
        for (i, m) in tok.models.iter().take(m_vis).enumerate() {
            let rr = Rect::new(m_area.x, m_area.y + i as f32 * 54.0, m_area.w, 48.0);
            c.fill_rrect(rr, 14.0, rgba(148, 163, 184, 12));
            let val = format_tokens(m.total_tokens);
            let sub = format!(
                "{} · {} req · in {} / out {}",
                m.provider,
                m.requests,
                format_tokens(m.input_tokens),
                format_tokens(m.output_tokens)
            );
            c.draw_text(
                &mut self.fonts,
                &m.model,
                rr.x + 12.0,
                rr.y + 7.0,
                13.0,
                true,
                fg(),
            );
            c.draw_text(
                &mut self.fonts,
                &sub,
                rr.x + 12.0,
                rr.y + 26.0,
                11.5,
                false,
                fg_3(),
            );
            c.draw_text_right(
                &mut self.fonts,
                &val,
                rr.x + rr.w - 12.0,
                rr.y + 15.0,
                13.5,
                true,
                turq_bright(),
            );
        }

        let a_card = Rect::new(stage.x + m_w + gap, row3_y, a_w, row3_h);
        c.draw_card(a_card, 24.0, false);
        self.draw_card_header(
            c,
            a_card,
            "客户端",
            &format!("{} 个", tok.agents.len()),
            false,
            1,
        );
        let a_area = Rect::new(
            a_card.x + 14.0,
            a_card.y + 48.0,
            a_card.w - 28.0,
            a_card.h - 58.0,
        );
        let a_vis = (a_area.h / 50.0).floor() as usize;
        for (i, a) in tok.agents.iter().take(a_vis).enumerate() {
            let rr = Rect::new(a_area.x, a_area.y + i as f32 * 50.0, a_area.w, 44.0);
            c.fill_rrect(rr, 14.0, rgba(148, 163, 184, 12));
            c.draw_text(
                &mut self.fonts,
                &a.agent,
                rr.x + 12.0,
                rr.y + 13.0,
                13.0,
                true,
                fg(),
            );
            c.draw_text_right(
                &mut self.fonts,
                &format!("{} · {} req", format_tokens(a.total_tokens), a.requests),
                rr.x + rr.w - 12.0,
                rr.y + 13.0,
                12.5,
                true,
                cyan(),
            );
        }
    }

    fn draw_timeline_view(&mut self, c: &mut Canvas, stage: Rect) {
        let Some(data) = self.data.clone() else {
            self.draw_empty(c, stage, "加载中...");
            return;
        };
        c.draw_card(stage, 24.0, false);
        self.draw_card_header(
            c,
            stage,
            "轨迹",
            &format!("{} 段", data.timeline.len()),
            true,
            0,
        );
        let area = Rect::new(
            stage.x + 16.0,
            stage.y + 50.0,
            stage.w - 32.0,
            stage.h - 62.0,
        );
        if data.timeline.is_empty() {
            self.draw_empty(c, area, "当日暂无轨迹");
            return;
        }
        let row_h = 54.0_f32;
        let max_vis = (area.h / (row_h + 7.0)).floor() as usize;
        let skip = (self.scroll_y / (row_h + 7.0)).floor() as usize;
        for (i, b) in data
            .timeline
            .iter()
            .rev()
            .skip(skip)
            .take(max_vis)
            .enumerate()
        {
            let rr = Rect::new(area.x, area.y + i as f32 * (row_h + 7.0), area.w, row_h);
            c.fill_rrect(rr, 15.0, rgba(148, 163, 184, 12));
            let t_str = format!(
                "{}–{}",
                fmt_epoch_clock(b.start_epoch),
                fmt_epoch_clock(b.end_epoch)
            );
            c.draw_text(
                &mut self.fonts,
                &t_str,
                rr.x + 12.0,
                rr.y + 19.0,
                12.0,
                true,
                fg_2(),
            );

            let ix = rr.x + 102.0;
            let ico_px = (30.0 * c.scale).round().max(16.0) as u32;
            if let Some(pm) = self.icons.get_pixmap(&b.app, ico_px) {
                c.draw_pixmap(pm, ix, rr.y + 12.0);
            } else {
                c.fill_rrect(Rect::new(ix, rr.y + 12.0, 30.0, 30.0), 9.0, turq_soft());
            }
            let name = self.icons.resolver().resolve_meta(&b.app).display_name;
            let dur = format_duration(b.seconds);
            let dur_w = self.fonts.measure(&dur, 12.5, true) + 20.0;
            let tx = ix + 42.0;
            let max_w = (rr.x + rr.w - tx - dur_w - 14.0).max(80.0);
            let title_clip = self.fonts.truncate_to_width(
                if b.title.is_empty() { &b.app } else { &b.title },
                11.5,
                false,
                max_w,
            );
            c.draw_text(&mut self.fonts, &name, tx, rr.y + 9.0, 13.0, true, fg());
            c.draw_text(
                &mut self.fonts,
                &title_clip,
                tx,
                rr.y + 29.0,
                11.5,
                false,
                fg_3(),
            );
            c.draw_text_right(
                &mut self.fonts,
                &dur,
                rr.x + rr.w - 14.0,
                rr.y + 18.0,
                12.5,
                true,
                turq_bright(),
            );
        }
    }

    fn draw_manage_view(&mut self, c: &mut Canvas, stage: Rect) {
        let Some(data) = self.data.clone() else {
            self.draw_empty(c, stage, "加载中...");
            return;
        };
        let gap = 14.0_f32;

        // Top strip: ActivityWatch Server + Watcher Plugins Heartbeats + Focus Depth Metrics
        let top_h = 216.0_f32;
        let left_top_w = (stage.w - gap) * 0.60;
        let right_top_w = stage.w - gap - left_top_w;

        let aw_card = Rect::new(stage.x, stage.y, left_top_w, top_h);
        c.draw_card(aw_card, 24.0, false);
        let aw_chip = if data.aw.server_online {
            format!(
                "在线 · {}",
                data.aw.server_version.as_deref().unwrap_or("aw-server")
            )
        } else {
            "离线".to_owned()
        };
        self.draw_card_header(
            c,
            aw_card,
            "ActivityWatch 心跳与插件",
            &aw_chip,
            data.aw.server_online,
            0,
        );

        let w_area = Rect::new(
            aw_card.x + 14.0,
            aw_card.y + 48.0,
            aw_card.w - 28.0,
            aw_card.h - 58.0,
        );
        if data.aw.watchers.is_empty() {
            let msg = data
                .aw
                .error
                .as_deref()
                .unwrap_or("未检测到 ActivityWatch watcher 插件");
            self.draw_empty(c, w_area, msg);
        } else {
            let row_h = 44.0_f32;
            let max_vis = (w_area.h / (row_h + 6.0)).floor() as usize;
            for (i, w) in data.aw.watchers.iter().take(max_vis).enumerate() {
                let rr = Rect::new(
                    w_area.x,
                    w_area.y + i as f32 * (row_h + 6.0),
                    w_area.w,
                    row_h,
                );
                c.fill_rrect(rr, 14.0, rgba(148, 168, 190, 12));
                let dot_c = match w.state.as_str() {
                    "online" => emerald(),
                    "stale" => amber(),
                    "idle" => cyan(),
                    _ => rose(),
                };
                c.fill_circle(rr.x + 16.0, rr.y + 22.0, 4.5, dot_c);
                let age_txt = match w.age_seconds {
                    Some(a) if a < 60 => format!("{a}s 前"),
                    Some(a) if a < 3600 => format!("{}m 前", a / 60),
                    Some(a) => format!("{}h 前", a / 3600),
                    None => "无心跳".to_owned(),
                };
                let state_txt = format!("{} · {}", w.state, age_txt);
                let sw = self.fonts.measure(&state_txt, 12.0, true) + 20.0;
                let max_tw = (rr.w - sw - 38.0).max(60.0);
                let name_clip = self.fonts.truncate_to_width(&w.id, 12.5, true, max_tw);
                let sub_clip = self.fonts.truncate_to_width(
                    &format!("{} · {} ({})", w.client, w.kind, w.hostname),
                    11.0,
                    false,
                    max_tw,
                );
                c.draw_text(
                    &mut self.fonts,
                    &name_clip,
                    rr.x + 28.0,
                    rr.y + 6.0,
                    12.5,
                    true,
                    fg(),
                );
                c.draw_text(
                    &mut self.fonts,
                    &sub_clip,
                    rr.x + 28.0,
                    rr.y + 24.0,
                    11.0,
                    false,
                    fg_3(),
                );
                c.draw_text_right(
                    &mut self.fonts,
                    &state_txt,
                    rr.x + rr.w - 12.0,
                    rr.y + 14.0,
                    12.0,
                    true,
                    dot_c,
                );
            }
        }

        // Right top: Deep AW Metrics (focus streak, switches, web audible & max tabs)
        let deep_card = Rect::new(stage.x + left_top_w + gap, stage.y, right_top_w, top_h);
        c.draw_card(deep_card, 24.0, false);
        self.draw_card_header(
            c,
            deep_card,
            "深度指标",
            &format!("{} 会话", data.focus.sessions),
            false,
            3,
        );
        let metrics = [
            (
                "最长连续专注",
                format_duration(data.focus.longest_streak_seconds),
                turq_bright(),
            ),
            (
                "窗口切换次数",
                format!("{} 次", data.focus.switch_count),
                cyan(),
            ),
            (
                "网页音视频时长",
                format_duration(data.web.audible_seconds),
                indigo(),
            ),
            (
                "峰值标签页数",
                format!("{} 页", data.web.max_tabs),
                emerald(),
            ),
        ];
        for (i, (k, v, col)) in metrics.into_iter().enumerate() {
            let rr = Rect::new(
                deep_card.x + 14.0,
                deep_card.y + 48.0 + i as f32 * 38.0,
                deep_card.w - 28.0,
                32.0,
            );
            c.fill_rrect(rr, 11.0, rgba(148, 168, 190, 12));
            c.draw_text(
                &mut self.fonts,
                k,
                rr.x + 12.0,
                rr.y + 8.5,
                12.0,
                false,
                fg_2(),
            );
            c.draw_text_right(
                &mut self.fonts,
                &v,
                rr.x + rr.w - 12.0,
                rr.y + 8.5,
                12.5,
                true,
                col,
            );
        }

        // Bottom half: Custom Category Manager (Left: groups, Right: apps with checkboxes + Recommend button)
        let bot_y = stage.y + top_h + gap;
        let bot_h = (stage.y + stage.h - bot_y).max(200.0);
        let grp_w = (stage.w - gap) * 0.30;
        let app_w = stage.w - gap - grp_w;

        let grp_card = Rect::new(stage.x, bot_y, grp_w, bot_h);
        c.draw_card(grp_card, 24.0, false);
        self.draw_card_header(
            c,
            grp_card,
            "分组",
            &format!("{} 组", self.cat_config.groups.len()),
            false,
            2,
        );
        let groups = self.cat_config.groups.clone();
        for (i, g) in groups.iter().enumerate() {
            let rr = Rect::new(
                grp_card.x + 14.0,
                grp_card.y + 48.0 + i as f32 * 44.0,
                grp_card.w - 28.0,
                38.0,
            );
            if rr.y + rr.h > grp_card.y + grp_card.h - 10.0 {
                break;
            }
            let sel = self.selected_group == *g;
            let hov = rr.contains(self.pointer_x, self.pointer_y);
            c.fill_rrect(
                rr,
                13.0,
                if sel {
                    turq_soft()
                } else if hov {
                    surface_hover()
                } else {
                    rgba(148, 168, 190, 12)
                },
            );
            if sel {
                c.stroke_rrect(rr, 13.0, 1.0, border_hi());
            }
            c.fill_circle(rr.x + 16.0, rr.y + 19.0, 4.5, cat_color(i));
            let cnt = data
                .apps
                .iter()
                .filter(|a| {
                    self.cat_config
                        .is_in_group(&a.app, g, self.icons.resolver())
                })
                .count();
            c.draw_text(
                &mut self.fonts,
                g,
                rr.x + 28.0,
                rr.y + 11.0,
                13.0,
                sel,
                fg(),
            );
            c.draw_text_right(
                &mut self.fonts,
                &format!("{cnt}"),
                rr.x + rr.w - 12.0,
                rr.y + 11.0,
                12.0,
                true,
                fg_2(),
            );
            self.hits.push(HitBox {
                rect: rr,
                action: HitAction::SelectGroup(g.clone()),
            });
        }

        let chk_card = Rect::new(stage.x + grp_w + gap, bot_y, app_w, bot_h);
        c.draw_card(chk_card, 24.0, false);
        let hdr = format!("勾选归入「{}」", self.selected_group);
        self.draw_card_header(c, chk_card, &hdr, "", false, 1);

        let rec_label = "一键推荐";
        let rec_w = self.fonts.measure(rec_label, 12.0, true) + 24.0;
        let rec_btn = Rect::new(
            chk_card.x + chk_card.w - rec_w - 16.0,
            chk_card.y + 12.0,
            rec_w,
            26.0,
        );
        let rec_hov = rec_btn.contains(self.pointer_x, self.pointer_y);
        c.fill_rrect(rec_btn, 13.0, if rec_hov { turq() } else { turq_soft() });
        c.stroke_rrect(rec_btn, 13.0, 1.0, border_hi());
        c.draw_text_centered(
            &mut self.fonts,
            rec_label,
            rec_btn.x + rec_btn.w * 0.5,
            rec_btn.y + 5.5,
            12.0,
            true,
            if rec_hov {
                canvas::bg_base()
            } else {
                turq_bright()
            },
        );
        self.hits.push(HitBox {
            rect: rec_btn,
            action: HitAction::RecommendCategories,
        });

        let list_r = Rect::new(
            chk_card.x + 14.0,
            chk_card.y + 48.0,
            chk_card.w - 28.0,
            chk_card.h - 58.0,
        );
        let row_h = 44.0_f32;
        let max_vis = (list_r.h / (row_h + 6.0)).floor() as usize;
        let sel_group = self.selected_group.clone();
        for (i, a) in data.apps.iter().take(max_vis).enumerate() {
            let rr = Rect::new(
                list_r.x,
                list_r.y + i as f32 * (row_h + 6.0),
                list_r.w,
                row_h,
            );
            let checked = self
                .cat_config
                .is_in_group(&a.app, &sel_group, self.icons.resolver());
            let hov = rr.contains(self.pointer_x, self.pointer_y);
            c.fill_rrect(
                rr,
                14.0,
                if checked {
                    turq_soft()
                } else if hov {
                    surface_hover()
                } else {
                    rgba(148, 168, 190, 12)
                },
            );
            let cb = Rect::new(rr.x + 12.0, rr.y + 12.0, 20.0, 20.0);
            c.draw_checkbox(cb, checked, turq());
            let ico_px = (24.0 * c.scale).round().max(16.0) as u32;
            if let Some(pm) = self.icons.get_pixmap(&a.app, ico_px) {
                c.draw_pixmap(pm, rr.x + 42.0, rr.y + 10.0);
            }
            let cur_cat = self.cat_config.category_for(&a.app, self.icons.resolver());
            let rec_cat = self.icons.resolver().resolve_meta(&a.app).category;
            let right_tag = if cur_cat == rec_cat {
                format!("推荐: {rec_cat}")
            } else {
                format!("当前: {cur_cat} (推荐 {rec_cat})")
            };
            c.draw_text(
                &mut self.fonts,
                &a.display_name,
                rr.x + 74.0,
                rr.y + 13.0,
                13.0,
                true,
                fg(),
            );
            c.draw_text_right(
                &mut self.fonts,
                &right_tag,
                rr.x + rr.w - 14.0,
                rr.y + 13.5,
                11.5,
                false,
                fg_2(),
            );
            self.hits.push(HitBox {
                rect: rr,
                action: HitAction::ToggleAppGroup {
                    app: a.app.clone(),
                    group: sel_group.clone(),
                },
            });
        }
    }

    fn draw_card_header(
        &mut self,
        c: &mut Canvas,
        card: Rect,
        label: &str,
        chip: &str,
        accent_chip: bool,
        icon_kind: u8,
    ) {
        let cy = card.y + 24.0;
        let ix = card.x + 22.0;
        match icon_kind {
            0 => c.draw_icon_clock(ix, cy, 7.2, turq()),
            1 => c.draw_icon_globe(ix, cy, 7.2, turq()),
            2 => c.draw_icon_bars(ix, cy, 13.0, turq()),
            _ => c.draw_icon_spark(ix, cy, 7.5, turq()),
        }
        c.draw_text(
            &mut self.fonts,
            label,
            ix + 15.0,
            cy - 8.5,
            13.5,
            true,
            fg(),
        );

        let cw = self.fonts.measure(chip, 11.5, true) + 20.0;
        let cr = Rect::new(card.x + card.w - cw - 16.0, cy - 12.0, cw, 24.0);
        c.fill_rrect(
            cr,
            12.0,
            if accent_chip {
                turq_soft()
            } else {
                rgba(148, 163, 184, 18)
            },
        );
        c.stroke_rrect(
            cr,
            12.0,
            1.0,
            if accent_chip { border_hi() } else { border() },
        );
        c.draw_text_centered(
            &mut self.fonts,
            chip,
            cr.x + cr.w * 0.5,
            cr.y + 4.5,
            11.5,
            true,
            if accent_chip { turq_bright() } else { fg_2() },
        );
    }

    fn draw_hourly_bars(
        &mut self,
        c: &mut Canvas,
        area: Rect,
        values: &[f64; 24],
        active_hour: Option<usize>,
        ease: f32,
        is_tokens: bool,
    ) {
        let max_v = values.iter().copied().fold(1.0_f64, f64::max);
        let chart_h = (area.h - 22.0).max(40.0);
        let base_y = area.y + chart_h;
        let slot = area.w / 24.0;
        let bar_w = (slot * 0.56).clamp(8.0, 16.0);

        for i in 0..3 {
            let gy = area.y + chart_h * (i as f32 / 2.0);
            c.stroke_line(
                area.x,
                gy,
                area.x + area.w,
                gy,
                1.0,
                rgba(148, 163, 184, 16),
            );
        }

        for (hr, &v) in values.iter().enumerate() {
            let cx = area.x + slot * hr as f32 + slot * 0.5;
            let x = cx - bar_w * 0.5;
            let ratio = (v / max_v).clamp(0.0, 1.0) as f32;
            let bh = if v > 0.0 {
                (ratio * chart_h * ease).max(6.0)
            } else {
                4.0
            };
            let y = base_y - bh;
            let br = Rect::new(x, y, bar_w, bh);
            let is_now = active_hour == Some(hr);
            let hov = Rect::new(x - 3.0, area.y, bar_w + 6.0, chart_h)
                .contains(self.pointer_x, self.pointer_y);

            if v <= 0.0 {
                c.fill_rrect(br, bar_w * 0.5, rgba(148, 163, 184, 24));
            } else if is_now || hov {
                c.fill_rrect_vgrad(
                    br,
                    bar_w * 0.5,
                    rgb_bright(is_tokens),
                    if is_tokens { cyan() } else { turq() },
                );
            } else if is_tokens {
                c.fill_rrect_vgrad(br, bar_w * 0.5, cyan(), rgba(13, 148, 136, 185));
            } else {
                c.fill_rrect_vgrad(br, bar_w * 0.5, turq_bright(), turq_deep());
            }

            if v > 0.0 {
                let tip_txt = if is_tokens {
                    format!("{hr:02}:00 · {}", format_tokens(v as u64))
                } else {
                    format!("{hr:02}:00 · {}", format_duration(v))
                };
                self.tips.push(HoverTip {
                    rect: Rect::new(x - 3.0, area.y, bar_w + 6.0, chart_h),
                    text: tip_txt,
                });
            }

            if hr % 3 == 0 {
                c.draw_text_centered(
                    &mut self.fonts,
                    &format!("{hr:02}"),
                    cx,
                    base_y + 6.0,
                    10.5,
                    is_now,
                    if is_now { turq_bright() } else { fg_3() },
                );
            }
        }
    }

    fn draw_category_donut(&mut self, c: &mut Canvas, card: Rect, data: &DashboardData, ease: f32) {
        let cx = card.x + 86.0;
        let cy = card.y + card.h * 0.5 + 14.0;
        let radius = 54.0_f32;
        c.stroke_circle(cx, cy, radius, 14.0, rgba(148, 163, 184, 24));

        let total: f32 = data.categories.iter().map(|x| x.seconds).sum();
        if total > 0.0 {
            let mut angle = -std::f32::consts::FRAC_PI_2;
            let gap = if data.categories.len() > 1 { 0.08 } else { 0.0 };
            for (i, cat) in data.categories.iter().take(6).enumerate() {
                let sweep = ((cat.seconds / total) * std::f32::consts::TAU * ease - gap).max(0.02);
                c.stroke_arc(cx, cy, radius, angle, sweep, 14.0, cat_color(i));
                angle += (cat.seconds / total) * std::f32::consts::TAU * ease;
            }
        }

        let obs = data.snapshot.active_seconds + data.snapshot.idle_seconds;
        let pct = if obs > 0.0 {
            ((data.snapshot.active_seconds / obs) * 100.0).round() as u32
        } else {
            0
        };
        c.draw_text_centered(
            &mut self.fonts,
            &format!("{pct}%"),
            cx,
            cy - 13.0,
            19.0,
            true,
            fg(),
        );
        c.draw_text_centered(&mut self.fonts, "专注", cx, cy + 9.0, 11.0, false, fg_3());

        // Legend on the right
        let lx = cx + radius + 24.0;
        let max_lw = (card.x + card.w - lx - 16.0).max(60.0);
        for (i, cat) in data.categories.iter().take(5).enumerate() {
            let ly = card.y + 58.0 + i as f32 * 28.0;
            c.fill_circle(lx + 4.0, ly + 7.0, 4.5, cat_color(i));
            c.draw_text(
                &mut self.fonts,
                &cat.category,
                lx + 16.0,
                ly,
                12.5,
                false,
                fg_2(),
            );
            if max_lw > 75.0 {
                c.draw_text_right(
                    &mut self.fonts,
                    &format_duration(cat.seconds as f64),
                    card.x + card.w - 16.0,
                    ly,
                    12.5,
                    true,
                    fg(),
                );
            }
        }
    }

    fn draw_app_rows(
        &mut self,
        c: &mut Canvas,
        area: Rect,
        apps: &[EnrichedApp],
        total_sec: f64,
        ease: f32,
        jump_to_apps: bool,
    ) {
        if apps.is_empty() {
            self.draw_empty(c, area, "暂无应用记录");
            return;
        }
        let max_s = apps.iter().map(|a| a.seconds).fold(1.0_f64, f64::max);
        let row_h = 46.0_f32;
        let gap = 7.0_f32;
        let max_vis = (area.h / (row_h + gap)).floor() as usize;

        for (i, a) in apps.iter().take(max_vis).enumerate() {
            let rr = Rect::new(area.x, area.y + i as f32 * (row_h + gap), area.w, row_h);
            let selected = !jump_to_apps && self.selected_app.as_deref() == Some(&a.app);
            let hov = rr.contains(self.pointer_x, self.pointer_y);

            let bg = if selected {
                turq_soft()
            } else if hov {
                surface_hover()
            } else {
                rgba(148, 163, 184, 12)
            };
            c.fill_rrect(rr, 15.0, bg);
            if selected {
                c.stroke_rrect(rr, 15.0, 1.0, border_hi());
            }

            let ico_box = Rect::new(rr.x + 8.0, rr.y + 6.0, 34.0, 34.0);
            c.fill_rrect(ico_box, 10.0, rgba(255, 255, 255, 14));
            let ico_px = (24.0 * c.scale).round().max(16.0) as u32;
            if let Some(pm) = self.icons.get_pixmap(&a.app, ico_px) {
                c.draw_pixmap(pm, ico_box.x + 5.0, ico_box.y + 5.0);
            } else {
                let ch = a
                    .display_name
                    .chars()
                    .next()
                    .unwrap_or('?')
                    .to_ascii_uppercase()
                    .to_string();
                c.draw_text_centered(
                    &mut self.fonts,
                    &ch,
                    ico_box.x + 17.0,
                    ico_box.y + 8.0,
                    14.0,
                    true,
                    turq_bright(),
                );
            }

            let tx = ico_box.x + ico_box.w + 11.0;
            let dur = format_duration(a.seconds);
            let pct = if total_sec > 0.0 {
                ((a.seconds / total_sec) * 100.0).round() as u32
            } else {
                0
            };
            let right_txt = format!("{dur}  {pct}%");
            let rw = self.fonts.measure(&right_txt, 12.0, true) + 16.0;
            let name_w = (rr.x + rr.w - tx - rw - 12.0).max(40.0);
            let name = self
                .fonts
                .truncate_to_width(&a.display_name, 13.0, true, name_w);
            c.draw_text(&mut self.fonts, &name, tx, rr.y + 6.0, 13.0, true, fg());
            c.draw_text_right(
                &mut self.fonts,
                &dur,
                rr.x + rr.w - 12.0,
                rr.y + 6.0,
                12.5,
                true,
                fg(),
            );

            let bar_w = (rr.x + rr.w - tx - 14.0).max(40.0);
            let track = Rect::new(tx, rr.y + 30.0, bar_w, 6.0);
            c.fill_rrect(track, 3.0, rgba(148, 163, 184, 24));
            let fill_w = ((a.seconds / max_s) as f32 * bar_w * ease).max(6.0);
            c.fill_rrect_hgrad(
                Rect::new(track.x, track.y, fill_w, track.h),
                3.0,
                turq(),
                cyan(),
            );

            self.hits.push(HitBox {
                rect: rr,
                action: if jump_to_apps {
                    HitAction::JumpApp(a.app.clone())
                } else {
                    HitAction::SelectApp(a.app.clone())
                },
            });
        }
    }

    fn draw_trend_chart(
        &mut self,
        c: &mut Canvas,
        area: Rect,
        days: &[(NaiveDate, f64)],
        selected: NaiveDate,
        ease: f32,
        is_tokens: bool,
    ) {
        if days.is_empty() {
            self.draw_empty(c, area, "暂无 7 日数据");
            return;
        }
        let max_v = days.iter().map(|(_, v)| *v).fold(1.0_f64, f64::max);
        let chart_h = (area.h - 24.0).max(40.0);
        let base_y = area.y + chart_h;
        let slot = area.w / days.len() as f32;
        let bar_w = (slot * 0.44).clamp(12.0, 26.0);

        let mut line_pts = Vec::with_capacity(days.len());
        for (i, &(d, v)) in days.iter().enumerate() {
            let cx = area.x + slot * i as f32 + slot * 0.5;
            let ratio = (v / max_v).clamp(0.0, 1.0) as f32;
            let bh = if v > 0.0 {
                (ratio * chart_h * ease).max(8.0)
            } else {
                4.0
            };
            let y = base_y - bh;
            line_pts.push((cx, y));
            let br = Rect::new(cx - bar_w * 0.5, y, bar_w, bh);
            let is_sel = d == selected;
            let hit_r = Rect::new(cx - slot * 0.45, area.y, slot * 0.9, area.h);
            let hov = hit_r.contains(self.pointer_x, self.pointer_y);

            if v <= 0.0 {
                c.fill_rrect(br, bar_w * 0.5, rgba(148, 163, 184, 24));
            } else if is_sel || hov {
                c.fill_rrect_vgrad(
                    br,
                    bar_w * 0.5,
                    rgb_bright(is_tokens),
                    if is_tokens { cyan() } else { turq() },
                );
            } else if is_tokens {
                c.fill_rrect_vgrad(br, bar_w * 0.5, cyan(), rgba(13, 148, 136, 150));
            } else {
                c.fill_rrect_vgrad(br, bar_w * 0.5, turq_bright(), rgba(13, 148, 136, 150));
            }

            let label = d.format("%m-%d").to_string();
            c.draw_text_centered(
                &mut self.fonts,
                &label,
                cx,
                base_y + 7.0,
                11.0,
                is_sel,
                if is_sel { turq_bright() } else { fg_3() },
            );

            let tip_txt = if is_tokens {
                format!("{label} · {}", format_tokens(v as u64))
            } else {
                format!("{label} · {}", format_duration(v))
            };
            self.tips.push(HoverTip {
                rect: hit_r,
                text: tip_txt,
            });
            self.hits.push(HitBox {
                rect: hit_r,
                action: HitAction::PickDate(d),
            });
        }
        c.draw_polyline(&line_pts, 1.8, rgba(94, 234, 212, 120));
    }

    fn draw_empty(&mut self, c: &mut Canvas, area: Rect, msg: &str) {
        c.draw_text_centered(
            &mut self.fonts,
            msg,
            area.x + area.w * 0.5,
            area.y + area.h * 0.5 - 8.0,
            13.5,
            false,
            fg_3(),
        );
    }
}

fn rgb_bright(is_tokens: bool) -> tiny_skia::Color {
    if is_tokens {
        canvas::rgb(165, 243, 252)
    } else {
        canvas::rgb(204, 251, 241)
    }
}

fn fmt_epoch_clock(epoch: f64) -> String {
    use chrono::{DateTime, Utc};
    let secs = epoch.floor() as i64;
    DateTime::<Utc>::from_timestamp(secs, 0)
        .map(|dt| dt.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_else(|| "--:--".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        AppUsage, TokenAgentUsage, TokenDayUsage, TokenModelUsage, WebDomainUsage, WebPageUsage,
    };

    fn sample_data(date: NaiveDate) -> DashboardData {
        let mut timeline = [0.0; 24];
        timeline[9] = 1800.0;
        timeline[10] = 2700.0;
        timeline[14] = 3200.0;
        let mut hourly_tokens = [0u64; 24];
        hourly_tokens[10] = 420_000;
        hourly_tokens[14] = 890_000;

        let mut titles = HashMap::new();
        titles.insert(
            "so.stencil.tern".to_owned(),
            vec![TitleUsage {
                title: "tailctl — Rust GUI".to_owned(),
                seconds: 2400.0,
            }],
        );

        DashboardData {
            date,
            snapshot: Snapshot {
                date: date.to_string(),
                host: "apollo".to_owned(),
                active_seconds: 7700.0,
                idle_seconds: 1200.0,
                timeline,
                since: Some(1_765_000_000),
                apps: vec![
                    AppUsage {
                        app: "so.stencil.tern".to_owned(),
                        seconds: 4800.0,
                    },
                    AppUsage {
                        app: "zen".to_owned(),
                        seconds: 2900.0,
                    },
                ],
                current_app: Some("so.stencil.tern".to_owned()),
                current_title: Some("resume".to_owned()),
                status: "recording".to_owned(),
            },
            apps: vec![
                EnrichedApp {
                    app: "so.stencil.tern".to_owned(),
                    display_name: "Tern".to_owned(),
                    _category: "开发".to_owned(),
                    seconds: 4800.0,
                },
                EnrichedApp {
                    app: "zen".to_owned(),
                    display_name: "Zen Browser".to_owned(),
                    _category: "浏览".to_owned(),
                    seconds: 2900.0,
                },
            ],
            categories: vec![
                CategoryUsage {
                    category: "开发".to_owned(),
                    seconds: 4800.0,
                },
                CategoryUsage {
                    category: "浏览".to_owned(),
                    seconds: 2900.0,
                },
            ],
            week: (0..7)
                .rev()
                .filter_map(|ago| date.checked_sub_days(chrono::Days::new(ago)))
                .enumerate()
                .map(|(i, d)| DayUsage {
                    date: d,
                    seconds: (i as f64 + 1.0) * 1800.0,
                })
                .collect(),
            web: WebSummary {
                total_seconds: 1500.0,
                audible_seconds: 420.0,
                max_tabs: 14,
                domains: vec![WebDomainUsage {
                    domain: "github.com".to_owned(),
                    seconds: 1500.0,
                    visits: 12,
                }],
                pages: vec![WebPageUsage {
                    title: "Vitus213/TaiL".to_owned(),
                    url: "https://github.com/Vitus213/TaiL".to_owned(),
                    domain: "github.com".to_owned(),
                    seconds: 1500.0,
                    visits: 12,
                }],
                bucket: Some("aw-watcher-web-firefox".to_owned()),
            },
            tokens: TokenSummary {
                date: date.to_string(),
                source: "magpie@j1900".to_owned(),
                available: true,
                error: None,
                requests: 128,
                input_tokens: 1_200_000,
                output_tokens: 110_000,
                cache_read_tokens: 45_000,
                cache_write_tokens: 0,
                total_tokens: 1_355_000,
                hourly_tokens,
                models: vec![TokenModelUsage {
                    model: "gemini-4-neon".to_owned(),
                    provider: "gemini-2".to_owned(),
                    requests: 128,
                    input_tokens: 1_200_000,
                    output_tokens: 110_000,
                    cache_read_tokens: 45_000,
                    cache_write_tokens: 0,
                    total_tokens: 1_355_000,
                }],
                agents: vec![TokenAgentUsage {
                    agent: "omp".to_owned(),
                    requests: 128,
                    total_tokens: 1_355_000,
                }],
                recent_days: vec![TokenDayUsage {
                    date: date.to_string(),
                    requests: 128,
                    total_tokens: 1_355_000,
                }],
            },
            timeline: vec![TimelineBlock {
                start_epoch: 1_765_000_000.0,
                end_epoch: 1_765_001_200.0,
                seconds: 1200.0,
                app: "so.stencil.tern".to_owned(),
                title: "resume".to_owned(),
            }],
            focus: FocusStats {
                longest_streak_seconds: 2400.0,
                switch_count: 8,
                sessions: 3,
            },
            aw: AwHealth {
                server_online: true,
                server_version: Some("0.13.2".to_owned()),
                server_hostname: Some("apollo".to_owned()),
                error: None,
                watchers: vec![crate::model::WatcherHealth {
                    id: "aw-watcher-window_apollo".to_owned(),
                    client: "tailctl".to_owned(),
                    kind: "currentwindow".to_owned(),
                    hostname: "apollo".to_owned(),
                    age_seconds: Some(4),
                    state: "online".to_owned(),
                }],
            },
            titles,
            current_meta: Some(AppMeta {
                app_id: "so.stencil.tern".to_owned(),
                display_name: "Tern".to_owned(),
                category: "开发".to_owned(),
                has_icon: true,
            }),
        }
    }

    /// Counts pixels whose RGB differs from pure background inside a region.
    fn count_bright_text_pixels(canvas: &Canvas, rect: Rect) -> usize {
        let w = canvas.phys_width() as usize;
        let h = canvas.phys_height() as usize;
        let s = canvas.scale;
        let data = canvas.pixmap.data();
        let x0 = ((rect.x * s).max(0.0) as usize).min(w);
        let x1 = (((rect.x + rect.w) * s).max(0.0) as usize).min(w);
        let y0 = ((rect.y * s).max(0.0) as usize).min(h);
        let y1 = (((rect.y + rect.h) * s).max(0.0) as usize).min(h);
        let mut count = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (y * w + x) * 4;
                // Foreground text is bright (>160 in R/G/B)
                if data[i] > 160 && data[i + 1] > 160 && data[i + 2] > 160 {
                    count += 1;
                }
            }
        }
        count
    }

    #[test]
    fn font_engine_loads_and_renders_visible_ascii_and_cjk_glyphs() {
        let mut fonts = FontEngine::load_system();
        assert!(
            fonts.has_fonts(),
            "system must provide at least one verified TrueType/OTF font"
        );
        let mut c = Canvas::new(320, 80);
        c.pixmap.fill(canvas::bg_base());
        let w_ascii = fonts.measure("2h 08m · Tern", 18.0, true);
        let w_cjk = fonts.measure("今日活跃 专注", 18.0, false);
        assert!(
            w_ascii > 40.0,
            "ASCII text advance width too small: {w_ascii}"
        );
        assert!(w_cjk > 40.0, "CJK text advance width too small: {w_cjk}");

        c.draw_text(
            &mut fonts,
            "2h 08m · 今日活跃",
            12.0,
            20.0,
            18.0,
            true,
            fg(),
        );
        let ink = count_bright_text_pixels(&c, Rect::new(0.0, 0.0, 320.0, 80.0));
        assert!(
            ink > 200,
            "expected visible rendered text pixels (>200), got {ink}"
        );
    }

    #[test]
    fn all_five_dashboard_views_render_text_and_hit_targets() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        let (req_tx, _req_rx) = mpsc::channel();
        let (_resp_tx, resp_rx) = mpsc::channel();
        let mut app = GuiApp {
            view: View::Overview,
            date,
            selected_app: Some("so.stencil.tern".to_owned()),
            selected_group: "开发".to_owned(),
            cat_config: CategoryConfig::default(),
            data: Some(sample_data(date)),
            loading: false,
            error: None,
            scroll_y: 0.0,
            scroll_target: 0.0,
            pointer_x: -1.0,
            pointer_y: -1.0,
            anim_t: 1.0,
            spin_angle: 0.0,
            last_tick: Instant::now(),
            last_refresh: Instant::now(),
            hits: Vec::new(),
            tips: Vec::new(),
            fonts: FontEngine::load_system(),
            icons: IconCache::new(),
            req_tx,
            resp_rx,
        };

        let mut canvas = Canvas::new(1220, 800);
        for view in [
            View::Overview,
            View::Apps,
            View::Pages,
            View::Tokens,
            View::Timeline,
            View::Manage,
        ] {
            app.view = view;
            app.render(&mut canvas);
            assert!(
                app.hits.len() >= 10,
                "view {view:?} should register navigation + topbar hit boxes, got {}",
                app.hits.len()
            );
            let stage_ink =
                count_bright_text_pixels(&canvas, Rect::new(104.0, 86.0, 1100.0, 698.0));
            assert!(
                stage_ink > 100,
                "view {view:?} rendered too few text pixels ({stage_ink}); text may be invisible"
            );
        }
    }

    #[test]
    fn hidpi_fractional_scale_renders_at_physical_resolution() {
        let mut fonts = FontEngine::load_system();
        let mut c1 = Canvas::new_scaled(320, 80, 1.0);
        let mut c2 = Canvas::new_scaled(320, 80, 1.25);
        assert_eq!((c2.phys_width(), c2.phys_height()), (400, 100));

        c1.pixmap.fill(canvas::bg_base());
        c2.pixmap.fill(canvas::bg_base());
        c1.draw_text(&mut fonts, "TaiL · 2h 08m", 12.0, 20.0, 18.0, true, fg());
        c2.draw_text(&mut fonts, "TaiL · 2h 08m", 12.0, 20.0, 18.0, true, fg());

        let ink_1x = count_bright_text_pixels(&c1, Rect::new(0.0, 0.0, 320.0, 80.0));
        let ink_125x = count_bright_text_pixels(&c2, Rect::new(0.0, 0.0, 320.0, 80.0));
        assert!(
            ink_125x > ink_1x,
            "1.25x HiDPI physical buffer should contain more crisp glyph pixels ({ink_125x} <= {ink_1x})"
        );
    }

    #[test]
    fn donut_thumbnail_renders_2x_hidpi_png_with_ring_and_center_text() {
        let path = format!("/tmp/tailctl-e2e-donut-{}.png", std::process::id());
        render_donut_slices_png(&[3600.0, 1800.0, 900.0], 6300.0, &path, 136).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(
            bytes.len() > 2000,
            "donut PNG unexpectedly small: {}B",
            bytes.len()
        );

        let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).unwrap();
        // 2x HiDPI for logical 136px => 272x272 physical pixels
        assert_eq!((info.width, info.height), (272, 272));
        let opaque_pixels = buf[..info.buffer_size()]
            .chunks_exact(4)
            .filter(|px| px[3] > 200)
            .count();
        assert!(
            opaque_pixels > 5000,
            "donut ring + center text should have >5000 opaque pixels, got {opaque_pixels}"
        );
    }

    #[test]
    fn hover_and_navigation_hit_boxes_do_not_drift() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
        let (req_tx, _req_rx) = mpsc::channel();
        let (_resp_tx, resp_rx) = mpsc::channel();
        let mut app = GuiApp {
            view: View::Overview,
            date,
            selected_app: Some("so.stencil.tern".to_owned()),
            selected_group: "开发".to_owned(),
            cat_config: CategoryConfig::default(),
            data: Some(sample_data(date)),
            loading: false,
            error: None,
            scroll_y: 0.0,
            scroll_target: 0.0,
            pointer_x: -1.0,
            pointer_y: -1.0,
            anim_t: 1.0,
            spin_angle: 0.0,
            last_tick: Instant::now(),
            last_refresh: Instant::now(),
            hits: Vec::new(),
            tips: Vec::new(),
            fonts: FontEngine::load_system(),
            icons: IconCache::new(),
            req_tx,
            resp_rx,
        };
        let mut canvas = Canvas::new_scaled(1220, 800, 1.25);
        app.render(&mut canvas);
        assert!(
            !app.tips.is_empty(),
            "Overview should expose interactive hover tips for 24h/7d bars"
        );
        // Click second rail button (Apps) at logical (52, 178)
        let action = app.hit_test(52.0, 178.0);
        assert!(
            matches!(action, Some(HitAction::SwitchView(View::Apps))),
            "rail Apps button hit-box drifted"
        );
        app.handle_action(action.unwrap());
        assert_eq!(app.view, View::Apps);
    }
}
