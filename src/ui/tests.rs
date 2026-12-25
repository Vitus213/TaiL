use super::canvas::{Frame, Rect};
use super::*;
use crate::domain::*;

fn sample_data(date: NaiveDate) -> DashboardBundle {
    let mut timeline = [0.0; 24];
    timeline[9] = 1800.0;
    timeline[10] = 2700.0;
    timeline[14] = 3200.0;
    let mut hourly_tokens = [0u64; 24];
    hourly_tokens[10] = 420_000;
    hourly_tokens[14] = 890_000;

    DashboardBundle {
        date,
        prev_day_seconds: Some(5400.),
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
                has_icon: true,
                category: "开发".to_owned(),
                seconds: 4800.0,
            },
            EnrichedApp {
                app: "zen".to_owned(),
                display_name: "Zen Browser".to_owned(),
                has_icon: true,
                category: "浏览".to_owned(),
                seconds: 2900.0,
            },
        ],
        categories: vec![
            CategoryUsage {
                apps: 1,
                category: "开发".to_owned(),
                seconds: 4800.0,
            },
            CategoryUsage {
                apps: 1,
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
                ..Default::default()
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
            ..Default::default()
        },
        aw: AwHealth {
            server_online: true,
            server_version: Some("0.13.2".to_owned()),
            server_hostname: Some("apollo".to_owned()),
            error: None,
            watchers: vec![crate::domain::WatcherHealth {
                id: "aw-watcher-window_apollo".to_owned(),
                client: "tailctl".to_owned(),
                kind: "currentwindow".to_owned(),
                hostname: "apollo".to_owned(),
                age_seconds: Some(4),
                state: "online".to_owned(),
            }],
        },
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
    let data = canvas.pixmap.as_ref().data();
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
    let mut c_image = Image::new(320, 80, 1.);
    let mut c = c_image.canvas();
    c.pixmap.fill(bg_base());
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
        (12.0, 20.0),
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

fn rich_history(date: NaiveDate, range: TokenRange) -> TokenHistorySummary {
    let mut heatmap_days = Vec::with_capacity(371);
    for offset in 0..=370u64 {
        let day = date.checked_sub_days(chrono::Days::new(offset)).unwrap();
        let total_tokens = match offset % 17 {
            0 => 0,
            1 => 8_000,
            2 => 42_000,
            3 => 180_000,
            4 => 760_000,
            _ => 1_200_000 + (offset % 11) * 85_000,
        };
        heatmap_days.push(TokenDayUsage {
            date: day.to_string(),
            requests: if total_tokens == 0 {
                0
            } else {
                24 + offset % 91
            },
            total_tokens,
            input_tokens: total_tokens / 5,
            output_tokens: total_tokens / 12,
            cache_read_tokens: total_tokens / 2,
            cache_write_tokens: total_tokens / 20,
        });
    }
    let trend = match range {
        TokenRange::Day | TokenRange::Week => heatmap_days.iter().take(7).rev().cloned().collect(),
        TokenRange::Month => (1..=31)
            .map(|day| TokenDayUsage {
                date: format!("2026-12-{day:02}"),
                requests: 24 + day as u64,
                total_tokens: 180_000 + day as u64 * 12_000,
                input_tokens: 36_000,
                output_tokens: 15_000,
                cache_read_tokens: 90_000,
                cache_write_tokens: 6_000,
            })
            .collect(),
        TokenRange::Year => (1..=12)
            .map(|month| TokenDayUsage {
                date: format!("2026-{month:02}"),
                requests: 700 + month as u64 * 17,
                total_tokens: 18_000_000 + month as u64 * 4_200_000,
                input_tokens: 4_000_000,
                output_tokens: 1_500_000,
                cache_read_tokens: 10_000_000,
                cache_write_tokens: 500_000,
            })
            .collect(),
    };
    let hourly_tokens = std::array::from_fn(|hour| {
        if (8..=21).contains(&hour) {
            (hour as u64 + 1) * 31_000
        } else {
            3_000
        }
    });
    TokenHistorySummary {
        date: date.to_string(),
        range,
        range_start: date
            .checked_sub_days(chrono::Days::new(6))
            .unwrap()
            .to_string(),
        range_end: date.to_string(),
        source: "magpie@j1900 + agy".into(),
        available: true,
        error: None,
        requests: 1_824,
        input_tokens: 18_400_000,
        output_tokens: 6_200_000,
        cache_read_tokens: 42_600_000,
        cache_write_tokens: 1_100_000,
        total_tokens: 68_300_000,
        active_days: 27,
        daily_avg_tokens: 2_529_629,
        peak_date: Some(date.to_string()),
        peak_tokens: 4_860_000,
        heatmap_days,
        trend,
        models: vec![
            TokenModelUsage {
                model: "gpt-6.3-astra".into(),
                provider: "magpie".into(),
                requests: 620,
                input_tokens: 7_400_000,
                output_tokens: 2_800_000,
                cache_read_tokens: 18_000_000,
                cache_write_tokens: 300_000,
                total_tokens: 28_500_000,
            },
            TokenModelUsage {
                model: "claude-opus-4-6".into(),
                provider: "magpie".into(),
                requests: 420,
                input_tokens: 4_000_000,
                output_tokens: 1_600_000,
                cache_read_tokens: 11_000_000,
                cache_write_tokens: 250_000,
                total_tokens: 16_850_000,
            },
            TokenModelUsage {
                model: "gemini-3.5-pro".into(),
                provider: "agy".into(),
                requests: 390,
                input_tokens: 3_800_000,
                output_tokens: 1_000_000,
                cache_read_tokens: 9_000_000,
                cache_write_tokens: 300_000,
                total_tokens: 14_100_000,
            },
            TokenModelUsage {
                model: "glm-5.4".into(),
                provider: "magpie".into(),
                requests: 210,
                input_tokens: 2_100_000,
                output_tokens: 800_000,
                cache_read_tokens: 4_600_000,
                cache_write_tokens: 150_000,
                total_tokens: 7_650_000,
            },
        ],
        agents: vec![
            TokenAgentUsage {
                agent: "antigravity-cli".into(),
                requests: 510,
                total_tokens: 18_200_000,
            },
            TokenAgentUsage {
                agent: "omp".into(),
                requests: 480,
                total_tokens: 16_100_000,
            },
            TokenAgentUsage {
                agent: "codex".into(),
                requests: 430,
                total_tokens: 14_600_000,
            },
            TokenAgentUsage {
                agent: "claude-code".into(),
                requests: 280,
                total_tokens: 9_400_000,
            },
        ],
        hourly_tokens,
        day_total_tokens: 4_860_000,
        day_requests: 126,
    }
}

fn install_history(app: &mut App, range: TokenRange) {
    app.state.token_history = Some(rich_history(app.state.date, range));
    app.state.token_range = range;
    app.state.view = View::Tokens;
}
fn install_overview(app: &mut App, range: OverviewHeatRange) {
    let history = rich_history(app.state.date, TokenRange::Year);
    let active = (0..=370u64)
        .map(|offset| {
            let day = app
                .state
                .date
                .checked_sub_days(chrono::Days::new(offset))
                .unwrap();
            (day, 1800.0 + (offset % 9) as f64 * 900.0)
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    app.overview_heatmap = Some(OverviewHeatmapSummary::build(
        app.state.date,
        range,
        app.state.config.daily_goal_seconds(),
        &active,
        &history.heatmap_days,
        "test",
        true,
    ));
    app.state.overview_heat_range = range;
    app.state.overview_heat_mode = OverviewHeatMode::Dual;
    app.state.view = View::Overview;
}

#[test]
fn fill_rrect_diag_preserves_halves_and_smooths_the_split_at_hidpi() {
    for scale in [1.25, 2.0] {
        let mut image = Image::new(40, 40, scale);
        let mut canvas = image.canvas();
        canvas.pixmap.fill(bg_base());
        let red = tiny_skia::Color::from_rgba8(240, 40, 40, 255);
        let blue = tiny_skia::Color::from_rgba8(40, 80, 240, 255);
        canvas.fill_rrect_diag(Rect::new(4.0, 4.0, 24.0, 24.0), 2.0, red, blue);
        let w = canvas.phys_width() as usize;
        let px = |x: usize, y: usize| {
            let i = (y * w + x) * 4;
            &canvas.pixmap.as_ref().data()[i..i + 4]
        };
        assert!(px((6.0 * scale) as usize, (6.0 * scale) as usize)[0] > 150);
        assert!(px((25.0 * scale) as usize, (25.0 * scale) as usize)[2] > 150);
        let center = px((16.0 * scale) as usize, (16.0 * scale) as usize);
        assert!(
            center[0] > 40 && center[2] > 40,
            "diagonal must blend at {scale}x"
        );
    }
}

#[test]
fn overview_heatmap_renders_bands_and_preserves_data_on_mode_and_range_switches() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
    for (width, height, scale) in [(1220, 800, 1.25), (860, 560, 2.0)] {
        for range in [OverviewHeatRange::Year, OverviewHeatRange::Month] {
            let mut app = fixture(date);
            install_overview(&mut app, range);
            let mut image = Image::new(width, height, scale);
            app.render(&mut image.canvas());
            let body = Rect::new(100.0, 72.0, width as f32 - 116.0, height as f32 - 88.0);
            let b1 = if body.h >= 600.0 { 74.0 } else { 64.0 };
            let b2 = if body.h >= 600.0 { 166.0 } else { 130.0 };
            let band2 = Rect::new(body.x, body.y + b1 + GAP, body.w, b2);
            let lower = Rect::new(
                body.x,
                band2.y + b2 + GAP,
                body.w,
                body.h - b1 - b2 - 2.0 * GAP,
            );
            assert!(count_frame_ink(&image.canvas(), Rect::new(body.x, body.y, body.w, b1)) > 300);
            assert!(count_frame_ink(&image.canvas(), band2) > 300);
            assert!(count_frame_ink(&image.canvas(), lower) > 300);
            for mode in [
                OverviewHeatMode::Dual,
                OverviewHeatMode::Screen,
                OverviewHeatMode::Tokens,
            ] {
                assert!(
                    app.hits
                        .iter()
                        .any(|h| h.action == HitAction::SetOverviewHeatMode(mode))
                );
                app.act(HitAction::SetOverviewHeatMode(mode)).unwrap();
                assert!(app.overview_heatmap.is_some());
            }
            let target = if range == OverviewHeatRange::Year {
                OverviewHeatRange::Month
            } else {
                OverviewHeatRange::Year
            };
            assert!(
                app.hits
                    .iter()
                    .any(|h| h.action == HitAction::SetOverviewHeatRange(target))
            );
            app.act(HitAction::SetOverviewHeatRange(target)).unwrap();
            assert!(app.overview_heatmap.is_some());
            assert!(
                app.hits
                    .iter()
                    .any(|h| matches!(h.action, HitAction::PickDate(_)))
            );
            assert!(app.hits.iter().all(|h| h.rect.x >= 0.0
                && h.rect.y >= 0.0
                && h.rect.x + h.rect.w <= width as f32
                && h.rect.y + h.rect.h <= height as f32));
        }
    }
}

#[test]
#[ignore]
fn render_overview_heatmap_previews_to_scratch() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
    let dir = std::env::var("TAILCTL_PREVIEW_DIR").unwrap_or_else(|_| {
        "/home/vitus/.gemini/antigravity-cli/brain/2d772ca2-0833-452c-a12f-3d45f1719251/scratch"
            .into()
    });
    std::fs::create_dir_all(&dir).unwrap();
    for (name, width, height, scale, range) in [
        (
            "overview-dual-1220.png",
            1220,
            800,
            1.25,
            OverviewHeatRange::Year,
        ),
        (
            "overview-month-1220.png",
            1220,
            800,
            1.25,
            OverviewHeatRange::Month,
        ),
        (
            "overview-dual-860.png",
            860,
            560,
            2.0,
            OverviewHeatRange::Year,
        ),
    ] {
        let mut app = fixture(date);
        install_overview(&mut app, range);
        let mut image = Image::new(width, height, scale);
        app.render(&mut image.canvas());
        image
            .save_png(&std::path::Path::new(&dir).join(name).to_string_lossy())
            .unwrap();
    }
}

fn token_band_rects(width: u32, height: u32) -> [Rect; 3] {
    let body = Rect::new(100., 72., width as f32 - 116., height as f32 - 88.);
    let bands = token_band_heights(body.h);
    [
        Rect::new(body.x, body.y, body.w, bands[0]),
        Rect::new(body.x, body.y + bands[0] + GAP, body.w, bands[1]),
        Rect::new(
            body.x,
            body.y + bands[0] + GAP + bands[1] + GAP,
            body.w,
            bands[2],
        ),
    ]
}

fn count_frame_ink(canvas: &Canvas, rect: Rect) -> usize {
    let w = canvas.phys_width() as usize;
    let s = canvas.scale;
    let data = canvas.pixmap.as_ref().data();
    let x0 = (rect.x.max(0.) * s) as usize;
    let x1 = ((rect.x + rect.w).min(canvas.logical_width as f32) * s) as usize;
    let y0 = (rect.y.max(0.) * s) as usize;
    let y1 = ((rect.y + rect.h).min(canvas.logical_height as f32) * s) as usize;
    let bg = bg_base();
    let expected = [bg.red(), bg.green(), bg.blue()].map(|v| (v * 255.).round() as u8);
    data.chunks_exact(4)
        .enumerate()
        .filter(|(i, px)| {
            let x = i % w;
            let y = i / w;
            x >= x0
                && x < x1
                && y >= y0
                && y < y1
                && px[3] > 16
                && (px[0].abs_diff(expected[0]) > 3
                    || px[1].abs_diff(expected[1]) > 3
                    || px[2].abs_diff(expected[2]) > 3)
        })
        .count()
}

#[test]
fn token_ranges_render_three_bands_at_both_hidpi_sizes_and_themes() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
    for (width, height, scale) in [(1220, 800, 1.25), (860, 560, 2.0)] {
        for range in [
            TokenRange::Day,
            TokenRange::Week,
            TokenRange::Month,
            TokenRange::Year,
        ] {
            let mut app = fixture(date);
            install_history(&mut app, range);
            let mut dark = Image::new(width, height, scale);
            app.state.config.light = false;
            app.render(&mut dark.canvas());
            let bands = token_band_rects(width, height);
            for band in bands {
                assert!(
                    count_frame_ink(&dark.canvas(), band) > 300,
                    "{range:?} {width}x{height} band {band:?} has insufficient ink"
                );
            }
            let dark_bytes = dark.pixels_rgba8().to_vec();
            let mut light = Image::new(width, height, scale);
            app.state.config.light = true;
            app.render(&mut light.canvas());
            assert_ne!(
                dark_bytes,
                light.pixels_rgba8(),
                "light and dark token frames must differ"
            );
            assert!(
                count_bright_text_pixels(&light.canvas(), bands[0]) > 100,
                "Chinese/ASCII overview text missing for {range:?}"
            );
        }
    }
}

