//! niri 26.04 event stream + ext-idle-notify v2, with ActivityWatch storage.
//!
//! Protocol references:
//! - github.com/YaLTeR/niri/blob/v26.04/niri-ipc/src/{lib,state}.rs
//! - github.com/YaLTeR/niri/blob/v26.04/src/niri.rs (update_keyboard_focus)
//! - github.com/YaLTeR/niri/blob/v26.04/src/ipc/server.rs (refresh_windows)
//! - wayland-protocols/staging/ext-idle-notify/ext-idle-notify-v1.xml
//!
//! niri has no lock-state IPC event. Its real focus update clears the focused
//! toplevel during a session lock. Conservatively treating every no-focus period
//! as AFK also excludes launchers, overview, and the empty desktop.

mod storage;
mod wayland;

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;

use self::storage::{Command, WindowData};
use self::wayland::{IdleEvent, IdleSource};

const HEARTBEAT: Duration = Duration::from_secs(10);
const MAX_IPC_LINE: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Stamp {
    wall: DateTime<Utc>,
    monotonic: Duration,
    boot: Duration,
}

impl Stamp {
    fn now() -> Result<Self> {
        fn clock(id: libc::clockid_t) -> Result<Duration> {
            let mut value = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // SAFETY: value points to writable, initialized timespec storage.
            ensure!(
                unsafe { libc::clock_gettime(id, &mut value) } == 0,
                "reading system clock: {}",
                io::Error::last_os_error()
            );
            Ok(Duration::new(
                value.tv_sec.try_into()?,
                value.tv_nsec.try_into()?,
            ))
        }
        Ok(Self {
            wall: Utc::now(),
            monotonic: clock(libc::CLOCK_MONOTONIC)?,
            boot: clock(libc::CLOCK_BOOTTIME)?,
        })
    }

    fn discontinuity(self, previous: Self) -> bool {
        let monotonic = self
            .monotonic
            .saturating_sub(previous.monotonic)
            .as_secs_f64();
        let boot = self.boot.saturating_sub(previous.boot).as_secs_f64();
        let wall = (self.wall - previous.wall).num_milliseconds() as f64 / 1000.0;
        // BOOTTIME includes suspend; MONOTONIC does not. Also reject wall-clock
        // steps and intervals where this process could not observe its sources.
        (boot - monotonic).abs() > 0.005
            || (wall - monotonic).abs() > 0.25
            || monotonic > HEARTBEAT.as_secs_f64() * 2.0
    }
}

#[derive(Deserialize)]
struct Window {
    id: u64,
    app_id: Option<String>,
    title: Option<String>,
    is_focused: bool,
}

#[derive(Deserialize)]
struct WindowsChanged {
    windows: Vec<Window>,
}

#[derive(Deserialize)]
struct WindowOpenedOrChanged {
    window: Window,
}

#[derive(Deserialize)]
struct WindowClosed {
    id: u64,
}

#[derive(Deserialize)]
struct WindowFocusChanged {
    id: Option<u64>,
}

/// niri 26.04 事件流中 tailctl 关心的变体；其余变体（标题时间戳、工作区、
/// 配置重载等）内容不是单元值，serde 的 `other` 无法吞掉，需先看变体名再解析。
enum Event {
    WindowsChanged(Vec<Window>),
    WindowOpenedOrChanged(Window),
    WindowClosed(u64),
    WindowFocusChanged(Option<u64>),
}

impl Event {
    fn parse(line: &[u8]) -> Result<Option<Event>> {
        let value: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(line).context("invalid niri event JSON")?;
        let Some((kind, content)) = value.into_iter().next() else {
            bail!("niri event without variant");
        };
        let event = match kind.as_str() {
            "WindowsChanged" => Event::WindowsChanged(
                serde_json::from_value::<WindowsChanged>(content)
                    .with_context(|| format!("invalid niri {kind} event"))?
                    .windows,
            ),
            "WindowOpenedOrChanged" => Event::WindowOpenedOrChanged(
                serde_json::from_value::<WindowOpenedOrChanged>(content)
                    .with_context(|| format!("invalid niri {kind} event"))?
                    .window,
            ),
            "WindowClosed" => Event::WindowClosed(
                serde_json::from_value::<WindowClosed>(content)
                    .with_context(|| format!("invalid niri {kind} event"))?
                    .id,
            ),
            "WindowFocusChanged" => Event::WindowFocusChanged(
                serde_json::from_value::<WindowFocusChanged>(content)
                    .with_context(|| format!("invalid niri {kind} event"))?
                    .id,
            ),
            _ => return Ok(None),
        };
        Ok(Some(event))
    }
}

