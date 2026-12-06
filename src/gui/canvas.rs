//! Self-owned 2D vector canvas built on `tiny-skia` + `ab_glyph` + `resvg` + `png`.
//!
//! Renders anti-aliased rounded rectangles, gradients, vector icons, CJK/Latin
//! text with on-demand glyph caching (low memory, no full-font pre-parsing), and
//! decoded desktop app icons directly into a premultiplied RGBA `Pixmap`.

use std::collections::HashMap;
use std::fs;
use std::process::Command;

use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder,
    Pixmap, PixmapPaint, Point, RadialGradient, SpreadMode, Stroke, Transform,
};

use crate::icons::{IconData, IconResolver};

#[derive(Debug, Clone, Copy, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::from_rgba8(r, g, b, a)
}

pub fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

// TaiL Soft Nordic-Dusk & Muted Turquoise Palette (low eye strain, balanced luminance)
pub fn bg_base() -> Color {
    Color::from_rgba8(16, 21, 29, 255)
}
pub fn surface() -> Color {
    Color::from_rgba8(23, 30, 41, 242)
}
pub fn surface_2() -> Color {
    Color::from_rgba8(30, 39, 53, 248)
}
pub fn surface_hover() -> Color {
    Color::from_rgba8(37, 48, 66, 252)
}
pub fn border() -> Color {
    Color::from_rgba8(148, 168, 190, 26)
}
pub fn border_hi() -> Color {
    Color::from_rgba8(78, 205, 196, 105)
}
pub fn fg() -> Color {
    Color::from_rgba8(232, 238, 246, 255)
}
pub fn fg_2() -> Color {
    Color::from_rgba8(155, 170, 189, 255)
}
pub fn fg_3() -> Color {
    Color::from_rgba8(108, 123, 143, 255)
}
pub fn turq() -> Color {
    Color::from_rgba8(78, 205, 196, 255)
}
pub fn turq_bright() -> Color {
    Color::from_rgba8(129, 230, 217, 255)
}
pub fn turq_deep() -> Color {
    Color::from_rgba8(44, 145, 139, 255)
}
pub fn turq_soft() -> Color {
    Color::from_rgba8(78, 205, 196, 34)
}
pub fn cyan() -> Color {
    Color::from_rgba8(103, 184, 227, 255)
}
pub fn indigo() -> Color {
    Color::from_rgba8(154, 152, 235, 255)
}
pub fn emerald() -> Color {
    Color::from_rgba8(104, 207, 165, 255)
}
pub fn amber() -> Color {
    Color::from_rgba8(232, 188, 114, 255)
}
pub fn rose() -> Color {
    Color::from_rgba8(226, 137, 174, 255)
}

pub fn cat_color(idx: usize) -> Color {
    match idx % 6 {
        0 => turq(),
        1 => cyan(),
        2 => indigo(),
        3 => emerald(),
        4 => amber(),
        _ => rose(),
    }
}

#[derive(Hash, Eq, PartialEq, Clone, Copy)]
struct GlyphKey {
    ch: char,
    px_x4: u16,
    bold: bool,
}

struct CachedGlyph {
    width: usize,
    height: usize,
    xmin: i32,
    ymin: i32,
    advance: f32,
    bitmap: Vec<u8>,
}

pub struct FontEngine {
    /// Ordered fallback chain: primary CJK+Latin TrueType/OTF font(s), then Latin fallback.
    fonts: Vec<FontVec>,
    cache: HashMap<GlyphKey, CachedGlyph>,
}

