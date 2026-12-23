//! Pure-Rust native Wayland windowing layer (zero C GUI dependencies).
//!
//! Speaks `wl_compositor`, `wl_shm`, `xdg_wm_base`, `zxdg_decoration_manager_v1`,
//! `wp_fractional_scale_v1`, `wp_viewporter`, and `wl_seat` over the Wayland socket.
//! Uses lazy double-buffered memfd SHM slots tracked via `wl_buffer.release`
//! (single buffer memory when idle, tear-free swap during animations).

use std::fs::File;
use std::os::fd::AsFd;
use std::os::unix::io::FromRawFd;
use std::ptr;

use anyhow::{Context, Result, bail};
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_pointer, wl_registry, wl_seat, wl_shm,
    wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::decoration::zv1::client::{
    zxdg_decoration_manager_v1, zxdg_toplevel_decoration_v1,
};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

use crate::ui::canvas::{Canvas, Frame};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub enum InputEvent {
    PointerMove { x: f32, y: f32 },
    PointerDown { x: f32, y: f32, button: u32 },
    Scroll { dy: f32 },
    Key { keycode: u32 },
    Resize,
    Close,
}

pub const BTN_LEFT: u32 = 0x110;
pub const KEY_ESC: u32 = 1;
pub const KEY_1: u32 = 2;
pub const KEY_7: u32 = 8;
pub const KEY_Q: u32 = 16;
pub const KEY_R: u32 = 19;
pub const KEY_P: u32 = 25;
pub const KEY_T: u32 = 20;
pub const KEY_ENTER: u32 = 28;
pub const KEY_C: u32 = 46;
pub const KEY_PAGEUP: u32 = 104;
pub const KEY_PAGEDOWN: u32 = 109;
pub const KEY_J: u32 = 36;
pub const KEY_K: u32 = 37;
pub const KEY_UP: u32 = 103;
pub const KEY_LEFT: u32 = 105;
pub const KEY_RIGHT: u32 = 106;
pub const KEY_DOWN: u32 = 108;

struct ShmBuffer {
    buffer: wl_buffer::WlBuffer,
    mmap: *mut u8,
    len: usize,
    width: u32,
    height: u32,
}

impl Drop for ShmBuffer {
    fn drop(&mut self) {
        self.buffer.destroy();
        if !self.mmap.is_null() && self.len > 0 {
            unsafe {
                libc::munmap(self.mmap.cast(), self.len);
            }
        }
    }
}

impl ShmBuffer {
    fn create(
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<WaylandState>,
        slot: usize,
        width: u32,
        height: u32,
        format: wl_shm::Format,
    ) -> Result<Self> {
        let stride = width.checked_mul(4).context("Wayland stride overflow")?;
        let len = stride
            .checked_mul(height)
            .filter(|&n| n <= i32::MAX as u32)
            .context("Wayland surface too large")? as usize;
        let fd = unsafe { libc::memfd_create(c"tailctl-shm".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            bail!("memfd_create 失败: {}", std::io::Error::last_os_error());
        }
        let file = unsafe { File::from_raw_fd(fd) };
        file.set_len(len as u64)
            .context("调整 SHM 缓冲区大小失败")?;

        let mmap = unsafe {
            libc::mmap(
                ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if mmap == libc::MAP_FAILED {
            bail!("mmap SHM 失败: {}", std::io::Error::last_os_error());
        }

        let pool = shm.create_pool(file.as_fd(), len as i32, qh, ());
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride as i32,
            format,
            qh,
            slot,
        );

        // The buffer holds the server-side reference to the mapped storage.
        pool.destroy();
        Ok(Self {
            buffer,
            mmap: mmap.cast(),
            len,
            width,
            height,
        })
    }

    fn bytes_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.mmap, self.len) }
    }
}

struct WaylandState {
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm_base: Option<xdg_wm_base::XdgWmBase>,
    decoration_mgr: Option<zxdg_decoration_manager_v1::ZxdgDecorationManagerV1>,
    fractional_scale_mgr: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    seat: Option<wl_seat::WlSeat>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    keys: KeyboardState,

    surface: Option<wl_surface::WlSurface>,
    xdg_surface: Option<xdg_surface::XdgSurface>,
    toplevel: Option<xdg_toplevel::XdgToplevel>,
    _decoration: Option<zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1>,
    _fractional_scale: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    viewport: Option<wp_viewport::WpViewport>,

    configured: bool,
    frame_ready: bool,
    closed: bool,
    frame: Frame,
    format: wl_shm::Format,
    pointer_x: f32,
    pointer_y: f32,
    buffer_busy: [bool; 2],
    events: Vec<InputEvent>,
}

