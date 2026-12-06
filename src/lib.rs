//! n4-office: the New4 night office as a native background (GPUI on a Wayland layer-shell surface).
//! A library since 2026-12-03: the same `Office` view runs standalone (src/main.rs, its own layer surface) or
//! embedded in a host shell's wallpaper window (gplasma, feature `office`): one process, one GPU context, and the
//! host can tell it when it is covered (`Office::set_covered`) so it stops drawing at the panel's refresh rate.
//! Phase 1: painting + fascia (sign, clock, Fabric lamp, split-flap board) + node windows, drawn every
//! compositor frame (144 Hz on msi, 60 Hz elsewhere). Data comes from the read-only projections that
//! n4-termwall already writes (scene.json, status.json); this app never writes operational state.
use gpui::{
    AnyView, App, Bounds, Context, Div, Entity, FocusHandle, Focusable, FontWeight, Hsla, KeyDownEvent, MouseButton, PathBuilder,
    SharedString, StyleRefinement, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, canvas, div, fill, img,
    layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions}, point, prelude::*, px, rgba, size,
};
use gpui_platform::application;
mod activity;
mod chrome;
mod dwarfs;
mod kasim;
mod kasim_link;
mod lights;
mod objects;
mod overlays;
mod owl;
mod smoke;
mod stats;
mod term;
mod typist;
mod vnc;
mod wall;
use dwarfs::{Dwarfs, Real, View};
use kasim::Kasim;
use lights::Lights;
use objects::Objects;
use overlays::{Geom, Overlays};
use owl::Owl;
use term::{TermPane, TermTheme};
use typist::Typist;
use vnc::VncPane;
use wall::{Kind, Tab};
use serde_json::Value;
use std::{path::PathBuf, time::{Duration, Instant}};

const SW: f32 = 1920.;
const SH: f32 = 1080.;
const VIEW: (f32, f32, f32, f32) = (598., 300., 1290., 726.);   // camera on the storefront (same as office.html)

