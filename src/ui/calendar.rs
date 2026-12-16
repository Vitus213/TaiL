use super::{
    canvas::Rect,
    theme::*,
    wayland::*,
    widgets::{HitAction, HitAction::*, RenderCtx},
};
use chrono::{Datelike, Months, NaiveDate, TimeDelta};

pub(super) fn key(cursor: NaiveDate, code: u32) -> Option<HitAction> {
    let days = match code {
        KEY_ESC | KEY_C => return Some(ToggleCalendar),
        KEY_Q => return Some(Close),
        KEY_T => return Some(Today),
        KEY_ENTER => return Some(PickDate(cursor)),
        KEY_PAGEUP => return cursor.checked_sub_months(Months::new(1)).map(BrowseDate),
        KEY_PAGEDOWN => return cursor.checked_add_months(Months::new(1)).map(BrowseDate),
        KEY_LEFT => -1,
        KEY_RIGHT => 1,
        KEY_UP | KEY_K => -7,
        KEY_DOWN | KEY_J => 7,
        _ => return None,
    };
    cursor
        .checked_add_signed(TimeDelta::days(days))
        .map(BrowseDate)
}

impl RenderCtx<'_, '_> {
    pub(super) fn calendar(
        &mut self,
        cursor: NaiveDate,
        selected: NaiveDate,
        today: NaiveDate,
        anchor: Rect,
    ) {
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
        let (x, y) = (panel.x + OVERLAY_PAD_X, panel.y + OVERLAY_PAD_Y);
        self.hits.clear();
        self.tips.clear();
        self.hit(bounds, ToggleCalendar);
        self.hit(panel, BrowseDate(cursor));
        self.c
            .fill_rrect(bounds, 0., tint(current_palette().shadow, 130));
        self.c.surface(panel, Surface::Overlay);
        for (left, code, offset) in [(true, KEY_PAGEUP, 0.), (false, KEY_PAGEDOWN, 274.)] {
            if let Some(action) = key(cursor, code) {
                self.icon_button(
                    Rect::new(x + offset, y, CONTROL_H, CONTROL_H),
                    false,
                    false,
                    action,
                    |c, x, y, col| c.draw_icon_chevron(x, y, 6., left, col),
                );
            }
        }
        self.c.draw_text_centered(
            self.fonts,
            &cursor.format("%Y 年 %m 月").to_string(),
            (x + 154., y + 7.),
            17.,
            true,
            fg(),
        );
        for (col, label) in ["一", "二", "三", "四", "五", "六", "日"]
            .into_iter()
            .enumerate()
        {
            self.c.draw_text_centered(
                self.fonts,
                label,
                (x + 22. + 44. * col as f32, y + 44.),
                13.,
                false,
                if col >= 5 { accent() } else { fg_3() },
            );
        }
        let first = cursor.with_day(1).unwrap();
        let offset = first.weekday().num_days_from_monday();
        for day in 1..=31 {
            let Some(date) = first.with_day(day) else {
                break;
            };
            let i = offset + day - 1;
            let r = Rect::new(
                x + 2. + (i % 7) as f32 * 44.,
                y + 68. + (i / 7) as f32 * 39.,
                40.,
                36.,
            );
            let focused = date == cursor;
            if focused || self.hovered(r) || date == selected {
                self.c.fill_rrect(
                    r,
                    R_PILL,
                    if focused {
                        accent()
                    } else if self.hovered(r) {
                        surface_hover()
                    } else {
                        accent_soft()
                    },
                );
            }
            if date == today && !focused {
                self.c.stroke_rrect(r, R_PILL, 1., accent());
            }
            self.c.draw_text_centered(
                self.fonts,
                &day.to_string(),
                (r.x + 20., r.y + 9.),
                15.,
                focused,
                if focused {
                    color(current_palette().accent_ink)
                } else if i % 7 >= 5 {
                    accent()
                } else {
                    fg()
                },
            );
            self.hit(r, PickDate(date));
        }
        self.c.draw_text(
            self.fonts,
            "方向键选择 · Enter 确认",
            (x + 6., y + 316.),
            12.,
            false,
            fg_2(),
        );
        self.button(Rect::new(x + 238., y + 306., 70., 32.), "今天", true, Today);
    }
}
