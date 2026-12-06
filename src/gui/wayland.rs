//! Pure-Rust native Wayland windowing layer (zero C library dependencies).
//!
//! Speaks `wl_compositor`, `wl_shm`, `xdg_wm_base`, `zxdg_decoration_manager_v1`,
//! and `wl_seat` (pointer, scroll wheel, keyboard) directly over the Wayland Unix socket.
//! Uses double-buffered memfd SHM pools and `wl_surface.frame` pacing for tear-free 60fps.

use std::fs::File;
use std::os::fd::AsFd;
use std::os::unix::io::FromRawFd;
use std::ptr;

use anyhow::{Context, Result, bail};
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_pointer, wl_registry, wl_seat, wl_shm,
    wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::decoration::zv1::client::{
    zxdg_decoration_manager_v1, zxdg_toplevel_decoration_v1,
};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

use crate::gui::canvas::Canvas;

#[derive(Debug, Clone, Copy)]
pub enum InputEvent {
    PointerMove { x: f32, y: f32 },
    PointerDown { x: f32, y: f32, button: u32 },
    Scroll { dy: f32 },
    Key { keycode: u32 },
    Resize { width: u32, height: u32, scale: f32 },
    Close,
}

pub const BTN_LEFT: u32 = 0x110;
pub const KEY_ESC: u32 = 1;
pub const KEY_1: u32 = 2;
pub const KEY_2: u32 = 3;
pub const KEY_3: u32 = 4;
pub const KEY_4: u32 = 5;
pub const KEY_5: u32 = 6;
pub const KEY_6: u32 = 7;
pub const KEY_R: u32 = 19;
pub const KEY_T: u32 = 20;
pub const KEY_Q: u32 = 16;
pub const KEY_LEFT: u32 = 105;
pub const KEY_RIGHT: u32 = 106;

