use super::{State, canvas::Rect, theme::*, widgets::*};
use crate::domain::{
    DashboardBundle, TokenRange, day_delta_pct, format_duration as duration,
    format_tokens as tokens,
};
use HitAction::*;
use chrono::{Local, NaiveDate, Timelike};
use tiny_skia::Color;

impl Rect {
    fn columns(self) -> [Self; 2] {
        let w = (self.w - GAP) / 2.;
        [
            Self { w, ..self },
            Self {
                x: self.x + w + GAP,
                w,
                ..self
            },
        ]
    }
    fn below(self, h: f32) -> Self {
        Self {
            y: self.y + h,
            h: self.h - h,
            ..self
        }
    }
}

impl RenderCtx<'_, '_> {
    pub(super) fn button(&mut self, r: Rect, text: &str, active: bool, action: HitAction) {
        let hot = active || self.hovered(r);
        self.c.surface(
            r,
            if active {
                Surface::Selected
            } else if hot {
                Surface::Hover
            } else {
                Surface::Pill
            },
        );
        let label = self.fonts.truncate_to_width(text, 14., true, r.w - 10.);
        self.c.draw_text_centered(
            self.fonts,
            &label,
            (r.x + r.w / 2., r.y + r.h / 2. - 8.),
            14.,
            true,
            if hot { accent() } else { fg() },
        );
        self.hit(r, action);
    }
    fn panel(&mut self, r: Rect, label: &str, detail: &str, icon: u8) -> Rect {
        self.c.draw_card(r, R_CARD, false);
        let chip = self.fonts.truncate_to_width(detail, 11.5, true, r.w * 0.48);
        self.card_header(r, label, &chip, true, icon);
        r.inset(16., 8.).below(43.)
    }
    fn rail(&mut self, h: f32, s: &State) {
        self.c
            .surface(Rect::new(PAD, PAD, RAIL_W, h - 2. * PAD), Surface::Rail);
        self.c.draw_icon_clock(52., 50., 14., accent());
        let step = ((h - 164.) / View::ALL.len() as f32).min(NAV_H + NAV_GAP);
        for (i, view) in View::ALL.into_iter().enumerate() {
            let y = PAD + RAIL_W + i as f32 * step;
            let r = Rect::new(PAD + (RAIL_W - NAV_W) / 2., y, NAV_W, NAV_H);
            let selected = s.view == view;
            let color = if selected { accent() } else { fg_2() };
            if selected || self.hovered(r) {
                self.c.surface(
                    r,
                    if selected {
                        Surface::Selected
                    } else {
                        Surface::Hover
                    },
                );
            }
            let cy = y + 18.;
            match view {
                View::Overview => self.c.draw_icon_grid(52., cy, 17., color),
                View::Apps => self.c.draw_icon_bars(52., cy, 17., color),
                View::Pages => self.c.draw_icon_globe(52., cy, 9., color),
                View::Tokens => self.c.draw_icon_spark(52., cy, 9., color),
                View::Timeline => self.c.draw_icon_timeline(52., cy, 9., color),
                View::Manage => self.c.draw_icon_pulse(52., cy, 9., color),
                View::Quota => self.c.draw_icon_refresh(52., cy, 8., 0., color),
            }
            self.c.draw_text_centered(
                self.fonts,
                view.label(),
                (52., y + 33.),
                13.,
                selected,
                color,
            );
            self.hit(r, SwitchView(view));
        }
        self.icon_button(
            Rect::new(35., h - 66., 34., 34.),
            false,
            true,
            Close,
            |c, x, y, col| c.draw_icon_close(x, y, 6., col),
        );
    }
    pub(super) fn draw(
        &mut self,
        s: &mut State,
        data: Option<&DashboardBundle>,
        overview_heatmap: Option<&crate::domain::OverviewHeatmapSummary>,
        overview_heatmap_loading: bool,
    ) {
        let pointer = (self.px, self.py);
        if s.calendar.is_some() || s.scheme_open {
            (self.px, self.py) = (-1., -1.);
        }
        let (w, h) = (self.c.logical_width as f32, self.c.logical_height as f32);
        self.rail(h, s);
        let x = PAD + RAIL_W + GAP;
        let right = w - PAD;
        let body = Rect::new(x, PAD + TOPBAR_H, right - x, h - 2. * PAD - TOPBAR_H);
        self.c
            .draw_text(self.fonts, s.view.label(), (x + 4., 22.), 24., true, fg());
        let today = Local::now().date_naive();
        let quota = s.view == View::Quota;
        let loading = if quota { s.quota_loading } else { s.loading };
        let mut status: String = if loading {
            "同步中".to_owned()
        } else {
            String::new()
        };
        if quota && !loading {
            status = if s.date == today {
                "额度快照"
            } else {
                "本地记录"
            }
            .into();
        } else if let Some(d) = data
            && !quota
            && !s.loading
        {
            status = if today == s.date {
                format!(
                    "{}   {}",
                    d.snapshot.status,
                    d.current_meta.as_ref().map_or("", |a| &a.display_name)
                )
            } else {
                "历史记录".into()
            };
            if let Some(t) = &d.snapshot.current_title {
                self.tip(Rect::new(x + 76., 22., body.w - 686., 30.), t.as_str());
            }
        }
        let status = self
            .fonts
            .truncate_to_width(&status, 13., false, body.w - 702.);
        self.c.fill_circle(
            x + 80.,
            35.,
            4.,
            if loading || (!quota && s.message.is_some()) {
                amber()
            } else {
                accent()
            },
        );
        self.c
            .draw_text(self.fonts, &status, (x + 92., 28.), 13., false, fg_2());
        let button = |offset, width| Rect::new(right - offset, 18., width, CONTROL_H);
        let scheme_button = button(584., 72.);
        self.button(scheme_button, "配色", s.scheme_open, ToggleScheme);
        self.tip(scheme_button, "切换配色 · P");
        self.icon_button(button(504., 34.), false, false, PrevDay, |c, x, y, col| {
            c.draw_icon_chevron(x, y, 6., true, col)
        });
        let date_button = button(464., 116.);
        self.button(
            date_button,
            &s.date.to_string(),
            s.date == today,
            ToggleCalendar,
        );
        self.tip(date_button, "打开日历 · C");
        self.icon_button(button(342., 34.), false, false, NextDay, |c, x, y, col| {
            c.draw_icon_chevron(x, y, 6., false, col)
        });
        self.button(button(302., 57.), "今天", false, Today);
        if quota {
            if s.date == today {
                let query = button(239., 205.);
                self.button(query, "查询最新额度 · R", true, Refresh);
                self.tip(query, "更新官方 Antigravity 和 Magpie 额度");
            }
        } else {
            self.button(
                button(239., 110.),
                &format!("目标 {}h", s.config.daily_goal_hours),
                true,
                CycleDailyGoal,
            );
            if data.is_some() {
                self.button(button(123., 79.), "导出 CSV", false, ExportCsv);
            }
            self.icon_button(
                button(34., 34.),
                s.loading,
                false,
                Refresh,
                |c, x, y, col| c.draw_icon_refresh(x, y, 8., 0., col),
            );
        }
        match (s.view, data) {
            (View::Quota, _) => self.quota(body, s),
            (View::Overview, Some(d)) => {
                self.overview(body, s, d, overview_heatmap, overview_heatmap_loading)
            }
            (View::Apps, Some(d)) => self.apps(body, s, d),
            (View::Pages, Some(d)) => self.pages(body, s, d),
            (View::Tokens, Some(d)) => self.tokens(body, s, d),
            (View::Timeline, Some(d)) => self.timeline(body, s, d),
            (View::Manage, Some(d)) => self.manage(body, s, d),
            (_, None) => {
                self.c.surface(body, Surface::Card);
                self.empty_state(
                    body,
                    if s.loading {
                        "正在读取活动…"
                    } else {
                        "无法读取活动，按 R 重试"
                    },
                )
            }
        }
        if s.scheme_open {
            (self.px, self.py) = pointer;
            self.scheme_picker(s, scheme_button);
            return;
        }
        if let Some(cursor) = s.calendar {
            (self.px, self.py) = pointer;
            self.calendar(cursor, s.date, today, date_button);
            return;
        }
        let tip = self.tips.iter().rev().find(|t| self.hovered(t.rect));
        let message = s.message.as_deref().filter(|_| !quota);
        if let Some(text) = tip.map(|t| t.text.as_str()).or(message) {
            let text = self.fonts.truncate_to_width(text, 14., true, body.w - 44.);
            let width = self.fonts.measure(&text, 14., true) + 24.;
            let (tx, ty) = tip.map_or((x, h - 60.), |t| {
                (
                    (t.rect.x + t.rect.w * 0.5 - width * 0.5).clamp(x, right - width),
                    (t.rect.y - 42.).max(4.),
                )
            });
            let r = Rect::new(tx, ty, width, 34.);
            self.c.surface(r, Surface::Overlay);
            self.c
                .draw_text(self.fonts, &text, (tx + 12., ty + 9.), 14., true, fg());
        }
    }
    fn overview(
        &mut self,
        r: Rect,
        s: &State,
        d: &DashboardBundle,
        overview_heatmap: Option<&crate::domain::OverviewHeatmapSummary>,
        overview_heatmap_loading: bool,
    ) {
        let a = &d.snapshot;
        let t = &d.tokens;
        let f = &d.focus;
        let k = (r.w - 3. * GAP) / 4.;
        let cards = [
            (
                duration(a.active_seconds),
                "活跃时长",
                accent(),
                View::Timeline,
            ),
            (
                duration(f.longest_streak_seconds),
                "最长专注",
                indigo(),
                View::Timeline,
            ),
            (
                if t.available {
                    tokens(t.total_tokens)
                } else {
                    "—".into()
                },
                if t.available {
                    "Token"
                } else {
                    "Token · 无数据"
                },
                cyan(),
                View::Tokens,
            ),
            (
                duration(d.web.total_seconds),
                "网页浏览",
                amber(),
                View::Pages,
            ),
        ];
        let band1_h = if r.h >= 600.0 { 74.0 } else { 64.0 };
        for (i, (value, label, accent_color, view)) in cards.iter().enumerate() {
            let delta = if i == 0 && k >= 238. {
                day_delta_pct(a.active_seconds, d.prev_day_seconds)
            } else {
                None
            };
            self.kpi_card(
                Rect::new(r.x + i as f32 * (k + GAP), r.y, k, band1_h),
                value,
                label,
                delta,
                *accent_color,
                row_bg(),
                i as u8,
                Some(SwitchView(*view)),
            );
        }
        let band2_h = if r.h >= 600.0 { 166.0 } else { 130.0 };
        let band2 = Rect::new(r.x, r.y + band1_h + GAP, r.w, band2_h);
        self.overview_heatmap(
            band2,
            overview_heatmap,
            s.date,
            s.overview_heat_mode,
            s.overview_heat_range,
            overview_heatmap_loading,
        );
        let lower = Rect::new(
            r.x,
            band2.y + band2_h + GAP,
            r.w,
            (r.h - band1_h - band2_h - 2. * GAP).max(1.0),
        );
        if r.h >= 600.0 {
            let row_h = (lower.h - GAP) * 0.5;
            let [l, b] = lower.columns();
            let hours_card = Rect { h: row_h, ..l };
            let ring_card = Rect { h: row_h, ..b };
            let hours = self.panel(
                hours_card,
                "分时活跃",
                &format!("空闲 {}", duration(a.idle_seconds)),
                0,
            );
            self.hourly_bars(hours, &a.timeline, now_hour(s.date), false);
            self.panel(
                ring_card,
                "应用分类",
                &format!("{} 个应用", d.apps.len()),
                2,
            );
            let pct = (100. * a.active_seconds / (a.active_seconds + a.idle_seconds).max(1.))
                .round() as u32;
            self.category_donut(ring_card, &d.categories, f.focus_score, pct);
            let apps_card = Rect {
                y: lower.y + row_h + GAP,
                h: lower.h - row_h - GAP,
                ..l
            };
            let trend_card = Rect {
                y: lower.y + row_h + GAP,
                h: lower.h - row_h - GAP,
                ..b
            };
            let apps = self.panel(apps_card, "应用排行", "时长 · 全天占比", 2);
            self.app_rows(apps, &d.apps, None, a.active_seconds, None, &mut 0, true);
            let trend = self.panel(
                trend_card,
                "最近七天",
                &format!("目标 {}h", s.config.daily_goal_hours),
                4,
            );
            let days: Vec<_> = d.week.iter().map(|v| (v.date, v.seconds)).collect();
            self.trend_chart(
                trend,
                &days,
                s.date,
                Some(s.config.daily_goal_seconds()),
                false,
            );
        } else {
            let w1 = lower.w * 0.33;
            let w2 = lower.w * 0.36;
            let h1 = Rect::new(lower.x, lower.y, w1 - GAP * 0.5, lower.h);
            let h2 = Rect::new(h1.x + h1.w + GAP, lower.y, w2 - GAP * 0.5, lower.h);
            let h3 = Rect::new(
                h2.x + h2.w + GAP,
                lower.y,
                (lower.x + lower.w - h2.x - h2.w - GAP).max(1.0),
                lower.h,
            );
            let hours = self.panel(
                h1,
                "分时活跃",
                &format!("空闲 {}", duration(a.idle_seconds)),
                0,
            );
            self.hourly_bars(hours, &a.timeline, now_hour(s.date), false);
            self.panel(h2, "应用分类", &format!("{} 个应用", d.apps.len()), 2);
            let pct = (100. * a.active_seconds / (a.active_seconds + a.idle_seconds).max(1.))
                .round() as u32;
            self.category_donut(h2, &d.categories, f.focus_score, pct);
            let apps = self.panel(
                h3,
                "应用排行",
                if h3.w < 250.0 {
                    "占比"
                } else {
                    "时长 · 全天占比"
                },
                2,
            );
            self.app_rows(apps, &d.apps, None, a.active_seconds, None, &mut 0, true);
        }
    }
    fn apps(&mut self, r: Rect, s: &mut State, d: &DashboardBundle) {
        let [l, b] = r.columns();
        let mut list = self.panel(l, "应用", &duration(d.snapshot.active_seconds), 2);
        if let Some(category) = &s.category {
            self.button(
                Rect { h: 30., ..list },
                &format!("{category}  ×"),
                true,
                FilterCategory(None),
            );
            list = list.below(40.);
        }
        self.app_rows(
            list,
            &d.apps,
            s.category.as_deref(),
            d.snapshot.active_seconds,
            s.selected_app.as_deref(),
            &mut s.scroll[0],
            false,
        );
        let id = s.selected_app.as_deref().unwrap_or("");
        let area = self.panel(b, "窗口标题", id, 0);
        match s.titles.rows.get(id) {
            Some(Ok(titles)) => self.rows(area, titles.len(), &mut s.scroll[1], |ctx, i, row| {
                let t = &titles[i];
                ctx.line(row, &t.title, &duration(t.seconds), fg());
            }),
            Some(Err(error)) => {
                self.empty_state(area, "窗口标题读取失败，按 R 重试");
                self.tip(area, error.as_str());
            }
            None if id.is_empty() => self.empty_state(area, "暂无应用记录"),
            None => self.empty_state(area, "正在读取窗口标题…"),
        }
    }
    fn pages(&mut self, r: Rect, s: &mut State, d: &DashboardBundle) {
        let [l, b] = r.columns();
        let web = &d.web;
        let area = self.panel(l, "网站", &duration(web.total_seconds), 1);
        self.rows(area, web.domains.len(), &mut s.scroll[0], |ctx, i, row| {
            let item = &web.domains[i];
            let active = s.domain.as_ref() == Some(&item.domain);
            ctx.line(
                row,
                &item.domain,
                &format!("{} 次 · {}", item.visits, duration(item.seconds)),
                if active { accent() } else { fg() },
            );
            ctx.hit(row, FilterDomain((!active).then(|| item.domain.clone())));
        });
        let mut area = self.panel(
            b,
            "页面",
            &format!(
                "有声 {} · {} 标签",
                duration(web.audible_seconds),
                web.max_tabs
            ),
            1,
        );
        if let Some(domain) = &s.domain {
            self.button(
                Rect { h: 30., ..area },
                &format!("{domain}  ×"),
                true,
                FilterDomain(None),
            );
            area = area.below(40.);
        }
        let pages: Vec<_> = web
            .pages
            .iter()
            .filter(|p| s.domain.as_ref().is_none_or(|name| name == &p.domain))
            .collect();
        self.rows(area, pages.len(), &mut s.scroll[1], |ctx, i, row| {
            let p = pages[i];
            ctx.line(
                row,
                &p.title,
                &format!("{} 次 · {}", p.visits, duration(p.seconds)),
                fg(),
            );
            ctx.tip(row, p.url.as_str());
        });
    }
    fn tokens(&mut self, r: Rect, s: &mut State, d: &DashboardBundle) {
        let t = &d.tokens;
        let history = s.token_history.as_ref();
        let range = s.token_range;
        let header_h = if r.h >= 600.0 { 44.0 } else { 40.0 };
        let bands = super::token_band_heights(r.h);
        let top = Rect { h: bands[0], ..r };
        let middle = Rect::new(r.x, r.y + bands[0] + GAP, r.w, bands[1]);
        let bottom = Rect::new(r.x, middle.y + bands[1] + GAP, r.w, bands[2]);
        self.c.draw_card(top, R_CARD, false);

        let cy = top.y + header_h * 0.5;
        self.c.draw_icon_spark(top.x + 22.0, cy, 7.5, accent());
        self.c.draw_text(
            self.fonts,
            "Token 消耗",
            (top.x + 37.0, cy - 8.5),
            15.0,
            true,
            fg(),
        );
        let period = match range {
            TokenRange::Day => s.date.to_string(),
            TokenRange::Week => "近 7 天".into(),
            TokenRange::Month => s.date.format("%Y 年 %m 月").to_string(),
            TokenRange::Year => "近一年".into(),
        };
        let period_w = self.fonts.measure(&period, 11.5, true) + 18.0;
        let period_rect = Rect::new(top.x + 145.0, cy - 11.0, period_w, 22.0);
        self.c.surface(period_rect, Surface::Pill);
        self.c.draw_text_centered(
            self.fonts,
            &period,
            (
                period_rect.x + period_rect.w * 0.5,
                period_rect.y + period_rect.h * 0.5 - 11.5 * 0.54,
            ),
            11.5,
            true,
            fg_3(),
        );

        let pill_w = if r.w >= 900.0 { 42.0 } else { 38.0 };
        let pill_h = 26.0;
        let pill_gap = 4.0;
        let pills_x = top.x + top.w - 14.0 - (pill_w * 4.0 + pill_gap * 3.0);
        let pill_y = cy - pill_h * 0.5;
        for (index, value) in [
            TokenRange::Day,
            TokenRange::Week,
            TokenRange::Month,
            TokenRange::Year,
        ]
        .into_iter()
        .enumerate()
        {
            self.button(
                Rect::new(
                    pills_x + index as f32 * (pill_w + pill_gap),
                    pill_y,
                    pill_w,
                    pill_h,
                ),
                value.short_label(),
                range == value,
                SetTokenRange(value),
            );
        }
        let legend_end = pills_x - 14.0;
        let legend_w = if r.w >= 920.0 { 126.0 } else { 50.0 };
        let legend_x = legend_end - legend_w;
        if r.w >= 920.0 {
            self.c
                .draw_text(self.fonts, "少", (legend_x, cy - 5.0), 11.0, false, fg_3());
            for level in 0..5 {
                let square = Rect::new(legend_x + 18.0 + level as f32 * 13.0, cy - 5.0, 10.0, 10.0);
                self.c.fill_rrect(
                    square,
                    2.5,
                    if level == 0 {
                        track_bg()
                    } else {
                        color(current_palette().heat[level])
                    },
                );
                if level == 0 {
                    self.c
                        .stroke_rrect(square, 2.5, 1.0, color(current_palette().edge_soft));
                }
            }
            self.c.draw_text(
                self.fonts,
                "多",
                (legend_x + 86.0, cy - 5.0),
                11.0,
                false,
                fg_3(),
            );
        } else {
            for level in 0..5 {
                let square = Rect::new(legend_x + level as f32 * 10.0, cy - 4.0, 8.0, 8.0);
                self.c.fill_rrect(
                    square,
                    2.0,
                    if level == 0 {
                        track_bg()
                    } else {
                        color(current_palette().heat[level])
                    },
                );
            }
        }

        let body = Rect::new(
            top.x + 16.0,
            top.y + header_h + 8.0,
            (top.w - 32.0).max(1.0),
            (top.h - header_h - 18.0).max(1.0),
        );
        let left_w = body.w * 0.68;
        let left = Rect::new(body.x, body.y, (left_w - 8.0).max(1.0), body.h);
        let divider_x = body.x + left_w;
        self.c.stroke_line(
            divider_x,
            body.y + 4.0,
            divider_x,
            body.y + body.h - 4.0,
            1.0,
            color(current_palette().edge_soft),
        );
        let right = Rect::new(
            divider_x + 9.0,
            body.y,
            (body.x + body.w - divider_x - 9.0).max(1.0),
            body.h,
        );
        if let Some(history) = history {
            if range == TokenRange::Month {
                self.token_month_calendar(left, history, s.date);
            } else {
                self.token_heatmap(left, history, s.date);
            }
        } else {
            self.empty_state(
                left,
                if s.token_history_loading {
                    "正在读取 Token 历史…"
                } else {
                    "暂无 Token 历史"
                },
            );
        }

        let total = history.map_or(t.total_tokens, |h| h.total_tokens);
        let requests = history.map_or(t.requests, |h| h.requests);
        let active_days = history.map_or_else(
            || t.recent_days.iter().filter(|v| v.total_tokens > 0).count() as u32,
            |h| h.active_days,
        );
        let input = history.map_or(t.input_tokens, |h| h.input_tokens);
        let output = history.map_or(t.output_tokens, |h| h.output_tokens);
        let daily_avg =
            history.map_or_else(|| total / active_days.max(1) as u64, |h| h.daily_avg_tokens);
        let peak = history.map_or_else(
            || {
                t.recent_days
                    .iter()
                    .map(|v| v.total_tokens)
                    .max()
                    .unwrap_or(0)
            },
            |h| h.peak_tokens,
        );
        let cache_hit =
            history.map_or(100.0 * t.cache_hit_ratio(), |h| 100.0 * h.cache_hit_ratio());
        let hero_font = if right.h >= 115.0 { 24.0 } else { 20.0 };
        let hero_y = right.y + if right.h >= 115.0 { 4.0 } else { 2.0 };
        let hero = tokens(total);
        self.c
            .draw_text(self.fonts, &hero, (right.x, hero_y), hero_font, true, fg());
        let label_font = if right.h >= 115.0 { 11.0 } else { 10.5 };
        let label_x = (right.x + self.fonts.measure(&hero, hero_font, true) + 8.0).min(
            (right.x + right.w - self.fonts.measure("总消耗", label_font, false)).max(right.x),
        );
        let label_y = hero_y + (hero_font - label_font) * 0.86;
        self.c.draw_text(
            self.fonts,
            "总消耗",
            (label_x, label_y),
            label_font,
            false,
            fg_3(),
        );

        let source = history.map_or(t.source.as_str(), |h| h.source.as_str());
        let source = self.fonts.truncate_to_width(
            source,
            label_font,
            false,
            (right.w - if right.h >= 115.0 { 12.0 } else { 8.0 }).max(1.0),
        );
        let source_y = right.y + if right.h >= 115.0 { 104.0 } else { 68.0 };
        self.c.fill_circle(
            right.x + 3.0,
            source_y + label_font * 0.45,
            3.0,
            if history.is_some_and(|h| !h.available) {
                amber()
            } else {
                accent()
            },
        );
        self.c.draw_text(
            self.fonts,
            &source,
            (right.x + 11.0, source_y),
            label_font,
            false,
            fg_3(),
        );

        if right.h >= 115.0 {
            let primary = if range == TokenRange::Day {
                format!("{} 次请求 · 缓存命中 {:.0}%", requests, cache_hit)
            } else {
                format!("{} 次请求 · {} 活跃天", requests, active_days)
            };
            self.c.draw_text(
                self.fonts,
                &primary,
                (right.x, right.y + 30.0),
                12.0,
                false,
                fg_2(),
            );
            let stat_w = right.w * 0.5;
            let stats = [
                ("输入", input),
                ("输出", output),
                (
                    if range == TokenRange::Day {
                        "缓存读"
                    } else {
                        "日均"
                    },
                    if range == TokenRange::Day {
                        history.map_or(t.cache_read_tokens, |h| h.cache_read_tokens)
                    } else {
                        daily_avg
                    },
                ),
                ("峰值", peak),
            ];
            for (index, (label, value)) in stats.into_iter().enumerate() {
                let x = right.x + (index % 2) as f32 * stat_w;
                let y = right.y + if index < 2 { 52.0 } else { 76.0 };
                self.c
                    .draw_text(self.fonts, label, (x, y), 10.5, false, fg_3());
                let value_x = x + self.fonts.measure(label, 10.5, false) + 6.0;
                self.c
                    .draw_text(self.fonts, &tokens(value), (value_x, y), 12.0, true, fg_2());
            }
            if let Some(peak_date) = history.and_then(|h| h.peak_date.as_deref()) {
                self.tip(
                    Rect::new(right.x + stat_w, right.y + 76.0, stat_w, 20.0),
                    format!("峰值日期 {peak_date}"),
                );
            }
        } else {
            let primary = if range == TokenRange::Day {
                format!("{} 次 · 缓存 {:.0}%", requests, cache_hit)
            } else {
                format!("{} 次 · 活跃 {} 天", requests, active_days)
            };
            self.c.draw_text(
                self.fonts,
                &primary,
                (right.x, right.y + 26.0),
                11.0,
                false,
                fg_2(),
            );
            self.c.draw_text(
                self.fonts,
                &format!("入 {} · 出 {}", tokens(input), tokens(output)),
                (right.x, right.y + 46.0),
                11.0,
                false,
                fg_2(),
            );
        }

        let [middle_left, middle_right] = middle.columns();
        let day_total = history.map_or(t.total_tokens, |h| h.day_total_tokens);
        let distribution = self.panel(
            middle_left,
            "Token 分布",
            &format!("{} · {}", s.date, tokens(day_total)),
            3,
        );
        let hourly = history.map_or(t.hourly_tokens, |h| h.hourly_tokens);
        self.hourly_bars(
            distribution,
            &hourly.map(|n| n as f64),
            now_hour(s.date),
            true,
        );
        let trend_title = match range {
            TokenRange::Month => "本月趋势",
            TokenRange::Year => "近 12 月趋势",
            _ => "最近七天",
        };
        let trend_total = history.map_or(total, |h| h.trend.iter().map(|v| v.total_tokens).sum());
        let trend = self.panel(middle_right, trend_title, &tokens(trend_total), 4);
        if let Some(history) = history {
            self.token_trend_chart(trend, history, s.date);
        } else {
            let days: Vec<_> = t
                .recent_days
                .iter()
                .filter_map(|v| Some((v.date.parse().ok()?, v.total_tokens as f64)))
                .collect();
            self.trend_chart(trend, &days, s.date, None, true);
        }
        let [bottom_left, bottom_right] = bottom.columns();
        let model_in = history.map_or(t.input_tokens, |h| h.input_tokens);
        let model_out = history.map_or(t.output_tokens, |h| h.output_tokens);
        let model_area = self.panel(
            bottom_left,
            "模型",
            &format!("输入 {} · 输出 {}", tokens(model_in), tokens(model_out)),
            3,
        );
        if let Some(history) = history {
            self.rows_with_height(
                model_area,
                history.models.len(),
                &mut s.scroll[0],
                42.,
                36.,
                |ctx, i, row| {
                    let model = &history.models[i];
                    ctx.line(
                        row,
                        &model.model,
                        &format!("{} 次 · {}", model.requests, tokens(model.total_tokens)),
                        fg(),
                    );
                    ctx.tip(
                        row,
                        format!(
                            "{} · 输入 {} · 输出 {}",
                            model.provider,
                            tokens(model.input_tokens),
                            tokens(model.output_tokens)
                        ),
                    );
                },
            );
        } else {
            self.rows_with_height(
                model_area,
                t.models.len(),
                &mut s.scroll[0],
                42.,
                36.,
                |ctx, i, row| {
                    let model = &t.models[i];
                    ctx.line(
                        row,
                        &model.model,
                        &format!("{} 次 · {}", model.requests, tokens(model.total_tokens)),
                        fg(),
                    );
                    ctx.tip(
                        row,
                        format!(
                            "{} · 输入 {} · 输出 {}",
                            model.provider,
                            tokens(model.input_tokens),
                            tokens(model.output_tokens)
                        ),
                    );
                },
            );
        }
        let agent_area = self.panel(
            bottom_right,
            "Agent",
            &format!("缓存命中 {:.0}%", cache_hit),
            2,
        );
        if let Some(history) = history {
            self.rows_with_height(
                agent_area,
                history.agents.len(),
                &mut s.scroll[1],
                42.,
                36.,
                |ctx, i, row| {
                    let agent = &history.agents[i];
                    ctx.line(
                        row,
                        &agent.agent,
                        &format!("{} 次 · {}", agent.requests, tokens(agent.total_tokens)),
                        fg(),
                    );
                },
            );
        } else {
            self.rows_with_height(
                agent_area,
                t.agents.len(),
                &mut s.scroll[1],
                42.,
                36.,
                |ctx, i, row| {
                    let agent = &t.agents[i];
                    ctx.line(
                        row,
                        &agent.agent,
                        &format!("{} 次 · {}", agent.requests, tokens(agent.total_tokens)),
                        fg(),
                    );
                },
            );
        }
    }
    fn quota(&mut self, r: Rect, s: &mut State) {
        let report = match &s.quota {
            Some(Ok(report)) => report,
            other => {
                let area = self.panel(r, "模型与账户额度", "Antigravity · Magpie", 3);
                let msg = match other {
                    Some(Err(error)) => error.as_str(),
                    _ => "正在读取额度…",
                };
                let text = self.fonts.truncate_to_width(msg, 14., false, area.w);
                self.empty_state(area, &text);
                return;
            }
        };
        let total = report.windows().count();
        let area = self.panel(
            r,
            &format!("模型与账户额度  ·  {total} 项"),
            &report.stamp(),
            3,
        );
        let cols = [0., 0.31, 0.53, 0.65, 0.835, 1.];
        let x = |i: usize| area.x + area.w * cols[i] + 12.;
        for (i, label) in [
            "来源 / 账户 / 周期",
            "采样时剩余",
            "窗口已用",
            "当日观测消耗",
            "本地重置时间",
        ]
        .iter()
        .enumerate()
        {
            self.c
                .draw_text(self.fonts, label, (x(i), area.y + 7.), 13., true, fg_2());
        }
        let available = area.h - 102.;
        let count = ((available / 76.) as usize).min(total.max(4)).max(1);
        let step = (available / count as f32).min(112.);
        let height = step * count as f32;
        let start = s.scroll[0].min(total.saturating_sub(count));
        s.scroll[0] = start;
        let ag_count = report
            .antigravity
            .as_ref()
            .map_or(0, |day| day.windows.len());
        for (i, w) in report.windows().skip(start).take(count).enumerate() {
            let row = Rect::new(area.x, area.y + 36. + i as f32 * step, area.w, step - 8.);
            let cy = row.y + row.h * 0.5;
            self.c.surface(
                row,
                if self.hovered(row) {
                    Surface::Hover
                } else {
                    Surface::Row
                },
            );
            let color = match w.balance.remaining_fraction {
                Some(f) if f <= 0.1 => rose(),
                Some(_) => accent(),
                None if w.issue.is_some() => amber(),
                None if w.balance.disabled => fg_3(),
                None => fg(),
            };
            let cells = [
                &w.group,
                &w.remaining(),
                &w.used(),
                &w.observed_usage(),
                &w.reset_label(),
            ];
            for (col, text) in cells.into_iter().enumerate() {
                let size = if col == 1 { 17. } else { 13.5 };
                let width = x(col + 1) - x(col) - 18.;
                let label = self.fonts.truncate_to_width(text, size, true, width);
                if label != *text {
                    self.tip(row, text.as_str());
                }
                let y = if col < 2 { cy - 19. } else { cy - 8. };
                self.c.draw_text(
                    self.fonts,
                    &label,
                    (x(col), y),
                    size,
                    true,
                    if col == 1 { color } else { fg() },
                );
            }
            let source = if start + i < ag_count { "AG" } else { "Magpie" };
            let detail = format!("{source} · {}", w.period());
            let label = self
                .fonts
                .truncate_to_width(&detail, 13., false, x(1) - x(0) - 18.);
            self.c
                .draw_text(self.fonts, &label, (x(0), cy + 4.), 13., false, fg_2());
            if let Some(at) = w.read_at {
                self.tip(
                    row,
                    format!(
                        "{} · {} · 读取于 {}",
                        w.group,
                        detail,
                        at.with_timezone(&Local).format("%m-%d %H:%M")
                    ),
                );
            }
            if w.window != "balance" {
                let bar = Rect::new(x(1), cy + 11., x(2) - x(1) - 32., 5.);
                self.c.fill_rrect(bar, 2.5, track_bg());
                let Some(f) = w.balance.remaining_fraction.filter(|&f| f > 0.) else {
                    continue;
                };
                self.c.fill_rrect(
                    Rect {
                        w: bar.w * f as f32,
                        ..bar
                    },
                    2.5,
                    color,
                );
            }
        }
        let y = area.y + height + 44.;
        let note = match (&report.antigravity, report.warnings.is_empty()) {
            (_, false) => format!("{} · 仅显示可用快照", report.warnings.join(" · ")),
            (Some(day), true) => format!("AG · {}", day.limit_note()),
            (None, true) => "AG 暂无记录".to_owned(),
        };
        self.c
            .draw_text(self.fonts, &note, (x(0), y), 14., true, amber());
        if total > count {
            self.c.draw_text(
                self.fonts,
                &format!("滚动查看  {}–{} / {total}", start + 1, start + count),
                (x(3), y),
                13.,
                true,
                fg_2(),
            );
        }
        self.c.draw_text(
            self.fonts,
            "只累计当天同一窗口内观测到的下降量。不同窗口不可相加，— 表示数据不足。",
            (x(0), y + 24.),
            13.,
            false,
            fg_2(),
        );
    }
    fn timeline(&mut self, r: Rect, s: &mut State, d: &DashboardBundle) {
        let f = &d.focus;
        let area = self.panel(
            r,
            "当日轨迹",
            &format!(
                "{} 次切换 · {} 段专注 · {} 段 ≥15m",
                f.switch_count, f.sessions, f.deep_sessions
            ),
            0,
        );
        // Build once per refresh, only if the timeline is opened. Indices stay valid
        // when the user reassigns an app's category in place.
        if s.timeline_apps.is_empty() && !d.timeline.is_empty() {
            let indices: std::collections::HashMap<_, _> = d
                .apps
                .iter()
                .enumerate()
                .map(|(i, a)| (a.app.as_str(), i))
                .collect();
            s.timeline_apps.extend(
                d.timeline
                    .iter()
                    .map(|block| indices.get(block.app.as_str()).copied()),
            );
        }
        let app_for = |i: usize| s.timeline_apps[i].map(|idx| &d.apps[idx]);
        self.gantt_strip(area, d.date, &d.timeline, app_for);
        self.rows(
            area.below(64.),
            d.timeline.len(),
            &mut s.scroll[0],
            |ctx, i, row| {
                let index = d.timeline.len() - 1 - i;
                let span = &d.timeline[index];
                let name = app_for(index).map_or(&span.app, |a| &a.display_name);
                ctx.line(
                    row,
                    &format!(
                        "{}–{}    {}    {}",
                        fmt_epoch_clock(span.start_epoch),
                        fmt_epoch_clock(span.end_epoch),
                        name,
                        span.title
                    ),
                    &duration(span.seconds),
                    fg(),
                );
                ctx.hit(row, JumpApp(span.app.clone()));
            },
        );
    }
    fn manage(&mut self, r: Rect, s: &mut State, d: &DashboardBundle) {
        let [l, b] = r.columns();
        let area = self.panel(l, "分组与采集器", &d.snapshot.host, 2);
        let n = s.config.groups.len();
        self.rows(
            area,
            n + d.aw.watchers.len(),
            &mut s.scroll[0],
            |ctx, i, row| {
                if let Some(g) = s.config.groups.get(i) {
                    ctx.button(row, g, *g == s.group, SelectGroup(g.clone()));
                } else {
                    let w = &d.aw.watchers[i - n];
                    ctx.line(
                        row,
                        &w.id,
                        &w.state,
                        if w.state == "online" {
                            emerald()
                        } else {
                            amber()
                        },
                    );
                    ctx.tip(
                        row,
                        format!(
                            "{} · {} · {}",
                            w.client,
                            w.hostname,
                            w.age_seconds
                                .map_or("无心跳".into(), |v| duration(v as f64))
                        ),
                    );
                }
            },
        );
        let area = self.panel(b, "应用归类", &s.group, 2);
        self.button(
            Rect { h: 32., ..area },
            "应用推荐分组",
            true,
            RecommendCategories,
        );
        self.rows(
            area.below(44.),
            d.apps.len(),
            &mut s.scroll[1],
            |ctx, i, row| {
                let a = &d.apps[i];
                let checked = a.category == s.group;
                ctx.c.draw_checkbox(
                    Rect::new(row.x + 5., row.y + 10., 19., 19.),
                    checked,
                    accent(),
                );
                ctx.line(
                    Rect {
                        x: row.x + 30.,
                        w: row.w - 30.,
                        ..row
                    },
                    &a.display_name,
                    &a.category,
                    fg(),
                );
                ctx.hit(
                    row,
                    ToggleAppGroup {
                        app: a.app.clone(),
                        group: s.group.clone(),
                    },
                );
            },
        );
    }
    fn rows(
        &mut self,
        r: Rect,
        n: usize,
        offset: &mut usize,
        draw: impl FnMut(&mut Self, usize, Rect),
    ) {
        self.rows_with_height(r, n, offset, 46., 40., draw);
    }
    fn rows_with_height(
        &mut self,
        r: Rect,
        n: usize,
        offset: &mut usize,
        row_step: f32,
        row_height: f32,
        mut draw: impl FnMut(&mut Self, usize, Rect),
    ) {
        let count = (r.h / row_step) as usize;
        *offset = (*offset).min(n.saturating_sub(count));
        if n == 0 {
            self.empty_state(r, "暂无记录");
        }
        for (idx, i) in (*offset..n).take(count).enumerate() {
            let row = Rect::new(r.x, r.y + idx as f32 * row_step, r.w, row_height);
            self.c.surface(
                row,
                if self.hovered(row) {
                    Surface::Hover
                } else {
                    Surface::Row
                },
            );
            draw(self, i, row);
        }
    }
    fn line(&mut self, r: Rect, label: &str, value: &str, color: Color) {
        let value = self.fonts.truncate_to_width(value, 13., true, r.w * 0.46);
        let max = r.w - 36. - self.fonts.measure(&value, 13., true);
        let clipped = self.fonts.truncate_to_width(label, 14., false, max);
        if clipped != label {
            self.tip(r, label);
        }
        self.c.draw_text(
            self.fonts,
            &clipped,
            (r.x + 12., r.y + 12.),
            14.,
            false,
            color,
        );
        self.c.draw_text_right(
            self.fonts,
            &value,
            (r.x + r.w - 12., r.y + 12.),
            13.,
            true,
            fg_2(),
        );
    }
}
fn now_hour(date: NaiveDate) -> Option<usize> {
    let now = Local::now();
    (now.date_naive() == date).then_some(now.hour() as usize)
}