#[test]
fn token_range_hitboxes_keep_activity_data_and_heatmap_selection() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
    let mut app = fixture(date);
    install_history(&mut app, TokenRange::Day);
    let data_ptr = app.data.as_ref().unwrap().date;
    let mut image = Image::new(1220, 800, 1.25);
    for range in [
        TokenRange::Day,
        TokenRange::Week,
        TokenRange::Month,
        TokenRange::Year,
    ] {
        app.render(&mut image.canvas());
        let hit = app
            .hits
            .iter()
            .find(|hit| hit.action == HitAction::SetTokenRange(range))
            .expect("missing token range pill");
        assert!(hit.rect.y < 72. + 44. && hit.rect.y >= 72.);
        app.act(hit.action.clone()).unwrap();
        assert_eq!(app.state.token_range, range);
        assert_eq!(app.data.as_ref().unwrap().date, data_ptr);
    }
    app.state.token_range = TokenRange::Year;
    app.render(&mut image.canvas());
    assert!(
        app.hits
            .iter()
            .any(|hit| matches!(hit.action, HitAction::PickDate(_)))
    );
    let year_trend = app
        .hits
        .iter()
        .find(|hit| matches!(hit.action, HitAction::PickDate(_)) && hit.rect.y >= 274.)
        .expect("Year trend must expose monthly PickDate bars");
    assert!(matches!(
        app.hit_test(
            year_trend.rect.x + year_trend.rect.w / 2.,
            year_trend.rect.y + 4.
        ),
        Some(HitAction::PickDate(_))
    ));
}

#[test]
fn token_scroll_ignores_band_one_and_scrolls_band_three_columns() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
    let mut app = fixture(date);
    install_history(&mut app, TokenRange::Year);
    app.scroll_at((200., 100.), 1, 1220., 800.);
    assert_eq!(app.state.scroll, [0, 0]);
    app.scroll_at((200., 620.), 1, 1220., 800.);
    assert_eq!(app.state.scroll, [1, 0]);
    app.scroll_at((1_000., 620.), 1, 1220., 800.);
    assert_eq!(app.state.scroll, [1, 1]);
}

