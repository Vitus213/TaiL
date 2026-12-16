//! Noctalia surfaces shared by TaiL and Voiceless. Colors are straight RGBA
//! (0xRRGGBBAA), dimensions are logical pixels. Sync the entire module.
#![allow(dead_code)] // Consumers support different subsets of the roles.

/// Default window width.
pub const WINDOW_W: f32 = 1220.;
/// Default window height.
pub const WINDOW_H: f32 = 800.;
/// Minimum window width.
pub const MIN_W: f32 = 860.;
/// Minimum window height.
pub const MIN_H: f32 = 560.;
/// Navigation rail width.
pub const RAIL_W: f32 = 72.;
/// Toolbar height.
pub const TOPBAR_H: f32 = 56.;
/// Navigation target width.
pub const NAV_W: f32 = 58.;
/// Navigation target height.
pub const NAV_H: f32 = 56.;
/// Space between navigation targets.
pub const NAV_GAP: f32 = 8.;
/// Standard toolbar control height.
pub const CONTROL_H: f32 = 34.;
/// Popup width.
pub const OVERLAY_W: f32 = 336.;
/// Popup height.
pub const OVERLAY_H: f32 = 360.;
/// Space between the popup and its anchor.
pub const OVERLAY_GAP: f32 = 10.;
/// Horizontal popup inset.
pub const OVERLAY_PAD_X: f32 = 14.;
/// Vertical popup inset.
pub const OVERLAY_PAD_Y: f32 = 12.;
/// Window content inset.
pub const PAD: f32 = 16.;
/// Space between adjacent panels.
pub const GAP: f32 = 12.;
/// Card and popup corner radius.
pub const R_CARD: f32 = 20.;
/// Row corner radius.
pub const R_ROW: f32 = 14.;
/// Compact control corner radius.
pub const R_PILL: f32 = 12.;

/// Semantic colors for one scheme and brightness mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// Window background.
    pub bg: u32,
    /// Navigation rail fill.
    pub sidebar: u32,
    /// Primary panel fill.
    pub card: u32,
    /// Nested row fill.
    pub card_2: u32,
    /// Hovered row fill.
    pub card_hover: u32,
    /// Standard outline.
    pub edge: u32,
    /// Low contrast divider.
    pub edge_soft: u32,
    /// Light reflected along the upper edge.
    pub highlight: u32,
    /// Shadow beneath floating surfaces.
    pub shadow: u32,
    /// Popup fill with extra opacity for text legibility.
    pub overlay: u32,
    /// Primary label color.
    pub text: u32,
    /// Secondary label color.
    pub text_2: u32,
    /// Hint and metadata color.
    pub muted: u32,
    /// Active control and link color.
    pub accent: u32,
    /// Selected row fill.
    pub accent_dim: u32,
    /// Text on a solid accent button.
    pub accent_ink: u32,
    /// Secondary gradient stop and positive indicator.
    pub mint: u32,
    /// Subtle positive indicator fill.
    pub mint_dim: u32,
    /// Information indicator.
    pub blue: u32,
    /// Subtle information fill.
    pub blue_dim: u32,
    /// Warning indicator.
    pub amber: u32,
    /// Subtle warning fill.
    pub amber_dim: u32,
    /// Supplementary category color.
    pub violet: u32,
    /// Subtle category fill.
    pub violet_dim: u32,
    /// Recording indicator.
    pub rec: u32,
    /// Background for recording indicators.
    pub rec_dim: u32,
    /// Error text.
    pub err: u32,
    /// Heat map from lowest to highest intensity.
    pub heat: [u32; 5],
    /// Chart colors in series order.
    pub series: [u32; 4],
}

/// Base dark colors.
pub const DARK: Palette = Palette {
    bg: 0x131320ff,
    sidebar: 0x1e1d32ed,
    card: 0x29283fce,
    card_2: 0x313049d9,
    card_hover: 0x3a3854ee,
    edge: 0xdad4ff35,
    edge_soft: 0xdad4ff1c,
    highlight: 0xffffff49,
    shadow: 0x07061752,
    overlay: 0x29283ff8,
    text: 0xf6f3ffff,
    text_2: 0xd7d4ebff,
    muted: 0xb5b2cfff,
    accent: 0xc4b5fdff,
    accent_dim: 0xc4b5fd2b,
    accent_ink: 0x27194dff,
    mint: 0x87e3caff,
    mint_dim: 0x87e3ca24,
    blue: 0x92caffff,
    blue_dim: 0x92caff24,
    amber: 0xffce8eff,
    amber_dim: 0xffce8e24,
    violet: 0xe0aefaff,
    violet_dim: 0xe0aefa24,
    rec: 0xff95aeff,
    rec_dim: 0xff95ae24,
    err: 0xff9b99ff,
    heat: [0x302e47ff, 0x4c456eff, 0x7263a4ff, 0x9a87dbff, 0xc4b5fdff],
    series: [0xc4b5fdff, 0x87e3caff, 0xffce8eff, 0x92caffff],
};

