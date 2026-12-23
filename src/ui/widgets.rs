//! Composable UI widget primitives & decoupled render context (`RenderCtx`).
//!
//! By separating `RenderCtx` (canvas, fonts, icons, hit-boxes, tooltips) from
//! `UiState` + `DashboardBundle`, every view borrows data by shared reference
//! with ZERO per-frame deep clones.

use chrono::{Datelike, Days, Local, Months, NaiveDate, TimeZone, Timelike};
use tiny_skia::Color;

use crate::domain::{
    CategoryUsage, EnrichedApp, OverviewHeatMode, OverviewHeatRange, OverviewHeatmapSummary,
    TimelineBlock, TokenDayUsage, TokenHistorySummary, TokenRange, compute_heat_levels,
    format_duration, format_tokens,
};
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
    SetTokenRange(crate::domain::TokenRange),
    SetOverviewHeatMode(crate::domain::OverviewHeatMode),
    SetOverviewHeatRange(crate::domain::OverviewHeatRange),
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

    fn history_day<'a>(
        history: &'a TokenHistorySummary,
        date: NaiveDate,
    ) -> Option<&'a TokenDayUsage> {
        history
            .heatmap_days
            .iter()
            .find(|day| day.date.parse::<NaiveDate>().ok() == Some(date))
    }

    fn token_heat_color(level: u8) -> Color {
        if level == 0 {
            track_bg()
        } else {
            color(current_palette().heat[level.min(4) as usize])
        }
    }

    pub fn token_heatmap(
        &mut self,
        area: Rect,
        history: &TokenHistorySummary,
        selected: NaiveDate,
    ) {
        if history.heatmap_days.is_empty() {
            self.empty_state(area, "暂无热力图数据");
            return;
        }
        let anchor = history.date.parse::<NaiveDate>().unwrap_or(selected);
        let end = anchor + Days::new(6 - anchor.weekday().num_days_from_monday() as u64);
        let start = end - Days::new(370);
        let mut dates = Vec::with_capacity(371);
        let mut date = start;
        while date <= end {
            dates.push((
                date,
                Self::history_day(history, date)
                    .cloned()
                    .unwrap_or_default(),
            ));
            date = date.succ_opt().unwrap();
        }
        let totals: Vec<u64> = dates.iter().map(|(_, day)| day.total_tokens).collect();
        let levels = compute_heat_levels(&totals);
        let label_w = 20.0;
        let label_h = 16.0;
        let grid = Rect::new(
            area.x + label_w,
            area.y + label_h,
            (area.w - label_w).max(1.0),
            (area.h - label_h).max(1.0),
        );
        let pitch = (grid.w / 53.0).min(grid.h / 7.0);
        let gap = (pitch * 0.22).clamp(1.5, 3.0);
        let cell = (pitch - gap).max(4.0);
        let radius = (cell * 0.24).clamp(1.5, 3.0);
        let used_w = pitch * 53.0;
        let used_h = pitch * 7.0;
        let ox = grid.x + (grid.w - used_w).max(0.0) * 0.5 + (pitch - cell) * 0.5;
        let oy = grid.y + (grid.h - used_h).max(0.0) * 0.5 + (pitch - cell) * 0.5;
        for (row, label) in [(0, "一"), (2, "三"), (4, "五")] {
            self.c.draw_text(
                self.fonts,
                label,
                (area.x, oy + row as f32 * pitch + 1.0),
                10.0,
                false,
                fg_3(),
            );
        }
        let today = Local::now().date_naive();
        let mut last_month_label_x = f32::NEG_INFINITY;
        for (index, (day, usage)) in dates.iter().enumerate() {
            let col = index / 7;
            let row = index % 7;
            let rect = Rect::new(ox + col as f32 * pitch, oy + row as f32 * pitch, cell, cell);
            let level = levels[index];
            self.c
                .fill_rrect(rect, radius, Self::token_heat_color(level));
            if level == 0 {
                self.c
                    .stroke_rrect(rect, radius, 1.0, color(current_palette().edge_soft));
            }
            if day.day() == 1 {
                let label_x = rect.x;
                if label_x - last_month_label_x >= 28.0 {
                    self.c.draw_text(
                        self.fonts,
                        &format!("{}月", day.month()),
                        (label_x, area.y + 1.0),
                        10.0,
                        false,
                        fg_3(),
                    );
                    last_month_label_x = label_x;
                }
            }
            if *day > today {
                self.c
                    .fill_rrect(rect, radius, tint(current_palette().edge_soft, 80));
                continue;
            }
            let hot = self.hovered(rect);
            if hot {
                self.c.stroke_rrect(rect, radius, 1.5, cyan());
            }
            if *day == selected {
                self.c.stroke_rrect(rect, radius, 1.5, fg());
            } else if history.range == TokenRange::Week
                && *day >= selected - Days::new(6)
                && *day <= selected
            {
                self.c
                    .stroke_rrect(rect, radius, 1.0, tint(current_palette().blue, 160));
            }
            let tip = if usage.total_tokens == 0 {
                format!("{} · 无消耗", day.format("%Y-%m-%d"))
            } else {
                format!(
                    "{} · {} · {} 次",
                    day.format("%Y-%m-%d"),
                    format_tokens(usage.total_tokens),
                    usage.requests
                )
            };
            self.tip(rect, tip);
            self.hit(rect, HitAction::PickDate(*day));
        }
    }

    pub fn token_month_calendar(
        &mut self,
        area: Rect,
        history: &TokenHistorySummary,
        selected: NaiveDate,
    ) {
        let anchor = history.date.parse::<NaiveDate>().unwrap_or(selected);
        let first = anchor.with_day(1).unwrap();
        let next = first.checked_add_months(Months::new(1)).unwrap();
        let days = (next - first).num_days() as u32;
        let weeks = ((first.weekday().num_days_from_monday() + days + 6) / 7) as usize;
        let calendar_w = (area.w * 0.64).max(1.0);
        let calendar = Rect::new(area.x, area.y, calendar_w, area.h);
        let rhythm = Rect::new(
            area.x + calendar_w + 24.0,
            area.y,
            (area.w - calendar_w - 24.0).max(1.0),
            area.h,
        );
        let header_y = calendar.y + 1.0;
        let gap = 4.0;
        let grid_y = calendar.y + 20.0;
        let cell = (((calendar.w - gap * 6.0) / 7.0)
            .min((calendar.h - 20.0 - gap * (weeks.saturating_sub(1) as f32)) / weeks as f32))
        .max(6.0);
        for (column, label) in ["一", "二", "三", "四", "五", "六", "日"]
            .iter()
            .enumerate()
        {
            let x = calendar.x + column as f32 * (cell + gap) + cell * 0.5;
            self.c
                .draw_text_centered(self.fonts, label, (x, header_y + 9.0), 11.0, false, fg_3());
        }
        let totals: Vec<u64> = (1..=days)
            .map(|day| {
                Self::history_day(history, first + Days::new((day - 1) as u64))
                    .map_or(0, |v| v.total_tokens)
            })
            .collect();
        let levels = compute_heat_levels(&totals);
        for day_num in 1..=days {
            let day = first + Days::new((day_num - 1) as u64);
            let slot = first.weekday().num_days_from_monday() as usize + day_num as usize - 1;
            let row = slot / 7;
            let column = slot % 7;
            let rect = Rect::new(
                calendar.x + column as f32 * (cell + gap),
                grid_y + row as f32 * (cell + gap),
                cell,
                cell,
            );
            self.c.fill_rrect(
                rect,
                5.0_f32.min(cell * 0.25),
                Self::token_heat_color(levels[(day_num - 1) as usize]),
            );
            self.c.draw_text_centered(
                self.fonts,
                &day_num.to_string(),
                (
                    rect.x + rect.w * 0.5,
                    rect.y + rect.h * 0.5 - 11.0_f32.min(cell) * 0.54,
                ),
                11.0_f32.min(cell),
                true,
                if levels[(day_num - 1) as usize] >= 3 {
                    bg_base()
                } else {
                    fg()
                },
            );
            let usage = Self::history_day(history, day).cloned().unwrap_or_default();
            let hot = self.hovered(rect);
            if hot {
                self.c
                    .stroke_rrect(rect, 5.0_f32.min(cell * 0.25), 1.5, cyan());
            }
            if day == selected {
                self.c
                    .stroke_rrect(rect, 5.0_f32.min(cell * 0.25), 1.5, fg());
            }
            let tip = if usage.total_tokens == 0 {
                format!("{} · 无消耗", day.format("%Y-%m-%d"))
            } else {
                format!(
                    "{} · {} · {} 次",
                    day.format("%Y-%m-%d"),
                    format_tokens(usage.total_tokens),
                    usage.requests
                )
            };
            self.tip(rect, tip);
            self.hit(rect, HitAction::PickDate(day));
        }
        let mut week_values = vec![0u64; weeks];
        for day_num in 1..=days {
            let day = first + Days::new((day_num - 1) as u64);
            let slot = first.weekday().num_days_from_monday() as usize + day_num as usize - 1;
            week_values[slot / 7] = week_values[slot / 7]
                .saturating_add(Self::history_day(history, day).map_or(0, |v| v.total_tokens));
        }
        let max_week = week_values.iter().copied().max().unwrap_or(1).max(1);
        self.c.draw_text(
            self.fonts,
            "周节奏",
            (rhythm.x, rhythm.y + 1.0),
            16.0,
            true,
            fg_2(),
        );
        for (week, value) in week_values.iter().enumerate() {
            let y = rhythm.y + 26.0 + week as f32 * ((rhythm.h - 28.0) / weeks as f32).max(12.0);
            self.c.draw_text(
                self.fonts,
                &format!("第{}周", week + 1),
                (rhythm.x, y + 1.0),
                10.0,
                false,
                fg_3(),
            );
            let bar = Rect::new(rhythm.x + 34.0, y, (rhythm.w - 96.0).max(8.0), 8.0);
            self.c.fill_rrect(bar, 4.0, track_bg());
            self.c.fill_rrect(
                Rect {
                    w: bar.w * (*value as f32 / max_week as f32),
                    ..bar
                },
                4.0,
                accent(),
            );
            self.c.draw_text_right(
                self.fonts,
                &format_tokens(*value),
                (rhythm.x + rhythm.w, y + 1.0),
                10.0,
                true,
                fg_2(),
            );
        }
    }

    pub fn token_trend_chart(
        &mut self,
        area: Rect,
        history: &TokenHistorySummary,
        selected: NaiveDate,
    ) {
        if history.trend.is_empty() {
            self.empty_state(area, "暂无趋势数据");
            return;
        }
        let max_v = history
            .trend
            .iter()
            .map(|v| v.total_tokens as f64)
            .fold(1.0, f64::max);
        let plot = self.chart_grid(area, max_v, true);
        let slot = plot.w / history.trend.len() as f32;
        let bar_w = (slot * 0.56).clamp(4.0, 24.0);
        let base = plot.y + plot.h;
        for (index, usage) in history.trend.iter().enumerate() {
            let parsed = usage.date.parse::<NaiveDate>().ok();
            let click_date = parsed.unwrap_or_else(|| {
                let month = NaiveDate::parse_from_str(&format!("{}-01", usage.date), "%Y-%m-%d")
                    .unwrap_or(selected);
                history
                    .heatmap_days
                    .iter()
                    .filter_map(|day| day.date.parse::<NaiveDate>().ok())
                    .filter(|day| day.year() == month.year() && day.month() == month.month())
                    .filter(|day| {
                        Self::history_day(history, *day).is_some_and(|value| value.total_tokens > 0)
                    })
                    .max()
                    .unwrap_or(month)
            });
            let cx = plot.x + (index as f32 + 0.5) * slot;
            let bh = ((usage.total_tokens as f64 / max_v) as f32 * plot.h * self.ease)
                .max(if usage.total_tokens == 0 { 3.0 } else { 5.0 });
            let rect = Rect::new(cx - bar_w * 0.5, base - bh, bar_w, bh);
            let hit = Rect::new(cx - slot * 0.48, plot.y, slot * 0.96, plot.h + 24.0);
            let active = click_date == selected;
            self.c.fill_rrect_vgrad(
                rect,
                bar_w * 0.35,
                if active { fg() } else { accent() },
                cyan(),
            );
            self.tip(
                hit,
                format!("{} · {}", usage.date, format_tokens(usage.total_tokens)),
            );
            self.hit(hit, HitAction::PickDate(click_date));
            let label = if history.range == TokenRange::Year {
                usage.date.get(5..7).map_or_else(
                    || usage.date.clone(),
                    |m| format!("{}月", m.trim_start_matches('0')),
                )
            } else {
                click_date.format("%d").to_string()
            };
            self.c.draw_text_centered(
                self.fonts,
                &label,
                (cx, base + 7.0),
                10.0,
                active,
                if active { accent() } else { fg_3() },
            );
        }
    }

    /// 7-day trend bar + spline chart with optional daily goal dashed line.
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

    pub fn overview_heatmap(
        &mut self,
        card: Rect,
        summary: Option<&OverviewHeatmapSummary>,
        selected: NaiveDate,
        mode: OverviewHeatMode,
        range: OverviewHeatRange,
        loading: bool,
    ) {
        self.c.draw_card(card, R_CARD, false);
        let compact = card.h < 150.0;
        let header_h = if compact { 34.0 } else { 40.0 };
        let cy = card.y + header_h * 0.5;
        self.c.draw_icon_pulse(card.x + 22.0, cy, 8.0, accent());
        self.c.draw_text(
            self.fonts,
            "活动节奏",
            (card.x + 38.0, cy - 8.0),
            if compact { 14.0 } else { 15.0 },
            true,
            fg(),
        );
        let period = match range {
            OverviewHeatRange::Year => "近一年".to_owned(),
            OverviewHeatRange::Month => selected.format("%Y 年 %-m 月").to_string(),
        };
        let period_w = self.fonts.measure(&period, 11.5, true) + 20.0;
        let period_rect = Rect::new(card.x + 118.0, cy - 12.0, period_w, 24.0);
        self.button(
            period_rect,
            &period,
            false,
            HitAction::SetOverviewHeatRange(range),
        );
        let metric_w = if compact { 40.0 } else { 46.0 };
        let range_w = 38.0;
        let gap = 4.0;
        let group_w = metric_w * 3.0 + range_w * 2.0 + gap * 4.0 + 10.0;
        let mut x = card.x + card.w - 14.0 - group_w;
        for value in [
            OverviewHeatMode::Dual,
            OverviewHeatMode::Screen,
            OverviewHeatMode::Tokens,
        ] {
            let metric_w = self.fonts.measure(value.label(), 14.0, true) + 18.0;
            let r = Rect::new(x, cy - 12.0, metric_w, 24.0);
            self.button(
                r,
                value.label(),
                mode == value,
                HitAction::SetOverviewHeatMode(value),
            );
            x += metric_w + gap;
        }
        x += 10.0;
        for value in [OverviewHeatRange::Month, OverviewHeatRange::Year] {
            let r = Rect::new(x, cy - 12.0, range_w, 24.0);
            self.button(
                r,
                if value == OverviewHeatRange::Month {
                    "月"
                } else {
                    "年"
                },
                range == value,
                HitAction::SetOverviewHeatRange(value),
            );
            x += range_w + gap;
        }
        let body = Rect::new(
            card.x + 16.0,
            card.y + header_h + 8.0,
            card.w - 32.0,
            (card.h - header_h - 18.0).max(1.0),
        );
        let left_w = body.w * 0.72;
        let left = Rect::new(body.x, body.y, (left_w - 9.0).max(1.0), body.h);
        let divider_x = body.x + left_w;
        self.c.stroke_line(
            divider_x,
            body.y,
            divider_x,
            body.y + body.h,
            1.0,
            color(current_palette().edge_soft),
        );
        let right = Rect::new(
            divider_x + 10.0,
            body.y,
            (body.x + body.w - divider_x - 10.0).max(1.0),
            body.h,
        );
        let Some(summary) = summary else {
            self.empty_state(
                body,
                if loading {
                    "正在读取活动节奏…"
                } else {
                    "暂无活动节奏数据"
                },
            );
            return;
        };
        let active_values: Vec<u64> = summary
            .days
            .iter()
            .map(|d| d.active_seconds.round() as u64)
            .collect();
        let token_values: Vec<u64> = summary.days.iter().map(|d| d.token_total).collect();
        let active_levels = compute_heat_levels(&active_values);
        let token_levels = compute_heat_levels(&token_values);
        let day_at = |d: NaiveDate| summary.days.iter().position(|v| v.date == d.to_string());
        let paint_cell = |ctx: &mut Self, rect: Rect, ai: u8, ti: u8| {
            let screen = if ai == 0 {
                track_bg()
            } else {
                color(current_palette().heat[ai.min(4) as usize])
            };
            let token = if ti == 0 {
                track_bg()
            } else {
                token_heat_ramp()[ti.min(4) as usize]
            };
            match mode {
                OverviewHeatMode::Dual => ctx.c.fill_rrect_diag(rect, 2.5, screen, token),
                OverviewHeatMode::Screen => ctx.c.fill_rrect(rect, 2.5, screen),
                OverviewHeatMode::Tokens => ctx.c.fill_rrect(rect, 2.5, token),
            }
            if (mode == OverviewHeatMode::Dual && ai == 0 && ti == 0)
                || (mode == OverviewHeatMode::Screen && ai == 0)
                || (mode == OverviewHeatMode::Tokens && ti == 0)
            {
                ctx.c
                    .stroke_rrect(rect, 2.5, 1.0, color(current_palette().edge_soft));
            }
        };
        match range {
            OverviewHeatRange::Year => {
                let grid = Rect::new(
                    left.x + 18.0,
                    left.y + 15.0,
                    (left.w - 18.0).max(1.0),
                    (left.h - 15.0).max(1.0),
                );
                let pitch = (grid.w / 53.0).min(grid.h / 7.0);
                let cell = (pitch * 0.78).max(2.0);
                let ox = grid.x + (grid.w - pitch * 53.0).max(0.0) * 0.5 + (pitch - cell) * 0.5;
                let oy = grid.y + (grid.h - pitch * 7.0).max(0.0) * 0.5 + (pitch - cell) * 0.5;
                for (row, label) in [(0, "一"), (2, "三"), (4, "五")] {
                    self.c.draw_text(
                        self.fonts,
                        label,
                        (left.x, oy + row as f32 * pitch),
                        10.0,
                        false,
                        fg_3(),
                    );
                }
                let mut month_x = f32::NEG_INFINITY;
                for (index, day) in summary.days.iter().enumerate() {
                    let col = index / 7;
                    let row = index % 7;
                    let rect =
                        Rect::new(ox + col as f32 * pitch, oy + row as f32 * pitch, cell, cell);
                    paint_cell(self, rect, active_levels[index], token_levels[index]);
                    if let Ok(date) = day.date.parse::<NaiveDate>() {
                        if date.day() == 1 && rect.x - month_x >= 28.0 {
                            self.c.draw_text(
                                self.fonts,
                                &format!("{}月", date.month()),
                                (rect.x, left.y),
                                10.0,
                                false,
                                fg_3(),
                            );
                            month_x = rect.x;
                        }
                        if date <= Local::now().date_naive() {
                            if date == selected {
                                self.c.stroke_rrect(rect, 2.5, 1.5, fg());
                            }
                            if self.hovered(rect) {
                                self.c.stroke_rrect(rect, 2.5, 1.5, cyan());
                            }
                            let tip = if day.active_seconds <= 0.0 && day.token_total == 0 {
                                format!("{} · 无记录", date)
                            } else {
                                format!(
                                    "{} · 屏幕 {} · Token {}",
                                    date,
                                    format_duration(day.active_seconds),
                                    format_tokens(day.token_total)
                                )
                            };
                            self.tip(rect, tip);
                            self.hit(rect, HitAction::PickDate(date));
                        }
                    }
                }
            }
            OverviewHeatRange::Month => {
                let first = selected.with_day(1).unwrap();
                let days = chrono::Months::new(1);
                let last = first.checked_add_months(days).unwrap() - chrono::Days::new(1);
                let weeks =
                    ((first.weekday().num_days_from_monday() + last.day()) as usize).div_ceil(7);
                let rhythm_w = (left.w * 0.32).max(112.0).min(180.0);
                let cal = Rect::new(left.x, left.y, (left.w - rhythm_w - 28.0).max(1.0), left.h);
                let cell = ((cal.w - 24.0) / 7.0)
                    .min((cal.h - 20.0) / weeks as f32)
                    .max(6.0);
                for (i, label) in ["一", "二", "三", "四", "五", "六", "日"]
                    .iter()
                    .enumerate()
                {
                    self.c.draw_text_centered(
                        self.fonts,
                        label,
                        (cal.x + i as f32 * (cell + 4.0) + cell * 0.5, cal.y + 7.0),
                        10.0,
                        false,
                        fg_3(),
                    );
                }
                for number in 1..=last.day() {
                    let date = first + chrono::Days::new((number - 1) as u64);
                    let slot =
                        first.weekday().num_days_from_monday() as usize + number as usize - 1;
                    let rect = Rect::new(
                        cal.x + (slot % 7) as f32 * (cell + 4.0),
                        cal.y + 17.0 + (slot / 7) as f32 * (cell + 4.0),
                        cell,
                        cell,
                    );
                    let (ai, ti) =
                        day_at(date).map_or((0, 0), |i| (active_levels[i], token_levels[i]));
                    paint_cell(self, rect, ai, ti);
                    self.c.draw_text_centered(
                        self.fonts,
                        &number.to_string(),
                        (
                            rect.x + cell * 0.5,
                            rect.y + cell * 0.5 - cell.min(11.0) * 0.54,
                        ),
                        cell.min(11.0),
                        true,
                        if ai.max(ti) >= 3 { bg_base() } else { fg() },
                    );
                    if date <= Local::now().date_naive() {
                        if date == selected {
                            self.c.stroke_rrect(rect, 2.5, 1.5, fg());
                        }
                        if self.hovered(rect) {
                            self.c.stroke_rrect(rect, 2.5, 1.5, cyan());
                        }
                        let day = day_at(date).map(|i| &summary.days[i]);
                        let tip = day.map_or_else(
                            || format!("{} · 无记录", date),
                            |d| {
                                if d.active_seconds <= 0.0 && d.token_total == 0 {
                                    format!("{} · 无记录", date)
                                } else {
                                    format!(
                                        "{} · 屏幕 {} · Token {}",
                                        date,
                                        format_duration(d.active_seconds),
                                        format_tokens(d.token_total)
                                    )
                                }
                            },
                        );
                        self.tip(rect, tip);
                        self.hit(rect, HitAction::PickDate(date));
                    }
                }
                let rhythm = Rect::new(cal.x + cal.w + 24.0, left.y, rhythm_w, left.h);
                self.c.draw_text(
                    self.fonts,
                    "周节奏",
                    (rhythm.x, rhythm.y + 1.0),
                    12.0,
                    true,
                    fg_2(),
                );
                let week_data: Vec<(f64, u64)> = (0..weeks)
                    .map(|week| {
                        summary
                            .days
                            .iter()
                            .filter_map(|day| {
                                let date = day.date.parse::<NaiveDate>().ok()?;
                                let slot = first.weekday().num_days_from_monday() as usize
                                    + date.day() as usize
                                    - 1;
                                (slot / 7 == week).then_some((day.active_seconds, day.token_total))
                            })
                            .fold((0.0, 0), |(s, t), (ds, dt)| (s + ds, t + dt))
                    })
                    .collect();
                let max_week_seconds = week_data.iter().map(|(s, _)| *s).fold(1.0, f64::max);
                for week in 0..weeks {
                    let y = rhythm.y
                        + 20.0
                        + week as f32 * ((rhythm.h - 22.0) / weeks as f32).max(12.0);
                    let (seconds, total_tokens) = week_data[week];
                    let screen_text = format_duration(seconds);
                    let token_text = format_tokens(total_tokens);
                    let token_w = self.fonts.measure(&token_text, 9.0, true);
                    let bar_x = rhythm.x + 40.0;
                    let bar_right = rhythm.x + rhythm.w - token_w - 48.0;
                    let bar_w = (bar_right - bar_x).max(0.0);
                    if bar_w >= 12.0 {
                        self.c
                            .fill_rrect(Rect::new(bar_x, y + 2.0, bar_w, 5.0), 2.5, track_bg());
                        self.c.fill_rrect(
                            Rect::new(
                                bar_x,
                                y + 2.0,
                                bar_w * (seconds / max_week_seconds) as f32,
                                5.0,
                            ),
                            2.5,
                            color(current_palette().heat[3]),
                        );
                    }
                    self.c.draw_text(
                        self.fonts,
                        &format!("第{}周", week + 1),
                        (rhythm.x, y - 1.0),
                        10.0,
                        false,
                        fg_3(),
                    );
                    self.c.draw_text_right(
                        self.fonts,
                        &screen_text,
                        (rhythm.x + rhythm.w - token_w - 8.0, y - 1.0),
                        9.0,
                        true,
                        fg_2(),
                    );
                    self.c.draw_text_right(
                        self.fonts,
                        &token_text,
                        (rhythm.x + rhythm.w, y - 1.0),
                        9.0,
                        true,
                        token_heat_ramp()[4],
                    );
                }
            }
        }
        let screen = format_duration(summary.total_active_seconds);
        let token = format_tokens(summary.total_tokens);
        let row_font = if right.h >= 100.0 { 16.0 } else { 13.0 };
        self.c
            .fill_circle(right.x + 5.0, right.y + 9.0, 3.0, accent());
        self.c.draw_text(
            self.fonts,
            &format!("屏幕 {}", screen),
            (right.x + 14.0, right.y + 2.0),
            row_font,
            true,
            fg(),
        );
        self.c
            .fill_circle(right.x + 5.0, right.y + 31.0, 3.0, token_heat_ramp()[4]);
        self.c.draw_text(
            self.fonts,
            &format!("Token {}", token),
            (right.x + 14.0, right.y + 24.0),
            row_font,
            true,
            fg(),
        );
        self.c.draw_text(
            self.fonts,
            &format!(
                "协同 {} 天 · 达标 {} 天",
                summary.synergy_days, summary.goal_met_days
            ),
            (
                right.x,
                right.y + if right.h >= 100.0 { 52.0 } else { 46.0 },
            ),
            10.5,
            false,
            fg_3(),
        );
        let legend_y = right.y + if right.h >= 100.0 { 75.0 } else { 64.0 };
        self.c
            .fill_rrect(Rect::new(right.x, legend_y + 2.0, 8.0, 8.0), 2.0, accent());
        self.c.draw_text(
            self.fonts,
            "↖时长",
            (right.x + 16.0, legend_y + 1.0),
            10.0,
            false,
            fg_3(),
        );
        self.c.fill_rrect(
            Rect::new(right.x + 44.0, legend_y + 2.0, 8.0, 8.0),
            2.0,
            token_heat_ramp()[4],
        );
        self.c.draw_text(
            self.fonts,
            "↘Token",
            (right.x + 56.0, legend_y + 1.0),
            10.0,
            false,
            fg_3(),
        );
    }

    /// Category distribution ring + interactive legend (clicking legend filters Apps view!).
    /// Category distribution ring + interactive legend (clicking legend filters Apps view!).
    pub fn category_donut(
        &mut self,
        card: Rect,
        categories: &[CategoryUsage],
        focus_score: u32,
        active_pct: u32,
    ) {
        let compact = card.w < 300.0;
        let (cx, radius, stroke) = if compact {
            (card.x + 62.0, 42.0, 11.0)
        } else {
            (card.x + 86.0, 54.0, 14.0)
        };
        let cy = card.y + card.h * 0.5 + 14.0;
        self.c.stroke_circle(cx, cy, radius, stroke, track_bg());

        let total: f32 = categories.iter().map(|x| x.seconds as f32).sum();
        if total > 0.0 {
            let mut angle = -std::f32::consts::FRAC_PI_2;
            let gap = if categories.len() > 1 { 0.09 } else { 0.0 };
            for cat in categories {
                let frac = (cat.seconds as f32) / total;
                let sweep = (frac * std::f32::consts::TAU * self.ease - gap).max(0.02);
                self.c.stroke_arc_butt(
                    (cx, cy),
                    radius,
                    angle + gap * 0.5,
                    sweep,
                    stroke,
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

        let lx = cx + radius + if compact { 16.0 } else { 22.0 };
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