#[test]
fn token_trend_hitboxes_follow_ascending_dates() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
    for range in [
        TokenRange::Day,
        TokenRange::Week,
        TokenRange::Month,
        TokenRange::Year,
    ] {
        let mut app = fixture(date);
        install_history(&mut app, range);
        let mut image = Image::new(1220, 800, 1.25);
        app.render(&mut image.canvas());
        let trend_hits: Vec<_> = app
            .hits
            .iter()
            .filter_map(|hit| match &hit.action {
                HitAction::PickDate(day) if hit.rect.y >= 274.0 => Some((hit.rect.x, *day)),
                _ => None,
            })
            .collect();
        assert_eq!(trend_hits.len(), history_trend_len(range));
        assert!(
            trend_hits
                .windows(2)
                .all(|window| window[0].0 < window[1].0 && window[0].1 < window[1].1),
            "{range:?}: {trend_hits:?}"
        );
    }
}

fn history_trend_len(range: TokenRange) -> usize {
    match range {
        TokenRange::Day | TokenRange::Week => 7,
        TokenRange::Month => 31,
        TokenRange::Year => 12,
    }
}

#[test]
#[ignore]
fn render_token_heatmap_previews_to_scratch() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
    let dir = std::env::var("TAILCTL_PREVIEW_DIR").unwrap_or_else(|_| {
        "/home/vitus/.gemini/antigravity-cli/brain/2d772ca2-0833-452c-a12f-3d45f1719251/scratch"
            .into()
    });
    std::fs::create_dir_all(&dir).unwrap();
    for (name, width, height, scale, range) in [
        ("preview-year-1220.png", 1220, 800, 1.25, TokenRange::Year),
        ("preview-month-1220.png", 1220, 800, 1.25, TokenRange::Month),
        ("preview-week-1220.png", 1220, 800, 1.25, TokenRange::Week),
        ("preview-day-860.png", 860, 560, 2.0, TokenRange::Day),
    ] {
        let mut app = fixture(date);
        install_history(&mut app, range);
        let mut image = Image::new(width, height, scale);
        app.render(&mut image.canvas());
        image
            .save_png(&std::path::Path::new(&dir).join(name).to_string_lossy())
            .unwrap();
    }
}

#[test]
fn all_dashboard_views_render_text_and_hit_targets() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
    let mut app = fixture(date);

    for (w, h, scale) in [(1220, 800, 1.), (860, 560, 1.25), (860, 560, 2.)] {
        let mut canvas_image = Image::new(w, h, scale);
        let mut canvas = canvas_image.canvas();
        for view in View::ALL {
            app.state.view = view;
            app.render(&mut canvas);
            assert!(
                app.hits.len() >= 10,
                "view {view:?} should register navigation + topbar hit boxes, got {}",
                app.hits.len()
            );
            assert!(app.hit_test(52., 104.) == Some(HitAction::SwitchView(View::Overview)));
            let stage_ink =
                count_bright_text_pixels(&canvas, Rect::new(104.0, 86.0, 1100.0, 698.0));
            assert!(
                stage_ink > 100,
                "view {view:?} rendered too few text pixels ({stage_ink}); text may be invisible"
            );
        }
    }
}

#[test]
fn hidpi_fractional_scale_renders_at_physical_resolution() {
    let mut fonts = FontEngine::load_system();
    let mut c1_image = Image::new(320, 80, 1.0);
    let mut c1 = c1_image.canvas();
    let mut c2_image = Image::new(320, 80, 1.25);
    let mut c2 = c2_image.canvas();
    assert_eq!((c2.phys_width(), c2.phys_height()), (400, 100));

    c1.pixmap.fill(bg_base());
    c2.pixmap.fill(bg_base());
    c1.draw_text(&mut fonts, "TaiL · 2h 08m", (12.0, 20.0), 18.0, true, fg());
    c2.draw_text(&mut fonts, "TaiL · 2h 08m", (12.0, 20.0), 18.0, true, fg());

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
    render_donut_slices_png(
        &[3600.0, 1800.0, 900.0],
        6300.0,
        &path,
        &DonutOptions {
            size: 136,
            no_labels: false,
            series: None,
        },
    )
    .unwrap();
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
        .as_chunks::<4>()
        .0
        .iter()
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
    let mut app = fixture(date);
    let mut canvas_image = Image::new(1220, 800, 1.25);
    let mut canvas = canvas_image.canvas();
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
    app.act(action.unwrap()).unwrap();
    assert_eq!(app.state.view, View::Apps);
}

fn fixture(date: NaiveDate) -> App {
    let mut app = App::new(
        date,
        Arc::new(IconResolver::new()),
        CategoryConfig::default(),
    );
    app.accept(sample_data(date));
    app.state.titles.rows.insert(
        "so.stencil.tern".to_owned(),
        Ok(vec![TitleUsage {
            title: "tailctl — Rust GUI".to_owned(),
            seconds: 2400.0,
        }]),
    );
    app.state.ease = 1.;
    app
}
#[test]
fn stale_results_and_filter_navigation() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
    let mut app = fixture(date);
    app.act(HitAction::FilterCategory(Some("浏览".into())))
        .unwrap();
    assert_eq!(app.state.view, View::Apps);
    assert_eq!(app.state.selected_app.as_deref(), Some("zen"));
    app.act(HitAction::PrevDay).unwrap();
    app.accept(sample_data(date));
    assert!(app.data.is_none());
    assert_eq!(app.state.date, date.pred_opt().unwrap());
}
#[test]
fn timeline_index_tracks_reordered_and_unranked_apps() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
    let mut app = fixture(date);
    app.act(HitAction::SwitchView(View::Timeline)).unwrap();
    let mut canvas_image = Image::new(860, 560, 1.);
    let mut canvas = canvas_image.canvas();
    let mut data = sample_data(date);
    data.apps.reverse();
    app.accept(data);
    app.render(&mut canvas);
    assert_eq!(app.state.timeline_apps, [Some(1)]);
    let mut next = sample_data(date);
    next.apps.remove(0);
    app.accept(next);
    app.render(&mut canvas);
    assert_eq!(app.state.timeline_apps, [None]);
}

#[test]
fn refreshed_selection_stays_in_the_filtered_category() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
    let mut app = fixture(date);
    app.act(HitAction::FilterCategory(Some("浏览".into())))
        .unwrap();
    let mut next = sample_data(date);
    next.apps[1].category = "开发".into();
    app.accept(next);
    assert!(app.state.selected_app.is_none());
    app.accept(sample_data(date));
    assert_eq!(app.state.selected_app.as_deref(), Some("zen"));
}

#[test]
fn refresh_discards_old_title_responses_even_on_the_same_date() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
    let mut app = fixture(date);
    let previous = app.state.titles.generation;
    app.accept(sample_data(date));
    let titles = &mut app.state.titles;
    assert!(!titles.accept(previous, "zen".into(), Ok(vec![])));
    assert!(titles.accept(
        titles.generation,
        "zen".into(),
        Err(anyhow::anyhow!("offline"))
    ));
    assert_eq!(titles.rows["zen"].as_ref().unwrap_err(), "offline");
}

#[test]
fn compact_hidpi_controls_stay_inside_viewport() {
    let mut app = fixture(NaiveDate::from_ymd_opt(2026, 12, 6).unwrap());
    let mut canvas_image = Image::new(860, 560, 2.0);
    let mut canvas = canvas_image.canvas();
    assert_eq!((canvas.phys_width(), canvas.phys_height()), (1720, 1120));
    for view in View::ALL {
        app.state.view = view;
        app.render(&mut canvas);
        for hit in &app.hits {
            let r = hit.rect;
            assert!(
                r.x >= 0. && r.y >= 0. && r.x + r.w <= 860. && r.y + r.h <= 560.,
                "{view:?} {r:?}"
            );
        }
    }
}
#[test]
fn remaining_rings_show_the_correct_quadrants_and_never_fill_a_disabled_window() {
    let mut day = crate::domain::quota::QuotaDay::sample();
    let row = &mut day.windows[0];
    let mut fonts = FontEngine::load_system();
    for (fraction, disabled, quarter) in [
        (0., false, [false; 4]),
        (0.25, false, [true, false, false, false]),
        (0.75, false, [true, true, true, false]),
        (1., false, [true; 4]),
        (1., true, [false; 4]),
    ] {
        row.balance.remaining_fraction = (!disabled).then_some(fraction);
        row.balance.disabled = disabled;
        let mut image = quota_ring(row, ring_status(row, &[], Local::now()).0, &mut fonts);
        let mut canvas = image.canvas();
        let pixels = canvas.pixmap.pixels_mut();
        let filled = [(83, 21), (83, 83), (21, 83), (21, 21)]
            .map(|(x, y)| pixels[y * 104 + x].alpha() > 180);
        assert_eq!(filled, quarter);
    }
}