impl RenderCtx<'_, '_> {
    fn scheme_picker(&mut self, s: &State, anchor: Rect) {
        use crate::noctalia::{SCHEME_LABELS, SCHEMES, palette};
        let bounds = Rect::new(
            0.,
            0.,
            self.c.logical_width as f32,
            self.c.logical_height as f32,
        );
        let panel = Rect::new(
            anchor.x + (anchor.w - OVERLAY_W) / 2.,
            anchor.y + anchor.h + OVERLAY_GAP,
            OVERLAY_W,
            OVERLAY_H,
        );
        let (x, y, w) = (
            panel.x + OVERLAY_PAD_X,
            panel.y + OVERLAY_PAD_Y,
            panel.w - 2. * OVERLAY_PAD_X,
        );
        self.hits.clear();
        self.tips.clear();
        self.hit(bounds, ToggleScheme);
        self.hit(panel, SchemePanel);
        self.c
            .fill_rrect(bounds, 0., tint(current_palette().shadow, 130));
        self.c.surface(panel, Surface::Overlay);
        self.c
            .draw_text(self.fonts, "配色", (x + 6., y + 6.), 18., true, fg());
        self.button(
            Rect::new(x + w - 66., y, 66., CONTROL_H),
            "完成",
            true,
            ToggleScheme,
        );
        for (light, label, dx) in [(false, "深色", 0.), (true, "浅色", (w + GAP) / 2.)] {
            self.button(
                Rect::new(x + dx, y + 44., (w - GAP) / 2., CONTROL_H),
                label,
                s.config.light == light,
                SetLight(light),
            );
        }
        for (i, (id, label)) in SCHEMES.into_iter().zip(SCHEME_LABELS).enumerate() {
            let r = Rect::new(x, y + 92. + i as f32 * 44., w, CONTROL_H);
            let selected = s.config.scheme == id;
            self.button(r, label, selected, PickScheme(id));
            let p = palette(id, s.config.light);
            for (j, swatch) in [p.bg, p.card, p.accent].into_iter().enumerate() {
                let cx = x + 18. + j as f32 * 17.;
                self.c
                    .fill_circle(cx, r.y + 17., 7., tint(current_palette().text, 96));
                self.c.fill_circle(cx, r.y + 17., 6., tint(swatch, 255));
            }
            if selected {
                self.c.draw_text(
                    self.fonts,
                    "当前",
                    (x + w - 42., r.y + 10.),
                    12.,
                    true,
                    accent(),
                );
            }
        }
        self.c.draw_text_centered(
            self.fonts,
            "1–5 选配色 · 左右键切换明暗",
            (x + w / 2., y + 314.),
            12.,
            false,
            fg_2(),
        );
    }
}