impl FontEngine {
    pub fn load_system() -> Self {
        let mut fonts = Vec::new();
        let mut seen = Vec::new();

        // 1. Prefer crisp TrueType CJK+Latin fonts that `ab_glyph` rasterizes with low RSS.
        let cjk_patterns = [
            "Maple Mono NF CN:style=Regular:fontformat=TrueType",
            "LXGW WenKai Screen:fontformat=TrueType",
            "Noto Sans CJK SC:style=Regular:fontformat=TrueType",
            "WenQuanYi Micro Hei:fontformat=TrueType",
            ":lang=zh:fontformat=TrueType",
        ];
        for pat in cjk_patterns {
            if let Some(path) = fc_match_path(pat)
                && !seen.contains(&path)
                && let Some(font) = load_and_verify_font(&path, true)
            {
                seen.push(path);
                fonts.push(font);
                break;
            }
        }

        // 2. Always ensure a verified Latin fallback font is available (e.g. DejaVu Sans).
        let latin_patterns = [
            "Inter:style=Regular:fontformat=TrueType",
            "DejaVu Sans:style=Regular:fontformat=TrueType",
            "Liberation Sans:style=Regular:fontformat=TrueType",
            ":fontformat=TrueType",
        ];
        if fonts.is_empty() {
            for pat in latin_patterns {
                if let Some(path) = fc_match_path(pat)
                    && !seen.contains(&path)
                    && let Some(font) = load_and_verify_font(&path, false)
                {
                    seen.push(path);
                    fonts.push(font);
                    break;
                }
            }
        }

        // 3. Static filesystem fallbacks if fontconfig is unavailable.
        if fonts.is_empty() {
            for path in [
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "/usr/share/fonts/TTF/DejaVuSans.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            ] {
                if let Some(font) = load_and_verify_font(path, false) {
                    fonts.push(font);
                    break;
                }
            }
        }

        Self {
            fonts,
            cache: HashMap::new(),
        }
    }

    #[cfg(test)]
    pub fn has_fonts(&self) -> bool {
        !self.fonts.is_empty()
    }

    fn rasterize(&mut self, ch: char, px: f32, bold: bool) -> Option<&CachedGlyph> {
        let key = GlyphKey {
            ch,
            px_x4: (px * 4.0).round().clamp(16.0, 400.0) as u16,
            bold,
        };
        if !self.cache.contains_key(&key) {
            let font = self
                .fonts
                .iter()
                .find(|f| f.glyph_id(ch).0 != 0)
                .or_else(|| self.fonts.first())?;
            let scale = PxScale::from(px);
            let scaled = font.as_scaled(scale);
            let glyph_id = font.glyph_id(ch);
            let advance = scaled.h_advance(glyph_id);
            let glyph = glyph_id.with_scale_and_position(scale, ab_glyph::point(0.0, 0.0));

            let cached = if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                let w = bounds.width().ceil().max(0.0) as usize;
                let h = bounds.height().ceil().max(0.0) as usize;
                let mut bitmap = vec![0u8; w * h];
                // Slight stem-darkening gamma for crisp light-on-dark typography without horizontal blur
                let gamma = if bold { 0.72_f32 } else { 0.88_f32 };
                outlined.draw(|gx, gy, cov| {
                    let idx = (gy as usize) * w + (gx as usize);
                    if let Some(slot) = bitmap.get_mut(idx) {
                        let c = cov.clamp(0.0, 1.0).powf(gamma);
                        let v = (c * 255.0).round() as u8;
                        *slot = (*slot).max(v);
                    }
                });
                CachedGlyph {
                    width: w,
                    height: h,
                    xmin: bounds.min.x.floor() as i32,
                    ymin: bounds.min.y.floor() as i32,
                    advance,
                    bitmap,
                }
            } else {
                CachedGlyph {
                    width: 0,
                    height: 0,
                    xmin: 0,
                    ymin: 0,
                    advance,
                    bitmap: Vec::new(),
                }
            };
            self.cache.insert(key, cached);
        }
        self.cache.get(&key)
    }

    pub fn measure(&mut self, text: &str, px: f32, bold: bool) -> f32 {
        let mut width = 0.0_f32;
        for ch in text.chars() {
            if let Some(g) = self.rasterize(ch, px, bold) {
                width += g.advance;
            }
        }
        width
    }

    pub fn truncate_to_width(&mut self, text: &str, px: f32, bold: bool, max_w: f32) -> String {
        if self.measure(text, px, bold) <= max_w {
            return text.to_owned();
        }
        let ell_w = self.measure("…", px, bold);
        let budget = (max_w - ell_w).max(0.0);
        let mut out = String::new();
        let mut acc = 0.0_f32;
        for ch in text.chars() {
            let w = self
                .rasterize(ch, px, bold)
                .map(|g| g.advance)
                .unwrap_or(0.0);
            if acc + w > budget {
                break;
            }
            acc += w;
            out.push(ch);
        }
        out.push('…');
        out
    }
}