/// Base light colors.
pub const LIGHT: Palette = Palette {
    bg: 0xf4f3fbff,
    sidebar: 0xebe8f8ed,
    card: 0xffffffd9,
    card_2: 0xf0eefbd9,
    card_hover: 0xe6e2f7ee,
    edge: 0x43366d35,
    edge_soft: 0x43366d1c,
    highlight: 0xffffffe0,
    shadow: 0x35275820,
    overlay: 0xfdfcfff9,
    text: 0x211d35ff,
    text_2: 0x413b5aff,
    muted: 0x595370ff,
    accent: 0x6346b4ff,
    accent_dim: 0x6346b41c,
    accent_ink: 0xffffffff,
    mint: 0x086556ff,
    mint_dim: 0x08655618,
    blue: 0x255899ff,
    blue_dim: 0x25589918,
    amber: 0x884b06ff,
    amber_dim: 0x884b0618,
    violet: 0x80419fff,
    violet_dim: 0x80419f18,
    rec: 0xb12451ff,
    rec_dim: 0xb1245118,
    err: 0xaf2932ff,
    heat: [0xece8f6ff, 0xd8cff7ff, 0xb3a2e7ff, 0x8b71ceff, 0x6346b4ff],
    series: [0x6346b4ff, 0x086556ff, 0x884b06ff, 0x255899ff],
};

/// Persistent scheme identifiers in menu order.
pub const SCHEMES: [&str; 5] = ["default", "anthracite", "cyberpunk", "lagoon", "amber"];
/// Chinese menu labels in the same order as SCHEMES.
pub const SCHEME_LABELS: [&str; 5] = ["默认", "炭灰", "赛博", "青湾", "琥珀"];

// Interpolate straight RGB channels and keep the surface's own opacity.
fn blend(a: u32, b: u32, percent: u32, alpha: u8) -> u32 {
    let channel = |shift: u32| {
        let value = |c: u32| (c >> shift) & 255;
        ((value(a) * (100 - percent) + value(b) * percent) / 100) << shift
    };
    channel(24) | channel(16) | channel(8) | u32::from(alpha)
}

/// Tern-inspired variants retain the default status colors and glass opacities.
pub fn palette(scheme: &str, light: bool) -> Palette {
    let base = if light { LIGHT } else { DARK };
    let (bg, card, text, accent) = match (scheme, light) {
        ("anthracite", false) => (0x08080aff, 0x161619ff, 0xe4e4e7ff, 0x5fd39cff),
        ("anthracite", true) => (0xefefecff, 0xffffffff, 0x1f2126ff, 0x146342ff),
        ("cyberpunk", false) => (0x1b1027ff, 0x341c40ff, 0xffeffaff, 0xff8db2ff),
        ("cyberpunk", true) => (0xfff0f7ff, 0xfffbffff, 0x32112dff, 0xa31d54ff),
        ("lagoon", false) => (0x081d25ff, 0x103440ff, 0xe7fcffff, 0x69dfedff),
        ("lagoon", true) => (0xe4f6f8ff, 0xf8feffff, 0x0a303cff, 0x026075ff),
        ("amber", false) => (0x211810ff, 0x39291bff, 0xfff6e7ff, 0xf5b54aff),
        ("amber", true) => (0xfff4dfff, 0xfffdf7ff, 0x332311ff, 0x8d4900ff),
        _ => return base,
    };
    let tint = |color: u32, role: u32| (color & 0xffffff00) | (role & 255);
    let shades = |percent| blend(card, accent, percent, 255);
    Palette {
        bg,
        sidebar: blend(
            bg,
            if light { accent } else { card },
            if light { 5 } else { 50 },
            base.sidebar as u8,
        ),
        card: tint(card, base.card),
        card_2: blend(card, accent, 6, base.card_2 as u8),
        card_hover: blend(card, accent, 12, base.card_hover as u8),
        edge: tint(text, base.edge),
        edge_soft: tint(text, base.edge_soft),
        overlay: tint(card, base.overlay),
        shadow: tint(if light { text } else { bg }, base.shadow),
        text,
        text_2: blend(text, bg, 12, 255),
        muted: blend(text, bg, if light { 24 } else { 27 }, 255),
        accent,
        accent_dim: tint(accent, base.accent_dim),
        accent_ink: if light { 0xffffffff } else { bg },
        heat: [6, 25, 50, 75, 100].map(shades),
        series: [
            accent,
            base.violet,
            base.blue,
            if scheme == "amber" {
                base.mint
            } else {
                base.amber
            },
        ],
        ..base
    }
}