pub struct WaylandWindow {
    conn: Connection,
    queue: EventQueue<WaylandState>,
    state: WaylandState,
    slots: [Option<ShmBuffer>; 2],
    last_present: Instant,
}

pub(super) fn free_slot(busy: [bool; 2]) -> Option<usize> {
    busy.iter().position(|in_use| !in_use)
}

// Keep one reusable slot when the compositor has already released both.
pub(super) fn spare_slot(busy: [bool; 2]) -> Option<usize> {
    (0..2).rev().find(|&slot| !busy[slot])
}

impl WaylandWindow {
    pub fn open(title: &str, app_id: &str, init_w: u32, init_h: u32) -> Result<Self> {
        let conn = Connection::connect_to_env()
            .context("无法连接 Wayland 合成器（请确认 WAYLAND_DISPLAY）")?;
        let mut queue = conn.new_event_queue::<WaylandState>();
        let qh = queue.handle();

        let mut state = WaylandState {
            compositor: None,
            shm: None,
            wm_base: None,
            decoration_mgr: None,
            fractional_scale_mgr: None,
            viewporter: None,
            seat: None,
            pointer: None,
            keyboard: None,
            keys: KeyboardState::default(),
            surface: None,
            xdg_surface: None,
            toplevel: None,
            _decoration: None,
            _fractional_scale: None,
            viewport: None,
            configured: false,
            frame_ready: true,
            closed: false,
            frame: Frame::new(init_w, init_h, 1.),
            format: wl_shm::Format::Argb8888,
            pointer_x: -1.0,
            pointer_y: -1.0,
            buffer_busy: [false; 2],
            events: Vec::new(),
        };

        conn.display().get_registry(&qh, ());
        queue
            .roundtrip(&mut state)
            .context("Wayland registry roundtrip 失败")?;
        queue
            .roundtrip(&mut state)
            .context("Wayland seat roundtrip 失败")?;

        let compositor = state
            .compositor
            .as_ref()
            .context("Wayland 合成器未提供 wl_compositor")?;
        if state.shm.is_none() {
            bail!("Wayland 合成器未提供 wl_shm");
        }
        let wm_base = state
            .wm_base
            .as_ref()
            .context("Wayland 合成器未提供 xdg_wm_base")?;

        let surface = compositor.create_surface(&qh, ());
        if let Some(mgr) = state.fractional_scale_mgr.as_ref() {
            state._fractional_scale = Some(mgr.get_fractional_scale(&surface, &qh, ()));
        }
        if let Some(vp) = state.viewporter.as_ref() {
            state.viewport = Some(vp.get_viewport(&surface, &qh, ()));
        }
        let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg_surface.get_toplevel(&qh, ());
        toplevel.set_title(title.to_owned());
        toplevel.set_app_id(app_id.to_owned());
        use crate::noctalia::{MIN_H, MIN_W};
        toplevel.set_min_size(MIN_W as i32, MIN_H as i32);

        if let Some(mgr) = state.decoration_mgr.as_ref() {
            let dec = mgr.get_toplevel_decoration(&toplevel, &qh, ());
            dec.set_mode(zxdg_toplevel_decoration_v1::Mode::ServerSide);
            state._decoration = Some(dec);
        }

        surface.commit();
        state.surface = Some(surface);
        state.xdg_surface = Some(xdg_surface);
        state.toplevel = Some(toplevel);

        while !state.configured && !state.closed {
            queue.blocking_dispatch(&mut state)?;
        }

        Ok(Self {
            conn,
            queue,
            state,
            slots: [None, None],
            last_present: Instant::now(),
        })
    }

    pub fn width(&self) -> u32 {
        self.state.frame.width
    }
    pub fn is_closed(&self) -> bool {
        self.state.closed
    }
    pub fn frame_ready(&self) -> bool {
        self.state.frame_ready && free_slot(self.state.buffer_busy).is_some()
    }

    pub fn poll_events(&mut self, timeout_ms: i32) -> Result<Vec<InputEvent>> {
        let _ = self.conn.flush();
        self.queue.dispatch_pending(&mut self.state)?;

        if let Some(guard) = self.conn.prepare_read() {
            let fd = std::os::fd::AsRawFd::as_raw_fd(&guard.connection_fd());
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            if rc > 0 {
                let _ = guard.read();
            } else {
                drop(guard);
            }
            self.queue.dispatch_pending(&mut self.state)?;
        }

        if self.slots.iter().all(Option::is_some)
            && self.last_present.elapsed() >= Duration::from_millis(600)
            && let Some(slot) = spare_slot(self.state.buffer_busy)
        {
            self.slots[slot] = None;
        }
        Ok(std::mem::take(&mut self.state.events))
    }

