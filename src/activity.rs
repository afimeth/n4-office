//! The typist's activity signal: real events only, counted into atomics off the paint path.
//!  1) keys the owner types into a wall pane through n4-office (main.rs capture_key_down): count + Enter
//!  2) PTY output in a wall terminal pane (term.rs event loop: the cursor moved / the screen scrolled): chars + newlines
//!  3) system HID activity: the compositor's ext-idle-notify-v1 (input idle after 1 s / resumed), a yes/no only.
//!     No key codes, no content, no device access: the compositor tells us "someone is using the seat" and when that stops.
//! The paint path (typist.rs) only loads these atomics.
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed},
};
use std::time::Instant;

static KEYS: AtomicU32 = AtomicU32::new(0);        // strokes: keys into panes + PTY chars
static RETURNS: AtomicU32 = AtomicU32::new(0);     // Enter the owner sent into a pane
static FEEDS: AtomicU32 = AtomicU32::new(0);       // newlines / scrolls in a PTY's output
static LAST_MS: AtomicU64 = AtomicU64::new(0);     // last pane key / PTY event, ms since EPOCH (0 = never)
static HID_ON: AtomicBool = AtomicBool::new(false);
static HID_STATE: AtomicU32 = AtomicU32::new(0);   // 0 not started, 1 running, 2 unavailable
static EPOCH: OnceLock<Instant> = OnceLock::new();

pub fn now_ms() -> u64 { EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1 }

/// a key the owner sent into a wall pane (terminal or browser)
pub fn key(enter: bool) {
    KEYS.fetch_add(1, Relaxed);
    if enter { RETURNS.fetch_add(1, Relaxed); }
    LAST_MS.store(now_ms(), Relaxed);
}
/// output landed in a wall terminal: `chars` new cells on the cursor line, `newline` if it moved down / scrolled
pub fn pty(chars: u32, newline: bool) {
    KEYS.fetch_add(chars.min(64), Relaxed);
    if newline { FEEDS.fetch_add(1, Relaxed); }
    LAST_MS.store(now_ms(), Relaxed);
}

/// one snapshot for the typist: (strokes so far, Enters so far, PTY newlines so far, ms since the last pane/PTY event, HID active)
#[derive(Clone, Copy, Debug)]
pub struct Snap { pub keys: u32, pub returns: u32, pub feeds: u32, pub since_ms: u64, pub hid: bool }
pub fn snap() -> Snap {
    let last = LAST_MS.load(Relaxed);
    Snap { keys: KEYS.load(Relaxed), returns: RETURNS.load(Relaxed), feeds: FEEDS.load(Relaxed),
           since_ms: if last == 0 { u64::MAX } else { now_ms().saturating_sub(last) }, hid: HID_ON.load(Relaxed) }
}
pub fn hid_state() -> &'static str { match HID_STATE.load(Relaxed) { 1 => "ext-idle-notify", 2 => "unavailable", _ => "off" } }

/// start the HID watcher thread (own Wayland connection; blocks in dispatch, never touches the UI thread).
/// N4_NO_HID=1 skips it.
pub fn start_hid() {
    EPOCH.get_or_init(Instant::now);
    if std::env::var_os("N4_NO_HID").is_some() || HID_STATE.load(Relaxed) != 0 { return; }
    HID_STATE.store(1, Relaxed);
    let _ = std::thread::Builder::new().name("n4-idle".into()).spawn(|| {
        if let Err(e) = idle::run() { eprintln!("n4-office: HID activity off ({e})"); HID_STATE.store(2, Relaxed); HID_ON.store(false, Relaxed); }
    });
}

mod idle {
    use super::{HID_ON, Relaxed};
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, globals::{GlobalListContents, registry_queue_init}, protocol::{wl_registry, wl_seat}};
    use wayland_protocols::ext::idle_notify::v1::client::{ext_idle_notification_v1 as notif, ext_idle_notifier_v1 as notifier};

    struct St;
    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for St {
        fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
    }
    impl Dispatch<wl_seat::WlSeat, ()> for St {
        fn event(_: &mut Self, _: &wl_seat::WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    }
    impl Dispatch<notifier::ExtIdleNotifierV1, ()> for St {
        fn event(_: &mut Self, _: &notifier::ExtIdleNotifierV1, _: notifier::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    }
    impl Dispatch<notif::ExtIdleNotificationV1, ()> for St {
        fn event(_: &mut Self, _: &notif::ExtIdleNotificationV1, ev: notif::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            match ev { notif::Event::Idled => HID_ON.store(false, Relaxed), notif::Event::Resumed => HID_ON.store(true, Relaxed), _ => {} }
        }
    }

    pub fn run() -> Result<(), String> {
        let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
        let (globals, mut q) = registry_queue_init::<St>(&conn).map_err(|e| e.to_string())?;
        let qh = q.handle();
        let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=1, ()).map_err(|e| format!("wl_seat: {e}"))?;
        let n: notifier::ExtIdleNotifierV1 = globals.bind(&qh, 1..=2, ()).map_err(|e| format!("ext_idle_notifier_v1: {e}"))?;
        // input idle after 1 s without HID input; v2 ignores idle inhibitors (a playing video must not hide typing)
        let _note = if n.version() >= 2 { n.get_input_idle_notification(1000, &seat, &qh, ()) } else { n.get_idle_notification(1000, &seat, &qh, ()) };
        // HID_ON starts false (unknown is not typing); a resumed sets it, an idled 1 s after the last input clears it
        let mut st = St;
        loop { q.blocking_dispatch(&mut st).map_err(|e| e.to_string())?; }
    }
}