/// Roles that determine fill, border and rounding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    /// Primary content container.
    Card,
    /// Navigation sidebar.
    Rail,
    /// Resting list item.
    Row,
    /// Pointer over a row.
    Hover,
    /// Active navigation item.
    Selected,
    /// Floating popup.
    Overlay,
    /// Compact control.
    Pill,
}

/// Material values ready for a renderer to apply.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glass {
    /// Surface background.
    pub fill: u32,
    /// Surface outline.
    pub edge: u32,
    /// Light reflected along the upper edge.
    pub highlight: u32,
    /// Shadow below the surface.
    pub shadow: u32,
    /// Corner radius in logical pixels.
    pub radius: f32,
}

impl Palette {
    /// Resolve a role without depending on a particular rendering library.
    pub const fn surface(&self, role: Surface) -> Glass {
        use Surface::*;
        let (fill, edge, radius) = match role {
            Card => (self.card, self.edge, R_CARD),
            Rail => (self.sidebar, self.edge_soft, R_CARD),
            Row => (self.card_2, self.edge_soft, R_ROW),
            Hover => (self.card_hover, self.edge, R_ROW),
            Selected => (self.accent_dim, self.accent, R_ROW),
            Overlay => (self.overlay, self.edge, R_CARD),
            Pill => (self.card_2, self.edge, R_PILL),
        };
        Glass {
            fill,
            edge,
            radius,
            highlight: self.highlight,
            shadow: if matches!(role, Card | Rail | Overlay) {
                self.shadow
            } else {
                0
            },
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use Surface::*;

    fn contrast(fg: u32, fill: u32, bg: u32) -> f32 {
        fn lum(color: u32, base: u32) -> f32 {
            let alpha = (color & 255) as f32 / 255.;
            let channel = |shift: u32| {
                let c = |value: u32| ((value >> shift) & 255) as f32 / 255.;
                let v = c(color) * alpha + c(base) * (1. - alpha);
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(24) + 0.7152 * channel(16) + 0.0722 * channel(8)
        }
        let a = lum(fg, bg);
        let b = lum(fill, bg);
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn noctalia_legibility() {
        for p in SCHEMES
            .into_iter()
            .flat_map(|id| [palette(id, false), palette(id, true)])
        {
            assert!(contrast(p.accent_ink, p.accent, p.bg) >= 4.5);
            for role in [Card, Rail, Row, Hover, Selected, Overlay, Pill] {
                for ink in [p.text, p.text_2, p.muted, p.accent] {
                    let ratio = contrast(ink, p.surface(role).fill, p.bg);
                    assert!(ratio >= 4.5, "{role:?} {ink:x} contrast {ratio}");
                }
            }
        }
    }

    #[test]
    fn noctalia_material_states() {
        for p in SCHEMES
            .into_iter()
            .flat_map(|id| [palette(id, false), palette(id, true)])
        {
            let card = p.surface(Card);
            assert!((1..255).contains(&(card.fill & 255)));
            assert!(p.surface(Overlay).fill & 255 > card.fill & 255);
            assert!(card.radius > p.surface(Row).radius);
            assert_ne!(p.surface(Row).fill, p.surface(Hover).fill);
            assert_ne!(p.surface(Selected).edge, p.surface(Hover).edge);
            assert_ne!(card.highlight & 255, 0);
            assert_ne!(card.shadow & 255, 0);
        }
    }

    #[test]
    fn noctalia_schemes() {
        assert_eq!(
            SCHEMES,
            ["default", "anthracite", "cyberpunk", "lagoon", "amber"]
        );
        assert_eq!(SCHEME_LABELS.len(), SCHEMES.len());
        for (light, base) in [(false, DARK), (true, LIGHT)] {
            assert_eq!(palette("default", light), base);
            assert_eq!(palette("unknown", light), base);
            for (i, id) in SCHEMES.iter().enumerate() {
                let p = palette(id, light);
                for earlier in &SCHEMES[..i] {
                    let other = palette(earlier, light);
                    assert_ne!(p.bg, other.bg);
                    assert_ne!(p.accent, other.accent);
                }
                assert_eq!(p.heat[4], p.accent);
                assert_eq!(p.series[0], p.accent);
            }
        }
    }
}