    pub fn present(
        &mut self,
        request_next_frame: bool,
        draw: impl FnOnce(&mut Canvas),
    ) -> Result<()> {
        let shm = self.state.shm.as_ref().context("missing wl_shm")?;
        let surface = self.state.surface.as_ref().context("missing wl_surface")?;
        let qh = self.queue.handle();
        let frame = &mut self.state.frame;
        let (phys_w, phys_h) = frame.physical();
        let slot = free_slot(self.state.buffer_busy).context("all Wayland buffers busy")?;
        let target = &mut self.slots[slot];
        if target
            .as_ref()
            .is_none_or(|b| (b.width, b.height) != (phys_w, phys_h))
        {
            *target = Some(ShmBuffer::create(
                shm,
                &qh,
                slot,
                phys_w,
                phys_h,
                self.state.format,
            )?);
        }
        let buf = target.as_mut().unwrap();
        {
            // Only a released buffer may be borrowed, and the borrow ends before attach.
            let mut canvas = frame
                .canvas(buf.bytes_mut())
                .context("invalid SHM dimensions")?;
            draw(&mut canvas);
            if self.state.format == wl_shm::Format::Argb8888 {
                canvas.convert_to_argb8888();
            }
        }
        if let Some(vp) = self.state.viewport.as_ref() {
            vp.set_destination(frame.width as i32, frame.height as i32);
        } else {
            surface.set_buffer_scale(frame.scale as i32);
        }
        self.state.buffer_busy[slot] = true;
        surface.attach(Some(&buf.buffer), 0, 0);
        surface.damage_buffer(0, 0, phys_w as i32, phys_h as i32);
        if request_next_frame {
            self.state.frame_ready = false;
            surface.frame(&qh, ());
        }
        surface.commit();
        self.last_present = Instant::now();
        let _ = self.conn.flush();
        Ok(())
    }
}

delegate_noop!(WaylandState: ignore wl_compositor::WlCompositor);
delegate_noop!(WaylandState: ignore wl_surface::WlSurface);
impl Dispatch<wl_shm::WlShm, ()> for WaylandState {
    fn event(
        state: &mut Self,
        _: &wl_shm::WlShm,
        event: wl_shm::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_shm::Event::Format {
            format: WEnum::Value(wl_shm::Format::Abgr8888),
        } = event
        {
            state.format = wl_shm::Format::Abgr8888;
        }
    }
}
delegate_noop!(WaylandState: ignore wl_shm_pool::WlShmPool);
delegate_noop!(WaylandState: ignore zxdg_decoration_manager_v1::ZxdgDecorationManagerV1);
delegate_noop!(WaylandState: ignore zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1);
delegate_noop!(WaylandState: ignore wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1);
delegate_noop!(WaylandState: ignore wp_viewporter::WpViewporter);
delegate_noop!(WaylandState: ignore wp_viewport::WpViewport);