#[test]
fn quota_is_reachable_without_activity_data_and_clears_on_date_change() {
    let date = Local::now().date_naive();
    let mut app = fixture(date);
    app.data = None;
    app.act(app.key(KEY_7).unwrap()).unwrap();
    assert_eq!(app.state.view, View::Quota);
    let mut image = Image::new(860, 560, 2.);
    let mut canvas = image.canvas();
    app.state.quota = Some(Ok(crate::domain::quota::QuotaReport {
        magpie: Some(crate::domain::quota::QuotaDay::sample()),
        ..Default::default()
    }));
    app.render(&mut canvas);
    assert!(app.hit_test(52., 455.) == Some(HitAction::SwitchView(View::Quota)));
    assert!(app.hit_test(52., 510.) == Some(HitAction::Close));
    assert!(app.hit_test(664., 35.) == Some(HitAction::Refresh));
    assert!(count_bright_text_pixels(&canvas, Rect::new(120., 150., 700., 180.)) > 100);
    app.act(HitAction::PrevDay).unwrap();
    assert!(app.state.quota.is_none());
    app.render(&mut canvas);
    assert!(app.hit_test(664., 35.).is_none());
}

#[test]
fn every_builtin_category_has_a_distinct_filter_target() {
    let mut app = fixture(NaiveDate::from_ymd_opt(2026, 12, 6).unwrap());
    let categories = &mut app.data.as_mut().unwrap().categories;
    let sample = categories[0].clone();
    *categories = crate::infra::categories::DEFAULT_GROUPS
        .into_iter()
        .chain(["系统", "娱乐"])
        .map(|name| CategoryUsage {
            category: name.into(),
            ..sample.clone()
        })
        .collect();
    app.render(&mut Image::new(860, 560, 1.).canvas());
    let mut last_bottom = 0.;
    for cat in &app.data.as_ref().unwrap().categories {
        let action = HitAction::FilterCategory(Some(cat.category.clone()));
        let r = app
            .hits
            .iter()
            .find(|h| h.action == action)
            .expect("missing category filter")
            .rect;
        assert!(r.y >= last_bottom && app.hit_test(r.x + r.w / 2., r.y + r.h / 2.) == Some(action));
        last_bottom = r.y + r.h;
    }
}

#[test]
fn png_keeps_straight_alpha_and_channel_order() {
    let path = format!("/tmp/tailctl-alpha-{}.png", std::process::id());
    let mut image = Image::new(4, 1, 1.);
    image.canvas().pixmap.data_mut().copy_from_slice(&[
        0, 0, 0, 0, 100, 50, 25, 128, 19, 29, 39, 255, 39, 72, 60, 90,
    ]);
    image.save_png(&path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut buf = [0; 16];
    reader.next_frame(&mut buf).unwrap();
    assert_eq!(
        buf,
        [
            0, 0, 0, 0, 199, 100, 50, 128, 19, 29, 39, 255, 110, 204, 170, 90
        ]
    );
}

#[test]
fn calendar_blocks_background_and_commits_only_on_selection() {
    use HitAction::*;
    let date = NaiveDate::from_ymd_opt(2024, 3, 31).unwrap();
    let leap = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
    let mut app = fixture(date);
    let mut image = Image::new(860, 560, 1.25);
    app.render(&mut image.canvas());
    let open = app.hit_test(440., 35.).unwrap();
    assert!(open == ToggleCalendar);
    app.act(open).unwrap();
    app.act(app.key(KEY_PAGEUP).unwrap()).unwrap();
    assert_eq!(app.state.calendar, Some(leap));
    assert_eq!(app.state.date, date);
    app.render(&mut image.canvas());
    assert!(app.hit_test(52., 178.) == Some(ToggleCalendar));
    assert!(app.tips.is_empty());
    let day = app
        .hits
        .iter()
        .find(|h| h.action == PickDate(leap))
        .unwrap()
        .rect;
    assert!(day.y + day.h < 560. && day.x + day.w < 860.);
    let pick = app
        .hit_test(day.x + day.w / 2., day.y + day.h / 2.)
        .unwrap();
    assert!(pick == PickDate(leap));
    app.act(app.key(KEY_ESC).unwrap()).unwrap();
    assert_eq!(app.state.calendar, None);
    assert!(app.data.is_some());
    app.act(ToggleCalendar).unwrap();
    app.act(app.key(KEY_UP).unwrap()).unwrap();
    assert_eq!(
        app.state.calendar,
        date.checked_sub_days(chrono::Days::new(7))
    );
    app.act(app.key(KEY_ENTER).unwrap()).unwrap();
    assert_eq!(
        app.state.date,
        NaiveDate::from_ymd_opt(2024, 3, 24).unwrap()
    );
    assert!(app.state.calendar.is_none() && app.data.is_none());
}
#[test]
fn wayland_pixels_preserve_premultiplied_alpha() {
    let mut canvas_image = Image::new(2, 1, 1.);
    let mut canvas = canvas_image.canvas();
    canvas
        .pixmap
        .data_mut()
        .copy_from_slice(&[10, 20, 30, 40, 0, 1, 200, 255]);
    canvas.convert_to_argb8888();
    let output = canvas.pixmap.as_ref().data();
    assert_eq!(output, &[30, 20, 10, 40, 200, 1, 0, 255]);
}

#[test]
fn borrowed_frame_matches_offscreen_drawing_at_fractional_scale() {
    let mut frame = Frame::new(860, 560, 1.25);
    let mut shm = vec![0; 1075 * 700 * 4];
    let mut app = fixture(NaiveDate::from_ymd_opt(2026, 12, 6).unwrap());
    let mut image = Image::new(860, 560, 1.25);
    app.render(&mut image.canvas());
    app.render(&mut frame.canvas(&mut shm).unwrap());
    assert_eq!(shm.as_slice(), image.canvas().pixmap.as_ref().data());
    assert!(frame.canvas(&mut shm[..100]).is_none());
}

#[test]
fn spare_buffers_are_reclaimed_only_after_release() {
    assert_eq!(wayland::spare_slot([true, true]), None);
    assert_eq!(wayland::spare_slot([true, false]), Some(1));
    assert_eq!(wayland::spare_slot([false, true]), Some(0));
    assert_eq!(wayland::spare_slot([false, false]), Some(1));
}

#[test]
fn compositor_owns_busy_slots() {
    assert_eq!(wayland::free_slot([true, true]), None);
    assert_eq!(wayland::free_slot([true, false]), Some(1));
}

#[test]
fn noctalia_card_keeps_a_directional_reflection_and_legible_glyphs() {
    let mut fonts = FontEngine::load_system();
    for scale in [1.25, 2.] {
        let mut image = Image::new(320, 128, scale);
        let mut c = image.canvas();
        c.pixmap.fill(bg_base());
        c.draw_card(Rect::new(8., 8., 304., 112.), R_CARD, false);
        let px = |y: f32| {
            c.pixmap
                .as_ref()
                .pixel((160. * scale) as u32, (y * scale) as u32)
                .unwrap()
                .blue()
        };
        assert!(
            px(18.) > px(110.) + 4,
            "missing glass reflection at {scale}"
        );
        for (y, text) in [(25., "TaiL 2h 08m"), (70., "今日活跃")] {
            c.draw_text(&mut fonts, text, (28., y), 18., true, fg());
            let ink = count_bright_text_pixels(&c, Rect::new(28., y, 200., 28.));
            assert!(ink as f32 > 80. * scale * scale, "{text} at {scale}: {ink}");
        }
    }
}

#[test]
fn noctalia_gallery() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
    let Some(dir) = std::env::var_os("TAIL_TEST_SCREENSHOT_DIR") else {
        return;
    };
    let mut app = fixture(date);
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    app.state.quota = Some(Ok(crate::domain::quota::QuotaReport {
        magpie: Some(crate::domain::quota::QuotaDay::sample()),
        ..Default::default()
    }));
    let save = |app: &mut App, name: &str| {
        let mut image = Image::new(1220, 800, 1.);
        app.render(&mut image.canvas());
        image
            .save_png(dir.join(format!("{name}.png")).to_str().unwrap())
            .unwrap();
    };
    for view in View::ALL {
        app.state.view = view;
        save(&mut app, &format!("{view:?}"));
    }
    app.state.view = View::Overview;
    app.pointer = (800., 34.);
    save(&mut app, "Tooltip");
    app.act(HitAction::ToggleCalendar).unwrap();
    save(&mut app, "Calendar");
}