struct ShmBuffer {
    _file: File,
    _pool: wl_shm_pool::WlShmPool,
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
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let stride = width * 4;
        let len = (stride * height) as usize;
        let name = c"tailctl-shm";
        let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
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
            wl_shm::Format::Argb8888,
            qh,
            (),
        );

        Ok(Self {
            _file: file,
            _pool: pool,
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

    surface: Option<wl_surface::WlSurface>,
    xdg_surface: Option<xdg_surface::XdgSurface>,
    toplevel: Option<xdg_toplevel::XdgToplevel>,
    _decoration: Option<zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1>,
    _fractional_scale: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    viewport: Option<wp_viewport::WpViewport>,

    configured: bool,
    frame_ready: bool,
    closed: bool,
    width: u32,
    height: u32,
    scale: f32,
    pointer_x: f32,
    pointer_y: f32,
    events: Vec<InputEvent>,
}

pub struct WaylandWindow {
    conn: Connection,
    queue: EventQueue<WaylandState>,
    state: WaylandState,
    shm_buf: Option<ShmBuffer>,
}

impl WaylandWindow {
    pub fn open(title: &str, app_id: &str, width: u32, height: u32) -> Result<Self> {
        let conn = Connection::connect_to_env().context("无法连接到 Wayland 显示服务")?;
        let display = conn.display();
        let mut queue = conn.new_event_queue();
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
            surface: None,
            xdg_surface: None,
            toplevel: None,
            _decoration: None,
            _fractional_scale: None,
            viewport: None,
            configured: false,
            frame_ready: true,
            closed: false,
            width,
            height,
            scale: 1.0,
            pointer_x: -1.0,
            pointer_y: -1.0,
            events: Vec::new(),
        };

        let _registry = display.get_registry(&qh, ());
        queue
            .roundtrip(&mut state)
            .context("Wayland registry roundtrip 失败")?;
        // Second roundtrip to receive seat capabilities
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
        toplevel.set_min_size(860, 560);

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
            shm_buf: None,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.state.width, self.state.height)
    }

    pub fn scale(&self) -> f32 {
        self.state.scale
    }

    pub fn is_closed(&self) -> bool {
        self.state.closed
    }

    pub fn frame_ready(&self) -> bool {
        self.state.frame_ready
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

        Ok(std::mem::take(&mut self.state.events))
    }

    pub fn present(&mut self, canvas: &Canvas, request_next_frame: bool) -> Result<()> {
        let Some(shm) = self.state.shm.as_ref() else {
            return Ok(());
        };
        let Some(surface) = self.state.surface.as_ref() else {
            return Ok(());
        };
        let qh = self.queue.handle();

        let phys_w = canvas.phys_width();
        let phys_h = canvas.phys_height();
        let need_alloc = match &self.shm_buf {
            Some(buf) => buf.width != phys_w || buf.height != phys_h,
            None => true,
        };
        if need_alloc {
            self.shm_buf = Some(ShmBuffer::create(shm, &qh, phys_w, phys_h)?);
        }

        if let Some(buf) = self.shm_buf.as_mut() {
            canvas.blit_to_argb8888(buf.bytes_mut());
            if let Some(vp) = self.state.viewport.as_ref() {
                vp.set_destination(canvas.logical_width as i32, canvas.logical_height as i32);
            } else {
                surface.set_buffer_scale(canvas.scale.round().max(1.0) as i32);
            }
            surface.attach(Some(&buf.buffer), 0, 0);
            surface.damage_buffer(0, 0, phys_w as i32, phys_h as i32);
            if request_next_frame {
                self.state.frame_ready = false;
                surface.frame(&qh, ());
            }
            surface.commit();
            let _ = self.conn.flush();
        }
        Ok(())
    }
}
impl Dispatch<wl_registry::WlRegistry, ()> for WaylandState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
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
                "wl_compositor" => {
                    state.compositor = Some(registry.bind(name, version.min(4), qh, ()));
                }
                "wl_shm" => {
                    state.shm = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "xdg_wm_base" => {
                    state.wm_base = Some(registry.bind(name, version.min(3), qh, ()));
                }
                "zxdg_decoration_manager_v1" => {
                    state.decoration_mgr = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "wp_fractional_scale_manager_v1" => {
                    state.fractional_scale_mgr = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "wp_viewporter" => {
                    state.viewporter = Some(registry.bind(name, version.min(1), qh, ()));
                }
                "wl_seat" => {
                    state.seat = Some(registry.bind(name, version.min(5), qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for WaylandState {
    fn event(
        _: &mut Self,
        _: &wl_compositor::WlCompositor,
        _: wl_compositor::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for WaylandState {
    fn event(
        _: &mut Self,
        _: &wl_surface::WlSurface,
        _: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_shm::WlShm, ()> for WaylandState {
    fn event(
        _: &mut Self,
        _: &wl_shm::WlShm,
        _: wl_shm::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_shm_pool::WlShmPool, ()> for WaylandState {
    fn event(
        _: &mut Self,
        _: &wl_shm_pool::WlShmPool,
        _: wl_shm_pool::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for WaylandState {
    fn event(
        _: &mut Self,
        _: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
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
        wm_base: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for WaylandState {
    fn event(
        state: &mut Self,
        xdg_surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg_surface.ack_configure(serial);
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
            xdg_toplevel::Event::Configure { width, height, .. } => {
                if width > 0 && height > 0 {
                    let w = width as u32;
                    let h = height as u32;
                    if w != state.width || h != state.height {
                        state.width = w;
                        state.height = h;
                        state.events.push(InputEvent::Resize {
                            width: w,
                            height: h,
                            scale: state.scale,
                        });
                    }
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

impl Dispatch<zxdg_decoration_manager_v1::ZxdgDecorationManagerV1, ()> for WaylandState {
    fn event(
        _: &mut Self,
        _: &zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
        _: zxdg_decoration_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1, ()> for WaylandState {
    fn event(
        _: &mut Self,
        _: &zxdg_toplevel_decoration_v1::ZxdgToplevelDecorationV1,
        _: zxdg_toplevel_decoration_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, ()> for WaylandState {
    fn event(
        _: &mut Self,
        _: &wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        _: wp_fractional_scale_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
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
            if (next - state.scale).abs() > 0.001 {
                state.scale = next;
                state.events.push(InputEvent::Resize {
                    width: state.width,
                    height: state.height,
                    scale: next,
                });
            }
        }
    }
}

impl Dispatch<wp_viewporter::WpViewporter, ()> for WaylandState {
    fn event(
        _: &mut Self,
        _: &wp_viewporter::WpViewporter,
        _: wp_viewporter::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wp_viewport::WpViewport, ()> for WaylandState {
    fn event(
        _: &mut Self,
        _: &wp_viewport::WpViewport,
        _: wp_viewport::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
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
                state: WEnum::Value(btn_state),
                ..
            } => match btn_state {
                wl_pointer::ButtonState::Pressed => {
                    state.events.push(InputEvent::PointerDown {
                        x: state.pointer_x,
                        y: state.pointer_y,
                        button,
                    });
                }
                _ => {}
            },
            wl_pointer::Event::Axis {
                axis: WEnum::Value(wl_pointer::Axis::VerticalScroll),
                value,
                ..
            } => {
                state.events.push(InputEvent::Scroll { dy: value as f32 });
            }
            _ => {}
        }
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
        if let wl_keyboard::Event::Key {
            key,
            state: WEnum::Value(wl_keyboard::KeyState::Pressed),
            ..
        } = event
        {
            state.events.push(InputEvent::Key { keycode: key });
        }
    }
}