impl Dispatch<wl_registry::WlRegistry, ()> for WaylandState {
    fn event(
        state: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => state.compositor = Some(reg.bind(name, version.min(4), qh, ())),
                "wl_shm" => state.shm = Some(reg.bind(name, version.min(1), qh, ())),
                "xdg_wm_base" => state.wm_base = Some(reg.bind(name, version.min(3), qh, ())),
                "zxdg_decoration_manager_v1" => {
                    state.decoration_mgr = Some(reg.bind(name, version.min(1), qh, ()));
                }
                "wp_fractional_scale_manager_v1" => {
                    state.fractional_scale_mgr = Some(reg.bind(name, version.min(1), qh, ()));
                }
                "wp_viewporter" => state.viewporter = Some(reg.bind(name, version.min(1), qh, ())),
                "wl_seat" => state.seat = Some(reg.bind(name, version.min(5), qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, usize> for WaylandState {
    fn event(
        state: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        slot: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_buffer::Event::Release) && *slot < state.buffer_busy.len() {
            state.buffer_busy[*slot] = false;
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for WaylandState {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_callback::Event::Done { .. }) {
            state.frame_ready = true;
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for WaylandState {
    fn event(
        _: &mut Self,
        wm: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for WaylandState {
    fn event(
        state: &mut Self,
        xs: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xs.ack_configure(serial);
            state.configured = true;
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for WaylandState {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } if width > 0 && height > 0 => {
                let (w, h) = (width as u32, height as u32);
                if w != state.frame.width || h != state.frame.height {
                    state.frame = Frame::new(w, h, state.frame.scale);
                    state.events.push(InputEvent::Resize);
                }
            }
            xdg_toplevel::Event::Close => {
                state.closed = true;
                state.events.push(InputEvent::Close);
            }
            _ => {}
        }
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, ()> for WaylandState {
    fn event(
        state: &mut Self,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let next = (scale as f32 / 120.0).clamp(1.0, 4.0);
            let next = if state.viewport.is_some() {
                next
            } else {
                next.round()
            };
            if (next - state.frame.scale).abs() > 0.001 {
                state.frame = Frame::new(state.frame.width, state.frame.height, next);
                state.events.push(InputEvent::Resize);
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for WaylandState {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if caps.contains(wl_seat::Capability::Pointer) && state.pointer.is_none() {
                state.pointer = Some(seat.get_pointer(qh, ()));
            }
            if caps.contains(wl_seat::Capability::Keyboard) && state.keyboard.is_none() {
                state.keyboard = Some(seat.get_keyboard(qh, ()));
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for WaylandState {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                surface_x,
                surface_y,
                ..
            }
            | wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                state.pointer_x = surface_x as f32;
                state.pointer_y = surface_y as f32;
                state.events.push(InputEvent::PointerMove {
                    x: state.pointer_x,
                    y: state.pointer_y,
                });
            }
            wl_pointer::Event::Leave { .. } => {
                state.pointer_x = -1.0;
                state.pointer_y = -1.0;
                state
                    .events
                    .push(InputEvent::PointerMove { x: -1.0, y: -1.0 });
            }
            wl_pointer::Event::Button {
                button,
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } => state.events.push(InputEvent::PointerDown {
                x: state.pointer_x,
                y: state.pointer_y,
                button,
            }),
            wl_pointer::Event::Axis {
                axis: WEnum::Value(wl_pointer::Axis::VerticalScroll),
                value,
                ..
            } => state.events.push(InputEvent::Scroll { dy: value as f32 }),
            _ => {}
        }
    }
}

// wl_keyboard supplies Linux evdev codes, including the held keys on focus entry.
#[derive(Default)]
struct KeyboardState {
    modifiers: std::collections::BTreeSet<u32>,
}

impl KeyboardState {
    fn enter(&mut self, keys: &[u8]) {
        self.modifiers.clear();
        for bytes in keys.chunks_exact(4) {
            self.press(u32::from_ne_bytes(bytes.try_into().unwrap()));
        }
    }

    fn release(&mut self, key: u32) {
        self.modifiers.remove(&key);
    }

    fn press(&mut self, keycode: u32) -> InputEvent {
        const KEY_W: u32 = 17;
        const LEFT_CTRL: u32 = 29;
        const RIGHT_CTRL: u32 = 97;
        match keycode {
            // Both sides of Ctrl, Shift, Alt and Super.
            LEFT_CTRL | RIGHT_CTRL | 42 | 54 | 56 | 100 | 125 | 126 => {
                self.modifiers.insert(keycode);
            }
            KEY_W
                if !self.modifiers.is_empty()
                    && self
                        .modifiers
                        .iter()
                        .all(|&k| matches!(k, LEFT_CTRL | RIGHT_CTRL)) =>
            {
                return InputEvent::Close;
            }
            _ => {}
        }
        InputEvent::Key { keycode }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for WaylandState {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter { keys, .. } => state.keys.enter(&keys),
            wl_keyboard::Event::Leave { .. } => state.keys.enter(&[]),
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } => {
                state.events.push(state.keys.press(key));
            }
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Released),
                ..
            } => state.keys.release(key),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_close_shortcut_tracks_both_controls_and_focus() {
        let mut keys = KeyboardState::default();
        assert!(matches!(keys.press(17), InputEvent::Key { keycode: 17 }));
        keys.press(29);
        assert!(matches!(keys.press(17), InputEvent::Close));
        keys.press(97);
        keys.release(29);
        assert!(matches!(keys.press(17), InputEvent::Close));
        for extra in [42, 54, 56, 100, 125, 126] {
            keys.press(extra);
            assert!(matches!(keys.press(17), InputEvent::Key { keycode: 17 }));
            keys.release(extra);
        }
        keys.release(97);
        assert!(matches!(keys.press(17), InputEvent::Key { keycode: 17 }));
        keys.enter(&29u32.to_ne_bytes());
        assert!(matches!(keys.press(17), InputEvent::Close));
        keys.enter(&[]);
        assert!(matches!(keys.press(17), InputEvent::Key { keycode: 17 }));
    }
}