#[test]
fn noctalia_window_and_calendar_geometry() {
    use crate::noctalia::*;
    use HitAction::*;
    assert_eq!(
        (WINDOW_W, WINDOW_H, MIN_W, MIN_H),
        (1220., 800., 860., 560.)
    );
    assert_eq!((PAD + RAIL_W + GAP, PAD + TOPBAR_H), (100., 72.));
    assert_eq!((OVERLAY_PAD_X, OVERLAY_PAD_Y, NAV_GAP), (14., 12., 8.));
    let date = NaiveDate::from_ymd_opt(2024, 3, 31).unwrap();
    for (w, h, x) in [(1220, 800, 630.), (860, 560, 270.)] {
        let mut app = fixture(date);
        let mut image = Image::new(w, h, 1.25);
        app.render(&mut image.canvas());
        let nav = app
            .hits
            .iter()
            .find(|h| h.action == SwitchView(View::Overview))
            .unwrap()
            .rect;
        assert_eq!((nav.x, nav.y, nav.w, nav.h), (23., 88., 58., 56.));
        let trigger = app
            .hits
            .iter()
            .find(|h| h.action == ToggleCalendar)
            .unwrap()
            .rect;
        assert_eq!(
            (trigger.x, trigger.y, trigger.w, trigger.h),
            (x + 110., 18., 116., 34.)
        );
        app.act(ToggleCalendar).unwrap();
        app.render(&mut image.canvas());
        let panel = app
            .hits
            .iter()
            .find(|h| h.action == BrowseDate(date))
            .unwrap()
            .rect;
        assert_eq!((panel.x, panel.y, panel.w, panel.h), (x, 62., 336., 360.));
        assert_eq!(panel.y - trigger.y - trigger.h, 10.);
    }
}

#[test]
fn noctalia_schemes_picker() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 6).unwrap();
    let mut app = fixture(date);
    for (w, h, scale) in [(1220, 800, 1.), (860, 560, 1.25), (860, 560, 2.)] {
        let mut image = Image::new(w, h, scale);
        app.render(&mut image.canvas());
        let open = app.hit_test(w as f32 - 558., 35.).expect("配色 control");
        app.act(open.clone()).unwrap();
        app.render(&mut image.canvas());
        assert!(app.hit_test(52., 178.) == Some(open.clone()));
        assert!(app.key(KEY_ESC) == Some(open.clone()));
        assert!(app.key(KEY_C).is_none());
        assert!(app.tips.is_empty());
        assert!(app.hits.iter().filter(|h| h.rect.h == 34.).count() >= 7);
        for id in crate::noctalia::SCHEMES {
            let r = app
                .hits
                .iter()
                .find(|h| h.action == HitAction::PickScheme(id))
                .unwrap()
                .rect;
            let p = crate::noctalia::palette(id, app.state.config.light);
            let c = image.canvas();
            for (i, sample) in [p.bg, p.card | 255, p.accent].into_iter().enumerate() {
                let x = ((r.x + 18. + 17. * i as f32) * scale) as usize;
                let y = ((r.y + 17.) * scale) as usize;
                let at = 4 * (y * c.phys_width() as usize + x);
                assert_eq!(&c.pixmap.as_ref().data()[at..at + 4], &sample.to_be_bytes());
            }
        }
        app.act(open).unwrap();
    }
}

#[test]
fn noctalia_schemes_gallery() {
    use crate::noctalia::{SCHEMES, palette};
    let mut app = fixture(NaiveDate::from_ymd_opt(2026, 12, 6).unwrap());
    let dir = std::env::var_os("TAIL_TEST_SCREENSHOT_DIR").map(std::path::PathBuf::from);
    let mut image = Image::new(1220, 800, 1.);
    for (id, light) in SCHEMES
        .into_iter()
        .flat_map(|s| [(s, false), (s, true)])
        .chain([("default", false)])
    {
        app.state.config.scheme = id.to_owned();
        app.state.config.light = light;
        let mut c = image.canvas();
        app.render(&mut c);
        let p = palette(id, light);
        let data = c.pixmap.as_ref().data();
        assert_eq!(&data[data.len() - 4..], &p.bg.to_be_bytes());
        assert!(data.chunks_exact(4).any(|px| px == p.accent.to_be_bytes()));
        assert_eq!(accent(), color(crate::noctalia::DARK.accent));
        if let Some(dir) = &dir {
            std::fs::create_dir_all(dir).unwrap();
            let mode = if light { "light" } else { "dark" };
            let mut copy = Image::new(1220, 800, 1.);
            copy.canvas().pixmap.data_mut().copy_from_slice(data);
            copy.save_png(dir.join(format!("{id}-{mode}.png")).to_str().unwrap())
                .unwrap();
        }
    }
    if let Some(dir) = dir {
        app.act(HitAction::ToggleScheme).unwrap();
        app.render(&mut image.canvas());
        image
            .save_png(dir.join("Picker.png").to_str().unwrap())
            .unwrap();
    }
}

#[test]
fn noctalia_schemes_restart() {
    use HitAction::*;
    // Exercise the real save path in a child process without changing the suite's environment.
    if std::env::var_os("TAIL_TEST_SCHEME_CHILD").is_none() {
        let path = std::env::temp_dir().join(format!("tail-scheme-{}.json", std::process::id()));
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "ui::tests::noctalia_schemes_restart"])
            .env("TAIL_TEST_SCHEME_CHILD", "1")
            .env("TAILCTL_CATEGORIES_PATH", &path)
            .status()
            .unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(status.success() && saved.contains("lagoon"));
        return;
    }
    let mut app = fixture(NaiveDate::from_ymd_opt(2026, 12, 6).unwrap());
    app.act(ToggleScheme).unwrap();
    let mut image = Image::new(860, 560, 1.25);
    for action in [PickScheme("lagoon"), SetLight(true)] {
        app.render(&mut image.canvas());
        let r = app.hits.iter().find(|h| h.action == action).unwrap().rect;
        let hit = app.hit_test(r.x + r.w / 2., r.y + r.h / 2.).unwrap();
        assert!(hit == action);
        app.act(hit).unwrap();
    }
    let config = CategoryConfig::load();
    assert_eq!(config.scheme, "lagoon");
    assert!(config.light);
}

#[test]
fn quota_ring_status_matches_only_the_same_group_and_exact_zero() {
    use chrono::TimeZone;
    let now = Local
        .with_ymd_and_hms(2026, 12, 21, 19, 30, 0)
        .single()
        .unwrap();
    let tomorrow_reset = Local
        .with_ymd_and_hms(2026, 12, 22, 1, 20, 0)
        .single()
        .unwrap()
        .fixed_offset();
    let mut day = crate::domain::quota::QuotaDay::sample();
    day.windows[0].balance.reset_time = Some(tomorrow_reset);
    let mut short = QuotaWindow {
        group: "Gemini Models".into(),
        window: "5h".into(),
        ..Default::default()
    };
    short.balance.disabled = true;
    for fraction in [Some(0.85), Some(0.00001), None] {
        day.windows[0].balance.remaining_fraction = fraction;
        assert_eq!(
            ring_status(&short, &day.windows, now),
            ("停用", "上游停用".into(), String::new())
        );
    }
    day.windows[0].balance.remaining_fraction = Some(0.);
    let reset = day.windows[0].reset_label();
    assert_eq!(
        ring_status(&short, &day.windows, now),
        (
            "周耗尽",
            format!("周额度耗尽 · {reset} 重置"),
            "明01:20".into()
        )
    );
    day.windows[0].balance.reset_time = None;
    assert_eq!(
        ring_status(&short, &day.windows, now),
        ("周耗尽", "周额度耗尽".into(), String::new())
    );
    day.windows[0].expired = true;
    assert_eq!(ring_status(&short, &day.windows, now).0, "停用");
    day.windows[0].expired = false;
    short.group = "Other".into();
    assert_eq!(ring_status(&short, &day.windows, now).0, "停用");
    short.balance.disabled = false;
    assert_eq!(ring_status(&short, &day.windows, now).0, "—");
}

