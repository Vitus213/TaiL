//! tiny-skia adapter for the shared Noctalia palette.
use crate::infra::categories::CategoryConfig;
pub use crate::noctalia::{
    CONTROL_H, GAP, NAV_GAP, NAV_H, NAV_W, OVERLAY_GAP, OVERLAY_H, OVERLAY_PAD_X, OVERLAY_PAD_Y,
    OVERLAY_W, PAD, R_CARD, R_PILL, RAIL_W, Surface, TOPBAR_H, WINDOW_H, WINDOW_W,
};
use crate::noctalia::{DARK, Palette, palette};
use tiny_skia::Color;

// Keep drawing helpers local to the current render, including nested offscreen jobs.
thread_local! { static ACTIVE: std::cell::Cell<Palette> = const { std::cell::Cell::new(DARK) }; }

pub(super) fn current_palette() -> Palette {
    ACTIVE.get()
}

pub(super) struct PaletteGuard(Palette);
impl Drop for PaletteGuard {
    fn drop(&mut self) {
        ACTIVE.set(self.0);
    }
}
#[must_use]
pub(super) fn use_palette(config: &CategoryConfig) -> PaletteGuard {
    PaletteGuard(ACTIVE.replace(palette(&config.scheme, config.light)))
}

pub fn color(value: u32) -> Color {
    let [r, g, b, a] = value.to_be_bytes();
    rgba(r, g, b, a)
}

pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::from_rgba8(r, g, b, a)
}

pub fn tint(value: u32, opacity: u8) -> Color {
    color(value & 0xffffff00 | opacity as u32)
}

pub fn bg_base() -> Color {
    color(current_palette().bg)
}
pub fn surface_hover() -> Color {
    color(current_palette().card_hover)
}
pub fn row_bg() -> Color {
    color(current_palette().card_2)
}
pub fn track_bg() -> Color {
    color(current_palette().edge_soft)
}
pub fn border() -> Color {
    color(current_palette().edge)
}
pub fn fg() -> Color {
    color(current_palette().text)
}
pub fn fg_2() -> Color {
    color(current_palette().text_2)
}
pub fn fg_3() -> Color {
    color(current_palette().muted)
}
pub fn accent() -> Color {
    color(current_palette().accent)
}
pub fn accent_deep() -> Color {
    color(current_palette().heat[2])
}
pub fn accent_soft() -> Color {
    color(current_palette().accent_dim)
}
pub fn cyan() -> Color {
    color(current_palette().blue)
}
pub fn indigo() -> Color {
    color(current_palette().violet)
}
pub fn emerald() -> Color {
    color(current_palette().mint)
}
pub fn amber() -> Color {
    color(current_palette().amber)
}
pub fn rose() -> Color {
    color(current_palette().rec)
}

/// Token heat ramp. Lagoon uses emerald so its token half remains distinct from cyan accents.
#[allow(dead_code)]
pub fn token_heat_ramp() -> [Color; 5] {
    token_heat_ramp_values_from_palette(current_palette()).map(|value| color(value))
}

#[allow(dead_code)]
pub fn token_heat_ramp_values(scheme: &str, light: bool) -> [u32; 5] {
    token_heat_ramp_values_from_palette(crate::noctalia::palette(scheme, light))
}

#[allow(dead_code)]
fn token_heat_ramp_values_from_palette(palette: Palette) -> [u32; 5] {
    let lagoon = matches!(palette.accent, 0x69dfedff | 0x026075ff);
    let target = if lagoon { palette.mint } else { palette.blue };
    [6, 28, 52, 76, 100]
        .map(|percent| blend_value(palette.card, target, percent, palette.card as u8))
}

#[allow(dead_code)]
fn blend_value(a: u32, b: u32, percent: u32, alpha: u8) -> u32 {
    let channel = |shift: u32| {
        let left = (a >> shift) & 255;
        let right = (b >> shift) & 255;
        ((left * (100 - percent) + right * percent) / 100) << shift
    };
    channel(24) | channel(16) | channel(8) | u32::from(alpha)
}
#[inline]
pub fn cat_color(idx: usize) -> Color {
    match idx % 6 {
        0 => accent(),
        1 => cyan(),
        2 => indigo(),
        3 => emerald(),
        4 => amber(),
        _ => rose(),
    }
}

/// Stable semantic color for a category name across Donut, Badges, Gantt strip & Manager.
pub fn category_color(category: &str) -> Color {
    match category {
        "开发" => accent(),
        "浏览" => cyan(),
        "沟通" => indigo(),
        "文档" => emerald(),
        "影音" => amber(),
        "娱乐" => rose(),
        "系统" => rgba(213, 157, 119, 255),
        _ => rgba(138, 156, 178, 255),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::noctalia::{SCHEMES, palette};

    #[test]
    fn token_heat_ramp_has_five_levels_and_lagoon_uses_emerald() {
        for scheme in SCHEMES {
            for light in [false, true] {
                let ramp = token_heat_ramp_values(scheme, light);
                assert_eq!(ramp.len(), 5);
                assert_eq!(ramp[0] & 255, palette(scheme, light).card & 255);
                assert_ne!(ramp[0], ramp[4]);
            }
        }
        for light in [false, true] {
            let p = palette("lagoon", light);
            let ramp = token_heat_ramp_values("lagoon", light);
            assert_ne!(ramp[4], p.accent);
            assert_ne!(ramp[4], p.blue);
        }
    }
}