/// the X display's side across restarts (kasim_link's state dir): true = LinkedIn
fn x_side_load() -> bool { std::fs::read_to_string(kasim_link::state_dir().join("x-side")).is_ok_and(|s| s.trim() == "linkedin") }
fn x_side_save(back: bool) {
    let d = kasim_link::state_dir();
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join("x-side"), if back { "linkedin" } else { "x" });
}
/// bring that side's tab to the front of the wallpaper's X Firefox (n4-termwall/live/xflip.mjs, WebDriver BiDi); off
/// the UI thread, fire and forget
fn x_side_apply(back: bool) { x_side_run(back, false) }
/// the X display's home button: that side's tab back to its feed (x.com/home or linkedin.com/feed)
fn x_side_home(back: bool) { x_side_run(back, true) }
fn x_side_run(back: bool, home: bool) {
    let script = data_dir().join("live/xflip.mjs");
    let _ = std::thread::Builder::new().name("n4-xflip".into()).spawn(move || {
        let mut cmd = std::process::Command::new("node");
        cmd.arg(&script).arg(if back { "linkedin" } else { "x" });
        if home { cmd.arg("home"); }
        let out = cmd.output();
        if let Ok(o) = out && !o.status.success() { eprintln!("n4-office: xflip: {}", String::from_utf8_lossy(&o.stderr).trim()); }
    });
}
fn x_flip_t() -> f32 {
    static T: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *T.get_or_init(|| std::env::var("N4_XFLIP_T").ok().and_then(|v| v.parse().ok()).unwrap_or(0.85f32).max(0.1))   // test: slow motion
}
fn data_dir() -> PathBuf { std::env::var("N4_DATA").map(PathBuf::from).unwrap_or_else(|_| home().join("Projects/n4-termwall")) }
fn home() -> PathBuf { PathBuf::from(std::env::var("HOME").unwrap_or_default()) }
/// assets live next to the crate: <crate>/assets, found from the binary (<crate>/target/release/n4-office) so the
/// same build runs on any host and user; N4_ASSETS overrides.
/// Resolved once (it used to stat the disk on every frame). Embedded in a shell the binary is not in the crate, so
/// after the binary's ancestors: ~/Projects/n4-office/assets (same layout on every host), then the build path.
fn assets() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        if let Ok(p) = std::env::var("N4_ASSETS") { return PathBuf::from(p); }
        if let Ok(exe) = std::env::current_exe() {
            for dir in exe.ancestors().skip(1) {
                let c = dir.join("assets");
                if c.join("plate-native.png").exists() { return c; }
            }
        }
        let c = home().join("Projects/n4-office/assets");
        if c.join("plate-native.png").exists() { return c; }
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets")
    }).clone()
}
fn read_json(name: &str) -> Option<Value> { serde_json::from_slice(&std::fs::read(data_dir().join(name)).ok()?).ok() }
/// seconds since scene.json's generated_at (local time, as scene.py writes it); None if absent or unreadable
fn generated_age(v: &Value) -> Option<f64> {
    let t = chrono::NaiveDateTime::parse_from_str(v.get("generated_at")?.as_str()?.get(0..19)?, "%Y-%m-%dT%H:%M:%S").ok()?;
    let t = t.and_local_timezone(chrono::Local).earliest()?;
    Some((chrono::Local::now() - t).num_milliseconds() as f64 / 1000.)
}
fn c(r: u8, g: u8, b: u8, a: f32) -> Hsla { rgba(((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | ((a * 255.) as u32)).into() }

/// frames per second while the office is covered: the ticks clamp dt to 0.1 s, so ~10 fps is the slowest rate
/// at which the world (dwarfs, Kasım, the owl, the lights) still runs in real time. N4_COVERED_FPS overrides.
fn covered_interval() -> Duration {
    static D: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *D.get_or_init(|| {
        let fps = std::env::var("N4_COVERED_FPS").ok().and_then(|v| v.parse::<f32>().ok()).filter(|f| *f > 0.).unwrap_or(11.);
        Duration::from_secs_f32(1. / fps.clamp(0.2, 240.))
    })
}
/// frames per second while the office is in sight but nobody is using it (owner 2026-12-03 review: a wallpaper
/// does not need 144 Hz; most of the cost is GPUI rebuilding the element tree each frame). 72 = every second frame
/// of a 144 Hz panel (even pacing); on a 60 Hz panel it never binds. Pointer on the office, a grown pane, the lever:
/// every compositor frame. N4_FPS_CAP=0 turns the cap off.
fn cap_interval() -> Option<Duration> {
    static D: std::sync::OnceLock<Option<Duration>> = std::sync::OnceLock::new();
    *D.get_or_init(|| {
        let fps = std::env::var("N4_FPS_CAP").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(72.);
        (fps > 0.).then(|| Duration::from_secs_f32(1. / fps.clamp(1., 1000.)))
    })
}
/// profiling only: N4_SKIP=fascia,room,panes,kasim,typist,dwarfs,props,mid,notify,top leaves those layers out
pub(crate) fn skip(k: &str) -> bool {
    static S: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    S.get_or_init(|| std::env::var("N4_SKIP").unwrap_or_default()).split(',').any(|x| x == k)
}
/// Set while the office draws at the covered rate: the wall panes then keep their updates to themselves (a busy
/// terminal or the scrolling X timeline would otherwise redraw the window on every update) and are refreshed once
/// when the office is in sight again.
static QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn quiet() -> bool { QUIET.load(std::sync::atomic::Ordering::Relaxed) }

/// the pointer is on the office (so it is visible, whatever the window list says): full rate for this long after
const WAKE: Duration = Duration::from_secs(4);

pub struct Office {
    covered: bool,                      // the host shell says a maximized / fullscreen window hides the office
    wake_until: Instant,                // ...but the pointer was on it: full rate until then
    pace: Option<gpui::Task<()>>,       // the next slow frame (covered); dropped = cancelled
    slow_frames: u32,                   // frames drawn at the covered rate since the last fps line (N4_FPS_LOG)
    was_slow: bool,                     // the last frame was a covered one (leaving it refreshes the panes)
    t0: Instant,
    frames: u32,
    fps_at: Instant,
    fps: f32,
    scene: Option<Value>,
    status: Option<Value>,
    scene_at: Instant,
    dwarfs: Option<Dwarfs>,
    last: Instant,
    reals: [Real; dwarfs::N],
    quota: Option<Value>,
    // phase 2: live panes
    focus: FocusHandle,
    tabs_in: Option<Vec<Tab>>,          // newest GET /tabs answer, applied on the next frame (panes need the window)
    panes: Vec<WallPane>,
    xpane: Entity<VncPane>,             // the portrait X display, fixed rect; interactive once grown (owner 2026-12-01)
    grown: Option<String>,              // the pane that has the click: tab id, or "x"
    lever_open: bool,
    pull: Option<(Instant, Kind, bool)>,  // lever pull: start, what it opens, POST sent
    esc_at: Instant,
    overlays: Overlays,
    objects: Objects,
    test_grown: bool,
    grow: std::collections::HashMap<String, f32>,  // pane id ("x" = X display) -> grow progress 0 (on the wall) .. 1 (grown)
    animating: bool,                    // a pane is mid grow/shrink: draw every frame until it settles
    // the X display's back side (owner 2026-12-03): a button flips it 180 degrees in 3D to the LinkedIn feed and back.
    // x_back = LinkedIn is the side shown (persisted); x_flip = (started, the old side's last frame) while it turns
    x_back: bool,
    machine_view: Entity<objects::MachineView>,   // THE MACHINE, cached (objects.rs)
    started: Instant,
    x_flip: Option<(Instant, Option<std::sync::Arc<gpui::RenderImage>>)>,
    x_drop: Vec<std::sync::Arc<gpui::RenderImage>>,
    typist: Option<Typist>,             // the man at the counter: types while there is activity (typist.rs)
    smoke: smoke::Smoke,                // ...and now and then a smoke break (smoke.rs)
    lights: Lights,                     // ceiling tubes on/half/off + banker's lamp + screen glow (lights.rs)
    lights_tip: Option<lights::Mode>,   // the mode the switch tooltip was last written for
    keys_seen: u32,                     // activity::snap().keys at the last frame (keys into the grown pane)
    xact: (u64, f32),                   // the X display: updates seen, glow activity 0..1
    owl: Option<Owl>,                   // the mail owl: Gmail (via the Oppo, mailwatch.py) brought in through the door (owl.rs)
    kasim: Option<Kasim>,               // Kasım, the owner's cat, on the counter / the radio (kasim.rs); N4_NO_KASIM=1 off
    pal: Option<Kasim>,                 // his friend living out on the pavement (cat "kasim+neo": Neo; kasim/street.rs)
    hov: std::collections::HashMap<String, chrome::Hover>,   // pane id ("x" = X display) -> its glass control bar's hover/fade (chrome.rs)
}

/// LEVER/SHOULDER from office.html (plate coords)
const LEVER: (f32, f32, f32) = (1056., 572., 30.);   // owner 2026-12-01: raised 40 px, it overlapped the typewriter paper
const SHOULDER: (f32, f32) = (1003., 616.);    // typist: he stands 28 px left of where he was painted (atlas.json dx)
const LEVER_UP: f32 = -0.55;
const LEVER_DOWN: f32 = 0.62;
fn ease2(x: f32) -> f32 { if x < 0.5 { 2. * x * x } else { 1. - (-2. * x + 2.).powi(2) / 2. } }

enum PaneView { Term(Entity<TermPane>), Vnc(Entity<VncPane>) }
impl PaneView {
    fn any(&self) -> AnyView { match self { PaneView::Term(e) => e.clone().into(), PaneView::Vnc(e) => e.clone().into() } }
    fn focus(&self, cx: &App) -> FocusHandle { match self { PaneView::Term(e) => e.read(cx).focus_handle(cx), PaneView::Vnc(e) => e.read(cx).focus_handle(cx) } }
}
struct WallPane { id: String, kind: Kind, name: String, cell: u32, view: PaneView, asked: (u32, u32), act: (u64, f32) }

impl Office {
    /// The host shell's verdict on visibility (gplasma: a maximized or fullscreen window on this desktop and KWin
    /// not showing the desktop). Covered = ~10 fps instead of every compositor frame; nothing else changes.
    pub fn set_covered(&mut self, covered: bool, cx: &mut Context<Self>) {
        let covered = covered || std::env::var_os("N4_FORCE_COVERED").is_some();   // test hook: always covered
        if self.covered != covered { self.covered = covered; cx.notify(); }
    }
    pub fn is_covered(&self) -> bool { self.covered }
    /// the pointer moved or clicked on the office: it is in sight, draw at full rate for a while
    fn wake(&mut self, cx: &mut Context<Self>) {
        let was_hot = Instant::now() < self.wake_until;
        self.wake_until = Instant::now() + WAKE;
        if !was_hot { cx.notify(); }          // covered or capped: go to every compositor frame now
    }

    pub fn new(cx: &mut Context<Self>) -> Self {
        // poll the read-only projections every 3 s (cheap file reads, no network)
        // (file reads on the background executor; quota.json once a minute, like the web layer)
        cx.spawn(async move |this, cx| {
            let mut n = 0u32;
            loop {
                let want_q = n % 20 == 0; n = n.wrapping_add(1);
                let (scene, status, quota, mail) = cx.background_executor().spawn(async move {
                    (read_json("scene.json"), read_json("status.json"), if want_q { read_json("quota.json") } else { None },
                     owl::read_feed(&data_dir().join("mail.json")))
                }).await;
                if this.update(cx, |o, _| {
                    if let Some(sc) = scene {
                        // fresh = read in the last 15 s AND generated in the last 15 s (office.html rule): back-date by its age
                        let age = generated_age(&sc).unwrap_or(0.).clamp(0., 3600.);
                        o.scene_at = Instant::now().checked_sub(Duration::from_secs_f64(age)).unwrap_or_else(Instant::now);
                        o.scene = Some(sc);
                    }
                    o.status = status;
                    if let Some(ow) = o.owl.as_mut() { ow.feed(mail); }
                    if want_q { o.quota = quota; }                // a failed read clears it: unknown stays unknown
                    o.reals = Dwarfs::sids().map(|id| dwarfs::real_of(o.obj(id)));
                    let fresh = o.scene_at.elapsed() <= Duration::from_secs(15);
                    let objs = if fresh { o.scene.as_ref().and_then(|v| v.get("objects")) } else { None };
                    o.objects.set_scene(objs);
                    if let Some(d) = o.dwarfs.as_mut() { d.set_workers(objs); }   // the minis follow the scene (stale = none)
                }).is_err() { break; }
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
        }).detach();
        // the wall's panes: GET /tabs every 3 s (blocking HTTP on the background executor, never the UI thread)
        cx.spawn(async move |this, cx| {
            loop {
                let tabs = cx.background_executor().spawn(async move { wall::get_tabs() }).await;
                if this.update(cx, |o, _| { if tabs.is_some() { o.tabs_in = tabs; } }).is_err() { break; }
                cx.background_executor().timer(Duration::from_secs(3)).await;
            }
        }).detach();
        Overlays::start(cx, |o: &mut Office| &mut o.overlays);
        Objects::start(cx, |o: &mut Office| &mut o.objects);
        let xpane = cx.new(|cx| VncPane::new("127.0.0.1:5979", cx));
        if std::env::var_os("N4_TEST_XFLIP").is_none() { x_side_apply(x_side_load()); }   // the browser shows the side we remember
        activity::start_hid();
        // sprites at the screen's resolution: 1 px per plate unit on a 1080p panel (N4_SPRITE_PPU overrides)
        let ppu = std::env::var("N4_SPRITE_PPU").ok().and_then(|v| v.parse::<f32>().ok())
            .unwrap_or_else(|| {
                // widest display's logical width (gpui may not know the primary one yet under layer-shell); none = 1080p
                let w = cx.displays().iter().map(|d| f32::from(d.bounds().size.width)).fold(0f32, f32::max);
                eprintln!("n4-office: displays {} widest {w}", cx.displays().len());
                if w > 0. { (w / 1920. - 0.05).ceil().max(1.) } else { 1. }
            });
        lights::set_sprite_ppu(ppu);
        let lights = Lights::new(&assets());
        // the heavy sprite sets (typist, dwarfs, owl, Kasım) decode on the background executor: the shell's panel and
        // dock are not held up, and the people walk in a moment later
        let (maps, levels) = (lights.available().then(|| lights.maps.clone()), lights.variant_levels());
        cx.spawn(async move |this, cx| {
            let t = Instant::now();
            let (typist, dwarfs, owl, kasim, pal) = cx.background_executor().spawn(async move {
                let a = assets();
                let off = |k: &str| std::env::var_os(k).is_some();
                let typist = if off("N4_NO_TYPIST") { None } else { Typist::new(&a, maps.as_deref(), levels) };
                if typist.is_none() && !off("N4_NO_TYPIST") { eprintln!("n4-office: no typist sprites in {}/typist (tools/typist_compose.py)", a.display()); }
                let dwarfs = if off("N4_NO_DWARFS") { None } else { Dwarfs::new(&a) };   // N4_NO_DWARFS: A/B timing
                if dwarfs.is_none() && !off("N4_NO_DWARFS") { eprintln!("n4-office: no dwarf sprites in {}/dwarfs (run tools/bake_dwarfs.mjs)", a.display()); }
                let owl = if off("N4_NO_OWL") { None } else { Owl::new(&a) };
                if owl.is_none() && !off("N4_NO_OWL") { eprintln!("n4-office: no owl sprites in {}/owl (tools/bake_owl.mjs)", a.display()); }
                let kasim = if off("N4_NO_KASIM") { None } else { Kasim::new(&a, maps.as_deref()) };
                let pal = if off("N4_NO_KASIM") { None } else { kasim::friend_dir(&a).and_then(|d| Kasim::new_in(&d, maps.as_deref())) }
                    .map(|mut p| { p.make_resident(); p });
                if kasim.is_none() && !off("N4_NO_KASIM") { eprintln!("n4-office: no Kasım sprites in {}/kasim", a.display()); }
                (typist, dwarfs, owl, kasim, pal)
            }).await;
            eprintln!("n4-office: sprites ready in {} ms (ppu {ppu})", t.elapsed().as_millis());
            let _ = this.update(cx, |o, cx| {
                let mut kasim = kasim;
                // one Kasım across msi and monster (kasim_link.rs; no ~/.config/n4-office/kasim-link.conf = he lives here only).
                // Without him here (N4_NO_KASIM=1 / no sprites) the link still runs: it tells the peer and declines handoffs.
                let link = kasim_link::start(kasim.is_some());
                if let (Some(k), Some(l)) = (kasim.as_mut(), link) { k.set_link(l); }
                o.typist = typist; o.dwarfs = dwarfs; o.owl = owl; o.kasim = kasim; o.pal = pal;
                cx.notify();
            });
        }).detach();
        let (typist, dwarfs, owl, kasim) = (None, None, None, None);
        Self { covered: std::env::var_os("N4_FORCE_COVERED").is_some(), wake_until: Instant::now(), pace: None, slow_frames: 0, was_slow: false,
               t0: Instant::now(), frames: 0, fps_at: Instant::now(), fps: 0., scene: None, status: None, scene_at: Instant::now(),
               dwarfs, last: Instant::now(), reals: [Real::Other; dwarfs::N], quota: None,
               focus: cx.focus_handle(), tabs_in: None, panes: Vec::new(), xpane, grown: None, lever_open: false, pull: None,
               esc_at: Instant::now(), overlays: Overlays::new(), objects: Objects::new(), test_grown: false, grow: Default::default(), animating: false, x_back: x_side_load(), machine_view: cx.new(|_| objects::MachineView::default()), started: Instant::now(), x_flip: None, x_drop: Vec::new(), typist, smoke: smoke::Smoke::new(0x9e37_79b9 ^ std::process::id()),
               lights, lights_tip: None, keys_seen: 0, xact: (0, 0.), owl, kasim, pal: None, hov: Default::default() }
    }

    /// one call to the tabs API (POST/DELETE/PUT), then re-read the list now and once more 2.5 s later (office.html newTab)
    fn call_api(&mut self, method: &'static str, query: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let bg = cx.background_executor().clone();
            let timeout = Duration::from_secs(if method == "POST" { 20 } else { 8 });
            bg.spawn(async move { wall::request(method, &query, timeout) }).await;
            if method == "PUT" { return; }
            for wait in [0u64, 2500] {
                if wait > 0 { bg.timer(Duration::from_millis(wait)).await; }
                let tabs = bg.spawn(async move { wall::get_tabs() }).await;
                if this.update(cx, |o, _| { if tabs.is_some() { o.tabs_in = tabs; } }).is_err() { return; }
            }
        }).detach();
    }

    /// make the panes match the newest tab list (creates TermPane/VncPane entities; needs the window)
    fn sync_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.tabs_in.take() else { return };
        // gone from the list, pointed somewhere else, or a terminal whose attach client died: drop (TermPane hangs up its client only)
        self.panes.retain(|p| {
            let keep = list.iter().any(|t| t.id == p.id && t.kind == p.kind && t.name == p.name && t.cell == p.cell);
            let dead = matches!(&p.view, PaneView::Term(e) if e.read(cx).is_exited());
            keep && !dead
        });
        for t in &list {
            if self.panes.iter().any(|p| p.id == t.id) { continue; }
            let view = match t.kind {
                Kind::Terminal => { let name = t.name.clone(); PaneView::Term(cx.new(|cx| TermPane::new(&name, Some(TermTheme { font_size: 10.9, ..Default::default() }), window, cx))) }
                Kind::Browser => { let addr = format!("127.0.0.1:{}", 5901 + t.cell); PaneView::Vnc(cx.new(|cx| VncPane::new(&addr, cx))) }
            };
            self.panes.push(WallPane { id: t.id.clone(), kind: t.kind, name: t.name.clone(), cell: t.cell, view, asked: (0, 0), act: (0, 0.) });
        }
        self.panes.sort_by_key(|p| list.iter().position(|t| t.id == p.id).unwrap_or(usize::MAX));
        if let Some(g) = &self.grown && g != "x" && !self.panes.iter().any(|p| &p.id == g) { self.grown = None; }
        // test hook (headless test compositor without a pointer): N4_TEST_GROW=1 grows + focuses the first pane once
        if std::env::var_os("N4_TEST_GROW").is_some() && self.grown.is_none() && !self.test_grown && let Some(p) = self.panes.first() {
            self.test_grown = true; self.grown = Some(p.id.clone()); let fh = p.view.focus(cx); window.focus(&fh, cx);
        }
    }

    /// let go of the keyboard: shrink the grown pane and focus the office itself (no pane gets keys)
    fn release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.grown = None; self.lever_open = false;
        window.focus(&self.focus, cx);
    }
    /// turn the X display to its other side (the corner button and the glass bar's flip)
    fn x_flip_now(&mut self, cx: &mut Context<Self>) {
        if self.x_flip.is_some() { return; }
        let old = self.xpane.read(cx).frame();
        self.x_back = !self.x_back;
        self.x_flip = Some((Instant::now(), old));
        x_side_save(self.x_back);
        x_side_apply(self.x_back);
        cx.notify();
    }
    /// the glass bar's grow/shrink: the same as a click on the pane / Esc
    fn toggle_grow(&mut self, id: &str, fh: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        if self.grown.as_deref() == Some(id) { self.release(window, cx); }
        else { self.grown = Some(id.to_string()); self.lever_open = false; window.focus(fh, cx); }
        cx.notify();
    }
    fn obj(&self, id: &str) -> Option<&Value> {
        if self.scene_at.elapsed() > Duration::from_secs(15) { return None; }   // stale = unknown, never a guess
        self.scene.as_ref()?.get("objects")?.get(id)
    }
}

