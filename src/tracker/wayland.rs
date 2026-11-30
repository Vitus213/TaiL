use std::collections::VecDeque;

use anyhow::{Context, Result, bail, ensure};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::{self, ExtIdleNotifierV1},
};

#[derive(Clone, Copy)]
pub(super) enum IdleEvent {
    Idled,
    Resumed,
}

#[derive(Clone, Copy)]
pub(super) struct Watch {
    generation: u64,
    probe: bool,
}

pub(super) struct IdleState {
    generation: u64,
    seat_name: u32,
    notifier_name: u32,
    events: VecDeque<IdleEvent>,
    removed: bool,
    probe: Option<ExtIdleNotificationV1>,
}

pub(super) struct IdleSource {
    pub queue: EventQueue<IdleState>,
    state: IdleState,
    notifier: ExtIdleNotifierV1,
    seat: wl_seat::WlSeat,
    notification: ExtIdleNotificationV1,
    // Keeping the connection and globals alive also keeps registry-removal
    // notifications available for fail-stop handling.
    _connection: Connection,
    _globals: wayland_client::globals::GlobalList,
}

impl IdleSource {
    pub fn new(timeout_ms: u32) -> Result<Self> {
        let connection =
            Connection::connect_to_env().context("connecting to the Wayland session")?;
        let (globals, mut queue) =
            registry_queue_init::<IdleState>(&connection).context("reading Wayland globals")?;
        let seats = globals.contents().with_list(|list| {
            list.iter()
                .filter(|g| g.interface == "wl_seat")
                .cloned()
                .collect::<Vec<_>>()
        });
        ensure!(
            seats.len() == 1,
            "collector requires the single niri Wayland seat"
        );
        let seat_global = &seats[0];
        let notifier_name = globals
            .contents()
            .with_list(|list| {
                list.iter()
                    .find(|g| g.interface == "ext_idle_notifier_v1")
                    .map(|g| g.name)
            })
            .context("ext-idle-notify is unavailable")?;
        let qh = queue.handle();
        let seat: wl_seat::WlSeat = globals.registry().bind(seat_global.name, 1, &qh, ());
        // v2 is essential: v1 idle notifications honor inhibitors and could
        // otherwise count an unattended video player as continued user input.
        let notifier: ExtIdleNotifierV1 = globals
            .bind(&qh, 2..=2, ())
            .context("ext-idle-notify v2 is required (niri 26.04)")?;
        let notification = notifier.get_input_idle_notification(
            timeout_ms,
            &seat,
            &qh,
            Watch {
                generation: 0,
                probe: false,
            },
        );
        let probe = notifier.get_input_idle_notification(
            0,
            &seat,
            &qh,
            Watch {
                generation: 0,
                probe: true,
            },
        );
        let mut state = IdleState {
            generation: 0,
            seat_name: seat_global.name,
            notifier_name,
            events: VecDeque::new(),
            removed: false,
            probe: Some(probe),
        };
        // The zero-timeout probe first idles, then its first resumed event is
        // evidence of input. No historical idle duration is exposed by Wayland,
        // so startup remains AFK until this confirmation rather than guessing.
        queue
            .roundtrip(&mut state)
            .context("initializing idle notifications")?;
        Ok(Self {
            queue,
            state,
            notifier,
            seat,
            notification,
            _connection: connection,
            _globals: globals,
        })
    }

    pub fn reset(&mut self, timeout_ms: u32) -> Result<()> {
        self.state.generation = self.state.generation.wrapping_add(1);
        self.state.events.clear();
        self.notification.destroy();
        if let Some(probe) = self.state.probe.take() {
            probe.destroy();
        }
        let qh = self.queue.handle();
        let generation = self.state.generation;
        self.notification = self.notifier.get_input_idle_notification(
            timeout_ms,
            &self.seat,
            &qh,
            Watch {
                generation,
                probe: false,
            },
        );
        self.state.probe = Some(self.notifier.get_input_idle_notification(
            0,
            &self.seat,
            &qh,
            Watch {
                generation,
                probe: true,
            },
        ));
        self.queue.flush().context("resetting idle notifications")?;
        Ok(())
    }

    pub fn dispatch(&mut self) -> Result<VecDeque<IdleEvent>> {
        self.queue
            .dispatch_pending(&mut self.state)
            .context("dispatching idle notifications")?;
        if self.state.removed {
            bail!("Wayland idle notifier or seat removed; collection stopped");
        }
        Ok(std::mem::take(&mut self.state.events))
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for IdleState {
    fn event(
        state: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::GlobalRemove { name } = event
            && (name == state.seat_name || name == state.notifier_name)
        {
            state.removed = true;
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for IdleState {
    fn event(
        _: &mut Self,
        _: &wl_seat::WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotifierV1, ()> for IdleState {
    fn event(
        _: &mut Self,
        _: &ExtIdleNotifierV1,
        _: ext_idle_notifier_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotificationV1, Watch> for IdleState {
    fn event(
        state: &mut Self,
        notification: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        watch: &Watch,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if watch.generation != state.generation {
            return;
        }
        match event {
            ext_idle_notification_v1::Event::Idled if !watch.probe => {
                state.events.push_back(IdleEvent::Idled);
            }
            ext_idle_notification_v1::Event::Resumed => {
                if watch.probe {
                    if state
                        .probe
                        .as_ref()
                        .is_none_or(|p| p.id() != notification.id())
                    {
                        return;
                    }
                    notification.destroy();
                    state.probe = None;
                }
                state.events.push_back(IdleEvent::Resumed);
            }
            _ => {}
        }
    }
}
