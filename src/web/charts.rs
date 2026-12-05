//! Rust-compiled WebAssembly chart & layout geometry engine for TaiL.
//!
//! Compiled to `wasm32-unknown-unknown` with zero external crates:
//! generates crisp, rounded SVG visualizations (24h activity bar chart,
//! category donut ring, 7-day trend spline, token velocity chart) directly
//! from Rust into WASM linear memory.

use core::fmt::Write;
use core::slice;

struct Buf {
    data: [u8; 65536],
    len: usize,
}

impl Buf {
    const fn new() -> Self {
        Self {
            data: [0; 65536],
            len: 0,
        }
    }
    fn clear(&mut self) {
        self.len = 0;
    }
    fn push_str(&mut self, s: &str) {
        let b = s.as_bytes();
        let avail = self.data.len().saturating_sub(self.len);
        let n = b.len().min(avail);
        self.data[self.len..self.len + n].copy_from_slice(&b[..n]);
        self.len += n;
    }
}

impl Write for Buf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.push_str(s);
        Ok(())
    }
}

static mut OUT: Buf = Buf::new();
static mut IN_F64: [f64; 128] = [0.0; 128];

#[unsafe(no_mangle)]
pub extern "C" fn in_ptr() -> *mut f64 {
    core::ptr::addr_of_mut!(IN_F64).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn out_ptr() -> *const u8 {
    unsafe { (*core::ptr::addr_of!(OUT)).data.as_ptr() }
}

#[unsafe(no_mangle)]
pub extern "C" fn out_len() -> usize {
    unsafe { (*core::ptr::addr_of!(OUT)).len }
}

/// Renders a 24-hour rounded capsule bar chart SVG with smooth staggered animations.
/// Input: `IN_F64[0..24]` = seconds (or tokens) per hour.
/// `active_hour`: current hour 0..23, or -1 if not today.
/// `mode`: 0 = activity (turquoise), 1 = tokens (cyan-mint).
#[unsafe(no_mangle)]
pub extern "C" fn render_hourly_svg(active_hour: i32, mode: i32) -> usize {
    let vals = unsafe { slice::from_raw_parts(core::ptr::addr_of!(IN_F64).cast::<f64>(), 24) };
    let out = unsafe { &mut *core::ptr::addr_of_mut!(OUT) };
    out.clear();

    let mut max_v = 1.0_f64;
    for &v in vals {
        if v > max_v {
            max_v = v;
        }
    }

    let w = 640.0_f64;
    let h = 158.0_f64;
    let pad_x = 12.0_f64;
    let pad_top = 14.0_f64;
    let pad_bot = 26.0_f64;
    let chart_h = h - pad_top - pad_bot;
    let slot = (w - pad_x * 2.0) / 24.0;
    let bar_w = (slot * 0.56).clamp(8.0, 16.0);

    let (grad_id, c1, c2, glow) = if mode == 1 {
        ("tokGrad", "#67e8f9", "#14b8a6", "#22d3ee")
    } else {
        ("actGrad", "#5eead4", "#0d9488", "#2dd4bf")
    };

    let _ = write!(
        out,
        r##"<svg viewBox="0 0 {w} {h}" class="chart-svg" xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="{grad_id}" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{c1}"/><stop offset="100%" stop-color="{c2}" stop-opacity="0.72"/></linearGradient><linearGradient id="{grad_id}Hi" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="#ccfbf1"/><stop offset="100%" stop-color="{glow}"/></linearGradient></defs>"##
    );

    // Subtle horizontal guide lines
    for i in 0..3 {
        let y = pad_top + chart_h * (i as f64 / 2.0);
        let _ = write!(
            out,
            r##"<line x1="{pad_x}" y1="{y:.1}" x2="{x2:.1}" y2="{y:.1}" stroke="rgba(148,163,184,0.09)" stroke-dasharray="3 5"/>"##,
            x2 = w - pad_x
        );
    }

    for (hr, &v) in vals.iter().enumerate() {
        let cx = pad_x + slot * (hr as f64) + slot * 0.5;
        let x = cx - bar_w * 0.5;
        let ratio = (v / max_v).clamp(0.0, 1.0);
        let bh = if v > 0.0 {
            (ratio * chart_h).max(6.0)
        } else {
            4.0
        };
        let y = pad_top + chart_h - bh;
        let is_now = active_hour == hr as i32;
        let fill = if v <= 0.0 {
            "rgba(148,163,184,0.10)"
        } else if is_now {
            if mode == 1 {
                "url(#tokGradHi)"
            } else {
                "url(#actGradHi)"
            }
        } else if mode == 1 {
            "url(#tokGrad)"
        } else {
            "url(#actGrad)"
        };
        let delay = hr * 18;
        let _ = write!(
            out,
            r##"<rect class="bar-rect" data-hr="{hr}" data-val="{v:.2}" x="{x:.1}" y="{y:.1}" width="{bar_w:.1}" height="{bh:.1}" rx="{rx:.1}" fill="{fill}" style="animation-delay:{delay}ms"/>"##,
            rx = bar_w * 0.5
        );

        if hr % 3 == 0 {
            let label_color = if is_now { "#5eead4" } else { "#64748b" };
            let _ = write!(
                out,
                r##"<text x="{cx:.1}" y="{ly:.1}" text-anchor="middle" font-size="10.5" fill="{label_color}" font-weight="{fw}">{hr:02}</text>"##,
                ly = h - 7.0,
                fw = if is_now { "600" } else { "500" }
            );
        }
    }

    out.push_str("</svg>");
    out.len
}

/// Renders a sleek rounded SVG donut chart for category distribution.
/// Input: `IN_F64[0..count]` = segment values.
#[unsafe(no_mangle)]
pub extern "C" fn render_donut_svg(count: usize) -> usize {
    let n = count.min(8);
    let vals = unsafe { slice::from_raw_parts(core::ptr::addr_of!(IN_F64).cast::<f64>(), n) };
    let out = unsafe { &mut *core::ptr::addr_of_mut!(OUT) };
    out.clear();

    let total: f64 = vals.iter().copied().filter(|v| *v > 0.0).sum();
    let palette = [
        "#2dd4bf", "#38bdf8", "#818cf8", "#34d399", "#fbbf24", "#f472b6", "#94a3b8", "#64748b",
    ];
    let r = 56.0_f64;
    let circ = 2.0 * core::f64::consts::PI * r;

    out.push_str(
        r##"<svg viewBox="0 0 148 148" class="donut-svg" xmlns="http://www.w3.org/2000/svg"><circle cx="74" cy="74" r="56" fill="none" stroke="rgba(148,163,184,0.12)" stroke-width="14"/>"##,
    );

    if total > 0.0 {
        let mut offset = 0.0_f64;
        for (i, &v) in vals.iter().enumerate() {
            if v <= 0.0 {
                continue;
            }
            let frac = v / total;
            let gap = if n > 1 { 4.5 } else { 0.0 };
            let dash = (frac * circ - gap).max(2.0);
            let color = palette[i % palette.len()];
            let _ = write!(
                out,
                r##"<circle class="donut-seg" cx="74" cy="74" r="56" fill="none" stroke="{color}" stroke-width="14" stroke-linecap="round" stroke-dasharray="{dash:.2} {circ:.2}" stroke-dashoffset="{off:.2}" transform="rotate(-90 74 74)"/>"##,
                off = -offset
            );
            offset += frac * circ;
        }
    }

    out.push_str("</svg>");
    out.len
}

/// Renders a 7-day smooth area + capsule bar trend chart.
/// Input: `IN_F64[0..count]` = daily values.
/// `selected_idx`: index of currently viewed day (0..count-1).
#[unsafe(no_mangle)]
pub extern "C" fn render_trend_svg(count: usize, selected_idx: i32, mode: i32) -> usize {
    let n = count.clamp(1, 31);
    let vals = unsafe { slice::from_raw_parts(core::ptr::addr_of!(IN_F64).cast::<f64>(), n) };
    let out = unsafe { &mut *core::ptr::addr_of_mut!(OUT) };
    out.clear();

    let mut max_v = 1.0_f64;
    for &v in vals {
        if v > max_v {
            max_v = v;
        }
    }

    let w = 320.0_f64;
    let h = 112.0_f64;
    let pad_x = 14.0_f64;
    let pad_top = 12.0_f64;
    let pad_bot = 14.0_f64;
    let chart_h = h - pad_top - pad_bot;
    let slot = (w - pad_x * 2.0) / (n as f64);
    let bar_w = (slot * 0.44).clamp(6.0, 22.0);

    let (c_top, c_bot, c_hi) = if mode == 1 {
        ("#67e8f9", "#0891b2", "#a5f3fc")
    } else {
        ("#5eead4", "#0f766e", "#99f6e4")
    };

    let _ = write!(
        out,
        r##"<svg viewBox="0 0 {w} {h}" class="trend-svg" xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="trGrad{mode}" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{c_top}"/><stop offset="100%" stop-color="{c_bot}" stop-opacity="0.45"/></linearGradient><linearGradient id="trArea{mode}" x1="0" y1="0" x2="0" y2="1"><stop offset="0%" stop-color="{c_top}" stop-opacity="0.22"/><stop offset="100%" stop-color="{c_top}" stop-opacity="0.0"/></linearGradient></defs>"##
    );

    // Smooth polyline path
    let mut line_pts = Buf::new();
    let mut area_pts = Buf::new();
    let base_y = pad_top + chart_h;
    for (i, &v) in vals.iter().enumerate() {
        let cx = pad_x + slot * (i as f64) + slot * 0.5;
        let ratio = (v / max_v).clamp(0.0, 1.0);
        let cy = base_y - (ratio * chart_h);
        if i == 0 {
            let _ = write!(line_pts, "M{cx:.1},{cy:.1}");
            let _ = write!(area_pts, "M{cx:.1},{base_y:.1} L{cx:.1},{cy:.1}");
        } else {
            let _ = write!(line_pts, " L{cx:.1},{cy:.1}");
            let _ = write!(area_pts, " L{cx:.1},{cy:.1}");
        }
        if i + 1 == n {
            let _ = write!(area_pts, " L{cx:.1},{base_y:.1} Z");
        }
    }
    let line_str = core::str::from_utf8(&line_pts.data[..line_pts.len]).unwrap_or("");
    let area_str = core::str::from_utf8(&area_pts.data[..area_pts.len]).unwrap_or("");
    let _ = write!(
        out,
        r##"<path d="{area_str}" fill="url(#trArea{mode})"/><path d="{line_str}" fill="none" stroke="{c_top}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" opacity="0.55"/>"##
    );

    for (i, &v) in vals.iter().enumerate() {
        let cx = pad_x + slot * (i as f64) + slot * 0.5;
        let x = cx - bar_w * 0.5;
        let ratio = (v / max_v).clamp(0.0, 1.0);
        let bh = if v > 0.0 {
            (ratio * chart_h).max(6.0)
        } else {
            4.0
        };
        let y = base_y - bh;
        let sel = selected_idx == i as i32;
        let fill = if v <= 0.0 {
            "rgba(148,163,184,0.12)"
        } else if sel {
            c_hi
        } else {
            if mode == 1 {
                "url(#trGrad1)"
            } else {
                "url(#trGrad0)"
            }
        };
        let _ = write!(
            out,
            r##"<rect class="trend-bar{cls}" data-idx="{i}" x="{x:.1}" y="{y:.1}" width="{bar_w:.1}" height="{bh:.1}" rx="{rx:.1}" fill="{fill}"/>"##,
            cls = if sel { " is-selected" } else { "" },
            rx = bar_w * 0.5
        );
    }

    out.push_str("</svg>");
    out.len
}