impl Render for Office {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // draw every compositor frame while in sight; covered (and nothing of ours has the keyboard or is mid-move):
        // one frame every covered_interval(), enough to keep the world running in real time
        if skip("kasim") { self.kasim = None; self.pal = None; }
        if skip("typist") { self.typist = None; }
        let hot = self.animating || self.x_flip.is_some() || Instant::now() < self.wake_until || self.grown.is_some() || self.pull.is_some() || self.lever_open;
        let slow = self.covered && !hot;
        QUIET.store(slow, std::sync::atomic::Ordering::Relaxed);
        if self.was_slow && !slow {       // back in sight: the panes show what they held back
            for p in &self.panes {
                match &p.view { PaneView::Term(e) => e.update(cx, |t, cx| t.refresh(cx)), PaneView::Vnc(e) => e.update(cx, |v, cx| v.refresh(cx)) }
            }
            self.xpane.update(cx, |v, cx| v.refresh(cx));
        }
        self.was_slow = slow;
        if slow {
            self.slow_frames += 1;
            self.pace = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(covered_interval()).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            }));
        } else if let (false, Some(iv)) = (hot, cap_interval()) {
            // in sight, idle: capped (the timer runs from this frame's start, the compositor presents at its next vblank)
            self.pace = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(iv).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            }));
        } else {
            self.pace = None;
            window.request_animation_frame();
        }
        self.frames += 1;
        let el = self.fps_at.elapsed().as_secs_f32();
        if el >= 2. {
            self.fps = self.frames as f32 / el; self.frames = 0; self.fps_at = Instant::now();
            if std::env::var_os("N4_FPS_LOG").is_some() {
                let terms: Vec<String> = self.panes.iter().filter_map(|p| match &p.view { PaneView::Term(e) => { let st = e.read(cx).stats(); Some(format!("{}x{}/{}", st.cols, st.rows, st.prepares)) } _ => None }).collect();
                let ty = self.typist.as_ref().map(|t| format!(" typist {} strikes {} returns {} hid {}{}", t.state(), t.strikes, t.returns, activity::hid_state(), if activity::snap().hid { "+" } else { "" })).unwrap_or_default();
                let glow: Vec<String> = self.panes.iter().map(|p| format!("{:.2}", p.act.1)).collect();
                let tb = self.objects.tb_state();
                let ty = format!("{ty}{}", self.kasim.as_ref().map(|k| format!(" kasim {} x {:.0} radio {} pets {} crossings {} outings {}{}", k.state(), k.x(), k.radio_visits, k.pets, k.crossings, k.outings, if k.hold_man() { " hold" } else { "" })).unwrap_or_default());
                let ty = format!("{ty}{}", self.pal.as_ref().map(|p| format!(" pal {} x {:.0}", p.state(), p.x())).unwrap_or_default());
                let ty = format!("{ty} covered {} slow-frames {}", self.covered, self.slow_frames);
                eprintln!("n4-office fps {:.1} panes {} terms [{}] x-updates {}{} lights {} level {:.2} flips {} glow [{}] x {:.2} board {:.1}/{:.1} up {} down {} big {}", self.fps, self.panes.len(), terms.join(" "),
                    self.xpane.read(cx).updates(), ty, self.lights.mode().name(), self.lights.level(), self.lights.flips, glow.join(" "), self.xact.1,
                    tb.0, tb.1, tb.2, tb.3, self.objects.task_board_big());
            }
            self.slow_frames = 0;
        }
        let t = self.t0.elapsed().as_secs_f32();
        let vp = window.viewport_size();
        let (w, h) = (f32::from(vp.width), f32::from(vp.height));
        let s = (w / VIEW.2).max(h / VIEW.3);
        let (ox, oy) = ((w - VIEW.2 * s) / 2. - VIEW.0 * s, (h - VIEW.3 * s) / 2. - VIEW.1 * s);
        // a box in painting coordinates
        let at = |x: f32, y: f32, bw: f32, bh: f32| div().absolute().left(px(ox + x * s)).top(px(oy + y * s)).w(px(bw * s)).h(px(bh * s));
        let a = assets();
        let g = Geom::new(w, h);

        let mut root = div().size_full().relative().bg(c(10, 17, 16, 1.)).overflow_hidden()
            .track_focus(&self.focus)
            // a click anywhere else shrinks the grown pane and takes the keyboard back from it
            .on_mouse_down(MouseButton::Left, cx.listener(move |o, ev: &gpui::MouseDownEvent, window, cx| {
                // a dwarf? he lifts his board and the quota paper unrolls (dwarfs.js click); then the usual let-go
                let objs = if o.scene_at.elapsed() <= Duration::from_secs(15) { o.scene.as_ref().and_then(|v| v.get("objects")) } else { None };
                let hit = o.overlays.on_mouse_down(ev.position, g, objs, cx, |o: &mut Office| &mut o.overlays);
                if let Some(k) = o.kasim.as_mut() && k.hit(ev.position, g) { k.click(); }
                else if let Some(p) = o.pal.as_mut() && p.hit(ev.position, g) { p.click(); }
                if std::env::var_os("N4_POSE_LOG").is_some() { eprintln!("n4-office click {:?} at {:?}", hit, ev.position); }
                o.wake(cx);
                o.release(window, cx)
            }))
            .on_mouse_move(cx.listener(move |o, ev: &gpui::MouseMoveEvent, _, cx| {
                o.wake(cx);
                let objs = if o.scene_at.elapsed() <= Duration::from_secs(15) { o.scene.as_ref().and_then(|v| v.get("objects")) } else { None };
                o.overlays.on_mouse_move(ev.position, g, objs);
                if let Some(k) = o.kasim.as_mut() { k.on_mouse_move(ev.position, g); }
                if let Some(p) = o.pal.as_mut() { p.on_mouse_move(ev.position, g); }
            }))
            // Esc lets go too: at once from a browser/X pane; a terminal keeps a single Esc (vim), a second within 0.45 s lets go
            .capture_key_down(cx.listener(|o, ev: &KeyDownEvent, window, cx| {
                let k = &ev.keystroke;
                // the typist: a key the owner sends into a wall pane (count + Enter only, never which key)
                if o.grown.is_some() && !ev.is_held { activity::key(k.key == "enter"); }
                if k.key != "escape" || k.modifiers.control || k.modifiers.alt || k.modifiers.shift || k.modifiers.platform { return; }
                o.overlays.on_escape();
                if o.objects.escape() { cx.stop_propagation(); return; }
                if o.lever_open { o.lever_open = false; cx.stop_propagation(); return; }
                let Some(g) = o.grown.clone() else { return };
                let term = o.panes.iter().any(|p| p.id == g && p.kind == Kind::Terminal);
                if term && o.esc_at.elapsed() > Duration::from_millis(450) { o.esc_at = Instant::now(); return; }
                o.release(window, cx); cx.stop_propagation();
            }))
            .child(img(a.join("plate-native.png")).absolute().left(px(ox)).top(px(oy)).w(px(SW * s)).h(px(SH * s)))
            .child(img(a.join("glow.png")).absolute().left(px(ox)).top(px(oy)).w(px(SW * s)).h(px(SH * s)))
            // owner 2026-12-02: owner's own sticker image on the wooden panel under the X screen, ~78% opacity (assets/sticker-owner.png; private wallpaper only, keep out of public repos)
            .child(img(a.join("sticker-owner.png")).absolute().left(px(ox + (1786. - 32.) * s)).top(px(oy + (746. - 32.) * s)).w(px(64. * s)).h(px(64. * s)));

        // node windows upstairs: tenant lit or blind pulled, name on the glass
        let nodes = self.status.as_ref().and_then(|v| v.get("nodes")).and_then(|v| v.as_array()).cloned().unwrap_or_default();
        for i in 0..6 { for (row, (sy, sh)) in [(40., 123.), (180., 122.)].into_iter().enumerate() {
            let k = i * 2 + row; let (sx, swd) = (698. + 197. * i as f32, 117.);
            let n = nodes.get(k);
            let online = n.and_then(|n| n.get("online")).and_then(|v| v.as_bool()).unwrap_or(false);
            if !online { root = root.child(at(sx, sy, swd, sh).bg(c(14, 12, 10, 0.8))); }
            if let Some(name) = n.and_then(|n| n.get("name")).and_then(|v| v.as_str()) {
                root = root.child(at(sx + 8., sy + sh - 22., swd, 16.).text_size(px(12. * s)).font_family("Oswald").font_weight(FontWeight::MEDIUM)
                    .text_color(if online { c(60, 36, 20, 0.75) } else { c(170, 140, 110, 0.45) }).child(SharedString::from(name.to_uppercase())));
            }
        }}

        // fascia: NEW4, brand copy, split-flap board, Fabric lamp, clock
        let cy = 364. + 31.;
        root = root
            .child(at(618., cy - 30., 200., 60.).flex().items_center().text_size(px(46. * s)).font_family("Oswald").font_weight(FontWeight::SEMIBOLD).text_color(c(228, 218, 184, 1.)).child("NEW4"))
            .child(at(788., cy - 15., 320., 30.).flex().items_center().text_size(px(20. * s)).font_family("Oswald").font_weight(FontWeight::MEDIUM).text_color(c(196, 186, 152, 1.)).child("FABRIC  ·  OPEN ALL NIGHT"))
            // whose shop this is: the host's name where the clock used to be (feed.py host_label)
            .child(at(1580., cy - 15., 300., 30.).flex().items_center().justify_end().text_size(px(20. * s)).font_family("Oswald").font_weight(FontWeight::MEDIUM).text_color(c(196, 186, 152, 1.))
                .child(SharedString::from(self.status.as_ref().and_then(|v| v.get("host_label")).and_then(|v| v.as_str()).unwrap_or("").to_uppercase())));

        // split-flap board + Fabric lamp (objects.rs, office.html drawBoard/drawSignLamp)
        let dt = self.last.elapsed().as_secs_f32(); self.last = Instant::now();
        let ov = objects::View { ox, oy, s, w, h };
        let mut walkers = [objects::DoorWalker::default(); dwarfs::N + 2];
        if let Some(d) = self.dwarfs.as_ref() { walkers[..dwarfs::N].copy_from_slice(&d.door_walkers()); }
        if let Some(ow) = self.owl.as_ref() { walkers[dwarfs::N] = ow.door_walker(); }      // the owl opens the door too
        if let Some(k) = self.kasim.as_ref() { walkers[dwarfs::N + 1] = k.door_walker(); }  // and Kasım going out / in
        self.objects.tick(dt, t, &walkers);
        if !skip("fascia") { root = root.child(self.objects.fascia(ov)); }

        // the lights: the switch turned? (persisted off the UI thread), then the switch on the wall, the room's
        // darkness, the lamp's pool, the switch's pilot (lights.rs)
        for _ in 0..self.objects.take_switch_clicks() {
            let m = self.lights.cycle();
            cx.background_executor().spawn(async move { lights::save_mode(m) }).detach();
        }
        self.lights.tick(dt, t);
        if self.lights_tip != Some(self.lights.mode()) {
            self.lights_tip = Some(self.lights.mode());
            let (now, next) = (self.lights.mode(), self.lights.mode().next());
            let up = |m: lights::Mode| m.name().to_uppercase();
            self.objects.set_lights(format!("Ceiling lights: {}\nclick: {}", up(now), up(next)).into(), self.lights.floor(), 0., 0., 0.);
        }
        {
            let (fl, kr) = self.lights.dim_at(objects::RADIO.x + objects::RADIO.w / 2., objects::RADIO.y + objects::RADIO.h / 2.);
            let (_, kb) = self.lights.dim_at(objects::BELL.x + objects::BELL.w / 2., objects::BELL.y + objects::BELL.h / 2.);
            let (_, kt) = self.lights.dim_at(objects::TBOARD.x + objects::TBOARD.w / 2., objects::TBOARD.y + objects::TBOARD.h / 2.);
            self.objects.set_dims(fl, kr, kb, kt);
        }
        let sw = (objects::SWITCH.x, objects::SWITCH.y, objects::SWITCH.w, objects::SWITCH.h);
        root = self.lights.paint_switch(root, ox, oy, s, sw);
        if !skip("room") { root = self.lights.paint_room(root, ox, oy, s); }
        root = self.lights.paint_pilot(root, ox, oy, s, sw, self.objects.hovering_switch());
        if self.frames == 1 && std::env::var_os("N4_POSE_LOG").is_some() {
            eprintln!("n4-office switch at {:.0},{:.0}", ox + (sw.0 + sw.2 / 2.) * s, oy + (sw.1 + sw.3 / 2.) * s);
        }

        // phase 2: live panes on the wall screen (tabs API) + the X display; the grown one is drawn last, above everything
        self.sync_panes(window, cx);
        let (sx0, sy0, sw0, sh0) = wall::SCREEN;
        root = root.child(at(sx0 - 2., sy0 - 2., sw0 + 4., sh0 + 4.).bg(if self.panes.is_empty() { c(11, 21, 16, 0.92) } else { c(27, 32, 28, 1.) }));
        // (screen rect, grow factor) → on-screen box: grows around its centre, kept on screen (office.html place())
        // parallax (office.html): panes sit inside the room and drift a few px against the mouse, depth 5 (wall) / 3 (X);
        // rounded to whole px so the cached pane views only re-layout when the offset really changes
        let par = self.objects.parallax();
        let place = |x: f32, y: f32, pw: f32, ph: f32, g: f32, depth: f32| {
            let (w0, h0) = (pw * s, ph * s);
            let (bw, bh, m) = (w0 * g, h0 * g, 8.);
            // owner 2026-12-03: panes are fixed to the wall (no parallax) — only their content moves
            let _ = (par, depth); let (dx, dy) = (0f32, 0f32);
            ((ox + x * s + w0 / 2. - bw / 2. + dx).max(m).min(w - bw - m), (oy + y * s + h0 / 2. - bh / 2. + dy).max(m).min(h - bh - m), bw, bh)
        };
        let rects = wall::grid(self.panes.len());
        // each pane's real activity (terminal output events / browser screen updates / keys into it), and its glow
        // on the counter under it: before the panes, so only the spill shows
        {
            let snap_keys = activity::snap().keys;
            let typed = snap_keys != self.keys_seen; self.keys_seen = snap_keys;
            let decay = (-dt / 1.4).exp();
            for p in self.panes.iter_mut() {
                let n = match &p.view { PaneView::Term(e) => e.read(cx).activity_count(), PaneView::Vnc(e) => e.read(cx).updates() };
                let hit = n != p.act.0 || (typed && self.grown.as_deref() == Some(p.id.as_str()));
                p.act = (n, if hit { 1. } else { p.act.1 * decay });
            }
            let xn = self.xpane.read(cx).updates();
            self.xact = (xn, if xn != self.xact.0 { 1. } else { self.xact.1 * decay });
            let counter = sy0 + sh0;                     // the counter top under the wall screen (685)
            for (i, r) in rects.iter().enumerate() { root = self.lights.paint_pane_glow(root, ox, oy, s, *r, counter, self.lights.pane_glow(self.panes[i].act.1)); }
            root = self.lights.paint_pane_glow(root, ox, oy, s, wall::XRECT, wall::XRECT.1 + wall::XRECT.3, self.lights.pane_glow(self.xact.1) * 0.7);
        }
        // grow / shrink transitions (owner 2026-12-03: depth through transitions and a light gaussian motion blur):
        // each pane eases between the wall and its grown size; while it moves, fading ghost frames trail it (motion
        // blur), a soft wide shadow lifts it off the room and the room behind it recedes (a scrim, the depth of field)
        static GT: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
        let grow_t = *GT.get_or_init(|| std::env::var("N4_GROW_T").ok().and_then(|v| v.parse().ok()).unwrap_or(0.26f32).max(0.05));   // test: slow motion
        {
            let mut ids: Vec<String> = self.panes.iter().map(|p| p.id.clone()).collect();
            ids.push("x".into());
            self.grow.retain(|k, _| ids.contains(k));
            let step = dt.min(0.05) / grow_t;
            for id in ids {
                let tgt = self.grown.as_deref() == Some(id.as_str());
                let k = self.grow.entry(id).or_insert(0.);
                *k = if tgt { (*k + step).min(1.) } else { (*k - step).max(0.) };
            }
            self.animating = self.grow.values().any(|k| *k > 0. && *k < 1.);
        }
        let ease = |k: f32| { let k = k.clamp(0., 1.); 1. - (1. - k).powi(3) };
        let lift = self.grow.values().fold(0f32, |a, k| a.max(ease(*k)));       // the strongest raised pane
        let mut top: Option<Div> = None;
        // what a raised pane brings: the scrim (once), its gaussian shadow, and the motion trail while it moves
        let raise = |top: Option<Div>, x: f32, y: f32, pw: f32, ph: f32, g: f32, k: f32, growing: bool, el: Div, extra: Option<Div>| -> Div {
            let mut t = top.unwrap_or_else(|| div().absolute().size_full().child(div().absolute().size_full().bg(c(4, 6, 6, 0.38 * lift))));
            let e = ease(k);
            if k < 1. {
                for (lag, a) in [(0.10f32, 0.20f32), (0.20, 0.12), (0.32, 0.06)] {
                    let eg = 1. + (g - 1.) * ease(if growing { k - lag } else { k + lag });   // the trail lies where it came from
                    let (gl, gt, gw, gh) = place(x, y, pw, ph, eg, 0.);
                    t = t.child(div().absolute().left(px(gl)).top(px(gt)).w(px(gw)).h(px(gh)).rounded(px(3.)).bg(c(8, 12, 11, a))
                        .shadow(vec![gpui::BoxShadow { color: c(0, 0, 0, a), offset: gpui::point(px(0.), px(0.)), blur_radius: px(14.), spread_radius: px(2.), inset: false }]));
                }
            }
            let (sl, st, sw, sh) = place(x, y, pw, ph, 1. + (g - 1.) * e, 0.);
            t = t.child(div().absolute().left(px(sl)).top(px(st)).w(px(sw)).h(px(sh)).rounded(px(3.))
                .shadow(vec![
                    gpui::BoxShadow { color: c(0, 0, 0, 0.55 * e), offset: gpui::point(px(0.), px(18. * e)), blur_radius: px(44. * e + 1.), spread_radius: px(0.), inset: false },
                    gpui::BoxShadow { color: c(255, 226, 170, 0.06 * e), offset: gpui::point(px(0.), px(0.)), blur_radius: px(60. * e + 1.), spread_radius: px(6. * e), inset: false },
                ]));
            t = t.child(el);
            if let Some(x) = extra { t = t.child(x); }
            t
        };
        // the glass control bars: fade each one toward its hover state (the grown pane keeps its bar)
        {
            let mut ids: Vec<String> = self.panes.iter().map(|p| p.id.clone()).collect();
            ids.push("x".into());
            self.hov.retain(|k, _| ids.contains(k));
            for id in ids {
                // test hook (headless, no pointer): N4_TEST_HOVER=1 shows every bar
                let pinned = self.grown.as_deref() == Some(id.as_str()) || std::env::var_os("N4_TEST_HOVER").is_some();
                if self.hov.entry(id).or_default().step(dt, pinned) { self.animating = true; }
            }
        }
        let close_red = c(226, 74, 64, 0.78);
        for (i, (x, y, pw, ph)) in rects.into_iter().enumerate() {
            let ha = self.hov.get(&self.panes[i].id).map(|h| h.a).unwrap_or(0.);
            let (w0, h0) = (pw * s, ph * s);
            let g = (560. / w0).max(1.5);
            let big = self.grown.as_deref() == Some(self.panes[i].id.as_str());
            let k = self.grow.get(&self.panes[i].id).copied().unwrap_or(0.);
            let raised = k > 0.;
            let ge = 1. + (g - 1.) * ease(k);
            let (l, tp, bw, bh) = place(x, y, pw, ph, ge, 5.);
            let p = &mut self.panes[i];
            match &p.view {
                // terminals render at >= 300 px wide and scale down (k), so the grid keeps its shape when it grows
                PaneView::Term(e) => { let fs = 14. * (w0 / 300.).min(0.78) * ge; e.update(cx, |t, cx| t.set_font_size(fs, cx)); }
                // the real browser window takes the pane's shape; ask tabs.py for it (debounced 400 ms, like askSize)
                PaneView::Vnc(_) => {
                    let want = wall::browser_size(w0, h0);
                    if (want.0 as i64 - p.asked.0 as i64).abs() > 8 || (want.1 as i64 - p.asked.1 as i64).abs() > 8 {
                        p.asked = want;
                        let id = p.id.clone();
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(Duration::from_millis(400)).await;
                            let still = this.update(cx, |o, _| o.panes.iter().any(|q| q.id == id && q.asked == want)).unwrap_or(false);
                            if still { let _ = this.update(cx, |o, cx| o.call_api("PUT", format!("id={}&w={}&h={}", wall::enc(&id), want.0, want.1), cx)); }
                        }).detach();
                    }
                }
            }
            let fh = p.view.focus(cx);
            let fh_bar = fh.clone();
            let id = p.id.clone();
            let id_x = p.id.clone();
            let id_h = p.id.clone();
            let id_bh = p.id.clone();
            let id_g = p.id.clone();
            let vnc_e = match &p.view { PaneView::Vnc(e) => Some(e.clone()), PaneView::Term(_) => None };
            let el = div().absolute().left(px(l)).top(px(tp)).w(px(bw)).h(px(bh)).bg(c(6, 8, 7, 1.)).overflow_hidden()
                .when(big, |d| d.shadow_lg())
                .on_mouse_down(MouseButton::Left, cx.listener(move |o, _, window, cx| {
                    o.grown = Some(id.clone()); o.lever_open = false; window.focus(&fh, cx); cx.stop_propagation();
                }))
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                .child(p.view.any().cached(StyleRefinement::default().size_full()));
            // hover needs a stateful element; the zero-size holder keeps it a Div at its room coordinates
            let el = div().absolute().left_0().top_0().child(el.id(SharedString::from(format!("pane-{id_h}")))
                .on_hover(cx.listener(move |o, h: &bool, _, cx| { o.hov.entry(id_h.clone()).or_default().set_pane(*h); cx.notify(); })));
            // the glass control bar over the pane's top edge (chrome.rs), only while it shows
            let close = (ha > 0.001).then(|| {
                let mut b: Vec<Option<(chrome::Icon, Option<Hsla>, chrome::OnClick)>> = Vec::new();
                if let Some(e) = vnc_e {
                    for (ic, keys) in [(chrome::Icon::Back, &[chrome::ALT, chrome::LEFT][..]), (chrome::Icon::Fwd, &[chrome::ALT, chrome::RIGHT][..]),
                                       (chrome::Icon::Reload, &[chrome::F5][..]), (chrome::Icon::Home, &[chrome::ALT, chrome::HOME][..])] {
                        let e = e.clone();
                        b.push(Some((ic, None, Box::new(move |_, _, cx: &mut App| chrome::chord(e.read(cx).client(), keys)))));
                    }
                    b.push(None);
                }
                b.push(Some((if big { chrome::Icon::Shrink } else { chrome::Icon::Grow }, None,
                    Box::new(cx.listener(move |o, _: &gpui::MouseDownEvent, window, cx| o.toggle_grow(&id_g, &fh_bar, window, cx))))));
                // close = DELETE the tab: the session/window behind it is tabs.py's business
                b.push(Some((chrome::Icon::Close, Some(close_red), Box::new(cx.listener(move |o, _: &gpui::MouseDownEvent, window, cx| {
                    if o.grown.as_deref() == Some(id_x.as_str()) { o.release(window, cx); }
                    o.call_api("DELETE", format!("id={}", wall::enc(&id_x)), cx);
                })))));
                chrome::bar(SharedString::from(format!("bar-{id_bh}")), l + bw / 2., tp + 20., bw - 12., ha, b, Box::new(cx.listener(move |o, h: &bool, _, cx| { o.hov.entry(id_bh.clone()).or_default().set_bar(*h); cx.notify(); })))
            });
            if raised { top = Some(raise(top, x, y, pw, ph, g, k, big, el, close)); } else { root = root.child(el); if let Some(cl) = close { root = root.child(cl); } }
        }
        {
            let (x, y, pw, ph) = wall::XRECT;
            let k = self.grow.get("x").copied().unwrap_or(0.);
            let (l, tp, bw, bh) = place(x, y, pw, ph, 1. + 0.5 * ease(k), 3.);
            let fh = self.xpane.read(cx).focus_handle(cx);
            let fh_bar = fh.clone();
            let xa = self.hov.get("x").map(|h| h.a).unwrap_or(0.);
            // the flip: 0 .. 1 over X_FLIP_T; done = drop the old side's frame from the sprite atlas next paint
            for old in self.x_drop.drain(..) { let _ = window.drop_image(old); }
            // test hook (headless, no pointer): N4_TEST_XFLIP=1 turns the pane once, 4 s in, without touching the browser
            if std::env::var_os("N4_TEST_XFLIP").is_some() && self.x_flip.is_none() && !self.test_grown && self.started.elapsed().as_secs_f32() > 4. {
                self.test_grown = true; self.x_flip = Some((Instant::now(), self.xpane.read(cx).frame())); self.x_back = !self.x_back;
            }
            let flip = self.x_flip.as_ref().map(|(t0, _)| (t0.elapsed().as_secs_f32() / x_flip_t()).min(1.));
            if flip == Some(1.) { if let Some((_, Some(old))) = self.x_flip.take() { self.x_drop.push(old); } self.x_flip = None; }
            let flip = flip.filter(|f| *f < 1.);
            let mut el = div().absolute().left(px(l)).top(px(tp)).w(px(bw)).h(px(bh)).overflow_hidden()
                .on_mouse_down(MouseButton::Left, cx.listener(move |o, _, window, cx| {
                    o.grown = Some("x".into()); o.lever_open = false; window.focus(&fh, cx); cx.stop_propagation();
                }))
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation());
            if let Some(f) = flip {
                // 180 degrees about the vertical axis, in perspective: the pane is cut into vertical strips, each drawn
                // at the height its depth gives it (a real trapezoid), shaded as it turns away from the room's light;
                // the old side until it is edge-on, then the new side (LinkedIn's back is the X's front, mirrored)
                let e = { let k: f32 = f.clamp(0., 1.); if k < 0.5 { 4. * k * k * k } else { 1. - (-2. * k + 2.).powi(3) / 2. } };
                let th = std::f32::consts::PI * e;
                let (a, img) = if th < std::f32::consts::FRAC_PI_2 { (th, self.x_flip.as_ref().and_then(|(_, o)| o.clone())) }
                               else { (th - std::f32::consts::PI, self.xpane.read(cx).frame()) };
                el = el.child(canvas(|_, _, _| (), move |b, _, window, _| {
                    let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
                    let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                    let (cxp, cyp, fz) = (x0 + w / 2., y0 + h / 2., 2.6 * w);           // focal length: a mild, real perspective
                    let (sa, ca) = (a.sin(), a.cos());
                    let proj = |u: f32| { let z = u * w / 2. * sa; let k = fz / (fz + z); (cxp + u * w / 2. * ca * k, k) };
                    const N: usize = 28;
                    for j in 0..N {
                        let (u0, u1) = (-1. + 2. * j as f32 / N as f32, -1. + 2. * (j + 1) as f32 / N as f32);
                        let ((sx0, k0), (sx1, k1)) = (proj(u0), proj(u1));
                        let (lx, rx) = (sx0.min(sx1), sx0.max(sx1) + 0.6);
                        if rx - lx < 0.3 { continue; }
                        let kh = (k0 + k1) / 2.;
                        let sh = h * kh;
                        let strip = Bounds { origin: point(px(lx), px(cyp - sh / 2.)), size: size(px(rx - lx), px(sh)) };
                        // the image laid out so this strip's slice lands on [lx, rx]
                        let full_w = (rx - lx - 0.6) / ((u1 - u0) / 2.);
                        let full = Bounds { origin: point(px(lx - (u0 + 1.) / 2. * full_w), px(cyp - sh / 2.)), size: size(px(full_w), px(sh)) };
                        window.paint_quad(fill(strip, c(6, 8, 7, 1.)));
                        if let Some(im) = img.clone() { let _ = window.paint_image(strip, full, gpui::Corners::default(), im, 0, false); }
                        // turning away from the shop light: darker overall, darkest on the far edge
                        let far = ((u0 + u1) / 2. * a.signum()).max(0.);
                        let dark = (0.55 * sa.abs() * (0.55 + 0.45 * far)).min(0.85);
                        if dark > 0.01 { window.paint_quad(fill(strip, c(0, 0, 0, dark))); }
                    }
                    // the panel's edge when it is nearly edge-on: a thin dark slab with a lit rim
                    if ca.abs() < 0.25 {
                        let t = (1. - ca.abs() / 0.25) * 4.;
                        window.paint_quad(fill(Bounds { origin: point(px(cxp - t / 2.), px(y0)), size: size(px(t), px(h)) }, c(20, 24, 22, 0.95)));
                        window.paint_quad(fill(Bounds { origin: point(px(cxp - 0.5), px(y0)), size: size(px(1.), px(h)) }, c(220, 210, 180, 0.35)));
                    }
                }).absolute().left_0().top_0().size_full());
            } else {
                el = el.bg(c(6, 8, 7, 1.)).child(AnyView::from(self.xpane.clone()).cached(StyleRefinement::default().size_full()));
            }
            // the flip button on the pane's bottom-right corner: shows the side it turns to
            let to_back = !self.x_back;
            let btn = div().absolute().left(px(l + bw - 15.)).top(px(tp + bh - 12.)).w(px(22.)).h(px(22.)).rounded_full()
                .flex().items_center().justify_center().cursor_pointer()
                .bg(if to_back { c(10, 102, 194, 0.95) } else { c(12, 12, 12, 0.95) })
                .border_1().border_color(c(240, 232, 210, 0.55))
                .shadow(vec![gpui::BoxShadow { color: c(0, 0, 0, 0.6), offset: gpui::point(px(0.), px(2.)), blur_radius: px(5.), spread_radius: px(0.), inset: false }])
                .text_color(c(255, 255, 255, 1.)).font_weight(FontWeight::BOLD).text_size(px(if to_back { 11. } else { 12. }))
                .child(if to_back { "in" } else { "𝕏" })
                .on_mouse_down(MouseButton::Left, cx.listener(|o, _, _, cx| { cx.stop_propagation(); o.x_flip_now(cx); }));
            // the glass bar: back / forward / reload / home | flip | grow (keys go down the X display's VNC; home and
            // flip through the BiDi script, so "home" lands on the feed of whichever side is showing)
            let xbig = self.grown.as_deref() == Some("x");
            let xbar = (xa > 0.001).then(|| {
                let mut b: Vec<Option<(chrome::Icon, Option<Hsla>, chrome::OnClick)>> = Vec::new();
                for (ic, keys) in [(chrome::Icon::Back, &[chrome::ALT, chrome::LEFT][..]), (chrome::Icon::Fwd, &[chrome::ALT, chrome::RIGHT][..]), (chrome::Icon::Reload, &[chrome::F5][..])] {
                    let e = self.xpane.clone();
                    b.push(Some((ic, None, Box::new(move |_, _, cx: &mut App| { let cl = e.read(cx).client(); chrome::chord(cl, &[chrome::ESC]); chrome::chord(cl, keys); }))));
                }
                b.push(Some((chrome::Icon::Home, None, Box::new(cx.listener(|o, _: &gpui::MouseDownEvent, _, _| x_side_home(o.x_back))))));
                b.push(None);
                b.push(Some((chrome::Icon::Flip, Some(if self.x_back { c(40, 40, 40, 0.8) } else { c(10, 102, 194, 0.8) }),
                    Box::new(cx.listener(|o, _: &gpui::MouseDownEvent, _, cx| o.x_flip_now(cx))))));
                b.push(None);
                b.push(Some((if xbig { chrome::Icon::Shrink } else { chrome::Icon::Grow }, None,
                    Box::new(cx.listener(move |o, _: &gpui::MouseDownEvent, window, cx| o.toggle_grow("x", &fh_bar, window, cx))))));
                chrome::bar("bar-x", l + bw / 2., tp + 20., bw - 10., xa, b, Box::new(cx.listener(|o, h: &bool, _, cx| { o.hov.entry("x".into()).or_default().set_bar(*h); cx.notify(); })))
            });
            let el = div().absolute().left_0().top_0().child(el.id("x-pane")
                .on_hover(cx.listener(|o, h: &bool, _, cx| { o.hov.entry("x".into()).or_default().set_pane(*h); cx.notify(); })));
            // a zero-size holder at the origin: its children keep their absolute room coordinates, it covers nothing
            let extra = match xbar { Some(xb) => div().absolute().left_0().top_0().child(btn).child(xb), None => div().absolute().left_0().top_0().child(btn) };
            if k > 0. { top = Some(raise(top, x, y, pw, ph, 1.5, k, xbig, el, Some(extra))); } else { root = root.child(el).child(extra); }
        }

        // the typist at the counter: in front of the wall screen, behind the lever, the dwarfs and the glass
        let lv = self.lights.variant();
        // Kasım first: his step for this frame, then the man's hold / pet pose and the keys his paws pressed
        let klight = self.lights.available().then(|| (self.lights.maps.clone(), self.lights.level()));
        let kl = klight.as_ref().map(|(m, l)| (&**m, *l));
        let sn = activity::snap();
        let idle_s = if sn.hid { 0. } else { (sn.since_ms.min(86_400_000) as f32) / 1000. };
        let base = kasim::Ctx {
            man_idle: self.typist.as_ref().is_none_or(|t| t.is_idle()), idle_s, owner_busy: sn.hid || sn.since_ms < 1500,
            owl_busy: self.owl.as_ref().is_some_and(|o| o.busy()), can_pet: self.typist.as_ref().is_some_and(|t| t.can_pet()),
            mates: self.dwarfs.as_ref().map(|d| d.mates()).unwrap_or([None; dwarfs::N]), pal: None,
        };
        // one yarn game on the pavement at a time: while one cat plays, the dwarfs are not free for the other
        let free = |other: Option<&Kasim>| if other.is_some_and(|o| o.mate_req().is_some()) { [None; dwarfs::N] } else { base.mates };
        if let Some(p) = self.pal.as_mut() {
            let ctx = kasim::Ctx { mates: free(self.kasim.as_ref()), pal: self.kasim.as_ref().and_then(|k| k.pal_of()), ..base };
            p.tick(dt, ctx);
        }
        if let Some(k) = self.kasim.as_mut() {
            let ctx = kasim::Ctx { mates: free(self.pal.as_ref()), pal: self.pal.as_ref().and_then(|p| p.pal_of()), ..base };
            k.tick(dt, ctx);
            if let Some(ow) = self.owl.as_mut() { ow.set_radio_taken(k.radio_claimed()); }
            if let Some(ty) = self.typist.as_mut() {
                ty.hold = k.hold_man(); ty.man = k.man_pose();
                let n = k.take_strikes(); if n > 0 { ty.cat_strike(n); }
            }
        }
        // THE MACHINE painted on the inner wall: behind the cat, the man and the window post
        if !skip("machine") {
            let nf = self.overlays.notice_flags();
            let p = objects::POST;
            let (fl, kp) = self.lights.dim_at(p.x + p.w / 2., p.y + p.h / 2.);
            let snap = self.objects.machine_snap(ov, &nf);
            if self.machine_view.read(cx).snap.as_ref() != Some(&snap) { self.machine_view.update(cx, |m, cx| { m.snap = Some(snap); cx.notify(); }); }
            root = root.child(div().absolute().left_0().top_0().size_full().child(AnyView::from(self.machine_view.clone()).cached(StyleRefinement::default().size_full())));
            root = self.objects.paint_post(root, ov, (kp > 0.01).then_some(gpui::Hsla { a: kp, ..fl }));
        }
        // on the counter: behind the lamp, the machine, the man and the mullion; at the machine: in front of it
        if let Some(k) = self.kasim.as_ref() { root = k.paint(root, g, kasim::Layer::Counter, kl); }
        if let Some(ty) = self.typist.as_mut() {
            ty.tick(dt);
            root = ty.paint_back(root, ox, oy, s, lv);
            if let Some(k) = self.kasim.as_ref() { root = k.paint(root, g, kasim::Layer::Machine, kl); }
            root = ty.paint_front(root, ox, oy, s, lv, false);   // at the machine he sits in front of the lamp
        } else if let Some(k) = self.kasim.as_ref() { root = k.paint(root, g, kasim::Layer::Machine, kl); }

        // the lever (office.html drawLever): click → TERMINAL/BROWSER → the man pulls it → POST /tabs?kind=
        let (mut ang, mut reach) = (LEVER_UP, 0.);
        if let Some((t0, kind, fired)) = self.pull {
            let e = t0.elapsed().as_secs_f32();
            if !fired && e >= 0.75 {
                self.pull = Some((t0, kind, true));
                self.call_api("POST", format!("kind={}", if kind == Kind::Terminal { "terminal" } else { "browser" }), cx);
            }
            if e < 0.35 { reach = ease2(e / 0.35); }
            else if e < 0.75 { reach = 1.; ang = LEVER_UP + (LEVER_DOWN - LEVER_UP) * ease2((e - 0.35) / 0.4); }
            else if e < 1.15 { reach = 1. - ease2((e - 0.75) / 0.4); ang = LEVER_DOWN; }
            else if e < 1.45 { ang = LEVER_DOWN + (LEVER_UP - LEVER_DOWN) * ease2((e - 1.15) / 0.3); }
            else { self.pull = None; }
        }
        {
            let sp = move |x: f32, y: f32| point(px(ox + x * s), px(oy + y * s));
            let (lx, ly, len) = LEVER;
            let (hx, hy) = (lx + ang.sin() * len, ly - ang.cos() * len);
            let circle = move |x: f32, y: f32, r: f32| Bounds { origin: sp(x - r, y - r), size: size(px(2. * r * s), px(2. * r * s)) };
            // the lever sits in the room's light (lights.rs): its colours as they look there now
            let li = &self.lights;
            let lc = |col: Hsla| li.shade(col, lx, ly);
            let (k_box, k_hi, k_rod, k_knob, k_glint, k_pin) = (lc(c(42, 32, 22, 1.)), lc(c(255, 225, 160, 0.18)), lc(c(141, 116, 64, 1.)), lc(c(90, 31, 20, 1.)), lc(c(255, 200, 170, 0.35)), lc(c(179, 146, 82, 1.)));
            let (k_coat, k_skin) = (lc(c(31, 38, 56, 1.)), lc(c(210, 160, 124, 1.)));
            root = root.child(canvas(|_, _, _| (), move |_, _, window, _| {
                window.paint_quad(fill(Bounds { origin: sp(lx - 6., ly - 9.), size: size(px(12. * s), px(22. * s)) }, k_box).corner_radii(px(2. * s)));
                window.paint_quad(fill(Bounds { origin: sp(lx - 6., ly - 9.), size: size(px(12. * s), px(1. * s)) }, k_hi));
                let mut rod = PathBuilder::stroke(px(2.6 * s));
                rod.move_to(sp(lx, ly)); rod.line_to(sp(hx, hy));
                if let Ok(path) = rod.build() { window.paint_path(path, k_rod); }
                window.paint_quad(fill(circle(hx, hy, 4.6), k_knob).corner_radii(px(4.6 * s)));
                window.paint_quad(fill(circle(hx - 1.3, hy - 1.5, 1.5), k_glint).corner_radii(px(1.5 * s)));
                window.paint_quad(fill(circle(lx, ly, 2.6), k_pin).corner_radii(px(2.6 * s)));
                if reach > 0.01 {      // the man's arm reaching out of his coat to the knob
                    let (ex, ey) = (SHOULDER.0 + (hx - SHOULDER.0) * reach, SHOULDER.1 + (hy - SHOULDER.1) * reach);
                    let (mx, my) = ((SHOULDER.0 + ex) / 2. + 3., SHOULDER.1.max(ey) + 6. * reach);
                    let mut arm = PathBuilder::stroke(px(9. * s));
                    arm.move_to(sp(SHOULDER.0, SHOULDER.1)); arm.curve_to(sp(ex, ey), sp(mx, my));
                    if let Ok(path) = arm.build() { window.paint_path(path, k_coat); }
                    window.paint_quad(fill(circle(ex, ey, 4.2), k_skin).corner_radii(px(4.2 * s)));
                }
            }).absolute().size_full());
            root = root.child(at(lx - 12., ly - 44., 26., 58.).cursor_pointer()
                .on_mouse_down(MouseButton::Left, cx.listener(|o, _, _, cx| { if o.pull.is_none() { o.lever_open = !o.lever_open; } cx.stop_propagation(); })));
        }

        // the man's smoke break (smoke.rs): in his hand when idle, from his mouth at the machine; paused while Kasım has him
        {
            let idle = self.typist.as_ref().is_some_and(|t| t.is_idle());
            let held = self.typist.as_ref().is_none_or(|t| t.hold || t.man.is_some());
            self.smoke.tick(dt, idle, held);
            let cig = self.smoke.cig();
            if cig.is_some() || !self.smoke.puffs.is_empty() {
                let sp = move |x: f32, y: f32| point(px(ox + x * s), px(oy + y * s));
                let circle = move |x: f32, y: f32, r: f32| Bounds { origin: sp(x - r, y - r), size: size(px(2. * r * s), px(2. * r * s)) };
                let li = &self.lights;
                let puffs: Vec<(f32, f32, f32, Hsla)> = self.smoke.puffs.iter().map(|p| {
                    let (r, g, b, a) = if p.pot { (226, 236, 214, 0.46) } else { (238, 241, 248, 0.38) };
                    (p.x, p.y, p.r, li.shade(c(r, g, b, a * p.alpha()), p.x, p.y))
                }).collect();
                let cig = cig.map(|(x, y, e, face)| (x, y, e, face, li.shade(c(236, 230, 214, 1.), x, y)));
                root = root.child(canvas(|_, _, _| (), move |_, _, window, _| {
                    for &(x, y, r, col) in &puffs {     // soft puff: three stacked discs, wide and faint to small and denser
                        for (k, f) in [(1.0f32, 0.30f32), (0.55, 0.45)] {
                            let mut cc = col; cc.a *= f / 0.45 * 0.5;
                            let rr = r * k; window.paint_quad(fill(circle(x, y, rr), cc).corner_radii(px(rr * s)));
                        }
                    }
                    if let Some((x, y, e, face, paper)) = cig {
                        if !face {      // in his hand: a short white stick angled down-forward
                            let mut st = PathBuilder::stroke(px(1.6 * s));
                            st.move_to(sp(x - 4., y + 1.5)); st.line_to(sp(x + 1., y));
                            if let Ok(path) = st.build() { window.paint_path(path, paper); }
                        }
                        let (gx, gy) = if face { (x, y) } else { (x + 1.2, y) };
                        let glow = c(255, 120, 40, 0.18 * e); let core = c(255, 170, 70, 0.55 + 0.45 * e);
                        window.paint_quad(fill(circle(gx, gy, 2.2 + 3.5 * e), glow).corner_radii(px((2.2 + 3.5 * e) * s)));
                        window.paint_quad(fill(circle(gx, gy, 0.9 + 0.5 * e), core).corner_radii(px((0.9 + 0.5 * e) * s)));
                    }
                }).absolute().size_full());
            }
        }

        // phase 3: the dwarfs, on the street and at their desks
        let now = self.t0.elapsed().as_secs_f64();
        let fresh = self.scene_at.elapsed() <= Duration::from_secs(15);
        let reals = if fresh { self.reals } else { [Real::Other; dwarfs::N] };        // stale = unknown: they just stroll
        let objects = if fresh { self.scene.as_ref().and_then(|v| v.get("objects")) } else { None };
        if let Some(dw) = self.dwarfs.as_mut() {
            if self.lights.available() { dw.set_light(self.lights.maps.clone(), self.lights.level()); }
            dw.hold(self.overlays.held(), self.overlays.is_open());
            if self.kasim.is_some() || self.pal.is_some() {
                let (k, p) = (self.kasim.as_ref(), self.pal.as_ref());
                let req = k.and_then(|k| k.mate_req()).or_else(|| p.and_then(|p| p.mate_req()));
                dw.set_cat([k.and_then(|k| k.street_x()), p.and_then(|p| p.street_x())], req, now);
            }
            dw.tick(dt, now, reals, objects, self.quota.as_ref());
            self.overlays.set_poses(dw.poses());
            self.overlays.set_minis(|v| dw.mini_poses(v));
            // test hook: where the dwarfs stand on screen (window px, mid-body), so a scripted pointer can click one
            if self.frames == 1 && std::env::var_os("N4_POSE_LOG").is_some() {
                let ps: Vec<String> = dw.poses().iter().map(|p| format!("{:.0},{:.0}", ox + p.x * s, oy + (p.lane - 60. * p.cs) * s)).collect();
                eprintln!("n4-office dwarfs {}", ps.join(" "));
            }
            // test hook: the minis' screen positions once a second (window px, mid-body) for scripted clicks
            // (N4_POSE_LOG=2: every 6th frame, for a test pointer chasing a running mini)
            let every = if std::env::var("N4_POSE_LOG").as_deref() == Ok("2") { 6 } else { 140 };
            if std::env::var_os("N4_POSE_LOG").is_some() && self.frames % every == 1 {
                let mut v = Vec::new(); dw.mini_poses(&mut v);
                let ps: Vec<String> = v.iter().filter(|m| !m.dying).map(|m| format!("{}@{:.0},{:.0}", m.w.label, ox + m.x * s, oy + (m.lane - 50. * m.cs) * s)).collect();
                if !ps.is_empty() { eprintln!("n4-office minis {}", ps.join(" ")); }
            }
            // Kasım off the counter (the floor, the street door, the pavement) goes into the dwarfs' depth order
            let cat = self.kasim.iter().chain(self.pal.iter())
                .filter_map(|k| k.out_lane().map(|l| (l, Box::new(move |r: Div| k.paint_out(r, g, kl)) as Box<dyn FnOnce(Div) -> Div>))).collect();
            if !skip("dwarfs") { root = dw.paint(root, View { ox, oy, s, w }, now, cat);
            root = self.overlays.paint_board(root, g); }
        }
        // radio (+ JarvDot pilot), bell, street door: over the dwarfs, under the vignette (office.html fg canvas)
        if !skip("props") { root = root.child(self.objects.props(ov)); }
        // Kasım on the radio: over it (and over the dwarfs, like the radio itself)
        let cat_up = self.kasim.as_ref().is_some_and(|k| k.on_radio());
        if let Some(k) = self.kasim.as_ref() { root = k.paint(root, g, kasim::Layer::Radio, kl); }
        // the radio is on the counter behind the typist: his coat goes back over it (only there); with Kasım up there
        // also over the cat's reach (his arm in front when he pets him, and the mullion)
        if let Some(ty) = self.typist.as_ref() {
            let r = objects::RADIO;
            let clip = if cat_up { (r.x - 20., r.y - 64., r.w + 40., r.h + 68.) } else { (r.x, r.y - 4., r.w, r.h + 8.) };
            root = ty.paint_over(root, ox, oy, s, clip, lv, cat_up);
        }

        // the mail owl (and the envelope in its beak): in the room, under the vignette
        let olight = self.lights.available().then(|| (&*self.lights.maps, self.lights.level()));
        if let Some(ow) = self.owl.as_mut() { root = ow.paint_owl(root, g, olight); }

        root = root.child(img(a.join("vignette.png")).absolute().left_0().top_0().size_full());
        if !skip("mid") { root = self.objects.layer_mid(root, ov, cx, |o: &mut Office| &mut o.objects); }
        if !skip("notify") { root = self.overlays.paint_notify(root, window, g); }
        // the envelope on the counter and the unfolded letter; a click on it opens the inbox in the default browser
        if let Some(ow) = self.owl.as_mut() && std::env::var_os("N4_TEST_OWL_CLICK").is_some() && ow.card_box().is_some() && ow.test_click_due() {
            ow.clicked(); open_inbox(cx);
        }
        if let Some(ow) = self.owl.as_mut() {
            let olight = self.lights.available().then(|| (&*self.lights.maps, self.lights.level()));
            root = ow.paint_letter(root, window, g, olight);
            if let Some((l, tp, bw, bh)) = ow.card_box() {
                root = root.child(div().absolute().left(px(l)).top(px(tp)).w(px(bw)).h(px(bh)).cursor_pointer()
                    .on_mouse_down(MouseButton::Left, cx.listener(|o, _, _, cx| {
                        if let Some(ow) = o.owl.as_mut() { ow.clicked(); }
                        open_inbox(cx);
                        cx.stop_propagation();
                    })));
            }
        }
        if let Some(t) = top { root = root.child(t); }
        if !skip("top") { root = self.overlays.paint_top(root, g); }
        if let Some(k) = self.kasim.as_ref() { root = k.paint_plate(root, g); }
        if let Some(p) = self.pal.as_ref() { root = p.paint_plate(root, g); }
        root = self.objects.layer_top(root, ov, cx, |o: &mut Office| &mut o.objects);
        if self.lever_open {
            let btn = |label: &'static str, kind: Kind| div().px(px(11.)).py(px(7.)).rounded(px(4.)).bg(c(214, 184, 110, 1.)).cursor_pointer()
                .text_size(px(12.)).font_family("Oswald").font_weight(FontWeight::SEMIBOLD).text_color(c(43, 38, 28, 1.)).child(label)
                .on_mouse_down(MouseButton::Left, cx.listener(move |o, _, _, cx| {
                    o.lever_open = false; o.pull = Some((Instant::now(), kind, false)); cx.stop_propagation();
                }));
            root = root.child(div().absolute().left(px(ox + LEVER.0 * s - 70.)).top(px(oy + (LEVER.1 - 50.) * s - 46.))
                .flex().gap(px(6.)).p(px(7.)).rounded(px(6.)).bg(c(58, 42, 26, 1.)).shadow_lg()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(btn("TERMINAL", Kind::Terminal)).child(btn("BROWSER", Kind::Browser)));
        }
        if std::env::var_os("N4_FPS").is_some() {
            root = root.child(div().absolute().left(px(12.)).bottom(px(12.)).text_size(px(13.)).text_color(c(224, 220, 196, 0.8))
                .child(SharedString::from(format!("{:.0} fps", self.fps))));
        }
        root
    }
}

