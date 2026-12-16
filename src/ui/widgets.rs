//! Composable UI widget primitives & decoupled render context (`RenderCtx`).
//!
//! By separating `RenderCtx` (canvas, fonts, icons, hit-boxes, tooltips) from
//! `UiState` + `DashboardBundle`, every view borrows data by shared reference
//! with ZERO per-frame deep clones.

use chrono::{Datelike, Local, NaiveDate, TimeZone, Timelike};
use tiny_skia::Color;

use crate::domain::{CategoryUsage, EnrichedApp, TimelineBlock, format_duration, format_tokens};
use crate::ui::canvas::{Canvas, FontEngine, IconCache, Rect};
use crate::ui::theme::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Overview,
    Apps,
    Pages,
    Tokens,
    Timeline,
    Manage,
    Quota,
}

impl View {
    pub const ALL: [View; 7] = [
        View::Overview,
        View::Apps,
        View::Pages,
        View::Tokens,
        View::Timeline,
        View::Manage,
        View::Quota,
    ];

    pub fn label(self) -> &'static str {
        match self {
            View::Overview => "概览",
            View::Apps => "应用",
            View::Pages => "网页",
            View::Tokens => "Token",
            View::Timeline => "轨迹",
            View::Manage => "管理",
            View::Quota => "额度",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum HitAction {
    SwitchView(View),
    PrevDay,
    NextDay,
    Today,
    Refresh,
    SelectApp(String),
    JumpApp(String),
    ToggleCalendar,
    ToggleScheme,
    SchemePanel,
    PickScheme(&'static str),
    SetLight(bool),
    BrowseDate(NaiveDate),
    PickDate(NaiveDate),
    FilterCategory(Option<String>),
    FilterDomain(Option<String>),
    SelectGroup(String),
    ToggleAppGroup { app: String, group: String },
    RecommendCategories,
    CycleDailyGoal,
    ExportCsv,
    Close,
}

pub struct HitBox {
    pub rect: Rect,
    pub action: HitAction,
}

pub struct HoverTip {
    pub rect: Rect,
    pub text: String,
}

pub struct RenderCtx<'a, 'pixels> {
    pub c: &'a mut Canvas<'pixels>,
    pub fonts: &'a mut FontEngine,
    pub icons: &'a mut IconCache,
    pub hits: &'a mut Vec<HitBox>,
    pub tips: &'a mut Vec<HoverTip>,
    pub px: f32,
    pub py: f32,
    pub ease: f32,
}

impl RenderCtx<'_, '_> {
    #[inline]
    pub fn hovered(&self, r: Rect) -> bool {
        r.contains(self.px, self.py)
    }

    #[inline]
    pub fn hit(&mut self, rect: Rect, action: HitAction) {
        self.hits.push(HitBox { rect, action });
    }

    #[inline]
    pub fn tip(&mut self, rect: Rect, text: impl Into<String>) {
        self.tips.push(HoverTip {
            rect,
            text: text.into(),
        });
    }

    pub fn empty_state(&mut self, area: Rect, msg: &str) {
        self.c.draw_text_centered(
            self.fonts,
            msg,
            (area.x + area.w * 0.5, area.y + area.h * 0.5 - 8.0),
            13.5,
            false,
            fg_3(),
        );
    }

    pub fn card_header(
        &mut self,
        card: Rect,
        label: &str,
        chip: &str,
        accent_chip: bool,
        icon_kind: u8,
    ) {
        let cy = card.y + 24.0;
        let ix = card.x + 22.0;
        match icon_kind {
            0 => self.c.draw_icon_clock(ix, cy, 7.2, accent()),
            1 => self.c.draw_icon_globe(ix, cy, 7.2, accent()),
            2 => self.c.draw_icon_bars(ix, cy, 13.0, accent()),
            3 => self.c.draw_icon_spark(ix, cy, 7.5, accent()),
            _ => self.c.draw_icon_pulse(ix, cy, 7.5, accent()),
        }
        self.c
            .draw_text(self.fonts, label, (ix + 15.0, cy - 9.), 15., true, fg());

        let cw = self.fonts.measure(chip, 11.5, true) + 20.0;
        let cr = Rect::new(card.x + card.w - cw - 16.0, cy - 12.0, cw, 24.0);
        self.c.fill_rrect(
            cr,
            R_PILL,
            if accent_chip { accent_soft() } else { row_bg() },
        );
        self.c.stroke_rrect(cr, R_PILL, 1., border());
        self.c.draw_text_centered(
            self.fonts,
            chip,
            (cr.x + cr.w * 0.5, cr.y + 4.5),
            11.5,
            true,
            if accent_chip { accent() } else { fg_2() },
        );
    }

    /// Rounded icon button in topbar/header.
    pub fn icon_button(
        &mut self,
        rect: Rect,
        active_or_danger: bool,
        danger: bool,
        action: HitAction,
        draw_icon: impl FnOnce(&mut Canvas, f32, f32, Color),
    ) {
        let hov = self.hovered(rect);
        let ic = if danger && hov {
            self.c
                .fill_rrect(rect, R_PILL, color(current_palette().rec_dim));
            self.c.stroke_rrect(rect, R_PILL, 1., rose());
            rose()
        } else {
            self.c.surface(
                rect,
                if active_or_danger && !danger {
                    Surface::Selected
                } else if hov {
                    Surface::Hover
                } else {
                    Surface::Pill
                },
            );
            if hov || active_or_danger && !danger {
                accent()
            } else {
                fg_2()
            }
        };
        draw_icon(self.c, rect.x + rect.w * 0.5, rect.y + rect.h * 0.5, ic);
        self.hit(rect, action);
    }

    /// KPI card with icon tile, main value, optional delta pill (`+12%`), subtitle & optional click action.
    #[allow(clippy::too_many_arguments)]
    pub fn kpi_card(
        &mut self,
        rect: Rect,
        value: &str,
        subtitle: &str,
        delta_pct: Option<i32>,
        fg_c: Color,
        bg_c: Color,
        icon_kind: u8,
        action: Option<HitAction>,
    ) {
        let hov = action.is_some() && self.hovered(rect);
        self.c.draw_card(rect, R_CARD, hov);
        let ico = Rect::new(rect.x + 14.0, rect.y + (rect.h - 44.0) * 0.5, 44.0, 44.0);
        self.c.fill_rrect(ico, 14.0, bg_c);
        let (icx, icy) = (ico.x + 22.0, ico.y + 22.0);
        match icon_kind {
            0 => self.c.draw_icon_clock(icx, icy, 9.5, fg_c),
            1 => self.c.draw_icon_bars(icx, icy, 15.5, fg_c),
            2 => self.c.draw_icon_spark(icx, icy, 9.5, fg_c),
            3 => self.c.draw_icon_globe(icx, icy, 9.0, fg_c),
            _ => self.c.draw_icon_pulse(icx, icy, 9.5, fg_c),
        }

        let tx = ico.x + ico.w + 12.0;
        let badge_w = if let Some(d) = delta_pct {
            let txt = if d >= 0 {
                format!("+{d}%")
            } else {
                format!("{d}%")
            };
            let w = self.fonts.measure(&txt, 10.5, true) + 12.0;
            let br = Rect::new(rect.x + rect.w - w - 12.0, rect.y + 18.0, w, 20.0);
            let (bg, col) = if d >= 0 {
                (tint(current_palette().mint, 30), emerald())
            } else {
                (tint(current_palette().rec, 30), rose())
            };
            self.c.fill_rrect(br, 10.0, bg);
            self.c.draw_text_centered(
                self.fonts,
                &txt,
                (br.x + br.w * 0.5, br.y + 3.0),
                10.5,
                true,
                col,
            );
            w + 8.0
        } else {
            0.0
        };

        let val_w = (rect.x + rect.w - tx - 12.0 - badge_w).max(36.0);
        let sub_w = (rect.x + rect.w - tx - 12.0).max(40.0);
        let v_clip = self.fonts.truncate_to_width(value, 21.0, true, val_w);
        let s_clip = self.fonts.truncate_to_width(subtitle, 12.0, false, sub_w);
        self.c
            .draw_text(self.fonts, &v_clip, (tx, rect.y + 16.0), 21.0, true, fg());
        self.c.draw_text(
            self.fonts,
            &s_clip,
            (tx, rect.y + 47.0),
            12.0,
            false,
            fg_2(),
        );

        if let Some(act) = action {
            self.hit(rect, act);
        }
    }

    fn chart_grid(&mut self, area: Rect, max: f64, tokens: bool) -> Rect {
        let plot = Rect::new(area.x + 44., area.y + 7., area.w - 44., area.h - 31.);
        for i in 0..=2 {
            let y = plot.y + plot.h * (i as f32 * 0.5);
            let v = max * (1. - i as f64 * 0.5);
            let label = if tokens {
                format_tokens(v.round() as u64)
            } else if v >= 3600. {
                format!("{:.1}h", v / 3600.)
            } else {
                format!("{:.0}m", v / 60.)
            };
            self.c.draw_text_right(
                self.fonts,
                &label,
                (plot.x - 7., y - 7.),
                12.,
                false,
                fg_3(),
            );
            self.c.stroke_line(
                plot.x,
                y,
                plot.x + plot.w,
                y,
                1.,
                tint(current_palette().edge, 24),
            );
        }
        plot
    }

    /// 24-hour vertical capsule bar chart with hover highlight & tooltip.
    pub fn hourly_bars(
        &mut self,
        area: Rect,
        values: &[f64; 24],
        active_hour: Option<usize>,
        is_tokens: bool,
    ) {
        let max_v = values
            .iter()
            .copied()
            .fold(if is_tokens { 2. } else { 3600. }, f64::max);
        let area = self.chart_grid(area, max_v, is_tokens);
        let chart_h = area.h;
        let base_y = area.y + chart_h;
        let slot = area.w / 24.0;
        let bar_w = (slot * 0.56).clamp(5.0, 16.0);

        for (hr, &v) in values.iter().enumerate() {
            let cx = area.x + slot * hr as f32 + slot * 0.5;
            let x = cx - bar_w * 0.5;
            let ratio = (v / max_v).clamp(0.0, 1.0) as f32;
            let bh = if v > 0.0 {
                (ratio * chart_h * self.ease).max(6.0)
            } else {
                4.0
            };
            let br = Rect::new(x, base_y - bh, bar_w, bh);
            let is_now = active_hour == Some(hr);
            let hover_r = Rect::new(cx - slot * 0.5, area.y, slot, chart_h);
            let hov = self.hovered(hover_r);

            if v <= 0.0 {
                self.c.fill_rrect(br, bar_w * 0.5, track_bg());
            } else if is_now || hov {
                let top = if is_tokens {
                    tint(current_palette().text, 255)
                } else {
                    tint(current_palette().text_2, 255)
                };
                self.c.fill_rrect_vgrad(
                    br,
                    bar_w * 0.5,
                    top,
                    if is_tokens { cyan() } else { accent() },
                );
            } else if is_tokens {
                self.c.fill_rrect_vgrad(
                    br,
                    bar_w * 0.5,
                    cyan(),
                    tint(current_palette().heat[2], 185),
                );
            } else {
                self.c
                    .fill_rrect_vgrad(br, bar_w * 0.5, accent(), accent_deep());
            }

            if v > 0.0 {
                let tip = if is_tokens {
                    format!("{hr:02}:00 · {}", format_tokens(v as u64))
                } else {
                    format!("{hr:02}:00 · {}", format_duration(v))
                };
                self.tip(hover_r, tip);
            }

            if hr % 3 == 0 {
                self.c.draw_text_centered(
                    self.fonts,
                    &format!("{hr:02}"),
                    (cx, base_y + 6.0),
                    12.,
                    is_now,
                    if is_now { accent() } else { fg_3() },
                );
            }
        }
    }

    /// 7-day trend bar + spline chart with optional daily goal dashed line.
    pub fn trend_chart(
        &mut self,
        area: Rect,
        days: &[(NaiveDate, f64)],
        selected: NaiveDate,
        goal_value: Option<f64>,
        is_tokens: bool,
    ) {
        if days.is_empty() {
            self.empty_state(area, "暂无 7 日数据");
            return;
        }
        let max_data = days.iter().map(|(_, v)| *v).fold(2.0_f64, f64::max);
        let max_v = goal_value.map_or(max_data, |g| {
            ((max_data.max(g) + 1.) / 7200.).ceil() * 7200.
        });
        let area = self.chart_grid(area, max_v, is_tokens);
        let chart_h = area.h;
        let base_y = area.y + chart_h;
        let slot = area.w / days.len() as f32;
        let bar_w = (slot * 0.44).clamp(12.0, 26.0);

        // Optional daily target reference line (e.g. 6h goal)
        if let Some(goal) = goal_value
            && goal > 0.0
        {
            let gy = base_y - ((goal / max_v).clamp(0.0, 1.0) as f32) * chart_h;
            self.c.stroke_dashed_h(
                area.x,
                area.x + area.w,
                gy,
                1.1,
                tint(current_palette().mint, 110),
            );
        }

        let mut pts = Vec::with_capacity(days.len());
        for (i, &(d, v)) in days.iter().enumerate() {
            let cx = area.x + slot * i as f32 + slot * 0.5;
            let ratio = (v / max_v).clamp(0.0, 1.0) as f32;
            let bh = if v > 0.0 {
                (ratio * chart_h * self.ease).max(8.0)
            } else {
                4.0
            };
            let y = base_y - bh;
            pts.push((cx, y));
            let br = Rect::new(cx - bar_w * 0.5, y, bar_w, bh);
            let is_sel = d == selected;
            let hit_r = Rect::new(cx - slot * 0.45, area.y, slot * 0.9, area.h + 24.);
            let hov = self.hovered(hit_r);

            if v <= 0.0 {
                self.c.fill_rrect(br, bar_w * 0.5, track_bg());
            } else if is_sel || hov {
                let top = if is_tokens {
                    tint(current_palette().text, 255)
                } else {
                    tint(current_palette().text_2, 255)
                };
                self.c.fill_rrect_vgrad(
                    br,
                    bar_w * 0.5,
                    top,
                    if is_tokens { cyan() } else { accent() },
                );
            } else if goal_value.is_some_and(|g| v >= g) {
                self.c
                    .fill_rrect_vgrad(br, bar_w * 0.5, emerald(), accent_deep());
            } else {
                self.c.fill_rrect_vgrad(
                    br,
                    bar_w * 0.5,
                    tint(current_palette().accent, 170),
                    tint(current_palette().heat[2], 95),
                );
            }

            let tip = if is_tokens {
                format!("{} · {}", d.format("%m/%d"), format_tokens(v as u64))
            } else {
                format!("{} · {}", d.format("%m/%d"), format_duration(v))
            };
            self.tip(hit_r, tip);
            self.hit(hit_r, HitAction::PickDate(d));

            self.c.draw_text_centered(
                self.fonts,
                &format!("{:02}/{:02}", d.month(), d.day()),
                (cx, base_y + 7.0),
                12.,
                is_sel,
                if is_sel { accent() } else { fg_3() },
            );
        }

        if pts.len() >= 2 {
            self.c
                .draw_polyline(&pts, 2.0, tint(current_palette().mint, 135));
            for (i, &(x, y)) in pts.iter().enumerate() {
                let sel = days[i].0 == selected;
                self.c.fill_circle(
                    x,
                    y,
                    if sel { 4.2 } else { 2.8 },
                    if sel { fg() } else { accent() },
                );
            }
        }
    }

    /// Category distribution ring + interactive legend (clicking legend filters Apps view!).
    pub fn category_donut(
        &mut self,
        card: Rect,
        categories: &[CategoryUsage],
        focus_score: u32,
        active_pct: u32,
    ) {
        let cx = card.x + 86.0;
        let cy = card.y + card.h * 0.5 + 14.0;
        let radius = 54.0_f32;
        self.c.stroke_circle(cx, cy, radius, 14.0, track_bg());

        let total: f32 = categories.iter().map(|x| x.seconds as f32).sum();
        if total > 0.0 {
            let mut angle = -std::f32::consts::FRAC_PI_2;
            let gap = if categories.len() > 1 { 0.08 } else { 0.0 };
            for cat in categories {
                let frac = (cat.seconds as f32) / total;
                let sweep = (frac * std::f32::consts::TAU * self.ease - gap).max(0.02);
                self.c.stroke_arc(
                    (cx, cy),
                    radius,
                    angle,
                    sweep,
                    14.0,
                    category_color(&cat.category),
                );
                angle += frac * std::f32::consts::TAU * self.ease;
            }
        }

        self.c.draw_text_centered(
            self.fonts,
            &format!("活跃 {active_pct}%"),
            (cx, cy - 18.0),
            14.0,
            true,
            fg(),
        );
        self.c.draw_text_centered(
            self.fonts,
            &format!("专注 {focus_score} 分"),
            (cx, cy + 4.0),
            12.5,
            false,
            accent(),
        );

        let lx = cx + radius + 22.0;
        let max_lw = (card.x + card.w - lx - 14.0).max(60.0);
        let visible = categories.len().min(((card.h - 50.) / 17.) as usize).max(1);
        let spacing = ((card.h - 50.) / visible as f32).floor().min(30.);
        for (i, cat) in categories.iter().take(visible).enumerate() {
            let row = Rect::new(
                lx - 4.,
                card.y
                    + 46.
                    + (card.h - 50. - spacing * visible as f32).max(0.) * 0.5
                    + i as f32 * spacing,
                max_lw + 8.,
                spacing,
            );
            let ly = row.y + spacing * 0.5 - 8.;
            if self.hovered(row) {
                self.c.fill_rrect(row, 8.0, row_bg());
            }
            self.c
                .fill_circle(lx + 4.0, ly + 8.0, 4.5, category_color(&cat.category));
            let label = self
                .fonts
                .truncate_to_width(&cat.category, 12.5, false, max_lw - 80.);
            self.c.draw_text(
                self.fonts,
                &label,
                (lx + 16.0, ly + 1.0),
                12.5,
                false,
                fg_2(),
            );
            if max_lw > 75.0 {
                self.c.draw_text_right(
                    self.fonts,
                    &format_duration(cat.seconds),
                    (card.x + card.w - 16.0, ly + 1.0),
                    12.5,
                    true,
                    fg(),
                );
            }
            self.hit(row, HitAction::FilterCategory(Some(cat.category.clone())));
        }
    }

    /// Reusable app ranking rows with native icons, category color dot & gradient bar.
    #[allow(clippy::too_many_arguments)]
    pub fn app_rows(
        &mut self,
        area: Rect,
        apps: &[EnrichedApp],
        category: Option<&str>,
        total_sec: f64,
        selected_app: Option<&str>,
        scroll: &mut usize,
        jump_to_apps: bool,
    ) {
        let filtered = apps
            .iter()
            .filter(|a| category.is_none_or(|c| a.category == c));
        let Some(first) = filtered.clone().next() else {
            self.empty_state(area, "暂无应用记录");
            return;
        };
        let max_s = first.seconds.max(1.);
        let row_h = 46.0_f32;
        let gap = 7.0_f32;
        let max_vis = (area.h / (row_h + gap)).floor().max(1.0) as usize;
        if *scroll > 0 {
            *scroll = (*scroll).min(filtered.clone().count().saturating_sub(max_vis));
        }
        for (i, a) in filtered.skip(*scroll).take(max_vis).enumerate() {
            let rr = Rect::new(area.x, area.y + i as f32 * (row_h + gap), area.w, row_h);
            let selected = !jump_to_apps && selected_app == Some(a.app.as_str());
            let hov = self.hovered(rr);

            self.c.surface(
                rr,
                if selected {
                    Surface::Selected
                } else if hov {
                    Surface::Hover
                } else {
                    Surface::Row
                },
            );
            let ico_box = Rect::new(rr.x + 8.0, rr.y + 6.0, 34.0, 34.0);
            self.c
                .fill_rrect(ico_box, 10.0, tint(current_palette().highlight, 14));
            let ico_px = (24.0 * self.c.scale).round().max(16.0) as u32;
            if let Some(pm) = self.icons.get_pixmap(&a.app, ico_px) {
                self.c.draw_pixmap(pm, ico_box.x + 5.0, ico_box.y + 5.0);
            } else {
                let ch = a
                    .display_name
                    .chars()
                    .next()
                    .unwrap_or('?')
                    .to_ascii_uppercase()
                    .to_string();
                self.c.draw_text_centered(
                    self.fonts,
                    &ch,
                    (ico_box.x + 17.0, ico_box.y + 8.0),
                    14.0,
                    true,
                    accent(),
                );
            }

            let tx = ico_box.x + ico_box.w + 11.0;
            let dur = format_duration(a.seconds);
            let pct = if total_sec > 0.0 {
                ((a.seconds / total_sec) * 100.0).round() as u32
            } else {
                0
            };
            let right_txt = format!("{dur} · {pct}%");
            let rw = self.fonts.measure(&right_txt, 12.0, true) + 16.0;
            let name_w = (rr.x + rr.w - tx - rw - 14.0).max(40.0);
            let name = self
                .fonts
                .truncate_to_width(&a.display_name, 13.0, true, name_w);
            self.c
                .draw_text(self.fonts, &name, (tx, rr.y + 6.0), 13.0, true, fg());
            self.c.draw_text_right(
                self.fonts,
                &right_txt,
                (rr.x + rr.w - 12.0, rr.y + 6.5),
                12.0,
                true,
                if selected { accent() } else { fg_2() },
            );

            let bar_w = (rr.x + rr.w - tx - 14.0).max(40.0);
            let track = Rect::new(tx, rr.y + 30.0, bar_w, 6.0);
            self.c.fill_rrect(track, 3.0, track_bg());
            let fill_w = ((a.seconds / max_s) as f32 * bar_w * self.ease).max(6.0);
            let cat_c = category_color(&a.category);
            self.c.fill_rrect_hgrad(
                Rect::new(track.x, track.y, fill_w, track.h),
                3.0,
                cat_c,
                cyan(),
            );

            self.hit(
                rr,
                if jump_to_apps {
                    HitAction::JumpApp(a.app.clone())
                } else {
                    HitAction::SelectApp(a.app.clone())
                },
            );
        }
    }

    /// 24-hour visual Gantt activity ribbon (Timing / ActivityWatch / Rize style).
    pub fn gantt_strip<'data>(
        &mut self,
        area: Rect,
        date: NaiveDate,
        blocks: &[TimelineBlock],
        app_for: impl Fn(usize) -> Option<&'data EnrichedApp>,
    ) {
        let track = Rect::new(area.x, area.y + 6.0, area.w, 24.0);
        self.c.fill_rrect(track, 10.0, track_bg());

        let midnight = |d: NaiveDate| {
            Local
                .from_local_datetime(&d.and_time(chrono::NaiveTime::MIN))
                .earliest()
                .map(|dt| dt.timestamp() as f64)
        };
        let (Some(start), Some(end)) = (midnight(date), date.succ_opt().and_then(midnight)) else {
            return;
        };
        let span = end - start;
        for (index, b) in blocks.iter().enumerate() {
            let s_off = (b.start_epoch - start).clamp(0., span);
            let e_off = (b.end_epoch - start).clamp(s_off, span);
            if e_off <= s_off {
                continue;
            }
            let x0 = track.x + (s_off / span) as f32 * track.w;
            let w = (((e_off - s_off) / span) as f32 * track.w).max(1.);
            let seg = Rect::new(
                x0,
                track.y + 3.0,
                w.min(track.x + track.w - x0),
                track.h - 6.0,
            );
            let app = app_for(index);
            self.c
                .fill_rrect(seg, 4.0, category_color(app.map_or("", |a| &a.category)));
            if seg.w >= 4.0 {
                let name = app.map_or(&b.app, |a| &a.display_name);
                self.tip(
                    seg,
                    format!(
                        "{}–{} · {} ({})",
                        fmt_epoch_clock(b.start_epoch),
                        fmt_epoch_clock(b.end_epoch),
                        name,
                        format_duration(b.seconds)
                    ),
                );
            }
        }

        // Hour ticks 00, 04, 08, 12, 16, 20, 24
        for hr in (0..=24).step_by(4) {
            let instant = if hr == 24 {
                end
            } else if let Some(t) = date
                .and_hms_opt(hr, 0, 0)
                .and_then(|t| Local.from_local_datetime(&t).earliest())
            {
                t.timestamp() as f64
            } else {
                continue;
            };
            let x = track.x + ((instant - start) / span) as f32 * track.w;
            let label = format!("{hr:02}:00");
            if hr == 0 {
                self.c.draw_text(
                    self.fonts,
                    &label,
                    (x, track.y + track.h + 5.0),
                    10.0,
                    false,
                    fg_3(),
                );
            } else if hr == 24 {
                self.c.draw_text_right(
                    self.fonts,
                    &label,
                    (x, track.y + track.h + 5.0),
                    10.0,
                    false,
                    fg_3(),
                );
            } else {
                self.c.draw_text_centered(
                    self.fonts,
                    &label,
                    (x, track.y + track.h + 5.0),
                    10.0,
                    false,
                    fg_3(),
                );
            }
        }
    }
}

pub fn fmt_epoch_clock(epoch: f64) -> String {
    Local
        .timestamp_opt(epoch.floor() as i64, 0)
        .single()
        .map(|dt| format!("{:02}:{:02}", dt.hour(), dt.minute()))
        .unwrap_or_else(|| "--:--".into())
}
