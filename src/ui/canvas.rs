//! Optimized 2D vector canvas built on `tiny-skia` + `ab_glyph` + `resvg` + `png`.
//!
//! Memory & performance architecture:
//! - System font files are `mmap(MAP_PRIVATE)`-backed (zero anonymous heap RSS for 15-20MB CJK fonts)
//! - `FontEngine::measure()` computes glyph advances without rasterizing bitmaps
//! - Bounded glyph cache (4096 entries) & icon cache (256 pixmaps) prevent unbounded growth
//! - The background cache holds one color per scanline, independent of display width.
//! - A drawing pass borrows the destination, either shared Wayland memory or a PNG image.

use std::collections::HashMap;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::process::Command;
use std::ptr;
use std::sync::Arc;

use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder,
    Pixmap, PixmapMut, PixmapPaint, Point, SpreadMode, Stroke, Transform,
};

use crate::infra::icons::{IconData, IconResolver};
use crate::ui::theme::{Surface, bg_base, border, color, current_palette, tint, track_bg};

const MAX_GLYPH_CACHE: usize = 4096;
const MAX_ICON_CACHE: usize = 256;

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
    #[inline]
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
    #[inline]
    pub fn inset(&self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            w: (self.w - dx * 2.0).max(0.0),
            h: (self.h - dy * 2.0).max(0.0),
        }
    }
}

/// Read-only memory-mapped font file so OS page cache backs large CJK TrueType fonts
/// instead of private anonymous heap allocations.
struct MappedFont {
    ptr: *const u8,
    len: usize,
}

// SAFETY: Mapping is immutable (`PROT_READ`, `MAP_PRIVATE`) and valid until `Drop`.
unsafe impl Send for MappedFont {}
unsafe impl Sync for MappedFont {}

impl Drop for MappedFont {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.len > 0 {
            unsafe {
                libc::munmap(self.ptr as *mut libc::c_void, self.len);
            }
        }
    }
}

impl MappedFont {
    fn open(path: &str) -> Option<Self> {
        let file = File::open(path).ok()?;
        let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
        if len == 0 {
            return None;
        }
        let ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return None;
        }
        Some(Self {
            ptr: ptr.cast(),
            len,
        })
    }

    #[inline]
    fn as_bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    #[inline]
    fn font_ref(&self) -> Option<FontRef<'_>> {
        FontRef::try_from_slice(self.as_bytes()).ok()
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
    font: Option<FontRef<'static>>,
    cache: HashMap<GlyphKey, CachedGlyph>,
}

// ab_glyph sizes include ascenders and descenders. Keep the visible glyphs
// legible at compact dashboard sizes and use the same scale for fitting.
const TEXT_SCALE: f32 = 1.14;

impl FontEngine {
    pub fn load_system() -> Self {
        // One immutable font for this process. Parse the face once, never per character.
        static FONT: std::sync::LazyLock<Option<MappedFont>> = std::sync::LazyLock::new(|| {
            [
                "Maple Mono NF CN:style=Regular:fontformat=TrueType",
                "LXGW WenKai Screen:fontformat=TrueType",
                ":lang=zh:fontformat=TrueType",
                "WenQuanYi Micro Hei:fontformat=TrueType",
            ]
            .into_iter()
            .filter_map(fc_match_path)
            .find_map(|p| load_and_verify_font(&p, true))
            .or_else(|| {
                fc_match_path("sans-serif:fontformat=TrueType")
                    .and_then(|p| load_and_verify_font(&p, false))
            })
            .or_else(|| {
                [
                    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                    "/usr/share/fonts/TTF/DejaVuSans.ttf",
                    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
                ]
                .into_iter()
                .find_map(|p| load_and_verify_font(p, false))
            })
        });
        Self {
            font: FONT.as_ref().and_then(MappedFont::font_ref),
            cache: HashMap::with_capacity(256),
        }
    }

    #[cfg(test)]
    pub fn has_fonts(&self) -> bool {
        self.font.is_some()
    }

    #[cfg(test)]
    pub fn cache_len(&self) -> usize {
        self.cache.len()
    }

    /// Zero-allocation glyph advance lookup (never rasterizes bitmaps).
    #[inline]
    fn char_advance(&self, ch: char, px: f32) -> f32 {
        let Some(font) = &self.font else {
            return 0.0;
        };
        let scaled = font.as_scaled(PxScale::from(px * TEXT_SCALE));
        scaled.h_advance(font.glyph_id(ch))
    }