/// the owl's letter was clicked: the Gmail inbox in the default browser (message ids are not in the notifications)
fn open_inbox(cx: &mut Context<Office>) {
    cx.background_executor().spawn(async move {
        let _ = std::process::Command::new("xdg-open").arg("https://mail.google.com/mail/u/0/#inbox")
            .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
            .spawn().map(|mut c| c.wait());
    }).detach();
}

/// `n4-office kasim-call` = call Kasım to this office; `kasim-send` = send him to the other one (kasim_link.rs);
/// `kasim-out` = invite him out to the street now (kasim.rs plan).
/// True if `arg` was one of them (handled; works whichever process hosts the office).
pub fn cli(arg: &str) -> bool {
    if arg != "kasim-call" && arg != "kasim-send" && arg != "kasim-out" { return false; }
    match kasim_link::trigger(arg) { Ok(()) => println!("{arg}: asked the running office"), Err(e) => eprintln!("{arg}: {e}") }
    true
}

/// Once per app, before the first `Office`: the sign's fonts.
pub fn init(cx: &mut App) {
    for f in ["Oswald-500.ttf", "Oswald-600.ttf"] {
        if let Ok(b) = std::fs::read(assets().join("fonts").join(f)) { let _ = cx.text_system().add_fonts(vec![b.into()]); }
    }
}

