use super::{State, canvas::Rect, theme::*, widgets::*};
use crate::domain::{
    DashboardBundle, day_delta_pct, format_duration as duration, format_tokens as tokens,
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
    pub(super) fn draw(&mut self, s: &mut State, data: Option<&DashboardBundle>) {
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
            (View::Overview, Some(d)) => self.overview(body, s, d),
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
    fn overview(&mut self, r: Rect, s: &State, d: &DashboardBundle) {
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
        for (i, (value, label, color, view)) in cards.iter().enumerate() {
            let delta = if i == 0 && k >= 238. {
                day_delta_pct(a.active_seconds, d.prev_day_seconds)
            } else {
                None
            };
            self.kpi_card(
                Rect::new(r.x + i as f32 * (k + GAP), r.y, k, 80.),
                value,
                label,
                delta,
                *color,
                row_bg(),
                i as u8,
                Some(SwitchView(*view)),
            );
        }
        let area = r.below(80. + GAP);
        let [l, b] = area.columns();
        let top = ((area.h - GAP) * 0.48).max(188.);
        let hours = self.panel(
            Rect { h: top, ..l },
            "分时活跃",
            &format!("空闲 {}", duration(a.idle_seconds)),
            0,
        );
        self.hourly_bars(hours, &a.timeline, now_hour(s.date), false);
        let ring = Rect { h: top, ..b };
        self.panel(ring, "应用分类", &format!("{} 个应用", d.apps.len()), 2);
        let pct =
            (100. * a.active_seconds / (a.active_seconds + a.idle_seconds).max(1.)).round() as u32;
        self.category_donut(ring, &d.categories, f.focus_score, pct);
        let apps = self.panel(l.below(top + GAP), "应用排行", "时长 · 全天占比", 2);
        self.app_rows(apps, &d.apps, None, a.active_seconds, None, &mut 0, true);
        let trend = self.panel(
            b.below(top + GAP),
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
        if !t.available {
            let area = self.panel(r, "Token", &t.source, 3);
            let err = self.fonts.truncate_to_width(
                t.error.as_deref().unwrap_or("无数据"),
                13.5,
                false,
                area.w,
            );
            self.empty_state(area, &err);
            return;
        }
        let [l, b] = r.columns();
        let h = r.h * 0.42;
        let area = self.panel(
            Rect { h, ..l },
            "Token 分布",
            &format!("{} · {} 次", tokens(t.total_tokens), t.requests),
            3,
        );
        self.hourly_bars(
            area,
            &t.hourly_tokens.map(|n| n as f64),
            now_hour(s.date),
            true,
        );
        let trend = self.panel(Rect { h, ..b }, "最近七天", &t.source, 4);
        let days: Vec<_> = t
            .recent_days
            .iter()
            .filter_map(|v| Some((v.date.parse().ok()?, v.total_tokens as f64)))
            .collect();
        self.trend_chart(trend, &days, s.date, None, true);
        let area = self.panel(
            l.below(h + GAP),
            "模型",
            &format!(
                "输入 {} · 输出 {}",
                tokens(t.input_tokens),
                tokens(t.output_tokens)
            ),
            3,
        );
        self.rows(area, t.models.len(), &mut s.scroll[0], |ctx, i, row| {
            let m = &t.models[i];
            ctx.line(
                row,
                &m.model,
                &format!("{} 次 · {}", m.requests, tokens(m.total_tokens)),
                fg(),
            );
            ctx.tip(
                row,
                format!(
                    "{} · 输入 {} · 输出 {}",
                    m.provider,
                    tokens(m.input_tokens),
                    tokens(m.output_tokens)
                ),
            );
        });
        let area = self.panel(
            b.below(h + GAP),
            "Agent",
            &format!("缓存命中 {:.0}%", 100. * t.cache_hit_ratio()),
            2,
        );
        self.rows(area, t.agents.len(), &mut s.scroll[1], |ctx, i, row| {
            let a = &t.agents[i];
            ctx.line(
                row,
                &a.agent,
                &format!("{} 次 · {}", a.requests, tokens(a.total_tokens)),
                fg(),
            );
        });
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
        mut draw: impl FnMut(&mut Self, usize, Rect),
    ) {
        let count = (r.h / 46.) as usize;
        *offset = (*offset).min(n.saturating_sub(count));
        if n == 0 {
            self.empty_state(r, "暂无记录");
        }
        for (idx, i) in (*offset..n).take(count).enumerate() {
            let row = Rect::new(r.x, r.y + idx as f32 * 46., r.w, 40.);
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