fn fc_match_path(pattern: &str) -> Option<String> {
    let out = Command::new("fc-match")
        .args(["-f", "%{file}", pattern])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if !path.is_empty() && std::path::Path::new(&path).is_file() {
        Some(path)
    } else {
        None
    }
}

/// Loads a font file and verifies it actually outlines real glyphs (rejecting
/// unsupported CFF2/VF collections that would silently render invisible text).
fn load_and_verify_font(path: &str, require_cjk: bool) -> Option<FontVec> {
    let bytes = fs::read(path).ok()?;
    let font = FontVec::try_from_vec(bytes).ok()?;
    let probe = font
        .glyph_id('A')
        .with_scale_and_position(PxScale::from(16.0), ab_glyph::point(0.0, 0.0));
    if font.outline_glyph(probe).is_none() {
        return None;
    }
    if require_cjk {
        let cjk_id = font.glyph_id('今');
        if cjk_id.0 == 0 {
            return None;
        }
        let cjk_probe =
            cjk_id.with_scale_and_position(PxScale::from(16.0), ab_glyph::point(0.0, 0.0));
        if font.outline_glyph(cjk_probe).is_none() {
            return None;
        }
    }
    Some(font)
}
pub struct IconCache {
    resolver: IconResolver,
    pixmaps: HashMap<(String, u32), Option<Pixmap>>,
}

impl IconCache {
    pub fn new() -> Self {
        Self {
            resolver: IconResolver::new(),
            pixmaps: HashMap::new(),
        }
    }

    pub fn resolver(&self) -> &IconResolver {
        &self.resolver
    }

    pub fn get_pixmap(&mut self, app_id: &str, size: u32) -> Option<&Pixmap> {
        let key = (app_id.to_owned(), size);
        if !self.pixmaps.contains_key(&key) {
            let decoded = self
                .resolver
                .resolve_icon(app_id)
                .and_then(|data| decode_icon(&data, size));
            self.pixmaps.insert(key.clone(), decoded);
        }
        self.pixmaps.get(&key).and_then(|o| o.as_ref())
    }
}

fn decode_icon(data: &IconData, size: u32) -> Option<Pixmap> {
    match data.content_type {
        "image/svg+xml" => {
            let opt = resvg::usvg::Options::default();
            let tree = resvg::usvg::Tree::from_data(&data.bytes, &opt).ok()?;
            let mut pixmap = Pixmap::new(size, size)?;
            let sz = tree.size();
            if sz.width() <= 0.0 || sz.height() <= 0.0 {
                return None;
            }
            let sx = size as f32 / sz.width();
            let sy = size as f32 / sz.height();
            let scale = sx.min(sy);
            let tx = (size as f32 - sz.width() * scale) * 0.5;
            let ty = (size as f32 - sz.height() * scale) * 0.5;
            let transform = Transform::from_scale(scale, scale).post_translate(tx, ty);
            resvg::render(&tree, transform, &mut pixmap.as_mut());
            Some(pixmap)
        }
        "image/png" => {
            let decoder = png::Decoder::new(std::io::Cursor::new(&data.bytes));
            let mut reader = decoder.read_info().ok()?;
            let mut buf = vec![0; reader.output_buffer_size()];
            let info = reader.next_frame(&mut buf).ok()?;
            let raw = &buf[..info.buffer_size()];
            let mut src = Pixmap::new(info.width, info.height)?;
            let dst = src.data_mut();
            match info.color_type {
                png::ColorType::Rgba => {
                    for (chunk, out) in raw.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
                        let a = chunk[3] as u16;
                        out[0] = ((chunk[0] as u16 * a) / 255) as u8;
                        out[1] = ((chunk[1] as u16 * a) / 255) as u8;
                        out[2] = ((chunk[2] as u16 * a) / 255) as u8;
                        out[3] = chunk[3];
                    }
                }
                png::ColorType::Rgb => {
                    for (chunk, out) in raw.chunks_exact(3).zip(dst.chunks_exact_mut(4)) {
                        out[0] = chunk[0];
                        out[1] = chunk[1];
                        out[2] = chunk[2];
                        out[3] = 255;
                    }
                }
                _ => return None,
            }
            if info.width == size && info.height == size {
                return Some(src);
            }
            let mut scaled = Pixmap::new(size, size)?;
            let sx = size as f32 / info.width as f32;
            let sy = size as f32 / info.height as f32;
            let scale = sx.min(sy);
            let tx = (size as f32 - info.width as f32 * scale) * 0.5;
            let ty = (size as f32 - info.height as f32 * scale) * 0.5;
            scaled.draw_pixmap(
                0,
                0,
                src.as_ref(),
                &PixmapPaint {
                    quality: tiny_skia::FilterQuality::Bilinear,
                    ..PixmapPaint::default()
                },
                Transform::from_scale(scale, scale).post_translate(tx, ty),
                None,
            );
            Some(scaled)
        }
        _ => None,
    }
}