struct Tracker {
    windows: HashMap<u64, Window>,
    focused: Option<u64>,
    data: Arc<WindowData>,
    window_cursor: DateTime<Utc>,
    afk_cursor: DateTime<Utc>,
    afk: bool,
    idle: bool,
    since: DateTime<Utc>,
    tx: mpsc::SyncSender<Command>,
    /// 是否已向 ActivityWatch 发布过窗口区间；启动后首个事件前不写空的占位区间。
    published: bool,
}

impl Tracker {
    fn send(&self, command: Command) -> Result<()> {
        self.tx.try_send(command).map_err(|_| {
            anyhow::anyhow!("ActivityWatch writer stopped or queue full; stopping collection")
        })
    }

    fn flush_window(&mut self, at: DateTime<Utc>) -> Result<()> {
        if at < self.window_cursor {
            return Ok(());
        }
        self.send(Command::Window {
            start: self.window_cursor,
            end: at,
            data: self.data.clone(),
        })?;
        self.window_cursor = at;
        self.published = true;
        Ok(())
    }

    fn flush_afk(&mut self, at: DateTime<Utc>) -> Result<()> {
        if at < self.afk_cursor {
            return Ok(());
        }
        self.send(Command::Afk {
            start: self.afk_cursor,
            end: at,
            afk: self.afk,
        })?;
        self.afk_cursor = at;
        Ok(())
    }

    fn flush(&mut self, at: DateTime<Utc>) -> Result<()> {
        self.flush_window(at)?;
        self.flush_afk(at)
    }

    fn update_afk(&mut self, at: DateTime<Utc>) -> Result<()> {
        let afk = self.idle || self.focused.and_then(|id| self.windows.get(&id)).is_none();
        if afk != self.afk {
            self.flush_afk(at)?;
            self.afk = afk;
            self.afk_cursor = at;
            self.flush_afk(at)?;
        }
        Ok(())
    }

    fn event(&mut self, event: Event, at: DateTime<Utc>) -> Result<()> {
        match event {
            Event::WindowsChanged(windows) => {
                self.focused = windows.iter().find(|w| w.is_focused).map(|w| w.id);
                self.windows = windows.into_iter().map(|w| (w.id, w)).collect();
            }
            Event::WindowOpenedOrChanged(window) => {
                if window.is_focused {
                    self.focused = Some(window.id);
                } else if self.focused == Some(window.id) {
                    self.focused = None;
                }
                self.windows.insert(window.id, window);
            }
            Event::WindowClosed(id) => {
                self.windows.remove(&id);
                if self.focused == Some(id) {
                    self.focused = None;
                }
            }
            Event::WindowFocusChanged(id) => self.focused = id,
        }
        let window = self.focused.and_then(|id| self.windows.get(&id));
        // A referenced window can temporarily be absent from the state. Never
        // extend the previous application while waiting for its metadata.
        let app = window.and_then(|w| w.app_id.as_deref()).unwrap_or("");
        let title = window.and_then(|w| w.title.as_deref()).unwrap_or("");
        if self.data.app != app || self.data.title != title {
            let data = Arc::new(WindowData {
                app: app.to_owned(),
                title: title.to_owned(),
            });
            if self.published {
                self.flush_window(at)?;
            } else {
                self.window_cursor = at;
            }
            self.data = data;
            // Publish a zero-duration new value immediately, including no focus.
            self.flush_window(at)?;
        }
        self.update_afk(at)
    }

    fn idle(&mut self, event: IdleEvent, at: DateTime<Utc>, timeout: u32) -> Result<()> {
        match event {
            IdleEvent::Idled => {
                self.idle = true;
                let boundary = (at - chrono::Duration::seconds(i64::from(timeout))).max(self.since);
                // Heartbeat merge can extend but cannot shrink. The storage
                // worker first replaces/deletes its own speculative AFK tail,
                // then writes AFK beginning at the actual last-input estimate.
                self.send(Command::RewindAfk {
                    start: boundary,
                    end: at,
                })?;
                self.afk = true;
                self.afk_cursor = at;
            }
            IdleEvent::Resumed => {
                self.idle = false;
                self.update_afk(at)?;
            }
        }
        Ok(())
    }

