use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry::{self, WlRegistry},
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as Manager,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as Pointer,
};
struct State;
delegate_noop!(State: ignore Manager);
delegate_noop!(State: ignore Pointer);
impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut State,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
fn main() {
    let conn = Connection::connect_to_env().unwrap();
    let (globals, q) = registry_queue_init::<State>(&conn).unwrap();
    let qh = q.handle();
    let m: Manager = globals.bind(&qh, 1..=2, ()).unwrap();
    let _p = m.create_virtual_pointer(None, &qh, ());
    conn.roundtrip().unwrap();
    println!("connected");
    let mut text = String::new();
    std::io::stdin().read_line(&mut text).unwrap();
}