pub struct Canvas {
    pub pixmap: Pixmap,
    pub logical_width: u32,
    pub logical_height: u32,
    pub scale: f32,
    /// Compatibility aliases for logical dimensions.
    pub width: u32,
    pub height: u32,
}

impl Canvas {
    #[cfg(test)]
    pub fn new(logical_width: u32, logical_height: u32) -> Self {
        Self::new_scaled(logical_width, logical_height, 1.0)
    }

    pub fn new_scaled(logical_width: u32, logical_height: u32, scale: f32) -> Self {
        let lw = logical_width.max(1);
        let lh = logical_height.max(1);
        let s = scale.clamp(1.0, 4.0);
        let pw = ((lw as f32 * s).round() as u32).max(1);
        let ph = ((lh as f32 * s).round() as u32).max(1);
        Self {
            pixmap: Pixmap::new(pw, ph).expect("allocate pixmap"),
            logical_width: lw,
            logical_height: lh,
            scale: s,
            width: lw,
            height: lh,
        }
    }

    pub fn phys_width(&self) -> u32 {
        self.pixmap.width()
    }

    pub fn phys_height(&self) -> u32 {
        self.pixmap.height()
    }

    fn xf(&self) -> Transform {
        Transform::from_scale(self.scale, self.scale)
    }

    pub fn resize_scaled(&mut self, logical_width: u32, logical_height: u32, scale: f32) {
        let lw = logical_width.max(1);
        let lh = logical_height.max(1);
        let s = scale.clamp(1.0, 4.0);
        let pw = ((lw as f32 * s).round() as u32).max(1);
        let ph = ((lh as f32 * s).round() as u32).max(1);
        if self.pixmap.width() != pw || self.pixmap.height() != ph || (self.scale - s).abs() > 0.001
        {
            self.pixmap = Pixmap::new(pw, ph).expect("resize pixmap");
        }
        self.logical_width = lw;
        self.logical_height = lh;
        self.width = lw;
        self.height = lh;
        self.scale = s;
    }

