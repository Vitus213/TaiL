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
        let mut image = quota_ring(row, &mut fonts);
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