/// What the office needs from the window it lives in, for a host that builds its own options: keys on demand
/// (the wall panes take typing once clicked) and no inactive-window frame pacing.
pub fn tune_window_options(options: &mut WindowOptions) {
    // a wallpaper is never the active window: without this gpui paces inactive windows at ~30 fps
    options.inactive_frame_interval = None;
    options.low_power_frame_interval = None;
    if let WindowKind::LayerShell(ls) = &mut options.kind { ls.keyboard_interactivity = KeyboardInteractivity::OnDemand; }
}

/// Standalone: the office on its own background layer surface (N4_WINDOWED=1: a normal window for testing).
pub fn run() {
    application().run(|cx: &mut App| {
        init(cx);
        let windowed = std::env::var_os("N4_WINDOWED").is_some();
        let mut options = WindowOptions {
            titlebar: None,
            focus: false,
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.), px(0.)), size: size(px(1920.), px(1080.)) })),
            app_id: Some("n4-office".into()),
            window_background: WindowBackgroundAppearance::Opaque,
            kind: if windowed { WindowKind::Normal } else { WindowKind::LayerShell(LayerShellOptions {
                namespace: "desktop".into(),
                layer: Layer::Background,
                anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                exclusive_zone: Some(px(-1.)),
                ..Default::default()
            }) },
            ..Default::default()
        };
        tune_window_options(&mut options);
        cx.open_window(options, |_, cx| cx.new(Office::new)).expect("open the office window");
    });
}