    pub fn clear_background(&mut self) {
        self.pixmap.fill(bg_base());
        let lw = self.logical_width as f32;
        let lh = self.logical_height as f32;
        let xf = self.xf();
        // Ambient turquoise glow top-left
        let mut paint = Paint::default();
        paint.anti_alias = true;
        if let Some(shader) = RadialGradient::new(
            Point::from_xy(lw * 0.14, lh * 0.08),
            Point::from_xy(lw * 0.14, lh * 0.08),
            lw * 0.48,
            vec![
                GradientStop::new(0.0, rgba(45, 212, 191, 30)),
                GradientStop::new(1.0, rgba(45, 212, 191, 0)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            paint.shader = shader;
            if let Some(r) = tiny_skia::Rect::from_xywh(0.0, 0.0, lw, lh) {
                self.pixmap.fill_rect(r, &paint, xf, None);
            }
        }
        // Subtle cyan glow top-right
        if let Some(shader) = RadialGradient::new(
            Point::from_xy(lw * 0.86, lh * 0.16),
            Point::from_xy(lw * 0.86, lh * 0.16),
            lw * 0.42,
            vec![
                GradientStop::new(0.0, rgba(56, 189, 248, 22)),
                GradientStop::new(1.0, rgba(56, 189, 248, 0)),
            ],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            paint.shader = shader;
            if let Some(r) = tiny_skia::Rect::from_xywh(0.0, 0.0, lw, lh) {
                self.pixmap.fill_rect(r, &paint, xf, None);
            }
        }
    }

    pub fn fill_rrect(&mut self, rect: Rect, radius: f32, color: Color) {
        let Some(path) = rounded_rect_path(rect, radius) else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        self.pixmap
            .fill_path(&path, &paint, FillRule::Winding, self.xf(), None);
    }

    pub fn fill_rrect_vgrad(&mut self, rect: Rect, radius: f32, top: Color, bottom: Color) {
        let Some(path) = rounded_rect_path(rect, radius) else {
            return;
        };
        let mut paint = Paint::default();
        paint.anti_alias = true;
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(rect.x, rect.y),
            Point::from_xy(rect.x, rect.y + rect.h),
            vec![GradientStop::new(0.0, top), GradientStop::new(1.0, bottom)],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            paint.shader = shader;
        } else {
            paint.set_color(top);
        }
        self.pixmap
            .fill_path(&path, &paint, FillRule::Winding, self.xf(), None);
    }

    pub fn fill_rrect_hgrad(&mut self, rect: Rect, radius: f32, left: Color, right: Color) {
        let Some(path) = rounded_rect_path(rect, radius) else {
            return;
        };
        let mut paint = Paint::default();
        paint.anti_alias = true;
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(rect.x, rect.y),
            Point::from_xy(rect.x + rect.w, rect.y),
            vec![GradientStop::new(0.0, left), GradientStop::new(1.0, right)],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            paint.shader = shader;
        } else {
            paint.set_color(left);
        }
        self.pixmap
            .fill_path(&path, &paint, FillRule::Winding, self.xf(), None);
    }