#[test]
fn quota_ring_credits_require_an_active_exhausted_codex_window() {
    let mut day = crate::domain::quota::QuotaDay::sample();
    let row = &mut day.windows[0];
    row.codex = Some(Box::new(
        serde_json::from_str(r#"{"reset_card_expiries":[],"credits":true}"#).unwrap(),
    ));
    let now = day.observed_at.with_timezone(&Local);
    for fraction in [None, Some(0.00001), Some(1.)] {
        row.balance.remaining_fraction = fraction;
        assert_ne!(ring_status(row, &[], now).0, "Credits");
    }
    row.balance.remaining_fraction = Some(0.);
    let (status, tip, reset) = ring_status(row, &[], now);
    assert_eq!(status, "Credits");
    assert_eq!(
        tip,
        format!("周额度已用尽，可使用额外额度 · {} 重置", row.reset_label())
    );
    assert_eq!(reset, row.compact_reset_label(now).unwrap());
    row.balance.disabled = true;
    assert_eq!(ring_status(row, &[], now).0, "停用");
    row.balance.disabled = false;
    row.expired = true;
    assert_eq!(ring_status(row, &[], now).0, "过期");
    row.expired = false;
    row.issue = Some(QuotaIssue::Unavailable);
    assert_eq!(ring_status(row, &[], now).0, "异常");
    row.issue = None;
    row.codex.as_mut().unwrap().credits = false;
    assert!(ring_status(row, &[], now).1.starts_with("剩余 0.00%"));
}

#[test]
fn quota_ring_expired_issue_rasterization_and_preview_alignment() {
    use crate::domain::quota::{Balance, QuotaDay, QuotaIssue, QuotaReport};
    use chrono::TimeZone;

    let now = Local
        .with_ymd_and_hms(2026, 12, 21, 19, 30, 0)
        .single()
        .unwrap();
    let same_day = Local
        .with_ymd_and_hms(2026, 12, 21, 20, 36, 0)
        .single()
        .unwrap()
        .fixed_offset();
    let next_day = Local
        .with_ymd_and_hms(2026, 12, 22, 1, 20, 0)
        .single()
        .unwrap()
        .fixed_offset();

    let expired_with_reset = QuotaWindow {
        group: "Gemini Models".into(),
        window: "5h".into(),
        expired: true,
        balance: Balance {
            reset_time: Some(same_day),
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(
        ring_status(&expired_with_reset, &[], now),
        (
            "过期",
            format!("已过期 · {} 重置", expired_with_reset.reset_label()),
            String::new()
        )
    );
    let expired_no_reset = QuotaWindow {
        expired: true,
        ..Default::default()
    };
    assert_eq!(
        ring_status(&expired_no_reset, &[], now),
        ("过期", "已过期".into(), String::new())
    );

    let auth_row = QuotaWindow {
        id: "codex/unknown".into(),
        group: "codex".into(),
        window: "unknown".into(),
        issue: Some(QuotaIssue::AuthRequired),
        ..Default::default()
    };
    assert_eq!(
        ring_status(&auth_row, &[], now),
        ("需重登", "登录已失效，请重新登录".into(), String::new())
    );

    let unavailable_row = QuotaWindow {
        id: "glm/unknown".into(),
        group: "glm".into(),
        window: "unknown".into(),
        issue: Some(QuotaIssue::Unavailable),
        ..Default::default()
    };
    assert_eq!(
        ring_status(&unavailable_row, &[], now),
        ("异常", "上游查询失败，请稍后刷新".into(), String::new())
    );

    // Rasterize ASCII + CJK rings and verify amber pixels & text ink inside the inner ring hole.
    let mut fonts = FontEngine::load_system();
    let expected_amber = straight_rgb(amber());
    let inner_glyph_ink = |c: &Canvas, match_rgb: Option<[u8; 3]>| -> usize {
        let w = c.phys_width() as usize;
        let data = c.pixmap.as_ref().data();
        let mut count = 0;
        // (10..42, 16..36) logical -> max radius from (26,26) is ~18.9 < inner radius 20.
        for y in 32..72 {
            for x in 20..84 {
                let i = (y * w + x) * 4;
                let a = data[i + 3] as u32;
                if a < 80 {
                    continue;
                }
                if let Some(rgb) = match_rgb {
                    let r = (data[i] as u32 * 255 / a).min(255) as u8;
                    let g = (data[i + 1] as u32 * 255 / a).min(255) as u8;
                    let b = (data[i + 2] as u32 * 255 / a).min(255) as u8;
                    if r.abs_diff(rgb[0]) <= 8 && g.abs_diff(rgb[1]) <= 8 && b.abs_diff(rgb[2]) <= 8
                    {
                        count += 1;
                    }
                } else {
                    count += 1;
                }
            }
        }
        count
    };
    for (row, status) in [(&auth_row, "需重登"), (&unavailable_row, "异常")] {
        let mut img = quota_ring(row, status, &mut fonts);
        let c = img.canvas();
        assert_eq!((c.phys_width(), c.phys_height()), (104, 104));
        let amber_ink = inner_glyph_ink(&c, Some(expected_amber));
        assert!(
            amber_ink > 40,
            "{status} ring must render legible amber CJK ink: {amber_ink}"
        );
    }
    let active_row = QuotaWindow {
        id: "zhipu/5h".into(),
        group: "zhipu".into(),
        window: "5h".into(),
        balance: Balance {
            remaining_fraction: Some(0.76),
            reset_time: Some(same_day),
            ..Default::default()
        },
        ..Default::default()
    };
    let mut active_img = quota_ring(&active_row, "—", &mut fonts);
    assert!(
        inner_glyph_ink(&active_img.canvas(), None) > 40,
        "ASCII percentage ring must render legible ink"
    );

    // Verify render_quota_rings returns RingPreview with 1:1 aligned tips and resets.
    let report = QuotaReport {
        antigravity: Some(QuotaDay {
            first_observed_at: now.fixed_offset(),
            observed_at: now.fixed_offset(),
            windows: vec![
                QuotaWindow {
                    id: "3p-weekly".into(),
                    group: "Claude and GPT models".into(),
                    window: "weekly".into(),
                    balance: Balance {
                        remaining_fraction: Some(0.0),
                        reset_time: Some(next_day),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                QuotaWindow {
                    id: "3p-5h".into(),
                    group: "Claude and GPT models".into(),
                    window: "5h".into(),
                    balance: Balance {
                        disabled: true,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            ],
        }),
        magpie: Some(QuotaDay {
            first_observed_at: now.fixed_offset(),
            observed_at: now.fixed_offset(),
            windows: vec![
                auth_row,
                QuotaWindow {
                    id: "deepseek/balance".into(),
                    group: "deepseek".into(),
                    window: "balance".into(),
                    credit: Some("$1.27".into()),
                    ..Default::default()
                },
                unavailable_row,
            ],
        }),
        warnings: Vec::new(),
    };
    let dir = std::env::temp_dir().join(format!("tailctl-ring-preview-{}", std::process::id()));
    let preview: RingPreview = render_quota_rings(&report, dir.to_str().unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(preview.tips.len(), 5);
    assert_eq!(preview.resets.len(), 5);
    assert_eq!(preview.tips[2], "登录已失效，请重新登录");
    assert_eq!(preview.resets[2], "");
    assert_eq!(preview.tips[3], "");
    assert_eq!(preview.resets[3], "");
    assert_eq!(preview.tips[4], "上游查询失败，请稍后刷新");
    assert_eq!(preview.resets[4], "");
    assert!(!preview.resets[0].is_empty());
    assert_eq!(preview.resets[1], preview.resets[0]);
}

// ---- tailctl donut：共享环规格（64..=512、默认 116、居中 0.09rad 缺口、Butt 端帽）----

fn render_donut(slices: &[f32], active: f64, opts: &DonutOptions) -> (u32, u32, Vec<u8>) {
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "tailctl-test-donut-{}-{seq}.png",
        std::process::id()
    ));
    render_donut_slices_png(slices, active, path.to_str().unwrap(), opts).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    let decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).unwrap();
    (info.width, info.height, buf)
}

fn straight_rgb(c: tiny_skia::Color) -> [u8; 3] {
    [c.red(), c.green(), c.blue()].map(|v| (v * 255.0).round() as u8)
}

fn donut_opts(size: u32) -> DonutOptions {
    DonutOptions {
        size,
        no_labels: true,
        series: None,
    }
}

fn px(buf: &[u8], x: i32, y: i32) -> [u8; 4] {
    let i = (y as usize * DONUT_PX as usize + x as usize) * 4;
    buf[i..i + 4].try_into().unwrap()
}

// 环上的物理像素坐标（角度从 12 点方向顺时针）。
fn ring_radius() -> f32 {
    let logical = 116.0_f32;
    let ring_w = (logical * 0.115).clamp(10.0, 20.0);
    (logical * 0.5 - ring_w * 0.65 - 4.0).max(ring_w * 0.5 + 2.0)
}

fn ring_point(angle: f32) -> (i32, i32) {
    let radius = ring_radius();
    let a = -std::f32::consts::FRAC_PI_2 + angle;
    let s = 2.0;
    (
        (58.0 * s + radius * a.cos() * s).floor() as i32,
        (58.0 * s + radius * a.sin() * s).floor() as i32,
    )
}

const DONUT_PX: u32 = 232; // 116 逻辑像素 @2x

fn transparent_runs_on_ring(buf: &[u8]) -> usize {
    let n = 3600;
    let mut transparent = Vec::with_capacity(n);
    for k in 0..n {
        let (x, y) = ring_point(k as f32 / n as f32 * std::f32::consts::TAU);
        transparent.push(px(buf, x, y)[3] < 40);
    }
    let mut runs = 0;
    for k in 0..n {
        if transparent[k] && !transparent[(k + n - 1) % n] {
            runs += 1;
        }
    }
    runs
}

#[test]
fn donut_size_clamps_to_64_512_at_2x() {
    for (size, expect) in [(32, 128), (116, 232), (800, 1024)] {
        let (w, h, _) = render_donut(&[60.0, 30.0], 90.0, &donut_opts(size));
        assert_eq!((w, h), (expect, expect), "size {size}");
    }
}

#[test]
fn donut_gap_is_centered_at_12_oclock_and_fully_transparent() {
    let (_, _, buf) = render_donut(&[300.0, 200.0, 100.0], 600.0, &donut_opts(116));
    // 12 点竖直射线穿过环：全部透明，且无背景轨道圆。
    for y in 0..(DONUT_PX as i32 / 2 - 24) {
        assert_eq!(
            px(&buf, 116, y)[3],
            0,
            "pixel (116,{y}) must be transparent"
        );
    }
    assert_eq!(
        transparent_runs_on_ring(&buf),
        3,
        "three slices => three transparent gaps"
    );
}

#[test]
fn donut_butt_caps_do_not_overlap_between_slices() {
    let (_, _, buf) = render_donut(&[0.6, 0.4], 1.0, &donut_opts(116));
    // 2 个切片 => 12 点与 6 点各一个 0.09rad 透明缺口（Round 端帽会互相覆盖）。
    assert_eq!(transparent_runs_on_ring(&buf), 2);
    for y in 0..(DONUT_PX as i32 / 2 - 24) {
        assert_eq!(px(&buf, 116, y)[3], 0);
    }
    let (_, _, buf) = render_donut(&[0.2, 0.2, 0.2, 0.2, 0.2], 1.0, &donut_opts(116));
    assert_eq!(transparent_runs_on_ring(&buf), 5);
}

#[test]
fn donut_single_segment_is_a_seamless_closed_ring() {
    let segments = build_donut_segments(&[500.0], 500.0, None);
    assert_eq!(segments.len(), 1);
    let (_, _, buf) = render_donut(&[500.0], 500.0, &donut_opts(116));
    assert_eq!(
        transparent_runs_on_ring(&buf),
        0,
        "single segment has no seam at 12 o'clock"
    );
    let (x, y) = ring_point(0.0);
    assert!(px(&buf, x, y)[3] > 200);
}

#[test]
fn donut_narrow_slice_stays_inside_its_slot() {
    let slices = [0.7, 0.29, 0.0, 0.0, 0.0, 0.006];
    let segments = build_donut_segments(&slices, 0.996, None);
    assert_eq!(segments.len(), 3, "0.6% slice is kept individually");
    let sum: f32 = segments.iter().map(|s| s.frac).sum();
    assert!((sum - 1.0).abs() < 1e-4, "sum {sum}");
    let (_, _, buf) = render_donut(&slices, 0.996, &donut_opts(116));
    // 窄槽（slot < gap + 0.012）内画居中细弧：两侧各留透明，不溢出相邻切片。
    // 切片 5 的槽位占 0.99..1.0 圈；细弧居中于槽位。
    let center = 0.995 * std::f32::consts::TAU;
    let (x, y) = ring_point(center);
    assert!(
        px(&buf, x, y)[3] > 30,
        "narrow slice center should be inked at ({x},{y}): {:?} {:?}",
        px(&buf, x, y),
        ring_point(center)
    );
    // 与切片 1 之间缺口的中点，以及 12 点缺口中心。
    let (x, y) = ring_point(center - 0.0436);
    assert_eq!(
        px(&buf, x, y)[3],
        0,
        "gap between slice 1 and the narrow slice"
    );
    let (x, y) = ring_point(0.0);
    assert_eq!(
        px(&buf, x, y)[3],
        0,
        "12 o'clock gap beside the narrow slice"
    );
}
#[test]
fn donut_tiny_slices_fold_into_other_remainder() {
    let segments = build_donut_segments(&[1000.0, 3.0], 1003.0, None);
    assert_eq!(
        segments.len(),
        1,
        "<0.5% slice and its dust are folded away"
    );
    assert_eq!(segments[0].frac, 1.0);
    assert!(segments[0].color == cat_color(0));
}

#[test]
fn donut_normalizes_against_active_seconds_with_muted_other() {
    let segments = build_donut_segments(&[600.0, 0.0, 300.0], 1200.0, None);
    assert_eq!(segments.len(), 3);
    let fr: Vec<f32> = segments.iter().map(|s| s.frac).collect();
    for (a, b) in fr.iter().zip([0.5, 0.25, 0.25]) {
        assert!((a - b).abs() < 1e-4);
    }
    assert!(segments[0].color == cat_color(0));
    assert!(
        segments[1].color == cat_color(2),
        "keeps original index for colors"
    );
    let other = tint(current_palette().muted, 112);
    assert!(segments[2].color == other);
    let (_, _, buf) = render_donut(&[600.0, 0.0, 300.0], 1200.0, &donut_opts(116));
    let (x, y) = ring_point(0.875 * std::f32::consts::TAU);
    let p = px(&buf, x, y);
    let [r, g, _] = straight_rgb(other);
    assert_eq!(
        p[3], 112,
        "other slice pixel {p:?} at ({x},{y}) expected {r:?} {g:?}"
    );
    assert!(
        (p[0] as i32 - r as i32).abs() <= 3 && (p[1] as i32 - g as i32).abs() <= 3,
        "{p:?}"
    );
}

#[test]
fn donut_active_only_renders_full_muted_ring() {
    let segments = build_donut_segments(&[0.0; 6], 1200.0, None);
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0].frac, 1.0);
    assert!(segments[0].color == tint(current_palette().muted, 112));
    let segments = build_donut_segments(&[0.001, 0.001], 1200.0, None);
    assert_eq!(
        segments.len(),
        1,
        "all <0.5% slices collapse into a single 其他"
    );
    assert_eq!(segments[0].frac, 1.0);
}

#[test]
fn donut_empty_state_draws_only_the_subtle_track() {
    let segments = build_donut_segments(&[0.0; 6], 0.0, None);
    assert!(segments.is_empty());
    let (_, _, buf) = render_donut(&[], 0.0, &donut_opts(116));
    let (x, y) = ring_point(1.0);
    let p = px(&buf, x, y);
    assert_eq!(p[3], 32, "track ring alpha");
    let (x, y) = ring_point(0.0);
    assert_eq!(px(&buf, x, y)[3], 32);
}

#[test]
fn donut_series_colors_override_slice_palette() {
    let series = parse_series_colors("#4ECDC4, #67B8E3").unwrap();
    let opts = DonutOptions {
        size: 116,
        no_labels: true,
        series: Some(series),
    };
    let (_, _, buf) = render_donut(&[100.0, 100.0], 200.0, &opts);
    // ring_point 的角度自 12 点顺时针：切片 0 覆盖 3 点，切片 1 覆盖 9 点。
    let half = std::f32::consts::FRAC_PI_2;
    for (angle, want) in [(half, [0x4E, 0xCD, 0xC4]), (3.0 * half, [0x67, 0xB8, 0xE3])] {
        let (x, y) = ring_point(angle);
        let p = px(&buf, x, y);
        assert_eq!(
            p[3],
            255,
            "angle {angle} at ({x},{y}) r={:?}",
            ring_radius()
        );
        for k in 0..3 {
            assert!((p[k] as i32 - want[k]).abs() <= 2, "{p:?} vs {want:?}");
        }
    }
    // 颜色按原始索引取模，不因跳过空位而错位。
    let series = parse_series_colors("#010203,#040506,#070809").unwrap();
    let segments = build_donut_segments(&[1.0, 0.0, 1.0], 2.0, Some(&series));
    assert!(segments[0].color == color(0x010203ff));
    assert!(
        segments[1].color == color(0x070809ff),
        "skipped slot keeps its index"
    );
    for bad in [
        "",
        "#4ECDC4,",
        " ,#4ECDC4",
        "4ECDC4",
        "#4ECDC",
        "#4ECDC4G",
        "#4ECDC44",
        "#4ecdc4,#ZZ0000",
    ] {
        assert!(
            parse_series_colors(bad).is_err(),
            "{bad:?} must be rejected"
        );
    }
}

#[test]
fn donut_no_labels_keeps_center_hole_fully_transparent() {
    let slices = [300.0, 200.0, 100.0];
    let (_, _, bare) = render_donut(&slices, 600.0, &donut_opts(116));
    let (_, _, labeled) = render_donut(
        &slices,
        600.0,
        &DonutOptions {
            no_labels: false,
            ..donut_opts(116)
        },
    );
    // 中心孔半径 (45.33 - 6.67) * 2 ≈ 77px；取内接方形避免采样到环。
    for y in 72..160 {
        for x in 72..160 {
            assert_eq!(
                px(&bare, x, y)[3],
                0,
                "({x},{y}) must be transparent with --no-labels"
            );
        }
    }
    let ink = (72..160)
        .flat_map(|y| (72..160).map(move |x| (x, y)))
        .filter(|(x, y)| px(&labeled, *x, *y)[3] > 200)
        .count();
    assert!(
        ink > 200,
        "center labels should have opaque text pixels, got {ink}"
    );
}

#[test]
fn round_cap_single_arcs_keep_their_seam_covered() {
    // quota_ring / draw_icon_refresh 仍走 Round 端帽的 stroke_arc。
    let mut round = Image::new(60, 60, 1.0);
    round.canvas().stroke_arc(
        (30.0, 30.0),
        14.0,
        -std::f32::consts::FRAC_PI_2,
        std::f32::consts::TAU * 0.999,
        8.0,
        color(0xff0000ff),
    );
    let at = |y: usize, x: usize| (y * 60 + x) * 4 + 3;
    assert_eq!(
        round.pixels_rgba8()[at(12, 29)],
        255,
        "round cap reaches past the arc start"
    );
    let mut butt = Image::new(60, 60, 1.0);
    butt.canvas().stroke_arc_butt(
        (30.0, 30.0),
        14.0,
        -std::f32::consts::FRAC_PI_2,
        0.6,
        8.0,
        color(0x0000ffff),
    );
    let d = butt.pixels_rgba8();
    // 起点之前（12 点方向外侧）与弧身内部同样一圈半径：Butt 端帽不越过起点。
    assert_eq!(
        d[at(12, 29)],
        0,
        "butt cap does not extend before the arc start"
    );
    assert_eq!(
        d[at(16, 31)],
        255,
        "butt arc body is inked just after the start"
    );
}

#[test]
fn token_view_renders_merged_magpie_and_agy_sources_cleanly() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
    let mut app = fixture(date);

    let mut magpie_hours = [0u64; 24];
    magpie_hours[10] = 600_000;
    let magpie = TokenSummary {
        date: date.to_string(),
        source: "magpie@j1900".into(),
        available: true,
        error: None,
        requests: 42,
        input_tokens: 180_000,
        output_tokens: 45_000,
        cache_read_tokens: 375_000,
        cache_write_tokens: 0,
        total_tokens: 600_000,
        hourly_tokens: magpie_hours,
        models: vec![TokenModelUsage {
            model: "gpt-6.3-astra".into(),
            provider: "codex".into(),
            requests: 42,
            input_tokens: 180_000,
            output_tokens: 45_000,
            cache_read_tokens: 375_000,
            cache_write_tokens: 0,
            total_tokens: 600_000,
        }],
        agents: vec![TokenAgentUsage {
            agent: "omp".into(),
            requests: 42,
            total_tokens: 600_000,
        }],
        recent_days: vec![TokenDayUsage {
            date: date.to_string(),
            requests: 42,
            total_tokens: 600_000,
            ..Default::default()
        }],
    };

    let mut agy_hours = [0u64; 24];
    agy_hours[14] = 814_400;
    let agy = TokenSummary {
        date: date.to_string(),
        source: "agy".into(),
        available: true,
        error: None,
        requests: 16,
        input_tokens: 249_000,
        output_tokens: 18_400,
        cache_read_tokens: 547_000,
        cache_write_tokens: 0,
        total_tokens: 814_400,
        hourly_tokens: agy_hours,
        models: vec![TokenModelUsage {
            model: "gemini-4-neon-high".into(),
            provider: "antigravity".into(),
            requests: 16,
            input_tokens: 249_000,
            output_tokens: 18_400,
            cache_read_tokens: 547_000,
            cache_write_tokens: 0,
            total_tokens: 814_400,
        }],
        agents: vec![TokenAgentUsage {
            agent: "agy".into(),
            requests: 16,
            total_tokens: 814_400,
        }],
        recent_days: vec![TokenDayUsage {
            date: date.to_string(),
            requests: 16,
            total_tokens: 814_400,
            ..Default::default()
        }],
    };

    let merged = TokenSummary::merge(date, &[magpie, agy]);
    assert_eq!(merged.source, "magpie@j1900 + agy");
    app.data.as_mut().unwrap().tokens = merged;
    app.state.view = View::Tokens;

    for (w, h, scale) in [(1220u32, 800u32, 1.25f32), (860, 560, 2.0)] {
        let col_w = (w as f32 - PAD - (PAD + RAIL_W + GAP) - GAP) / 2.0;
        assert_eq!(
            app.fonts
                .truncate_to_width("magpie@j1900 + agy", 11.5, true, col_w * 0.48),
            "magpie@j1900 + agy",
            "merged source chip should fit without truncation at {w}x{h}"
        );

        let mut image = Image::new(w, h, scale);
        let mut canvas = image.canvas();
        app.render(&mut canvas);

        assert!(
            app.tips.iter().any(|t| t.text.contains("antigravity")),
            "gemini-4-neon-high row should expose antigravity provider tooltip"
        );
        assert!(
            app.tips.iter().any(|t| t.text.contains("codex")),
            "gpt-6.3-astra row should expose codex provider tooltip"
        );

        let body_x = PAD + RAIL_W + GAP;
        let body_y = PAD + TOPBAR_H;
        let body_h = h as f32 - 2.0 * PAD - TOPBAR_H;
        let top_h = body_h * 0.42;
        let right_col_x = body_x + col_w + GAP;

        // Top-right panel header chip (`最近七天` + `magpie@j1900 + agy`)
        let chip_ink =
            count_bright_text_pixels(&canvas, Rect::new(right_col_x, body_y, col_w, 46.0));
        // Bottom-left Models panel (`模型` + `gemini-4-neon-high` + `gpt-6.3-astra`)
        let models_ink = count_bright_text_pixels(
            &canvas,
            Rect::new(body_x, body_y + top_h + GAP, col_w, body_h - top_h - GAP),
        );
        // Bottom-right Agent panel (`Agent` + `缓存命中` + `agy` + `omp`)
        let agents_ink = count_bright_text_pixels(
            &canvas,
            Rect::new(
                right_col_x,
                body_y + top_h + GAP,
                col_w,
                body_h - top_h - GAP,
            ),
        );
        assert!(
            chip_ink > 150,
            "source chip ink too low at {w}x{h}@{scale}: {chip_ink}"
        );
        assert!(
            models_ink > 300,
            "models panel ink too low at {w}x{h}@{scale}: {models_ink}"
        );
        assert!(
            agents_ink > 250,
            "agents panel ink too low at {w}x{h}@{scale}: {agents_ink}"
        );

        for hit in &app.hits {
            let r = hit.rect;
            assert!(
                r.x >= 0. && r.y >= 0. && r.x + r.w <= w as f32 && r.y + r.h <= h as f32,
                "Tokens view hit-box out of bounds at {w}x{h}: {r:?}"
            );
        }
    }

    // Verify unavailable multi-source fallback renders cleanly with visible CJK/ASCII ink.
    app.data.as_mut().unwrap().tokens = TokenSummary::merge(
        date,
        &[
            TokenSummary::unavailable(&date.to_string(), "magpie@j1900", "offline"),
            TokenSummary::unavailable(&date.to_string(), "agy", "未找到 agy 数据"),
        ],
    );
    let mut image = Image::new(860, 560, 1.25);
    let mut canvas = image.canvas();
    app.render(&mut canvas);
    let stage_ink = count_bright_text_pixels(&canvas, Rect::new(100.0, 72.0, 746.0, 474.0));
    assert!(
        stage_ink > 150,
        "unavailable merged Token view should render legible source + error ink, got {stage_ink}"
    );
}