    /// Measures text width in logical pixels without rasterizing or mutating the glyph cache.
    pub fn measure(&self, text: &str, px: f32, _bold: bool) -> f32 {
        text.chars().map(|ch| self.char_advance(ch, px)).sum()
    }

    pub fn truncate_to_width<'a>(
        &self,
        text: &'a str,
        px: f32,
        _bold: bool,
        max_w: f32,
    ) -> std::borrow::Cow<'a, str> {
        let budget = max_w - self.char_advance('…', px);
        let mut end = 0;
        let mut width = 0.;
        for (i, ch) in text.char_indices() {
            width += self.char_advance(ch, px);
            if width > max_w {
                return format!("{}…", &text[..end]).into();
            }
            if width <= budget {
                end = i + ch.len_utf8();
            }
        }
        text.into()
    }

    fn rasterize(&mut self, ch: char, px: f32, bold: bool) -> Option<&CachedGlyph> {
        let key = GlyphKey {
            ch,
            px_x4: (px * 4.0).round().clamp(16.0, 400.0) as u16,
            bold,
        };
        if !self.cache.contains_key(&key) {
            if self.cache.len() >= MAX_GLYPH_CACHE {
                self.cache.clear();
            }
            let font = self.font.as_ref()?;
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
                let gamma = if bold { 0.72_f32 } else { 0.88_f32 };
                outlined.draw(|gx, gy, cov| {
                    let idx = (gy as usize) * w + (gx as usize);
                    if let Some(slot) = bitmap.get_mut(idx) {
                        let v = (cov.clamp(0.0, 1.0).powf(gamma) * 255.0).round() as u8;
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
    (!path.is_empty() && std::path::Path::new(&path).is_file()).then_some(path)
}

fn load_and_verify_font(path: &str, require_cjk: bool) -> Option<MappedFont> {
    let mf = MappedFont::open(path)?;
    {
        let font = mf.font_ref()?;
        let probe = font
            .glyph_id('A')
            .with_scale_and_position(PxScale::from(16.0), ab_glyph::point(0.0, 0.0));
        font.outline_glyph(probe)?;
        if require_cjk {
            let cjk_id = font.glyph_id('今');
            if cjk_id.0 == 0 {
                return None;
            }
            let cjk_probe =
                cjk_id.with_scale_and_position(PxScale::from(16.0), ab_glyph::point(0.0, 0.0));
            font.outline_glyph(cjk_probe)?;
        }
    }
    Some(mf)
}

pub struct IconCache {
    resolver: Arc<IconResolver>,
    size: u32,
    pixmaps: HashMap<String, Option<Pixmap>>,
}

impl IconCache {
    pub fn with_resolver(resolver: Arc<IconResolver>) -> Self {
        Self {
            resolver,
            size: 0,
            pixmaps: HashMap::with_capacity(64),
        }
    }

    pub fn resolver(&self) -> &Arc<IconResolver> {
        &self.resolver
    }

    pub fn get_pixmap(&mut self, app_id: &str, size: u32) -> Option<&Pixmap> {
        // All visible icons share the current display scale.
        if self.size != size {
            self.size = size;
            self.pixmaps.clear();
        }
        if !self.pixmaps.contains_key(app_id) {
            if self.pixmaps.len() >= MAX_ICON_CACHE {
                self.pixmaps.clear();
            }
            let decoded = self
                .resolver
                .resolve_icon(app_id)
                .and_then(|data| decode_icon(&data, size));
            self.pixmaps.insert(app_id.to_owned(), decoded);
        }
        self.pixmaps.get(app_id).and_then(Option::as_ref)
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
            let scale = (size as f32 / sz.width()).min(size as f32 / sz.height());
            let tx = (size as f32 - sz.width() * scale) * 0.5;
            let ty = (size as f32 - sz.height() * scale) * 0.5;
            resvg::render(
                &tree,
                Transform::from_scale(scale, scale).post_translate(tx, ty),
                &mut pixmap.as_mut(),
            );
            Some(pixmap)
        }
        "image/png" => {
            let src = Pixmap::decode_png(&data.bytes).ok()?;
            let (width, height) = (src.width(), src.height());
            if width == size && height == size {
                return Some(src);
            }
            let mut scaled = Pixmap::new(size, size)?;
            let scale = size as f32 / width.max(height) as f32;
            let tx = (size as f32 - width as f32 * scale) * 0.5;
            let ty = (size as f32 - height as f32 * scale) * 0.5;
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

pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    bg_cache: Option<(u32, Vec<Color>)>,
}

impl Frame {
    pub fn new(width: u32, height: u32, scale: f32) -> Self {
        Self {
            width: width.max(1),
            height: height.max(1),
            scale: scale.clamp(1., 4.),
            bg_cache: None,
        }
    }

    pub fn physical(&self) -> (u32, u32) {
        let pixels = |n: u32| (n as f32 * self.scale).round() as u32;
        (pixels(self.width), pixels(self.height))
    }

    pub fn canvas<'a>(&'a mut self, bytes: &'a mut [u8]) -> Option<Canvas<'a>> {
        let (w, h) = self.physical();
        Some(Canvas {
            pixmap: PixmapMut::from_bytes(bytes, w, h)?,
            logical_width: self.width,
            logical_height: self.height,
            scale: self.scale,
            bg_cache: &mut self.bg_cache,
        })
    }
}

/// Only offline rendering owns a full pixel allocation. The encoder consumes it.
pub struct Image {
    frame: Frame,
    pixels: Pixmap,
}

impl Image {
    pub fn new(width: u32, height: u32, scale: f32) -> Self {
        let frame = Frame::new(width, height, scale);
        let (w, h) = frame.physical();
        Self {
            frame,
            pixels: Pixmap::new(w, h).expect("allocate image"),
        }
    }
    pub fn canvas(&mut self) -> Canvas<'_> {
        self.frame
            .canvas(self.pixels.data_mut())
            .expect("image dimensions match frame")
    }
    #[cfg(test)]
    pub(super) fn pixels_rgba8(&self) -> &[u8] {
        self.pixels.data()
    }
    pub fn save_png(self, path: &str) -> anyhow::Result<()> {
        let (width, height) = (self.pixels.width(), self.pixels.height());
        // PNG uses straight alpha. Reuse the allocation and tiny-skia's rounding.
        let mut bytes = self.pixels.take();
        for pixel in bytes.as_chunks_mut::<4>().0 {
            if let [r, g, b, a @ 1..=254] = *pixel {
                let color = tiny_skia::PremultipliedColorU8::from_rgba(r, g, b, a)
                    .expect("premultiplied pixmap")
                    .demultiply();
                *pixel = [color.red(), color.green(), color.blue(), a];
            }
        }
        let mut output = std::io::BufWriter::new(File::create(path)?);
        let mut encoder = png::Encoder::new(&mut output, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&bytes)?;
        writer.finish()?;
        std::io::Write::flush(&mut output)?;
        Ok(())
    }
}

pub struct Canvas<'a> {
    pub pixmap: PixmapMut<'a>,
    pub logical_width: u32,
    pub logical_height: u32,
    pub scale: f32,
    bg_cache: &'a mut Option<(u32, Vec<Color>)>,
}

impl Canvas<'_> {
    pub fn phys_width(&self) -> u32 {
        self.pixmap.width()
    }

    pub fn phys_height(&self) -> u32 {
        self.pixmap.height()
    }

    #[inline]
    fn xf(&self) -> Transform {
        Transform::from_scale(self.scale, self.scale)
    }

    pub fn clear_background(&mut self) {
        let (w, h) = (self.phys_width() as usize, self.phys_height());
        let p = current_palette();
        if self.bg_cache.as_ref().is_none_or(|(bg, _)| *bg != p.bg) {
            let [r, g, b, _] = p.bg.to_be_bytes();
            let rows = (0..h)
                .map(|y| {
                    let glow = (1. - y as f32 / h as f32).powi(3);
                    if p != crate::noctalia::DARK {
                        let [ar, ag, ab, _] = p.accent.to_be_bytes();
                        let blend = |v: u8, a: u8| {
                            (v as f32 + (a as f32 - v as f32) * glow * 0.08).round() as u8
                        };
                        return Color::from_rgba8(blend(r, ar), blend(g, ag), blend(b, ab), 255);
                    }
                    Color::from_rgba8(
                        r + (23. * glow) as u8,
                        g + (16. * glow) as u8,
                        b + (41. * glow) as u8,
                        255,
                    )
                })
                .collect();
            *self.bg_cache = Some((p.bg, rows));
        }
        let (_, rows) = self.bg_cache.as_ref().unwrap();
        for (row, color) in self.pixmap.pixels_mut().chunks_exact_mut(w).zip(rows) {
            row.fill(color.premultiply().to_color_u8());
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
    /// Fill a rounded rectangle split by a crisp, anti-aliased diagonal.
    /// The top-left half uses `top_left`, and the bottom-right half uses `bottom_right`.
    pub fn fill_rrect_diag(
        &mut self,
        rect: Rect,
        radius: f32,
        top_left: Color,
        bottom_right: Color,
    ) {
        if top_left == bottom_right {
            self.fill_rrect(rect, radius, top_left);
            return;
        }
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        let scale = self.scale;
        let x0 = ((rect.x * scale).floor() as i32).max(0);
        let y0 = ((rect.y * scale).floor() as i32).max(0);
        let x1 = (((rect.x + rect.w) * scale).ceil() as i32).min(self.phys_width() as i32);
        let y1 = (((rect.y + rect.h) * scale).ceil() as i32).min(self.phys_height() as i32);
        let half_w = rect.w * 0.5;
        let half_h = rect.h * 0.5;
        let radius = radius.min(half_w).min(half_h).max(0.0);
        let inv_diag = (1.0 / (rect.w * rect.w) + 1.0 / (rect.h * rect.h)).sqrt();
        let blend = |dst: &mut [u8], color: Color, coverage: f32| {
            let alpha = (color.alpha() * coverage).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                return;
            }
            let inv = 1.0 - alpha;
            let src = [color.red(), color.green(), color.blue()];
            for (slot, value) in dst[..3].iter_mut().zip(src) {
                *slot = ((value * alpha + (*slot as f32 / 255.0) * inv) * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
            dst[3] = ((alpha + dst[3] as f32 / 255.0 * inv) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
        };
        let width = self.phys_width() as usize;
        let data = self.pixmap.data_mut();
        for py in y0..y1 {
            for px in x0..x1 {
                let lx = (px as f32 + 0.5) / scale;
                let ly = (py as f32 + 0.5) / scale;
                let qx = (lx - rect.x - half_w).abs() - (half_w - radius);
                let qy = (ly - rect.y - half_h).abs() - (half_h - radius);
                let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
                let inside = qx.max(qy).min(0.0);
                let sdf = outside + inside - radius;
                let edge = (0.5 - sdf * scale).clamp(0.0, 1.0);
                if edge == 0.0 {
                    continue;
                }
                let signed = ((lx - (rect.x + half_w)) / rect.w
                    + (ly - (rect.y + half_h)) / rect.h)
                    / inv_diag
                    * scale;
                let split = (0.5 + signed * 0.5).clamp(0.0, 1.0);
                let index = (py as usize * width + px as usize) * 4;
                let dst = &mut data[index..index + 4];
                blend(dst, top_left, edge * (1.0 - split));
                blend(dst, bottom_right, edge * split);
            }
        }
    }

    pub fn fill_rrect_vgrad(&mut self, rect: Rect, radius: f32, top: Color, bottom: Color) {
        self.fill_rrect_grad(
            rect,
            radius,
            Point::from_xy(rect.x, rect.y),
            Point::from_xy(rect.x, rect.y + rect.h),
            top,
            bottom,
        );
    }

    pub fn fill_rrect_hgrad(&mut self, rect: Rect, radius: f32, left: Color, right: Color) {
        self.fill_rrect_grad(
            rect,
            radius,
            Point::from_xy(rect.x, rect.y),
            Point::from_xy(rect.x + rect.w, rect.y),
            left,
            right,
        );
    }

    fn fill_rrect_grad(
        &mut self,
        rect: Rect,
        radius: f32,
        p0: Point,
        p1: Point,
        c0: Color,
        c1: Color,
    ) {
        let Some(path) = rounded_rect_path(rect, radius) else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            ..Paint::default()
        };
        if let Some(shader) = LinearGradient::new(
            p0,
            p1,
            vec![GradientStop::new(0.0, c0), GradientStop::new(1.0, c1)],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            paint.shader = shader;
        } else {
            paint.set_color(c0);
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
        self.glass(rect, Surface::Card, radius, hovered);
    }

    pub fn surface(&mut self, rect: Rect, role: Surface) {
        self.glass(rect, role, current_palette().surface(role).radius, false);
    }

    fn glass(&mut self, rect: Rect, role: Surface, radius: f32, hovered: bool) {
        let glass = current_palette().surface(role);
        let radius = radius.min(rect.h * 0.5).min(rect.w * 0.5);
        let fill = if hovered {
            current_palette().card_hover
        } else {
            glass.fill
        };
        if glass.shadow != 0 {
            // Keep shadows outside the panel so its fill transmits the background.
            for (spread, alpha) in [(4., 14), (2., 26), (0., 46)] {
                let shadow = Rect {
                    y: rect.y + 4.,
                    ..rect
                }
                .inset(-spread, -spread);
                self.stroke_rrect(shadow, radius + spread, 2., tint(glass.shadow, alpha));
            }
            self.fill_rrect(rect, radius, color(fill));
            self.fill_rrect_grad(
                rect,
                radius,
                Point::from_xy(rect.x, rect.y),
                Point::from_xy(rect.x + rect.w * 0.22, rect.y + rect.h),
                tint(glass.highlight, 18),
                tint(glass.highlight, 0),
            );
            self.stroke_line(
                rect.x + radius,
                rect.y + 0.75,
                rect.x + rect.w - radius,
                rect.y + 0.75,
                1.,
                color(glass.highlight),
            );
        } else {
            self.fill_rrect(rect, radius, color(fill));
        }
        self.stroke_rrect(
            rect,
            radius,
            1.,
            color(if hovered {
                current_palette().accent
            } else {
                glass.edge
            }),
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

    /// Open arc with round caps (progress rings, refresh icon).
    pub fn stroke_arc(
        &mut self,
        center: (f32, f32),
        r: f32,
        start_rad: f32,
        sweep_rad: f32,
        width: f32,
        color: Color,
    ) {
        self.stroke_arc_with(
            center,
            r,
            (start_rad, sweep_rad),
            width,
            color,
            LineCap::Round,
        );
    }

    /// Open arc with flat caps: adjacent segments never bleed into the gap between them.
    pub fn stroke_arc_butt(
        &mut self,
        center: (f32, f32),
        r: f32,
        start_rad: f32,
        sweep_rad: f32,
        width: f32,
        color: Color,
    ) {
        self.stroke_arc_with(
            center,
            r,
            (start_rad, sweep_rad),
            width,
            color,
            LineCap::Butt,
        );
    }

    fn stroke_arc_with(
        &mut self,
        (cx, cy): (f32, f32),
        r: f32,
        (start_rad, sweep_rad): (f32, f32),
        width: f32,
        color: Color,
        line_cap: LineCap,
    ) {
        if sweep_rad.abs() < 0.005 {
            return;
        }
        let steps = ((sweep_rad.abs() * r / 3.0).ceil() as usize).clamp(8, 120);
        let mut pb = PathBuilder::new();
        for i in 0..=steps {
            let a = start_rad + sweep_rad * (i as f32 / steps as f32);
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
            line_cap,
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

    pub fn stroke_dashed_h(&mut self, x1: f32, x2: f32, y: f32, width: f32, color: Color) {
        let mut x = x1;
        while x < x2 {
            self.stroke_line(x, y, (x + 5.0).min(x2), y, width, color);
            x += 10.0;
        }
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
        self.pixmap.draw_pixmap(
            (x * self.scale).round() as i32,
            (y * self.scale).round() as i32,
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
        (x, y): (f32, f32),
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
        let phys_px = px * TEXT_SCALE * s;
        let baseline = (y + px * 0.86) * s;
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

            let r0 = (-gy).max(0);
            let r1 = (h - gy).min(gh);
            let c0 = (-gx).max(0);
            let c1 = (w - gx).min(gw);
            for row in r0..r1 {
                let row_dst = ((gy + row) * w) as usize;
                let row_src = (row * gw) as usize;
                for col in c0..c1 {
                    let cov = g.bitmap[row_src + col as usize] as u32;
                    if cov == 0 {
                        continue;
                    }
                    let alpha = (cov * ca) / 255;
                    if alpha == 0 {
                        continue;
                    }
                    let idx = (row_dst + (gx + col) as usize) * 4;
                    let inv = 255 - alpha;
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
        (right_x, y): (f32, f32),
        px: f32,
        bold: bool,
        color: Color,
    ) {
        let tw = fonts.measure(text, px, bold);
        self.draw_text(fonts, text, (right_x - tw, y), px, bold, color);
    }

    pub fn draw_text_centered(
        &mut self,
        fonts: &mut FontEngine,
        text: &str,
        (cx, y): (f32, f32),
        px: f32,
        bold: bool,
        color: Color,
    ) {
        let tw = fonts.measure(text, px, bold);
        self.draw_text(fonts, text, (cx - tw * 0.5, y), px, bold, color);
    }

    /// Fallback for compositors without ABGR8888. Alpha stays premultiplied.
    pub fn convert_to_argb8888(&mut self) {
        for pixel in self.pixmap.data_mut().as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    }

    // Crisp vector icon primitives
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
        let h = s * 0.48;
        self.stroke_line(cx - h, cy - h * 0.65, cx + h, cy - h * 0.65, 2.0, color);
        self.stroke_line(cx - h, cy, cx + h * 0.55, cy, 2.0, color);
        self.stroke_line(
            cx - h,
            cy + h * 0.65,
            cx + h * 0.15,
            cy + h * 0.65,
            2.0,
            color,
        );
        self.fill_circle(cx + h * 0.78, cy + h * 0.65, 2.2, color);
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
        for dy in [-0.55, 0.0, 0.55] {
            self.fill_circle(cx, cy + r * dy, 2.6, color);
        }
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
        let d = if left { 1.0 } else { -1.0 };
        self.draw_polyline(
            &[
                (cx + d * r * 0.35, cy - r * 0.6),
                (cx - d * r * 0.35, cy),
                (cx + d * r * 0.35, cy + r * 0.6),
            ],
            2.0,
            color,
        );
    }

    pub fn draw_icon_refresh(&mut self, cx: f32, cy: f32, r: f32, angle: f32, color: Color) {
        let sweep = std::f32::consts::PI * 1.55;
        self.stroke_arc((cx, cy), r, angle, sweep, 1.9, color);
        let tip = angle + sweep;
        self.fill_circle(cx + r * tip.cos(), cy + r * tip.sin(), 2.1, color);
    }

    pub fn draw_icon_close(&mut self, cx: f32, cy: f32, r: f32, color: Color) {
        self.stroke_line(cx - r, cy - r, cx + r, cy + r, 1.9, color);
        self.stroke_line(cx + r, cy - r, cx - r, cy + r, 1.9, color);
    }

    pub fn draw_icon_pulse(&mut self, cx: f32, cy: f32, r: f32, color: Color) {
        self.draw_polyline(
            &[
                (cx - r, cy),
                (cx - r * 0.45, cy),
                (cx - r * 0.2, cy - r * 0.72),
                (cx + r * 0.15, cy + r * 0.65),
                (cx + r * 0.42, cy),
                (cx + r, cy),
            ],
            1.9,
            color,
        );
    }

    pub fn draw_checkbox(&mut self, rect: Rect, checked: bool, color: Color) {
        if checked {
            self.fill_rrect(rect, 6.0, color);
            self.draw_polyline(
                &[
                    (rect.x + rect.w * 0.24, rect.y + rect.h * 0.52),
                    (rect.x + rect.w * 0.44, rect.y + rect.h * 0.72),
                    (rect.x + rect.w * 0.78, rect.y + rect.h * 0.30),
                ],
                2.0,
                bg_base(),
            );
        } else {
            self.fill_rrect(rect, 6.0, track_bg());
            self.stroke_rrect(rect, 6.0, 1.2, border());
        }
    }
}

pub fn rounded_rect_path(r: Rect, radius: f32) -> Option<Path> {
    if r.w <= 0.0 || r.h <= 0.0 {
        return None;
    }
    let rad = radius.min(r.w * 0.5).min(r.h * 0.5).max(0.0);
    let k = rad * 0.552_284_8;
    let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measure_is_zero_rasterization_and_cache_stays_empty() {
        let fonts = FontEngine::load_system();
        assert!(fonts.has_fonts(), "system font should load via mmap");
        let w = fonts.measure("TaiL 专注统计 12:34", 16.0, true);
        assert!(w > 40.0, "measured width should be positive, got {w}");
        assert_eq!(
            fonts.cache_len(),
            0,
            "measure() must NOT rasterize bitmaps into the glyph cache"
        );
    }

    #[test]
    fn background_cache_reuses_buffer_across_frames() {
        let mut image = Image::new(320, 200, 1.25);
        let mut c = image.canvas();
        assert!(c.bg_cache.is_none());
        c.clear_background();
        assert!(c.bg_cache.is_some());
        let first = c.pixmap.as_ref().data().to_vec();
        c.pixmap.fill(Color::WHITE);
        c.clear_background();
        assert_eq!(c.pixmap.as_ref().data(), first.as_slice());
    }
}