    pub fn stroke_rrect(&mut self, rect: Rect, radius: f32, width: f32, color: Color) {
        let Some(path) = rounded_rect_path(rect, radius) else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, self.xf(), None);
    }

    pub fn draw_card(&mut self, rect: Rect, radius: f32, hovered: bool) {
        // Soft diffused shadow
        self.fill_rrect(
            Rect::new(rect.x, rect.y + 4.0, rect.w, rect.h),
            radius,
            rgba(5, 9, 16, 62),
        );
        self.fill_rrect(rect, radius, if hovered { surface_2() } else { surface() });
        // Hairline top sheen for depth
        self.stroke_line(
            rect.x + radius,
            rect.y + 1.0,
            rect.x + rect.w - radius,
            rect.y + 1.0,
            1.0,
            rgba(220, 238, 255, if hovered { 24 } else { 13 }),
        );
        self.stroke_rrect(
            rect,
            radius,
            1.0,
            if hovered { border_hi() } else { border() },
        );
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, color: Color) {
        let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        self.pixmap
            .fill_path(&path, &paint, FillRule::Winding, self.xf(), None);
    }

    pub fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, width: f32, color: Color) {
        let Some(path) = PathBuilder::from_circle(cx, cy, r) else {
            return;
        };
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, self.xf(), None);
    }

    pub fn stroke_arc(
        &mut self,
        cx: f32,
        cy: f32,
        r: f32,
        start_rad: f32,
        sweep_rad: f32,
        width: f32,
        color: Color,
    ) {
        if sweep_rad.abs() < 0.005 {
            return;
        }
        let steps = ((sweep_rad.abs() * r / 3.0).ceil() as usize).clamp(8, 120);
        let mut pb = PathBuilder::new();
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let a = start_rad + sweep_rad * t;
            let x = cx + r * a.cos();
            let y = cy + r * a.sin();
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        let Some(path) = pb.finish() else { return };
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, self.xf(), None);
    }

    pub fn stroke_line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, color: Color) {
        let mut pb = PathBuilder::new();
        pb.move_to(x1, y1);
        pb.line_to(x2, y2);
        let Some(path) = pb.finish() else { return };
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, self.xf(), None);
    }

    pub fn draw_polyline(&mut self, pts: &[(f32, f32)], width: f32, color: Color) {
        if pts.len() < 2 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            pb.line_to(x, y);
        }
        let Some(path) = pb.finish() else { return };
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, self.xf(), None);
    }

    pub fn draw_pixmap(&mut self, pixmap: &Pixmap, x: f32, y: f32) {
        let px_x = (x * self.scale).round() as i32;
        let px_y = (y * self.scale).round() as i32;
        self.pixmap.draw_pixmap(
            px_x,
            px_y,
            pixmap.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }

    pub fn draw_text(
        &mut self,
        fonts: &mut FontEngine,
        text: &str,
        x: f32,
        y: f32,
        px: f32,
        bold: bool,
        color: Color,
    ) {
        let cr = (color.red() * 255.0) as u32;
        let cg = (color.green() * 255.0) as u32;
        let cb = (color.blue() * 255.0) as u32;
        let ca = (color.alpha() * 255.0) as u32;
        let w = self.pixmap.width() as i32;
        let h = self.pixmap.height() as i32;
        let s = self.scale;
        let phys_px = px * s;
        let baseline = (y + px * 0.82) * s;
        let mut cursor_x = x * s;

        for ch in text.chars() {
            let Some(g) = fonts.rasterize(ch, phys_px, bold) else {
                continue;
            };
            let gx = (cursor_x + g.xmin as f32).round() as i32;
            let gy = (baseline + g.ymin as f32).round() as i32;
            let gw = g.width as i32;
            let gh = g.height as i32;
            let dst = self.pixmap.data_mut();

            for row in 0..gh {
                let py = gy + row;
                if py < 0 || py >= h {
                    continue;
                }
                for col in 0..gw {
                    let px_i = gx + col;
                    if px_i < 0 || px_i >= w {
                        continue;
                    }
                    let cov = g.bitmap[(row * gw + col) as usize] as u32;
                    if cov == 0 {
                        continue;
                    }
                    let alpha = (cov * ca) / 255;
                    if alpha == 0 {
                        continue;
                    }
                    let idx = ((py * w + px_i) * 4) as usize;
                    let inv = 255 - alpha;
                    // Premultiplied alpha-over blend
                    dst[idx] = ((cr * alpha + dst[idx] as u32 * inv) / 255).min(255) as u8;
                    dst[idx + 1] = ((cg * alpha + dst[idx + 1] as u32 * inv) / 255).min(255) as u8;
                    dst[idx + 2] = ((cb * alpha + dst[idx + 2] as u32 * inv) / 255).min(255) as u8;
                    dst[idx + 3] = (alpha + (dst[idx + 3] as u32 * inv) / 255).min(255) as u8;
                }
            }
            cursor_x += g.advance;
        }
    }

    pub fn draw_text_right(
        &mut self,
        fonts: &mut FontEngine,
        text: &str,
        right_x: f32,
        y: f32,
        px: f32,
        bold: bool,
        color: Color,
    ) {
        let tw = fonts.measure(text, px, bold);
        self.draw_text(fonts, text, right_x - tw, y, px, bold, color);
    }

    pub fn draw_text_centered(
        &mut self,
        fonts: &mut FontEngine,
        text: &str,
        cx: f32,
        y: f32,
        px: f32,
        bold: bool,
        color: Color,
    ) {
        let tw = fonts.measure(text, px, bold);
        self.draw_text(fonts, text, cx - tw * 0.5, y, px, bold, color);
    }

    /// Writes premultiplied RGBA pixmap into Wayland ARGB8888 (little-endian BGRA) SHM buffer.
    pub fn blit_to_argb8888(&self, dst: &mut [u8]) {
        let src = self.pixmap.data();
        for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            d[0] = s[2]; // B
            d[1] = s[1]; // G
            d[2] = s[0]; // R
            d[3] = s[3]; // A
        }
    }

    // Crisp minimal vector icons (drawn directly with tiny-skia paths)
    pub fn draw_icon_clock(&mut self, cx: f32, cy: f32, r: f32, color: Color) {
        self.stroke_circle(cx, cy, r, 2.0, color);
        self.stroke_line(cx, cy, cx, cy - r * 0.52, 2.0, color);
        self.stroke_line(cx, cy, cx + r * 0.42, cy + r * 0.28, 2.0, color);
    }

    pub fn draw_icon_grid(&mut self, cx: f32, cy: f32, s: f32, color: Color) {
        let cell = s * 0.42;
        let gap = s * 0.16;
        let x0 = cx - cell - gap * 0.5;
        let y0 = cy - cell - gap * 0.5;
        let x1 = cx + gap * 0.5;
        let y1 = cy + gap * 0.5;
        for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
            self.stroke_rrect(Rect::new(x, y, cell, cell), 2.8, 1.8, color);
        }
    }

    pub fn draw_icon_bars(&mut self, cx: f32, cy: f32, s: f32, color: Color) {
        let half = s * 0.48;
        self.stroke_line(
            cx - half,
            cy - half * 0.65,
            cx + half,
            cy - half * 0.65,
            2.0,
            color,
        );
        self.stroke_line(cx - half, cy, cx + half * 0.55, cy, 2.0, color);
        self.stroke_line(
            cx - half,
            cy + half * 0.65,
            cx + half * 0.15,
            cy + half * 0.65,
            2.0,
            color,
        );
        self.fill_circle(cx + half * 0.78, cy + half * 0.65, 2.2, color);
    }

    pub fn draw_icon_globe(&mut self, cx: f32, cy: f32, r: f32, color: Color) {
        self.stroke_circle(cx, cy, r, 1.8, color);
        self.stroke_line(cx - r, cy, cx + r, cy, 1.6, color);
        self.stroke_line(cx, cy - r, cx, cy + r, 1.6, color);
    }

    pub fn draw_icon_spark(&mut self, cx: f32, cy: f32, r: f32, color: Color) {
        let mut pb = PathBuilder::new();
        let inner = r * 0.34;
        pb.move_to(cx, cy - r);
        pb.line_to(cx + inner, cy - inner);
        pb.line_to(cx + r, cy);
        pb.line_to(cx + inner, cy + inner);
        pb.line_to(cx, cy + r);
        pb.line_to(cx - inner, cy + inner);
        pb.line_to(cx - r, cy);
        pb.line_to(cx - inner, cy - inner);
        pb.close();
        if let Some(path) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color(color);
            paint.anti_alias = true;
            let stroke = Stroke {
                width: 1.8,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            self.pixmap
                .stroke_path(&path, &paint, &stroke, self.xf(), None);
        }
    }

    pub fn draw_icon_timeline(&mut self, cx: f32, cy: f32, r: f32, color: Color) {
        self.stroke_line(cx, cy - r, cx, cy + r, 1.8, color);
        self.fill_circle(cx, cy - r * 0.55, 2.6, color);
        self.fill_circle(cx, cy, 2.6, color);
        self.fill_circle(cx, cy + r * 0.55, 2.6, color);
        self.stroke_line(cx + 4.5, cy - r * 0.55, cx + r, cy - r * 0.55, 1.8, color);
        self.stroke_line(cx - r, cy, cx - 4.5, cy, 1.8, color);
        self.stroke_line(
            cx + 4.5,
            cy + r * 0.55,
            cx + r * 0.8,
            cy + r * 0.55,
            1.8,
            color,
        );
    }

    pub fn draw_icon_chevron(&mut self, cx: f32, cy: f32, r: f32, left: bool, color: Color) {
        let dir = if left { 1.0 } else { -1.0 };
        let pts = [
            (cx + dir * r * 0.35, cy - r * 0.6),
            (cx - dir * r * 0.35, cy),
            (cx + dir * r * 0.35, cy + r * 0.6),
        ];
        self.draw_polyline(&pts, 2.0, color);
    }

    pub fn draw_icon_refresh(&mut self, cx: f32, cy: f32, r: f32, angle_rad: f32, color: Color) {
        self.stroke_arc(
            cx,
            cy,
            r,
            angle_rad,
            std::f32::consts::PI * 1.55,
            1.9,
            color,
        );
        let tip_a = angle_rad + std::f32::consts::PI * 1.55;
        let tx = cx + r * tip_a.cos();
        let ty = cy + r * tip_a.sin();
        self.fill_circle(tx, ty, 2.1, color);
    }

    pub fn draw_icon_close(&mut self, cx: f32, cy: f32, r: f32, color: Color) {
        self.stroke_line(cx - r, cy - r, cx + r, cy + r, 1.9, color);
        self.stroke_line(cx + r, cy - r, cx - r, cy + r, 1.9, color);
    }

    pub fn draw_icon_pulse(&mut self, cx: f32, cy: f32, r: f32, color: Color) {
        let pts = [
            (cx - r, cy),
            (cx - r * 0.45, cy),
            (cx - r * 0.2, cy - r * 0.72),
            (cx + r * 0.15, cy + r * 0.65),
            (cx + r * 0.42, cy),
            (cx + r, cy),
        ];
        self.draw_polyline(&pts, 1.9, color);
    }

    pub fn draw_checkbox(&mut self, rect: Rect, checked: bool, color: Color) {
        if checked {
            self.fill_rrect(rect, 6.0, color);
            let pts = [
                (rect.x + rect.w * 0.24, rect.y + rect.h * 0.52),
                (rect.x + rect.w * 0.44, rect.y + rect.h * 0.72),
                (rect.x + rect.w * 0.78, rect.y + rect.h * 0.30),
            ];
            self.draw_polyline(&pts, 2.0, bg_base());
        } else {
            self.fill_rrect(rect, 6.0, rgba(148, 168, 190, 18));
            self.stroke_rrect(rect, 6.0, 1.2, rgba(148, 168, 190, 75));
        }
    }
}