    fn gap(&mut self, previous: Stamp, now: Stamp) -> Result<()> {
        // Nothing observed after `previous` can justify extending a window.
        self.flush(previous.wall)?;
        if now.wall > previous.wall {
            self.send(Command::RewindAfk {
                start: previous.wall,
                end: now.wall,
            })?;
            self.send(Command::Window {
                start: previous.wall,
                end: now.wall,
                data: Arc::new(WindowData::default()),
            })?;
        }
        self.window_cursor = now.wall;
        self.afk_cursor = now.wall;
        self.since = now.wall;
        self.afk = true;
        self.idle = true;
        // Even a backwards clock step must publish a fresh value separately.
        self.send(Command::Barrier)?;
        self.flush(now.wall)?;
        eprintln!("tailctl: suspend, clock step, or observation gap; intervals truncated");
        Ok(())
    }
}

struct SignalRegistrations(Vec<signal_hook::SigId>);
impl Drop for SignalRegistrations {
    fn drop(&mut self) {
        for id in self.0.drain(..) {
            signal_hook::low_level::unregister(id);
        }
    }
}

/// Collect until SIGINT/SIGTERM. Source or storage failures return an error;
/// systemd may restart the service, but no disconnected source is extrapolated.
pub fn run(server: &str, host: &str, idle_seconds: u32) -> Result<()> {
    let timeout_ms = idle_seconds
        .checked_mul(1000)
        .context("idle timeout overflows milliseconds")?;
    ensure!(idle_seconds > 0, "idle timeout must be positive");
    let socket = std::env::var_os("NIRI_SOCKET")
        .context("NIRI_SOCKET is missing; run inside the niri session")?;
    let mut niri = UnixStream::connect(socket).context("connecting to niri IPC")?;
    niri.write_all(b"\"EventStream\"\n")
        .context("requesting niri EventStream")?;
    niri.set_nonblocking(true)?;
    let mut idle = IdleSource::new(timeout_ms)?;
    let (mut wake_read, wake_write) = UnixStream::pair()?;
    wake_read.set_nonblocking(true)?;
    wake_write.set_nonblocking(true)?;
    let stop = Arc::new(AtomicBool::new(false));
    let mut registrations = SignalRegistrations(Vec::new());
    for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        registrations
            .0
            .push(signal_hook::flag::register(signal, stop.clone())?);
        registrations.0.push(signal_hook::low_level::pipe::register(
            signal,
            wake_write.try_clone()?,
        )?);
    }
    let (tx, rx) = mpsc::sync_channel(1024);
    let failed = Arc::new(AtomicBool::new(false));
    let worker_failed = failed.clone();
    let server = server.to_owned();
    let host = host.to_owned();
    let worker = std::thread::Builder::new().name("tail-aw-writer".into()).spawn(move || {
        let result = storage::run(&server, &host, idle_seconds, rx);
        if result.is_err() {
            eprintln!("tailctl: ActivityWatch write failed; collection stopped without retrying the write");
            worker_failed.store(true, Ordering::Release);
            let mut wake_write = wake_write;
            let _ = wake_write.write_all(&[1]);
        }
        result
    })?;
    let mut last = Stamp::now()?;
    let mut tracker = Tracker {
        windows: HashMap::new(),
        focused: None,
        data: Arc::new(WindowData::default()),
        window_cursor: last.wall,
        afk_cursor: last.wall,
        afk: true,
        idle: true,
        since: last.wall,
        tx,
        published: false,
    };
    let mut buffer = Vec::with_capacity(8192);
    let mut read_buffer = [0u8; 8192];
    let mut acknowledged = false;
    let mut next_heartbeat = Instant::now() + HEARTBEAT;
    let source_result = (|| -> Result<()> {
        loop {
            if failed.load(Ordering::Acquire) {
                bail!("ActivityWatch writer failed");
            }
            let now = Stamp::now()?;
            if now.discontinuity(last) {
                tracker.gap(last, now)?;
                idle.reset(timeout_ms)?;
            }
            last = now;
            // Dispatch only after checking clock continuity, so queued pre-sleep
            // events cannot accidentally extend usage through a suspended span.
            for event in idle.dispatch()? {
                tracker.idle(event, now.wall, idle_seconds)?;
            }
            if stop.load(Ordering::Relaxed) {
                tracker.flush(now.wall)?;
                return Ok(());
            }
            if Instant::now() >= next_heartbeat {
                tracker.flush(now.wall)?;
                next_heartbeat = Instant::now() + HEARTBEAT;
            }
            let guard = idle.queue.prepare_read();
            let Some(guard) = guard else {
                continue;
            };
            idle.queue.flush().context("flushing Wayland requests")?;
            let mut fds = [
                libc::pollfd {
                    fd: niri.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: guard.connection_fd().as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: wake_read.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            let remaining = next_heartbeat.saturating_duration_since(Instant::now());
            let timeout = if remaining.is_zero() {
                0
            } else {
                (remaining.as_millis() + 1).min(i32::MAX as u128) as i32
            };
            // SAFETY: fds points to three initialized pollfd entries for the
            // duration of poll; all owning objects remain alive.
            let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
            if ready < 0 {
                drop(guard);
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error).context("waiting for collector sources");
            }
            if fds[1].revents != 0 {
                // poll 报告可读后事件仍可能已被其它读取消费；WouldBlock 不是错误
                // （与 wayland-client 自带 blocking_read 的处理一致）。
                match guard.read() {
                let result = guard.read();
                match &result {
                    Err(wayland_client::backend::WaylandError::Io(error))
                        if error.kind() == io::ErrorKind::WouldBlock => {}
                    _ => {
                        result.context("reading Wayland idle events")?;
                    }
                }
            } else {
                drop(guard);
            }
            if fds[2].revents != 0 {
                let mut bytes = [0u8; 64];
                while wake_read.read(&mut bytes).is_ok_and(|n| n > 0) {}
            }
            // Clock continuity must be checked before consuming either source.
            let now = Stamp::now()?;
            if now.discontinuity(last) {
                tracker.gap(last, now)?;
                idle.reset(timeout_ms)?;
            }
            last = now;
            // Wayland first ensures input/idle boundaries are applied before a
            // focus change delivered in the same poll wakeup.
            for event in idle.dispatch()? {
                tracker.idle(event, now.wall, idle_seconds)?;
            }
            if fds[0].revents != 0 {
                loop {
                    match niri.read(&mut read_buffer) {
                        Ok(0) => bail!("niri event stream disconnected; collection stopped"),
                        Ok(n) => buffer.extend_from_slice(&read_buffer[..n]),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => return Err(e).context("reading niri event stream"),
                    }
                    let mut consumed = 0;
                    while let Some(length) = buffer[consumed..].iter().position(|b| *b == b'\n') {
                        ensure!(length <= MAX_IPC_LINE, "niri IPC line too large");
                        let line = &buffer[consumed..consumed + length];
                        if !acknowledged {
                            let reply: serde_json::Value = serde_json::from_slice(line)
                                .map_err(|_| anyhow::anyhow!("invalid niri reply JSON"))?;
                            ensure!(
                                reply.get("Ok").and_then(|v| v.as_str()) == Some("Handled"),
                                "niri rejected EventStream"
                            );
                            acknowledged = true;
                        } else {
                            if let Some(event) = Event::parse(line)? {
                                tracker.event(event, now.wall)?;
                            }
                        }
                        consumed += length + 1;
                    }
                    if consumed != 0 {
                        buffer.drain(..consumed);
                    }
                    ensure!(buffer.len() <= MAX_IPC_LINE, "niri IPC line too large");
                }
            }
        }
    })();
    // At failure, close at the last trustworthy observation, never at a fresh
    // wall time after an unobserved gap. The worker drains already queued writes.
    if source_result.is_err() && !failed.load(Ordering::Acquire) {
        let _ = tracker.flush(last.wall);
    }
    drop(tracker);
    let writer_result = worker
        .join()
        .map_err(|_| anyhow::anyhow!("ActivityWatch writer panicked"))?;
    writer_result?;
    source_result
}