pub fn rounded_rect_path(r: Rect, radius: f32) -> Option<Path> {
    if r.w <= 0.0 || r.h <= 0.0 {
        return None;
    }
    let rad = radius.min(r.w * 0.5).min(r.h * 0.5).max(0.0);
    let k = rad * 0.552_284_8;
    let x0 = r.x;
    let y0 = r.y;
    let x1 = r.x + r.w;
    let y1 = r.y + r.h;

    let mut pb = PathBuilder::new();
    pb.move_to(x0 + rad, y0);
    pb.line_to(x1 - rad, y0);
    if rad > 0.0 {
        pb.cubic_to(x1 - rad + k, y0, x1, y0 + rad - k, x1, y0 + rad);
    }
    pb.line_to(x1, y1 - rad);
    if rad > 0.0 {
        pb.cubic_to(x1, y1 - rad + k, x1 - rad + k, y1, x1 - rad, y1);
    }
    pb.line_to(x0 + rad, y1);
    if rad > 0.0 {
        pb.cubic_to(x0 + rad - k, y1, x0, y1 - rad + k, x0, y1 - rad);
    }
    pb.line_to(x0, y0 + rad);
    if rad > 0.0 {
        pb.cubic_to(x0, y0 + rad - k, x0 + rad - k, y0, x0 + rad, y0);
    }
    pb.close();
    pb.finish()
}
