//! Phase 4: the office objects the web wallpaper (n4-termwall/office.html) has and the native one lacked:
//! the street door, the task board "ON THE BOARD", the radio (+ JarvDot pilot lamp and the now-playing card),
//! the service bell (+ ASK card), and the fascia board + sign lamp redone to match drawBoard/drawSignLamp.
//!
//! Read-only like the web layer: scene.json is only read (the integrator hands it in), the Media Island is
//! polled on GET /state; the only writes are the ones office.html itself makes: radio controls
//! (GET /action?cmd=… on the island) and the JarvDot ack (localStorage there, a small state file here:
//! $XDG_STATE_HOME/n4-office/jarvdot-ack). Unknown stays unknown: no media = "Off the air", stale scene = no reading.
//!
//! Per frame: arithmetic, Arc/SharedString clones and quads. Text is derived from data only when the data
//! arrives (timers), never in paint. All network/file IO runs on the background executor.
use gpui::{
    App, BorderStyle, BoxShadow, Bounds, Context, Corners, Div, FontWeight, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PathBuilder, Pixels, Point, ScrollDelta, ScrollEvent, SharedString, TextAlign, TextRun, Window, canvas, div, fill, font, linear_color_stop,
    linear_gradient, point, prelude::*, px, quad, relative, rgba, size,
};
use serde_json::Value;
use std::{
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    cell::Cell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

// ---------- geometry, plate coordinates (office.html) ----------
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self { Self { x, y, w, h } }
    pub fn contains(&self, x: f32, y: f32) -> bool { x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h }
}
pub const RADIO: Rect = Rect::new(820., 646., 96., 44.);
pub const BELL: Rect = Rect::new(1140., 668., 26., 22.);     // v2 typist (2026-12-01): right of the banker's lamp (was 1038)
/// the ceiling-light switch on the wall left of the mullion (lights.rs draws it; a click cycles on -> half -> off)
pub const SWITCH: Rect = Rect::new(1101.5, 724., 13., 22.); // 2026-12-03 owner: on the counter front, right under the banker's lamp (x ~1108)
pub const SDOOR: Rect = Rect::new(676., 468., 72., 337.);
/// three separate docks (owner 2026-12-03): NOTICES top left (overlays.rs NOTICES), the board under it with a clear
/// gap, THE MACHINE (dial gauges, stats.rs) on the counter front left of the X display's post - not under the X
/// display itself, where the owner's sticker is
pub const TBOARD: Rect = Rect::new(651., 566., 124., 218.);
/// THE MACHINE + notices are painted on the light inner wall of the back room (x 842 cabinet edge .. 996 dark
/// screen), laid out around the window post below (see Objects::machine); drawn before the man and the post.
/// the window post in front of the inner wall (plate colours sampled 2026-12-03)
pub const POST: Rect = Rect::new(930., 470., 10., 84.);
/// where the cards start under the board's header (board CSS px)
const TB_LIST_TOP: f32 = 19.;
/// the reel: with no wheel / hover for TB_IDLE s the board turns one card every TB_DWELL s, rewinds at the end
const TB_DWELL: f32 = 4.5;
const TB_IDLE: f32 = 10.;
const TB_REEL_EASE: f32 = 3.;
pub const BOARD: Rect = Rect::new(1090., 379., 470., 32.);
pub const SIGN_LAMP: (f32, f32) = (1596., 395.);
pub const SWITCH_HIT: Rect = Rect::new(SWITCH.x - 4., SWITCH.y - 4., SWITCH.w + 8., SWITCH.h + 8.);
pub const SIGN_HIT: Rect = Rect::new(SIGN_LAMP.0 - 12., SIGN_LAMP.1 - 12., 100., 24.);
const TB_BIG: f32 = 2.1;
const TB_DEPTH: f32 = 0.;              // owner 2026-12-03: nothing drifts with the mouse any more
/// task board scrolling (2026-12-01): one wheel notch in board CSS px, the easing rate, the cards measured per frame
const TB_LINE: f32 = 26.;
const TB_EASE: f32 = 16.;
const TB_MAX: usize = 32;             // (Default for arrays stops at 32)
/// the brass tab's label: how many cards are out of sight that way (built once: no formatting per frame)
static TB_MORE: std::sync::LazyLock<Vec<SharedString>> = std::sync::LazyLock::new(|| (0..=TB_MAX).map(|n| SharedString::from(format!("{n} MORE"))).collect());

/// What the last paint of the task board measured (written in prepaint, read next frame; board CSS px): the card
/// list's and the viewport's height, each card's height, and for which rows/size those heights hold (`key`). Cards
/// out of sight are drawn as plain spacers of their measured height, so a long board costs what four cards cost.
#[derive(Default)]
pub struct TbMeas { list: Cell<f32>, view: Cell<f32>, n: Cell<usize>, key: Cell<Option<(u64, bool)>>, cards: [Cell<f32>; TB_MAX] }
/// the list's top padding and the gap under each card (board CSS px)
const TB_PT: f32 = 3.;
const TB_GAP: f32 = 5.;
impl TbMeas {
    /// (content height, viewport height)
    fn sizes(&self) -> (f32, f32) { (self.list.get(), self.view.get()) }
    /// cards mostly above / below the viewport at scroll offset `sc`
    fn hidden(&self, sc: f32) -> (usize, usize) {
        let vh = self.view.get();
        let (mut up, mut down, mut y) = (0, 0, TB_PT);
        for c in self.cards.iter().take(self.n.get()) {
            let mid = y + c.get() / 2.;
            if mid < sc { up += 1; } else if mid > sc + vh { down += 1; }
            y += c.get() + TB_GAP;
        }
        (up, down)
    }
}
/// Lettering painted on the wall (owner 2026-12-03: no boxes, as if written on the walls): dark ink, a soft shadow
/// under it and a faint highlight on its top edge from the ceiling lights, so it sits in the plaster.
pub(crate) const INK: (u8, u8, u8) = (47, 38, 26);
fn painted(txt: impl Into<SharedString>, size: Pixels, weight: FontWeight, a: f32, z: f32) -> Div {
    let txt: SharedString = txt.into();
    let layer = |dx: f32, dy: f32, col: Hsla| div().absolute().left(px(dx * z)).top(px(dy * z)).whitespace_nowrap().text_color(col).child(txt.clone());
    div().relative().font_family(SIGN).font_weight(weight).text_size(size).line_height(relative(1.)).whitespace_nowrap()
        .child(div().invisible().child(txt.clone()))                                      // takes the space
        .child(layer(0.25, 0.9, c(0, 0, 0, 0.32 * a)))                                    // shadow under the paint
        .child(layer(-0.2, -0.45, c(255, 246, 220, 0.22 * a)))                            // lit top edge
        .child(layer(0., 0., c(INK.0, INK.1, INK.2, 0.88 * a)))
}
const FADE: f32 = 0.25;                     // card open/close transition (office.html .25s)

/// How the painting maps onto the window: screen = o + plate * s (same numbers main.rs computes; h = window height).
#[derive(Clone, Copy, Debug)]
pub struct View { pub ox: f32, pub oy: f32, pub s: f32, pub w: f32, pub h: f32 }
impl View {
    fn x(&self, x: f32) -> f32 { self.ox + x * self.s }
    fn y(&self, y: f32) -> f32 { self.oy + y * self.s }
    fn pt(&self, x: f32, y: f32) -> Point<Pixels> { point(px(self.x(x)), px(self.y(y))) }
    fn rect(&self, x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> { Bounds { origin: self.pt(x, y), size: size(px(w * self.s), px(h * self.s)) } }
    fn circle(&self, x: f32, y: f32, r: f32) -> Bounds<Pixels> { self.rect(x - r, y - r, 2. * r, 2. * r) }
    /// window px -> plate coords
    pub fn to_plate(&self, sx: f32, sy: f32) -> (f32, f32) { ((sx - self.ox) / self.s, (sy - self.oy) / self.s) }
}

/// One dwarf as the door sees him (dwarfs.js N4Dwarfs.D: x and mode). `passing` = mode is toDoor, enter, exit or
/// inBack (office.html drawDoor: mode && mode !== 'out' && mode !== 'seat' && mode !== 'inWalk').
#[derive(Clone, Copy, Debug, Default)]
pub struct DoorWalker { pub x: f32, pub passing: bool }

/// What a click or hover landed on (plate-space hit test, see [`Objects::hit`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit { Radio, Bell, Sign, Board, TaskBoard, Switch }

fn c(r: u8, g: u8, b: u8, a: f32) -> Hsla { rgba(((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | ((a.clamp(0., 1.) * 255.) as u32)).into() }
fn hex(v: u32, a: f32) -> Hsla { c((v >> 16) as u8, (v >> 8) as u8, v as u8, a) }
const SERIF: &str = "Liberation Serif";     // the web says Georgia; Chrome draws it as Liberation Serif here (same as overlays.rs)
const SIGN: &str = "Oswald";

// ---------- Media Island (office.html ISLAND = http://127.0.0.1:18746; N4_ISLAND_URL overrides) ----------
#[derive(Clone, Debug, PartialEq)]
pub struct Media { pub title: String, pub artist: String, pub status: String, pub position: f64, pub length: f64, pub volume: i64 }
impl Media {
    pub fn playing(&self) -> bool { self.status == "Playing" }
    /// office.html `live`: the island answers and has something loaded
    pub fn live(&self) -> bool { self.title != "Not Playing" }
}
pub fn parse_media(v: &Value) -> Option<Media> {
    let o = v.as_object()?;
    let f = |k: &str| o.get(k).and_then(|v| v.as_f64()).filter(|x| x.is_finite()).unwrap_or(0.);
    let s = |k: &str| o.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    Some(Media { title: s("title"), artist: s("artist"), status: s("status"), position: f("position"), length: f("length"), volume: f("volume").round() as i64 })
}
fn island() -> (String, String) {
    let u = std::env::var("N4_ISLAND_URL").unwrap_or_else(|_| "http://127.0.0.1:18746".into());
    let u = u.strip_prefix("http://").unwrap_or(&u).trim_end_matches('/').to_string();
    match u.find('/') { Some(i) => (u[..i].to_string(), u[i..].to_string()), None => (u, String::new()) }
}
/// plain blocking HTTP/1.0 GET; Some(body) on 2xx. Background executor only.
fn http_get(path_q: &str, timeout: Duration) -> Option<String> {
    let (host, base) = island();
    let addr = host.to_socket_addrs().ok()?.next()?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(800)).ok()?;
    s.set_read_timeout(Some(timeout)).ok()?;
    s.set_write_timeout(Some(timeout)).ok()?;
    write!(s, "GET {base}{path_q} HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\n\r\n").ok()?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).ok()?;
    let txt = String::from_utf8_lossy(&buf);
    let (head, body) = txt.split_once("\r\n\r\n")?;
    let code: u16 = head.split_whitespace().nth(1)?.parse().ok()?;
    (200..300).contains(&code).then(|| body.to_string())
}
/// GET /state → Some(media) or None (unreachable / not JSON = unavailable, never faked)
pub fn fetch_media() -> Option<Media> { parse_media(&serde_json::from_str(&http_get("/state", Duration::from_secs(2))?).ok()?) }
#[derive(Clone, Debug, PartialEq)]
pub enum MediaCmd { PlayPause, Previous, Next, Seek(f64), Volume(i64) }
impl MediaCmd {
    fn query(&self) -> String {
        match self {
            MediaCmd::PlayPause => "/action?cmd=play-pause".into(),
            MediaCmd::Previous => "/action?cmd=previous".into(),
            MediaCmd::Next => "/action?cmd=next".into(),
            MediaCmd::Seek(s) => format!("/action?cmd=seek&value={s:.1}"),
            MediaCmd::Volume(v) => format!("/action?cmd=volume&value={}", v.clamp(&0, &100)),
        }
    }
}
fn mmss(x: f64) -> String {
    let x = x.max(0.).floor() as i64;
    let (h, m, s) = (x / 3600, (x / 60) % 60, x % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

// ---------- JarvDot ack (office.html localStorage n4.jarvdot.ack) ----------
fn ack_path() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state"));
    base.join("n4-office/jarvdot-ack")
}
fn read_ack() -> String { std::fs::read_to_string(ack_path()).map(|s| s.trim().to_string()).unwrap_or_default() }
fn write_ack(t: &str) {
    let p = ack_path();
    if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, t).is_ok() { let _ = std::fs::rename(&tmp, &p); }
}

// ---------- what the scene says, digested once per read ----------
fn ago(o: &Value) -> String {
    match o.get("freshness_s").and_then(|v| v.as_f64()) {
        None => "unknown age".into(),
        Some(f) if f < 90. => format!("{} s ago", f.round() as i64),
        Some(f) if f < 5400. => format!("{} min ago", (f / 60.).round() as i64),
        Some(f) => format!("{} h ago", (f / 3600.).round() as i64),
    }
}
fn st<'a>(v: &'a Value, k: &str) -> &'a str { v.get(k).and_then(|v| v.as_str()).unwrap_or("") }
fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] { v.get(k).and_then(|v| v.as_array()).map(|a| a.as_slice()).unwrap_or(&[]) }

#[derive(Clone, Debug, PartialEq)]
pub struct TbRow { pub who: SharedString, pub st: SharedString, pub word: SharedString, pub nm: SharedString, pub nd: SharedString }
#[derive(Clone, Debug, PartialEq)]
pub struct AskItem { pub head: SharedString, pub needs: SharedString, pub since: SharedString }
#[derive(Clone, Debug, PartialEq)]
pub struct Ask { pub title: SharedString, pub items: Vec<AskItem>, pub foot: SharedString }
#[derive(Clone, Debug, PartialEq)]
pub struct JMsg { pub head: SharedString, pub summary: SharedString }

/// renderTaskBoard() rows: GingerJarv's open sessions (with the bell's needs), Jarv, BlueJarv; blocked first.
pub fn task_rows(o: &Value) -> Vec<TbRow> {
    let word = |s: &str| -> SharedString { match s { "working" => "working", "blocked" => "needs you", "idle" => "idle", "done" => "done",
        "absent" => "away", "unknown" => "?", other => return other.to_string().into() }.into() };
    let mut rows = Vec::new();
    let pend = o.get("fabric.bell.ask").map(|b| arr(b, "pending")).unwrap_or(&[]);
    if let Some(g) = o.get("fabric.gnome.gingerjarv") {
        for s in arr(g, "sessions") {
            let (state, name) = (st(s, "state"), st(s, "name"));
            if state == "done" { continue; }                         // the board shows what is still open
            let nd = pend.iter().find(|p| st(p, "name") == name).map(|p| st(p, "needs")).unwrap_or("");
            rows.push(TbRow { who: "GingerJarv".into(), st: state.to_string().into(), word: word(state), nm: name.to_string().into(), nd: nd.to_string().into() });
        }
    }
    if let Some(j) = o.get("fabric.gnome.jarv") && st(j, "state") != "absent" {
        let s = st(j, "state");
        rows.push(TbRow { who: "Jarv".into(), st: s.to_string().into(), word: word(s),
            nm: if s == "working" { "a Codex task" } else { "Codex open, nothing running" }.into(), nd: "".into() });
    }
    if let Some(b) = o.get("fabric.gnome.bluejarv") && st(b, "state") != "absent" {
        let s = st(b, "state");
        let n = b.get("processes").and_then(|v| v.as_i64()).unwrap_or(0);
        rows.push(TbRow { who: "BlueJarv".into(), st: s.to_string().into(), word: word(s),
            nm: format!("{n} agy session{}", if n == 1 { "" } else { "s" }).into(), nd: "".into() });
    }
    // JS indexOf: states outside the list sort first (-1); the sort is stable
    let key = |s: &str| ["blocked", "working", "idle", "unknown"].iter().position(|x| *x == s).map(|i| i as i32).unwrap_or(-1);
    rows.sort_by_key(|r| key(&r.st));
    rows
}

/// renderAsk(): None = no reading
pub fn ask_card(bl: &Value) -> Ask {
    let pend = arr(bl, "pending");
    let n = pend.len();
    Ask {
        title: if n > 0 { format!("{n} open {}", if n > 1 { "asks" } else { "ask" }) } else { "Nothing waiting".into() }.into(),
        items: pend.iter().map(|a| AskItem {
            head: format!("{} · {}", st(a, "who"), st(a, "name")).into(),
            needs: st(a, "needs").to_string().into(),
            since: format!("since {}", st(a, "since").replacen('T', " ", 1)).into(),
        }).collect(),
        foot: format!("source: {} · observed {} · {}. Answer in the session itself; the bell approves nothing.", st(bl, "source"), ago(bl), st(bl, "evidence")).into(),
    }
}

/// drawBoard(): the 26-character row (uppercase, outside the flap alphabet -> space)
pub fn flap_text(bd: Option<&Value>) -> (String, bool) {
    let r = bd.and_then(|b| arr(b, "rows").first());
    let txt = match r {
        Some(r) => {
            let local = r.get("local").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string())
                .unwrap_or_else(|| st(r, "at").chars().skip(11).take(8).collect());
            format!("{} {} {}{}", local.chars().take(5).collect::<String>(), st(r, "operation"), st(r, "phase"),
                match r.get("ok") { Some(Value::Bool(false)) => " FAILED", Some(v) if v.as_bool() == Some(true) => " OK", _ => "" })
        }
        None => "NO READING".into(),
    };
    let up: String = txt.to_uppercase().chars().map(|ch| if FLAPCH.contains(&ch) { ch } else { ' ' }).collect();
    let row: String = up.chars().chain(std::iter::repeat(' ')).take(26).collect();
    (row, matches!(r.and_then(|r| r.get("ok")), Some(Value::Bool(false))))
}
const FLAPCH: [char; 42] = [' ', 'A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M', 'N', 'O', 'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W', 'X', 'Y', 'Z',
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', ':', '·', '-', '_', '.'];
const FLAPSTR: [&str; 42] = [" ", "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z",
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", ":", "·", "-", "_", "."];

fn lamp_of(state: &str) -> ((u8, u8, u8), SharedString) {
    let col = match state { "healthy" => (190, 220, 160), "degraded" => (235, 170, 70), "unavailable" => (200, 70, 50), "maintenance" => (140, 160, 190), _ => (90, 90, 80) };
    let txt: SharedString = match state { "healthy" => "FABRIC OK".into(), "degraded" => "DEGRADED".into(), "unavailable" => "DOWN".into(),
        "maintenance" => "MAINT.".into(), "unknown" => "NO READING".into(), other => other.to_uppercase().into() };
    (col, txt)
}

/// Fade for a card: 0..1 over FADE seconds in and out.
#[derive(Clone, Copy, Default)]
struct Fade { open: bool, at: Option<Instant> }
impl Fade {
    fn set(&mut self, open: bool) { if open != self.open { self.open = open; self.at = Some(Instant::now()); } }
    fn alpha(&self) -> f32 {
        let e = self.at.map(|a| a.elapsed().as_secs_f32() / FADE).unwrap_or(1.).min(1.);
        if self.open { e } else { 1. - e }
    }
}

pub struct Objects {
    // scene, digested
    fresh: bool,
    rows: Vec<TbRow>,
    ask: Option<Ask>,
    bell_on: bool,
    jarv: Option<Vec<JMsg>>,
    jd_first: Option<String>,
    ack: String,
    sign_state: String,
    tip_sign: SharedString,
    tip_board: SharedString,
    tip_bell: SharedString,
    tip_switch: SharedString,
    switch_clicks: u32,                   // clicks on the light switch not yet taken by the integrator
    dim: (Hsla, f32, f32, f32),           // the room's darkness over radio, bell, task board (lights.rs dim_at)
    // fascia
    flap: [u8; 26],
    flap_want: String,
    flap_failed: bool,
    flap_t0: f32,
    flap_dirty: bool,
    // media
    media: Option<Media>,
    media_at: Instant,
    media_err: u32,
    marquee: SharedString,                // "TITLE   ·   " (one copy)
    marquee2: SharedString,               // two copies
    title: SharedString,
    artist: SharedString,
    len_txt: SharedString,
    vol_drag: Option<i64>,
    // ui
    radio_card: Fade,
    ask_card: Fade,
    tb_big: bool,
    tb_scroll: f32,                       // task board: scroll offset now / wanted (board CSS px), eased
    tb_scroll_t: f32,
    tb_meas: Rc<TbMeas>,
    tb_gen: u64,                          // bumped when the rows change (the measured card heights no longer hold)
    tb_manual_t: f32,                     // when the wheel / a tab last moved the board (the reel waits TB_IDLE after)
    tb_auto_t: f32,                       // when the reel last turned
    tb_auto: bool,                        // the current scroll target came from the reel (slow ease)
    stats: crate::stats::Stats,
    door: f32,
    par: (f32, f32),
    par_t: (f32, f32),
    mouse: Option<(f32, f32)>,
    hover: Option<(Hit, Instant)>,
    t: f32,
}

impl Default for Objects { fn default() -> Self { Self::new() } }

impl Objects {
    pub fn new() -> Self {
        let mut o = Self {
            fresh: false, rows: Vec::new(), ask: None, bell_on: false, jarv: None, jd_first: None, ack: read_ack(),
            sign_state: "unknown".into(), tip_sign: "".into(), tip_board: "".into(), tip_bell: "".into(),
            tip_switch: "".into(), switch_clicks: 0, dim: (gpui::transparent_black(), 0., 0., 0.),
            flap: [0; 26], flap_want: String::new(), flap_failed: false, flap_t0: 0., flap_dirty: false,
            media: None, media_at: Instant::now(), media_err: 0, marquee: "".into(), marquee2: "".into(),
            title: "Off the air".into(), artist: "connecting…".into(), len_txt: "0:00".into(), vol_drag: None,
            radio_card: Fade::default(), ask_card: Fade::default(), tb_big: false, tb_scroll: 0., tb_scroll_t: 0., tb_meas: Rc::new(TbMeas::default()), tb_gen: 0, tb_manual_t: -1e9, tb_auto_t: 0., tb_auto: false, stats: crate::stats::Stats::start(), door: 0., par: (0., 0.), par_t: (0., 0.),
            mouse: None, hover: None, t: 0.,
        };
        o.set_scene(None);
        o
    }

    /// Spawn the Media Island poller (GET /state every 2 s on the background executor), like office.html pollMedia.
    /// `sel` finds this Objects inside the view that owns it, e.g. `|o: &mut Office| &mut o.objects`.
    pub fn start<V: 'static>(cx: &mut Context<V>, sel: fn(&mut V) -> &mut Objects) {
        cx.spawn(async move |this, cx| {
            loop {
                let m = cx.background_executor().spawn(async move { fetch_media() }).await;
                if this.update(cx, |v, _| sel(v).set_media(m)).is_err() { break; }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        }).detach();
    }

    /// Feed a /state answer (None = unreachable). Text for the card and the dial is built here, not in paint.
    pub fn set_media(&mut self, m: Option<Media>) {
        match &m {
            Some(md) => {
                self.media_err = 0;
                if self.media.as_ref().map(|o| &o.title) != Some(&md.title) {
                    let one = format!("{}   ·   ", md.title.to_uppercase());
                    self.marquee2 = format!("{one}{one}").into(); self.marquee = one.into();
                }
                self.title = if md.title.is_empty() { "Not playing".into() } else { md.title.clone().into() };
                self.artist = md.artist.clone().into();
                self.len_txt = mmss(md.length).into();
            }
            None => {
                self.media_err += 1;
                self.title = "Off the air".into();
                self.artist = if self.media_err > 0 { format!("media service unavailable ({})", island().0).into() } else { "connecting…".into() };
            }
        }
        self.media = m; self.media_at = Instant::now();
    }
    fn mpos(&self) -> f64 {
        let Some(m) = &self.media else { return 0. };
        (m.position + if m.playing() { self.media_at.elapsed().as_secs_f64() } else { 0. }).min(m.length.max(0.))
    }

    /// Feed scene.json's `objects` when it is fresh (≤ 15 s, office.html rule), None when stale/missing — call it on
    /// every scene timer tick so staleness shows within one tick.
    pub fn set_scene(&mut self, objects: Option<&Value>) {
        self.fresh = objects.is_some();
        let so = |id: &str| objects.and_then(|o| o.get(id));
        let rows = objects.map(task_rows).unwrap_or_default();
        if rows != self.rows { self.rows = rows; self.tb_gen += 1; }
        let bl = so("fabric.bell.ask");
        self.ask = bl.map(ask_card);
        self.bell_on = bl.map(|b| !arr(b, "pending").is_empty()).unwrap_or(false);
        self.tip_bell = match bl { None => "Bell: no reading".into(), Some(b) => match arr(b, "pending").len() {
            0 => "Nothing waiting on you".into(), n => format!("{n} waiting on you — click to read").into() } };
        let jd = so("jarvdot.radio");
        self.jarv = jd.map(|j| arr(j, "messages").iter().take(3).map(|m| JMsg {
            head: format!("{} · {}", st(m, "t"), st(m, "app")).into(), summary: st(m, "summary").to_string().into() }).collect());
        self.jd_first = jd.and_then(|j| arr(j, "messages").first()).map(|m| st(m, "t").to_string());
        let sg = so("fabric.sign.status");
        self.sign_state = sg.map(|s| st(s, "state").to_string()).unwrap_or_else(|| "unknown".into());
        self.tip_sign = match sg {
            None => "Fabric: no reading (scene feed stale or offline)".into(),
            Some(s) => {
                let rs: Vec<&str> = arr(s, "reasons").iter().filter_map(|r| r.as_str()).collect();
                format!("Fabric: {}{}\nsource: {}\nobserved {} · {}", st(s, "state"), if rs.is_empty() { String::new() } else { format!(" — {}", rs.join("; ")) },
                    st(s, "source"), ago(s), st(s, "evidence")).into()
            }
        };
        let bd = so("fabric.board.receipts");
        self.tip_board = match bd.filter(|b| !arr(b, "rows").is_empty()) {
            None => "Operations board: no reading".into(),
            Some(b) => {
                let mut t = String::from("Last operations on msi (realmdoor receipts):");
                for r in arr(b, "rows") {
                    let at: String = st(r, "at").chars().skip(11).take(8).collect();
                    let local = r.get("local").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or(&at);
                    let ok = match r.get("ok") { Some(Value::Bool(false)) => " FAILED", Some(Value::Bool(true)) => " ok", _ => "" };
                    t += &format!("\n#{} {} {} {}{}", r.get("seq").map(|v| v.to_string()).unwrap_or_default(), local, st(r, "operation"), st(r, "phase"), ok);
                }
                t += &format!("\nobserved {} · OBSERVED", ago(b));
                t.into()
            }
        };
        let (want, failed) = flap_text(bd);
        if want != self.flap_want { self.flap_want = want; self.flap_dirty = true; }
        self.flap_failed = failed;
    }

    fn jd_unread(&self) -> bool { self.jd_first.as_ref().is_some_and(|t| *t > self.ack) }

    /// Per frame: dt seconds since the last frame, t = seconds since start (same clock the integrator animates with),
    /// walkers = the three dwarfs (for the door).
    pub fn tick(&mut self, dt: f32, t: f32, walkers: &[DoorWalker]) {
        let dt = dt.clamp(0., 0.25);
        self.t = t;
        if self.flap_dirty {
            self.flap_dirty = false; self.flap_t0 = t;
            for (i, ch) in self.flap_want.chars().take(26).enumerate() { self.flap[i] = FLAPCH.iter().position(|c| *c == ch).unwrap_or(0) as u8; }
        }
        let mid = SDOOR.x + SDOOR.w / 2.;
        let near = walkers.iter().any(|d| d.passing && (d.x - mid).abs() < 46.);
        self.door += ((near as u8 as f32) - self.door) * (dt * 4.).min(1.);
        // parallax: the web eases 12 % per 20 fps frame
        let k = 1. - 0.88f32.powf(dt * 20.);
        self.par.0 += (self.par_t.0 - self.par.0) * k; self.par.1 += (self.par_t.1 - self.par.1) * k;
        // the task board's scroll: keep the wanted offset inside what the last paint measured, then ease to it
        self.stats.tick(dt);
        // the reel: turn one card at a time while nobody is looking at / scrolling the board
        let busy = self.tb_big || matches!(self.hover, Some((Hit::TaskBoard, _))) || t - self.tb_manual_t < TB_IDLE;
        let mx = self.tb_max();
        if busy || mx < 0.5 { self.tb_auto_t = t; }
        else if t - self.tb_auto_t > TB_DWELL {
            self.tb_auto_t = t;
            let mut next = None;
            let mut y = 0.;
            for c in self.tb_meas.cards.iter().take(self.tb_meas.n.get()) {
                if y > self.tb_scroll_t + 1. { next = Some(y); break; }
                y += c.get() + TB_GAP;
            }
            self.tb_scroll_t = match next { Some(y) if self.tb_scroll_t < mx - 0.5 => y.min(mx), _ => 0. };
            self.tb_auto = true;
        }
        self.tb_scroll_t = self.tb_scroll_t.clamp(0., mx);
        let e = 1. - (-dt * if self.tb_auto { TB_REEL_EASE } else { TB_EASE }).exp();
        self.tb_scroll += (self.tb_scroll_t - self.tb_scroll) * e;
        if (self.tb_scroll_t - self.tb_scroll).abs() < 0.05 { self.tb_scroll = self.tb_scroll_t; }
    }
    /// how far the task board can scroll (CSS px), from the last paint
    fn tb_max(&self) -> f32 { let (c, v) = self.tb_meas.sizes(); (c - v).max(0.) }
    /// the wheel over the task board: `d` CSS px down (negative = up)
    pub fn tb_wheel(&mut self, d: f32) { self.tb_auto = false; self.tb_manual_t = self.t; self.tb_scroll_t = (self.tb_scroll_t + d).clamp(0., self.tb_max()); }
    /// test hook / log: (offset now, max, cards above, cards below)
    pub fn tb_state(&self) -> (f32, f32, usize, usize) { let (u, d) = self.tb_meas.hidden(self.tb_scroll); (self.tb_scroll, self.tb_max(), u, d) }
    /// lights.rs: the switch tooltip for the current mode, and the darkness over the code-drawn props
    pub fn set_lights(&mut self, tip: SharedString, floor: Hsla, k_radio: f32, k_bell: f32, k_board: f32) {
        self.tip_switch = tip; self.dim = (floor, k_radio, k_bell, k_board);
    }
    pub fn set_dims(&mut self, floor: Hsla, k_radio: f32, k_bell: f32, k_board: f32) { self.dim = (floor, k_radio, k_bell, k_board); }
    /// clicks on the light switch since the last call
    pub fn take_switch_clicks(&mut self) -> u32 { std::mem::take(&mut self.switch_clicks) }
    pub fn hovering_switch(&self) -> bool { matches!(self.hover, Some((Hit::Switch, _))) }
    /// Mouse parallax (office.html parX/parY, -1..1, eased); panes use it with depth 5 (wall) / 3 (X), the board 4.
    pub fn parallax(&self) -> (f32, f32) { self.par }
    pub fn door_open(&self) -> f32 { self.door }
    pub fn task_board_big(&self) -> bool { self.tb_big }
    pub fn radio_open(&self) -> bool { self.radio_card.open }
    pub fn ask_open(&self) -> bool { self.ask_card.open }

    /// Esc: closes the radio card and the ASK card (office.html; the task board stays). true if something closed.
    pub fn escape(&mut self) -> bool {
        let any = self.radio_card.open || self.ask_card.open;
        self.radio_card.set(false); self.ask_card.set(false);
        any
    }
    /// A click that hit none of the objects: close everything (office.html window click listeners).
    pub fn click_outside(&mut self) {
        self.radio_card.set(false); self.ask_card.set(false); self.tb_big = false; self.vol_drag = None;
    }
    fn tb_rect(&self, v: &View) -> (f32, f32, f32, f32) {
        let k = if self.tb_big { TB_BIG } else { 1. };
        let (dx, dy) = if self.tb_big { (0., 0.) } else { (self.par.0 * TB_DEPTH, self.par.1 * TB_DEPTH * 0.7) };
        let (l, t, w, h) = (v.x(TBOARD.x) + dx, v.y(TBOARD.y) + dy, TBOARD.w * v.s * k, TBOARD.h * if self.tb_big { 1.5 } else { 1. } * v.s * k);
        if !self.tb_big { return (l, t, w, h); }
        // enlarged: kept on screen (it used to run off the bottom), the cards scroll inside it
        let h = h.min(v.h - 16.);
        (l, t.min(v.h - 8. - h).max(8.), w, h)
    }
    /// Plate-space hit test at window px (sx, sy): what a click there would open. The task board wins (it is on top).
    pub fn hit(&self, v: View, sx: f32, sy: f32) -> Option<Hit> {
        let (l, t, w, h) = self.tb_rect(&v);
        if sx >= l && sx < l + w && sy >= t && sy < t + h { return Some(Hit::TaskBoard); }
        let (x, y) = v.to_plate(sx, sy);
        if RADIO.contains(x, y) { Some(Hit::Radio) } else if BELL.contains(x, y) { Some(Hit::Bell) }
        else if SWITCH_HIT.contains(x, y) { Some(Hit::Switch) }
        else if SIGN_HIT.contains(x, y) { Some(Hit::Sign) } else if BOARD.contains(x, y) { Some(Hit::Board) } else { None }
    }
    /// Apply a click on `h` (what the web's hit elements do). Returns the ack to persist, if any.
    /// Opening one card closes the other (the web leaves both open when you click from one object to the other).
    pub fn click(&mut self, h: Hit) -> Option<String> {
        match h {
            Hit::Radio => {
                let open = !self.radio_card.open;
                self.radio_card.set(open); if open { self.ask_card.set(false); }
                self.tb_big = false;
                let ack = self.jd_first.clone().filter(|t| *t != self.ack);
                if let Some(t) = &ack { self.ack = t.clone(); }
                ack
            }
            Hit::Bell => { let open = !self.ask_card.open; self.ask_card.set(open); if open { self.radio_card.set(false); } self.tb_big = false; None }
            Hit::TaskBoard => { self.tb_big = !self.tb_big; None }
            Hit::Sign | Hit::Board => { self.click_outside(); None }      // tooltip-only objects (cursor: help)
            Hit::Switch => { self.switch_clicks += 1; None }
        }
    }
    fn hover_tip(&self, h: Hit) -> Option<SharedString> {
        match h {
            Hit::Radio => Some("Radio — now playing".into()),
            Hit::Bell => Some(self.tip_bell.clone()),
            Hit::Sign => Some(self.tip_sign.clone()),
            Hit::Board => Some(self.tip_board.clone()),
            Hit::Switch => Some(self.tip_switch.clone()),
            Hit::TaskBoard => None,
        }
    }

    // ================= painting =================

    /// The fascia's split-flap board and Fabric lamp, as office.html drawBoard/drawSignLamp draw them.
    /// Replaces main.rs's board + lamp block (see the differences in the integration notes).
    pub fn fascia(&self, v: View) -> impl IntoElement {
        let (t, t0, flap, failed) = (self.t, self.flap_t0, self.flap, self.flap_failed);
        let (col, label) = lamp_of(&self.sign_state);
        let st = self.sign_state.clone();
        canvas(|_, _, _| (), move |_, _, window, cx| {
            let Rect { x, y, w, h } = BOARD;
            let cw = w / 26.;
            window.paint_quad(fill(v.rect(x - 4., y - 3., w + 8., h + 6.), hex(0x0f1311, 1.)));
            window.paint_quad(fill(v.rect(x - 4., y - 3., w + 8., 1.2), c(224, 220, 196, 0.06)));
            let fnt = font(SIGN);
            let fs = h * 0.62;
            let col_t = if failed { hex(0xe0957a, 1.) } else { hex(0xe0dcc4, 1.) };
            for i in 0..26 {
                let cx0 = x + i as f32 * cw;
                let done = t - t0 > 0.25 + i as f32 * 0.035;
                let idx = if done { flap[i] as usize } else { ((((t - t0) * 30.).floor() as usize) + i * 7) % FLAPCH.len() };
                window.paint_quad(fill(v.rect(cx0 + 1., y, cw - 2., h), hex(0x1c211e, 1.)));
                window.paint_quad(fill(v.rect(cx0 + 1., y + h / 2. - 0.6, cw - 2., 1.2), c(0, 0, 0, 0.55)));
                text_center(window, cx, &v, FLAPSTR[idx], fnt.clone(), FontWeight::MEDIUM, fs, col_t, cx0 + cw / 2., y + h / 2. + 1.);
            }
            // the lamp
            let (lx, ly) = SIGN_LAMP;
            let pulse = if st == "degraded" || st == "unavailable" { 0.75 + 0.25 * (t * 2.2).sin() } else { 1. };
            glow(window, &v, lx, ly, 1., 22., col, 0.45 * pulse);
            window.paint_quad(fill(v.circle(lx, ly, 7.5), hex(0x121a16, 1.)).corner_radii(px(7.5 * v.s)));
            window.paint_quad(fill(v.circle(lx, ly, 5.2), c(col.0, col.1, col.2, if st == "unknown" { 0.5 } else { 0.95 * pulse })).corner_radii(px(5.2 * v.s)));
            window.paint_quad(fill(v.circle(lx - 1.6, ly - 1.8, 1.6), c(255, 255, 240, 0.35)).corner_radii(px(1.6 * v.s)));
            text_left(window, cx, &v, label.clone(), font(SIGN), FontWeight::MEDIUM, 12., c(224, 220, 196, 0.72), lx + 13., ly + 1.);
        }).absolute().size_full()
    }

    /// The radio (with the JarvDot pilot), the bell and the street door, painted like office.html's fg canvas.
    /// Add after the dwarfs and before the vignette (the web draws them on the top canvas, over the dwarfs).
    pub fn props(&self, v: View) -> impl IntoElement {
        let t = self.t;
        let on = self.media.as_ref().is_some_and(|m| m.playing());
        let live = self.media.as_ref().is_some_and(|m| m.live());
        let off = self.media.is_none() && self.media_err > 0;
        let k = self.media.as_ref().filter(|m| m.length > 0.).map(|m| (self.mpos() / m.length) as f32).unwrap_or(0.).clamp(0., 1.);
        let (m1, m2) = (self.marquee.clone(), self.marquee2.clone());
        let (bell_on, pilot, door) = (self.bell_on, self.jd_unread(), self.door);
        let (floor, k_radio, k_bell, _) = self.dim;
        canvas(|_, _, _| (), move |_, _, window, cx| {
            // ---- radio ----
            let Rect { x, y, w, h } = RADIO;
            if on { glow(window, &v, x + w * 0.7, y + 14., 4., 90., (255, 190, 110), 0.16); }
            ellipse(window, &v, x + w / 2., y + h + 1., w * 0.56, 4., c(30, 18, 8, 0.35));
            window.paint_quad(fill(v.rect(x, y, w, h), linear_gradient(180., linear_color_stop(hex(0x6b4528, 1.), 0.), linear_color_stop(hex(0x3e2614, 1.), 1.)))
                .corner_radii(Corners { top_left: px(14. * v.s), top_right: px(14. * v.s), bottom_right: px(3. * v.s), bottom_left: px(3. * v.s) }));
            window.paint_quad(fill(v.rect(x + 2., y + 1.5, w - 4., 3.), c(255, 235, 190, 0.16))
                .corner_radii(Corners { top_left: px(12. * v.s), top_right: px(12. * v.s), bottom_right: px(0.), bottom_left: px(0.) }));
            let (gx, gy, gw, gh) = (x + 7., y + 9., 36., h - 15.);
            window.paint_quad(fill(v.rect(gx, gy, gw, gh), hex(0xc9b88e, 1.)).corner_radii(px(4. * v.s)));
            for i in 1..6 { window.paint_quad(fill(v.rect(gx + i as f32 * gw / 6. - 0.6, gy + 1., 1.2, gh - 2.), c(70, 45, 25, 0.55))); }
            let (dx, dy, dw, dh) = (x + 48., y + 10., w - 55., 16.);
            let g = if on { 0.95 } else if live { 0.45 } else { 0.18 };
            window.paint_quad(fill(v.rect(dx - 1., dy - 1., dw + 2., dh + 2.), hex(0x1d140c, 1.)).corner_radii(px(3. * v.s)));
            window.paint_quad(fill(v.rect(dx, dy, dw, dh), linear_gradient(180., linear_color_stop(c(255, (200. + 30. * g) as u8, 120, g), 0.),
                linear_color_stop(c(220, 140, 60, g), 1.))).corner_radii(px(2. * v.s)));
            window.with_content_mask(Some(gpui::ContentMask { bounds: v.rect(dx + 1., dy, dw - 2., dh) }), |window| {
                for i in 0..=8 {
                    let th = if i % 2 == 1 { 3. } else { 5. };
                    window.paint_quad(fill(v.rect(dx + 2. + i as f32 * (dw - 4.) / 8., dy + dh - th, 0.8, th), c(60, 30, 10, 0.55)));
                }
                if off { text_top(window, cx, &v, "OFF".into(), FontWeight::SEMIBOLD, 8., c(200, 160, 110, 0.55), dx + dw / 2. - 7., dy + 4.); }
                if live && !m1.is_empty() {                          // the title creeping across the dial
                    let tw = shaped_width(window, &v, m1.clone(), FontWeight::SEMIBOLD, 8.);
                    let off_x = if on && tw > 0. { (t * 9.) % tw } else { 0. };
                    text_top(window, cx, &v, m2.clone(), FontWeight::SEMIBOLD, 8., c(55, 25, 8, 0.85), dx + 2. - off_x, dy + 2.);
                }
                window.paint_quad(fill(v.rect(dx + 1. + k * (dw - 3.), dy, 1.3, dh), hex(0x8e1f12, 1.)));      // needle = progress
            });
            if on { glow(window, &v, dx + dw / 2., dy + dh / 2., 2., 34., (255, 200, 120), 0.22); }
            for kx in [dx + 6., dx + dw - 6.] {
                let ky = y + h - 9.;
                window.paint_quad(fill(v.circle(kx, ky, 4.2), hex(0x2a1a0e, 1.)).corner_radii(px(4.2 * v.s)));
                window.paint_quad(fill(v.circle(kx - 1., ky - 1.2, 1.4), c(255, 235, 190, 0.25)).corner_radii(px(1.4 * v.s)));
            }
            for i in 0..5 {
                let fi = i as f32;
                let lv = if on { 0.5 + 0.5 * (t * (5. + fi * 1.7) + fi * 2.1).sin() * (t * 2.3 + fi).sin() } else { 0.05 };
                let hh = 5. * lv.max(0.15);
                window.paint_quad(fill(v.rect(dx + 14. + fi * ((dw - 28.) / 5.), y + h - 6. - hh, 2.2, hh),
                    c(255, (180 + i * 10) as u8, 100, if on { 0.35 + 0.5 * lv } else { 0.15 })));
            }
            // the room's darkness over the radio's body (its glows above stay: they are light)
            if k_radio > 0.01 {
                window.paint_quad(fill(v.rect(x, y, w, h), Hsla { a: k_radio, ..floor })
                    .corner_radii(Corners { top_left: px(14. * v.s), top_right: px(14. * v.s), bottom_right: px(3. * v.s), bottom_left: px(3. * v.s) }));
            }
            // ---- JarvDot pilot lamp: something new from Jarv since the last look ----
            if pilot {
                let (px_, py_) = (RADIO.x + RADIO.w - 6., RADIO.y + 6.);
                window.paint_quad(fill(v.circle(px_, py_, 2.3), c(230, 70, 40, 0.7 + 0.3 * (t * 2.).sin())).corner_radii(px(2.3 * v.s)));
                glow(window, &v, px_, py_, 1., 10., (230, 70, 40), 0.35);
            }
            // ---- bell ----
            let Rect { x, y, w, h } = BELL;
            let bx = x + w / 2.;
            if bell_on { glow(window, &v, bx, y + 4., 2., 34., (240, 170, 70), 0.32 + 0.1 * (t * 1.5).sin()); }
            ellipse(window, &v, bx, y + h + 0.5, 12., 2.4, c(30, 18, 8, 0.35));
            window.paint_quad(fill(v.rect(x + 2., y + h - 4., w - 4., 4.), hex(0x3a2a1a, 1.)));
            let mut dome = PathBuilder::fill();
            let (dcx, dcy) = (bx, y + h - 4.);
            dome.move_to(v.pt(dcx - 10., dcy));
            for i in 1..=24 { let a = std::f32::consts::PI * (1. + i as f32 / 24.); dome.line_to(v.pt(dcx + 10. * a.cos(), dcy + 10. * a.sin())); }
            dome.close();
            // three-stop brass (#e6c77a, #a98a3e, #6e5726) along (x, y+6) -> (x+w, y+h): two stops through the middle colour's line
            if let Ok(p) = dome.build() { window.paint_path(p, linear_gradient(122., linear_color_stop(hex(0xe6c77a, 1.), 0.15), linear_color_stop(hex(0x7a6230, 1.), 0.85))); }
            window.paint_quad(fill(v.rect(bx - 1.2, y + 2., 2.4, 4.), hex(0x5c4820, 1.)));
            window.paint_quad(fill(v.circle(bx, y + 2., 2.2), hex(0x5c4820, 1.)).corner_radii(px(2.2 * v.s)));
            if k_bell > 0.01 {                                     // the room's darkness over dome and base
                let mut d2 = PathBuilder::fill();
                d2.move_to(v.pt(dcx - 10., dcy));
                for i in 1..=24 { let a = std::f32::consts::PI * (1. + i as f32 / 24.); d2.line_to(v.pt(dcx + 10. * a.cos(), dcy + 10. * a.sin())); }
                d2.close();
                if let Ok(p) = d2.build() { window.paint_path(p, Hsla { a: k_bell, ..floor }); }
                window.paint_quad(fill(v.rect(x + 2., y + h - 4., w - 4., 4.), Hsla { a: k_bell, ..floor }));
                window.paint_quad(fill(v.rect(bx - 2.2, y - 0.2, 4.4, 6.), Hsla { a: k_bell, ..floor }).corner_radii(px(2. * v.s)));
            }
            window.paint_quad(fill(v.circle(x + w - 1., y + h - 2., 2.), if bell_on { c(255, 190, 90, 0.95) } else { c(110, 90, 60, 0.6) }).corner_radii(px(2. * v.s)));
            // ---- the street door: invisible when closed; doorway + leaf swinging inward while a dwarf passes ----
            if door >= 0.02 {
                let Rect { x, y, w, h } = SDOOR;
                window.paint_quad(fill(v.rect(x, y + 40., w, h - 48.), c(36, 30, 22, 0.6 * door)));
                let lw = w * (1. - 0.8 * door);
                // strokeRect(x+2, y+42, lw-4, h-52) at lineWidth 3: a 3-wide border centred on that path
                window.paint_quad(quad(v.rect(x + 0.5, y + 40.5, lw - 1., h - 49.), px(0.), gpui::transparent_black(), px(3. * v.s), c(32, 37, 31, 0.8 * door), BorderStyle::Solid));
                window.paint_quad(fill(v.rect(x + lw - 12., y + h * 0.55, 3., 28.), c(179, 146, 82, 0.8 * door)));
            }
        }).absolute().size_full()
    }

    /// Middle layer: the mouse tracker (parallax, hover, click-outside), the hit areas, and the task board at its
    /// normal size. Add after the vignette and before a grown pane (office.html: hits z3, #taskBoard z2 over the canvases).
    pub fn layer_mid<V: 'static>(&self, mut root: Div, v: View, cx: &mut Context<V>, sel: fn(&mut V) -> &mut Objects) -> Div {
        // full-window tracker: never stops propagation, so the panes and the office still get every event
        root = root.child(div().absolute().left_0().top_0().size_full()
            .on_mouse_move(cx.listener(move |o: &mut V, ev: &MouseMoveEvent, _, _| {
                let me = sel(o);
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                me.mouse = Some((x, y));
                me.par_t = (-((x / v.w) - 0.5) * 2., -((y / v.h) - 0.5) * 2.);
                let h = me.hit(v, x, y);
                if me.hover.map(|(k, _)| Some(k)) != Some(h) { me.hover = h.map(|k| (k, Instant::now())); }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |o: &mut V, _: &MouseDownEvent, _, _| sel(o).click_outside())));
        let hit = |r: Rect, h: Hit, pointer: bool| {
            let d = div().absolute().left(px(v.x(r.x))).top(px(v.y(r.y))).w(px(r.w * v.s)).h(px(r.h * v.s));
            let d = if pointer { d.cursor_pointer() } else { d };
            d.on_mouse_down(MouseButton::Left, cx.listener(move |o: &mut V, _: &MouseDownEvent, _, cx| {
                if let Some(t) = sel(o).click(h) { cx.background_executor().spawn(async move { write_ack(&t) }).detach(); }
                sel(o).hover = None;
                cx.stop_propagation();
            }))
        };
        root = root.child(hit(RADIO, Hit::Radio, true)).child(hit(BELL, Hit::Bell, true)).child(hit(SIGN_HIT, Hit::Sign, false)).child(hit(BOARD, Hit::Board, false))
            .child(hit(SWITCH_HIT, Hit::Switch, true));
        if !self.tb_big && !crate::skip("board") {
            root = root.child(self.task_board(v, cx, sel));
            // the board stands in the room: the same darkness over it (no handlers: clicks pass to the board)

        }
        root
    }

    /// Top layer: the radio card, the ASK card, the enlarged task board, the hover tooltip. Add last.
    pub fn layer_top<V: 'static>(&self, mut root: Div, v: View, cx: &mut Context<V>, sel: fn(&mut V) -> &mut Objects) -> Div {
        if self.tb_big { root = root.child(self.task_board(v, cx, sel)); }
        let a = self.radio_card.alpha();
        if a > 0. { root = root.child(self.radio_card_el(v, a, cx, sel)); }
        let a = self.ask_card.alpha();
        if a > 0. { root = root.child(self.ask_card_el(v, a, cx, sel)); }
        if let (Some((h, at)), Some((mx, my))) = (self.hover, self.mouse)
            && at.elapsed() > Duration::from_millis(600) && !self.radio_card.open && !self.ask_card.open
            && let Some(tip) = self.hover_tip(h) {
            let mut col = div().flex().flex_col();
            for line in tip.split('\n') { col = col.child(div().whitespace_nowrap().child(SharedString::from(line.to_string()))); }
            let left = (mx + 14.).min(v.w - 420.).max(4.);
            root = root.child(div().absolute().left(px(left)).top(px(my + 20.)).px(px(9.)).py(px(5.)).rounded(px(4.)).bg(hex(0xefe8cf, 1.))
                .text_color(hex(0x2b261c, 1.)).text_size(px(12.)).line_height(relative(1.3)).font_family(SERIF)
                .shadow(vec![BoxShadow { color: c(0, 0, 0, 0.45), offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.), inset: false }])
                .child(col));
        }
        root
    }

    /// THE MACHINE on the inner wall, plus the window post painted back in front of it. Call before the man.
    /// what THE MACHINE shows this frame, quantised (whole percents, the room's darkness in 1/100s): its cached view
    /// (MachineView) only lays out and paints again when this changes, not 70 times a second
    pub fn machine_snap(&self, v: View, notices: &[(SharedString, bool)]) -> MachineSnap {
        MachineSnap { v: [v.ox, v.oy, v.s, v.w, v.h], vals: self.stats.values().map(|x| if x < 0. { -1 } else { (x * 100.).round() as i32 }),
                      labels: self.stats.labels(), notices: notices.to_vec(), dark: (self.dim.3 * 100.).round() as i32 }
    }
    /// the window post painted back in front of THE MACHINE (lib.rs draws the cached MachineView first)
    pub fn paint_post(&self, root: Div, v: View, post_dim: Option<Hsla>) -> Div {
        let q = |x: f32, w: f32, col: Hsla| div().absolute().left(px(v.x(x))).top(px(v.y(POST.y))).w(px(w * v.s)).h(px(POST.h * v.s)).bg(col);
        let mut root = root.child(q(POST.x, 8., c(39, 48, 41, 1.))).child(q(POST.x + 8., 2., c(58, 62, 50, 1.)));
        if let Some(d) = post_dim { root = root.child(q(POST.x, POST.w, d)); }
        root
    }
}

/// THE MACHINE's inputs, quantised (see Objects::machine_snap)
#[derive(Clone, PartialEq)]
pub struct MachineSnap { v: [f32; 5], vals: [i32; 4], labels: [&'static str; 4], notices: Vec<(SharedString, bool)>, dark: i32 }

/// THE MACHINE as its own cached view: ~60 painted-lettering layers and four dial canvases, drawn again only when a
/// number, a notice, the light or the window changes (measured 2026-12-03: ~2.3 of msi's 12 % CPU went here)
#[derive(Default)]
pub struct MachineView { pub snap: Option<MachineSnap> }
impl Render for MachineView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.snap { Some(s) => machine_div(s), None => div() }
    }
}

/// THE MACHINE painted on the inner wall around the window post (owner 2026-12-03): the post (x 930-940) stands
/// in front of the wall, so the lettering is laid out around it like real signage seen through a window frame -
/// "THE | MACHINE", CPU RAM | SWAP GPU, the notices bottom left (the man's head is bottom right). Plate units.
fn machine_div(snap: &MachineSnap) -> Div {
    let [ox, oy, s, w, h] = snap.v;
    let v = &View { ox, oy, s, w, h };
    let notices = &snap.notices;
    {
        let s = v.s;
        let at = |x: f32, y: f32| div().absolute().left(px(v.x(x))).top(px(v.y(y)));
        let ink = |a: f32| c(INK.0, INK.1, INK.2, a);
        let (vals, labels) = (snap.vals.map(|x| if x < 0 { -1. } else { x as f32 / 100. }), snap.labels);
        let glow = ((snap.dark as f32 / 100. - 0.3) / 0.5).clamp(0., 1.);
        let mut root = div().absolute().left_0().top_0().size_full().opacity(1. - 0.45 * snap.dark as f32 / 100.)
            .child(at(POST.x - 4. - 60., 486.).w(px(60. * s)).flex().justify_end().child(painted("THE", px(14. * s), FontWeight::SEMIBOLD, 1., s)))
            .child(at(POST.x + POST.w + 4., 486.).child(painted("MACHINE", px(14. * s), FontWeight::SEMIBOLD, 1., s)));
        // dial cells: two left of the post, two right of it (the right pair ends at the dark screen, x 996)
        const CELL: f32 = 27.;
        let xs = [POST.x - 2. * CELL - 2., POST.x - CELL - 1., POST.x + POST.w + 1., POST.x + POST.w + CELL + 2.];
        for (i, val) in vals.iter().copied().enumerate() {
            let level = if val < 0. { hex(0x9a9a92, 1.) } else if val < 0.6 { hex(0x5f9d5a, 1.) } else if val < 0.85 { hex(0xc9a648, 1.) } else { hex(0xc0442c, 1.) };
            let txt: SharedString = if val < 0. { "—".into() } else { format!("{:.0}%", (val * 100.).round()).into() };
            let gauge = canvas(|_, _, _| (), move |b, _, window, _| {
                let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
                let (bw, bh) = (f32::from(b.size.width), f32::from(b.size.height));
                let (cxp, cyp) = (x0 + bw / 2., y0 + bh - 1. * s);
                let r = (bw / 2.).min(bh - 1.5 * s) - 1.2 * s;
                let arc = |a0: f32, a1: f32, wdt: f32, col: Hsla, window: &mut Window| {
                    let n = 16;
                    let mut p = PathBuilder::stroke(px(wdt));
                    for k in 0..=n {
                        let a = a0 + (a1 - a0) * k as f32 / n as f32;
                        let q = point(px(cxp + r * a.cos()), px(cyp - r * a.sin()));
                        if k == 0 { p.move_to(q) } else { p.line_to(q) }
                    }
                    if let Ok(p) = p.build() { window.paint_path(p, col); }
                };
                let pi = std::f32::consts::PI;
                arc(pi, 0., 2.2 * s, c(INK.0, INK.1, INK.2, 0.28), window);
                let f = val.clamp(0., 1.);
                if val >= 0. && f > 0.005 { arc(pi, pi - f * pi, 2.2 * s, level, window); }
                if val >= 0. {
                    let a = pi - f * pi;
                    let mut p = PathBuilder::stroke(px(1. * s));
                    p.move_to(point(px(cxp), px(cyp)));
                    p.line_to(point(px(cxp + (r - 0.8 * s) * a.cos()), px(cyp - (r - 0.8 * s) * a.sin())));
                    if let Ok(p) = p.build() { window.paint_path(p, hex(0x2b2218, 0.9)); }
                }
                window.paint_quad(fill(Bounds { origin: point(px(cxp - 1.2 * s), px(cyp - 1.2 * s)), size: size(px(2.4 * s), px(2.4 * s)) }, hex(0x2b2218, 1.)).corner_radii(px(1.2 * s)));
            }).w(px(22. * s)).h(px(13. * s));
            root = root.child(at(xs[i], 507.).w(px(CELL * s)).flex().flex_col().items_center()
                .child(gauge)
                .child(div().mt(px(1.5 * s)).relative().child(painted(txt.clone(), px(12. * s), FontWeight::SEMIBOLD, 1., s))
                    // lights off: the numbers glow faintly, like luminous paint on a gauge (owner's QA 2026-12-03)
                    .when(glow > 0.02, |d| d.child(div().absolute().left_0().top_0().font_family(SIGN).font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(12. * s)).line_height(relative(1.)).whitespace_nowrap().text_color(c(176, 236, 190, 0.75 * glow)).child(txt))))
                .child(div().mt(px(1.5 * s)).child(painted(labels[i], px(7. * s), FontWeight::MEDIUM, 0.75, s))));
        }
        // the notices: plain text with a lamp each (lit = notified in the last 10 min), left of the post
        let mut list = at(850., 556.).w(px((POST.x - 854.) * s)).flex().flex_col().gap(px(3. * s));
        if notices.is_empty() { list = list.child(painted("NOTICES  ○ none", px(8. * s), FontWeight::MEDIUM, 0.75, s)); }
        for (app, on) in notices.iter().take(3) {
            let lamp = if *on { hex(0xf0c060, 1.) } else { ink(0.35) };
            list = list.child(div().flex().items_center().gap(px(4. * s))
                .child(div().w(px(4.5 * s)).h(px(4.5 * s)).rounded_full().bg(lamp)
                    .when(*on, |d| d.shadow(vec![BoxShadow { color: hex(0xf0c060, 0.8), offset: point(px(0.), px(0.)), blur_radius: px(3. * s), spread_radius: px(0.), inset: false }])))
                .child(painted(app.clone(), px(8. * s), FontWeight::MEDIUM, 1., s))
                .child(painted(if *on { "yes" } else { "no" }, px(8. * s), FontWeight::MEDIUM, if *on { 1. } else { 0.6 }, s)));
        }
        root.child(list)
    }

}

impl Objects {
    fn task_board<V: 'static>(&self, v: View, cx: &mut Context<V>, sel: fn(&mut V) -> &mut Objects) -> Div {
        let big = self.tb_big;
        let (l, t, w, h) = self.tb_rect(&v);
        let z = v.s * if big { TB_BIG } else { 1. };          // CSS px inside the board -> window px
        let zp = |x: f32| px(x * z);
        let pin_col = |s: &str| match s { "blocked" => hex(0xc0442c, 1.), "working" => hex(0x5f9d5a, 1.), "idle" => hex(0xc9a648, 1.), _ => hex(0x9a9a92, 1.) };
        let st_col = |s: &str| match s { "blocked" => hex(0xa3361f, 1.), "working" => hex(0x3f7a3a, 1.), _ => hex(0x6b5a40, 1.) };
        let src = |txt: SharedString| div().w_full().text_center().text_size(zp(9.)).line_height(relative(1.2)).font_family(SERIF)
            .text_color(c(241, 223, 181, 0.75)).child(txt);                  // centred and wrapped (the footer is wider than the board)
        let h4 = |dy: f32, col: Hsla| div().absolute().left_0().top(zp(dy)).w_full().flex().justify_center().text_size(zp(10.)).line_height(relative(1.))
            .font_family(SIGN).font_weight(FontWeight::SEMIBOLD).text_color(col).child("ON THE BOARD");
        // on the wall (not enlarged): no cork, no frame - the heading is painted on the door, the cards are pinned to it
        let wall = !big;
        let dark = self.dim.3;                                     // the room's darkness here (lights.rs): paint and paper dim with it
        let src = move |txt: SharedString| if wall { div().w_full().flex().justify_center().child(painted(txt, zp(9.), FontWeight::MEDIUM, 0.8, z)) } else { src(txt) };
        let meas = self.tb_meas.clone();
        // the cards: every open row (up to TB_MAX), in a list that slides under the header; the wheel moves it.
        // Heights measured last frame hold while the rows and the size are the same: then only the cards in or near
        // the viewport are built, the rest are spacers. Otherwise everything is built once and measured.
        let (sc, key) = (self.tb_scroll, Some((self.tb_gen, big)));
        let valid = meas.key.get() == key;
        meas.key.set(key);
        let (vlo, vhi) = (sc - 40., sc + meas.view.get() + 40.);
        let mut y = TB_PT;
        let mut list = div().absolute().left_0().top(px(-sc * z)).w_full().flex().flex_col().pt(zp(TB_PT));
        let mut n_cards = 0;
        if !self.fresh {
            list = list.child(div().mt(zp(27.)).child(src("no reading".into())));          // stale scene: unknown, not "nothing open"
        } else if self.rows.is_empty() {
            list = list.child(div().mt(zp(27.)).child(src("nothing open".into())));
        } else {
            for (i, r) in self.rows.iter().take(TB_MAX).enumerate() {
                let hc = meas.cards[i].get();
                let (y0, y1) = (y, y + hc); y = y1 + TB_GAP; n_cards += 1;
                if valid && (y1 < vlo || y0 > vhi) { list = list.child(div().flex_none().h(zp(hc)).mb(zp(TB_GAP))); continue; }
                let m = meas.clone();
                let mut card = div().relative().w_full().mb(zp(TB_GAP)).pt(zp(4.)).pr(zp(5.)).pb(zp(3.)).pl(zp(7.)).bg(hex(0xefe4c8, 1.))
                    .shadow(vec![BoxShadow { color: c(0, 0, 0, 0.35), offset: point(px(0.), zp(1.)), blur_radius: zp(2.), spread_radius: px(0.), inset: false }])
                    .child(canvas(move |b, _, _| m.cards[i].set(f32::from(b.size.height) / z), |_, _, _, _| ()).absolute().size_full())
                    .child(div().absolute().top(zp(-3.)).left(relative(0.5)).w(zp(6.)).h(zp(6.)).rounded_full().bg(pin_col(&r.st))
                        .shadow(vec![BoxShadow { color: c(0, 0, 0, 0.5), offset: point(px(0.), zp(1.)), blur_radius: zp(1.), spread_radius: px(0.), inset: false }]))
                    .child(div().h(zp(11. * 1.25)).flex().justify_between().items_center().font_family(SIGN).font_weight(FontWeight::SEMIBOLD).text_size(zp(8.)).line_height(relative(1.))
                        .child(div().text_color(hex(0x6b5a40, 1.)).child(SharedString::from(r.who.to_uppercase())))
                        .child(div().text_color(st_col(&r.st)).child(r.word.clone())))
                    .child(div().mt(zp(2.)).text_size(zp(11.)).line_height(relative(1.25)).font_family(SERIF).text_color(hex(0x2b2218, 1.)).line_clamp(2).text_ellipsis().child(r.nm.clone()));
                if big && !r.nd.is_empty() {
                    card = card.child(div().mt(zp(3.)).text_size(zp(10.)).line_height(relative(1.25)).font_family(SERIF).text_color(hex(0x5a2a1c, 1.)).child(r.nd.clone()));
                }
                list = list.child(card);
            }
            if self.rows.len() > TB_MAX { list = list.child(src(format!("+{} more", self.rows.len() - TB_MAX).into())); }
        }
        meas.n.set(n_cards);
        if big { list = list.child(div().pb(zp(4.)).child(src("from the live scene".into())).child(src("read only".into()))); }
        let m = meas.clone();
        list = list.child(canvas(move |b, _, _| m.list.set(f32::from(b.size.height) / z), |_, _, _, _| ()).absolute().size_full());
        // out of sight: a soft fade of the cork at that edge + a little brass tab with how many cards are there
        let mx = self.tb_max();
        let (n_up, n_down) = meas.hidden(sc);
        let cork = hex(0x8a6a45, 1.);
        let fade = |down: bool| {
            let (a0, a1) = if down { (Hsla { a: 0., ..cork }, Hsla { a: 0.96, ..cork }) } else { (Hsla { a: 0.96, ..cork }, Hsla { a: 0., ..cork }) };
            let d = div().absolute().left_0().w_full().h(zp(16.)).bg(linear_gradient(180., linear_color_stop(a0, 0.), linear_color_stop(a1, 1.)));
            if down { d.bottom_0() } else { d.top_0() }
        };
        let m = meas.clone();
        let mut view = div().absolute().left(zp(7.)).top(zp(TB_LIST_TOP)).w(px(w - 20. * z)).bottom(zp(9.)).overflow_hidden()
            .child(list)
            .child(canvas(move |b, _, _| m.view.set(f32::from(b.size.height) / z), |_, _, _, _| ()).absolute().size_full());
        if !wall && sc > 0.5 { view = view.child(fade(false)); }
        if !wall && sc < mx - 0.5 { view = view.child(fade(true)); }
        let tab = |down: bool, n: usize| {
            let (tw, th) = (44. * z, 10. * z);
            let label = TB_MORE[n.min(TB_MAX)].clone();
            let d = div().absolute().left(px((w - tw) / 2.)).w(px(tw)).h(px(th)).rounded(zp(2.)).cursor_pointer()
                .bg(linear_gradient(180., linear_color_stop(hex(0xd9b866, 1.), 0.), linear_color_stop(hex(0x8f6d2c, 1.), 1.)))
                .border(px((0.6 * z).max(1.))).border_color(hex(0x4a3418, 1.))
                .shadow(vec![BoxShadow { color: c(0, 0, 0, 0.45), offset: point(px(0.), zp(1.)), blur_radius: zp(1.5), spread_radius: px(0.), inset: false }])
                .flex().items_center().justify_center().gap(zp(2.))
                // the chevron, pressed into the brass
                .child(canvas(|_, _, _| (), move |b, _, window, _| {
                    let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
                    let (bw, bh) = (f32::from(b.size.width), f32::from(b.size.height));
                    let mut p = PathBuilder::fill();
                    let (t, bt) = if down { (y0 + bh * 0.2, y0 + bh * 0.8) } else { (y0 + bh * 0.8, y0 + bh * 0.2) };
                    p.move_to(point(px(x0), px(t))); p.line_to(point(px(x0 + bw), px(t))); p.line_to(point(px(x0 + bw / 2.), px(bt))); p.close();
                    if let Ok(p) = p.build() { window.paint_path(p, hex(0x3b2a12, 0.9)); }
                }).w(zp(4.)).h(zp(4.)))
                .child(div().text_size(zp(6.6)).line_height(relative(1.)).font_family(SIGN).font_weight(FontWeight::SEMIBOLD).text_color(hex(0x3b2a12, 1.)).child(label))
                // a click on the tab turns one page that way (the board itself toggles its size)
                .on_mouse_down(MouseButton::Left, cx.listener(move |o: &mut V, _: &MouseDownEvent, _, cx| {
                    let me = sel(o); let (_, vh) = me.tb_meas.sizes();
                    me.tb_wheel(if down { vh * 0.8 } else { -vh * 0.8 }); me.hover = None; cx.stop_propagation();
                }));
            if down { d.bottom(zp(0.)) } else { d.top(zp(TB_LIST_TOP + 0.5)) }      // up: on the faded top of the list, under the header
        };
        let mut board = div().absolute().left(px(l)).top(px(t)).w(px(w)).h(px(h)).overflow_hidden().cursor_pointer().occlude();
        if wall {
            board = board.opacity(1. - 0.55 * dark)
                .child(div().absolute().left(zp(7.)).top(zp(6.)).w(px(w - 14. * z)).flex().justify_center().child(painted("ON THE BOARD", zp(11.), FontWeight::SEMIBOLD, 1., z)))
                .child(view);
            if sc > 0.5 && n_up > 0 { board = board.child(tab(false, n_up)); }
            if sc < mx - 0.5 && n_down > 0 { board = board.child(tab(true, n_down)); }
        } else { board = board
            .bg(cork).border(zp(3.)).border_color(hex(0x3b2a1a, 1.)).rounded(zp(2.))
            .shadow(vec![
                BoxShadow { color: c(0, 0, 0, 0.35), offset: point(px(0.), zp(6.)), blur_radius: zp(14.), spread_radius: px(0.), inset: false },
                BoxShadow { color: c(40, 25, 10, 0.45), offset: point(px(0.), px(0.)), blur_radius: zp(18.), spread_radius: px(0.), inset: true },
            ])
            // radial-gradient(circle at 30% 20%, rgba(255,230,180,.14), transparent 60%)
            .child(canvas(|_, _, _| (), move |b, _, window, _| {
                let (bx, by) = (f32::from(b.origin.x), f32::from(b.origin.y));
                let (bw, bh) = (f32::from(b.size.width), f32::from(b.size.height));
                let r1 = 0.6 * ((bw * bw + bh * bh) / 2.).sqrt();     // CSS circle, farthest-corner reference ≈ diagonal/√2
                let id = View { ox: bx, oy: by, s: 1., w: bw, h: bh };
                glow(window, &id, bw * 0.3, bh * 0.2, 0., r1, (255, 230, 180), 0.14);
            }).absolute().size_full())
            .child(div().absolute().left(zp(7.)).top(zp(7.)).w(px(w - 20. * z)).h(zp(10.)).child(h4(1., c(0, 0, 0, 0.4))).child(h4(0., hex(0xf1dfb5, 1.))))
            .child(view);
        if sc > 0.5 && n_up > 0 { board = board.child(tab(false, n_up)); }
        if sc < mx - 0.5 && n_down > 0 { board = board.child(tab(true, n_down)); }
        }
        board
            // the wheel over the board scrolls its cards (no focus taken: a wallpaper never grabs the keyboard)
            .on_scroll(cx.listener(move |o: &mut V, ev: &ScrollEvent, _, cx| {
                let d = match ev.delta { ScrollDelta::Pixels(p) => f32::from(p.y) / z, ScrollDelta::Lines(l) => l.y * TB_LINE };
                sel(o).tb_wheel(-d); cx.stop_propagation();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |o: &mut V, _: &MouseDownEvent, _, cx| {
                let me = sel(o); me.click(Hit::TaskBoard); me.hover = None; cx.stop_propagation();
            }))
    }

    fn radio_card_el<V: 'static>(&self, v: View, a: f32, cx: &mut Context<V>, sel: fn(&mut V) -> &mut Objects) -> Div {
        let (left, top) = (v.x(RADIO.x + RADIO.w) - 300., v.y(RADIO.y) - 210. + 8. * (1. - a));
        let (il, iw) = (left + 14., 300.);                    // inner box (CSS width 300 + padding 14): the bar spans it
        let on_media = self.media.is_some();
        let playing = self.media.as_ref().is_some_and(|m| m.playing());
        let (pos, len) = (self.mpos(), self.media.as_ref().map(|m| m.length).unwrap_or(0.));
        let frac = if len > 0. { (pos / len) as f32 } else { 0. }.clamp(0., 1.);
        let vol = self.vol_drag.or(self.media.as_ref().map(|m| m.volume)).unwrap_or(0);
        let k = |s: &str| div().font_family(SIGN).font_weight(FontWeight::MEDIUM).text_size(px(10.)).line_height(relative(1.)).text_color(hex(0x7a6748, 1.)).child(SharedString::from(s.to_string()));
        let dim = |d: Div| if on_media { d } else { d.opacity(0.35) };
        let act = move |cmd: MediaCmd| move |o: &mut V, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<V>| {
            if sel(o).media.is_some() { run_cmd(cmd.clone(), cx, sel); }
            cx.stop_propagation();
        };
        let button = |icon: Icon, big: bool, cmd: MediaCmd| {
            let d = if big { 42. } else { 34. };
            let fg = if big { hex(0xefe8cf, 1.) } else { hex(0x3a2f20, 1.) };
            let mut b = div().w(px(d)).h(px(d)).rounded_full().cursor_pointer()
                .child(canvas(|_, _, _| (), move |bb, _, window, _| paint_icon(window, bb, icon, fg)).size_full());
            if big { b = b.bg(hex(0x5a3a22, 1.)); } else { b = b.hover(|s| s.bg(hex(0xe0d6b6, 1.))); }
            if on_media { b = b.on_mouse_down(MouseButton::Left, cx.listener(act(cmd))); }
            b
        };
        // the volume range: fixed label/number widths so the track's x-range is known for clicks
        let (vl, vr) = (il + 22. + 8., il + iw - 26. - 8.);
        let vol_of = move |x: f32| (((x - vl) / (vr - vl)).clamp(0., 1.) * 100.).round() as i64;
        let mut slider = div().relative().flex_1().h(px(16.)).cursor_pointer()
            .child(div().absolute().left_0().right_0().top(px(6.)).h(px(4.)).rounded(px(2.)).bg(hex(0xd8cfb0, 1.)))
            .child(div().absolute().left_0().top(px(6.)).h(px(4.)).w(relative(vol as f32 / 100.)).rounded(px(2.)).bg(hex(0x8a5a2b, 1.)))
            .child(div().absolute().left(px((vr - vl) * vol as f32 / 100. - 7.)).top(px(1.)).w(px(14.)).h(px(14.)).rounded_full().bg(hex(0x8a5a2b, 1.)));
        if on_media {
            slider = slider
                .on_mouse_down(MouseButton::Left, cx.listener(move |o: &mut V, ev: &MouseDownEvent, _, cx| { sel(o).vol_drag = Some(vol_of(f32::from(ev.position.x))); cx.stop_propagation(); }))
                .on_mouse_move(cx.listener(move |o: &mut V, ev: &MouseMoveEvent, _, _| {
                    let me = sel(o);
                    if me.vol_drag.is_some() && ev.pressed_button == Some(MouseButton::Left) { me.vol_drag = Some(vol_of(f32::from(ev.position.x))); }
                }));
        }
        let mut bar = div().relative().h(px(6.)).mt(px(10.)).mb(px(3.)).rounded(px(3.)).bg(hex(0xd8cfb0, 1.))
            .child(div().absolute().left_0().top_0().bottom_0().w(relative(frac)).rounded(px(3.)).bg(hex(0x8a5a2b, 1.)));
        if on_media && len > 0. {
            bar = bar.cursor_pointer().on_mouse_down(MouseButton::Left, cx.listener(move |_: &mut V, ev: &MouseDownEvent, _, cx| {
                let f = ((f32::from(ev.position.x) - il) / iw).clamp(0., 1.) as f64;
                run_cmd(MediaCmd::Seek(f * len), cx, sel); cx.stop_propagation();
            }));
        }
        let mut jb = div().mt(px(10.)).pt(px(8.)).border_t_1().border_color(c(43, 38, 28, 0.18)).flex().flex_col();
        match &self.jarv {
            None => { jb = jb.child(k("JARVDOT")).child(div().my(px(5.)).text_size(px(12.5)).child("No reading.")); }
            Some(ms) => {
                jb = jb.child(div().font_family(SIGN).font_weight(FontWeight::SEMIBOLD).text_size(px(10.)).line_height(relative(1.)).text_color(hex(0x7a6748, 1.)).child("JARVDOT · FROM JARV"));
                if ms.is_empty() { jb = jb.child(div().my(px(5.)).text_size(px(12.5)).child("Nothing heard.")); }
                for m in ms {
                    jb = jb.child(div().my(px(5.)).text_size(px(12.5)).flex().flex_col()
                        .child(div().text_size(px(11.)).text_color(hex(0x7a6748, 1.)).child(m.head.clone()))
                        .child(div().child(m.summary.clone())));
                }
                jb = jb.child(div().mt(px(8.)).text_size(px(11.)).text_color(hex(0x8a7a5a, 1.)).child("proxy: phone notifications (Oppo) · not the inbox itself"));
            }
        }
        let card = div().absolute().left(px(left)).top(px(top)).w(px(328.)).pt(px(12.)).px(px(14.)).pb(px(12.)).rounded(px(10.)).bg(hex(0xefe8cf, 1.))
            .text_color(hex(0x2b261c, 1.)).font_family(SERIF).text_size(px(13.)).line_height(relative(1.3)).opacity(a).occlude()
            .shadow(vec![
                BoxShadow { color: c(0, 0, 0, 0.55), offset: point(px(0.), px(18.)), blur_radius: px(50.), spread_radius: px(0.), inset: false },
                BoxShadow { color: c(43, 38, 28, 0.35), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: false },
            ])
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, cx.listener(move |o: &mut V, _: &MouseUpEvent, _, cx| { if let Some(v) = sel(o).vol_drag.take() { run_cmd(MediaCmd::Volume(v), cx, sel); } }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(move |o: &mut V, _: &MouseUpEvent, _, cx| { if let Some(v) = sel(o).vol_drag.take() { run_cmd(MediaCmd::Volume(v), cx, sel); } }))
            .child(k("ON THE RADIO"))
            .child(div().mt(px(4.)).mb(px(1.)).text_size(px(15.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(self.title.clone()))
            .when(!self.artist.is_empty(), |d| d.child(div().text_color(hex(0x5a5040, 1.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(self.artist.clone())))
            .child(dim(bar))
            .child(dim(div().flex().justify_between().text_size(px(11.)).line_height(relative(1.)).text_color(hex(0x7a6748, 1.))
                .child(SharedString::from(mmss(pos))).child(if on_media { self.len_txt.clone() } else { "0:00".into() })))
            .child(dim(div().flex().items_center().justify_center().gap(px(14.)).mt(px(8.)).mb(px(6.))
                .child(button(Icon::Prev, false, MediaCmd::Previous)).child(button(if playing { Icon::Pause } else { Icon::Play }, true, MediaCmd::PlayPause))
                .child(button(Icon::Next, false, MediaCmd::Next))))
            .child(dim(div().flex().items_center().gap(px(8.)).text_size(px(12.)).text_color(hex(0x7a6748, 1.))
                .child(div().w(px(22.)).child("vol")).child(slider)
                .child(div().w(px(26.)).child(if on_media { SharedString::from(vol.to_string()) } else { "".into() }))))
            .child(jb);
        card
    }

    fn ask_card_el<V: 'static>(&self, v: View, a: f32, _cx: &mut Context<V>, _sel: fn(&mut V) -> &mut Objects) -> impl IntoElement {
        let (left, top) = (v.x(BELL.x) - 60., v.y(BELL.y) - 300. + 8. * (1. - a));
        let k = |s: &'static str| div().font_family(SIGN).font_weight(FontWeight::SEMIBOLD).text_size(px(10.)).line_height(relative(1.)).text_color(hex(0x7a6748, 1.)).child(s);
        let h3 = |s: SharedString| div().mt(px(4.)).mb(px(8.)).font_family(SIGN).font_weight(FontWeight::SEMIBOLD).text_size(px(19.)).line_height(relative(1.1)).child(s);
        let pv = |s: SharedString| div().mt(px(8.)).text_size(px(11.)).text_color(hex(0x8a7a5a, 1.)).child(s);
        let mut body = div().flex().flex_col();
        match &self.ask {
            None => { body = body.child(k("SERVICE BELL")).child(h3("No reading".into())).child(div().child("The scene feed is stale or offline.")); }
            Some(ask) => {
                body = body.child(k("SERVICE BELL · WAITING ON YOU")).child(h3(ask.title.clone()));
                for it in &ask.items {
                    body = body.child(div().py(px(8.)).border_t_1().border_color(c(43, 38, 28, 0.15))
                        .child(div().font_weight(FontWeight::BOLD).child(it.head.clone()))
                        .child(div().child(it.needs.clone()))
                        .child(pv(it.since.clone())));
                }
                body = body.child(pv(ask.foot.clone()));
            }
        }
        div().id("n4-ask-card").absolute().left(px(left)).top(px(top)).w(px(412.)).max_h(px(v.h * 0.6)).overflow_y_scroll()
            .pt(px(14.)).pb(px(14.)).px(px(16.)).rounded(px(6.)).bg(hex(0xefe8cf, 1.)).opacity(a).occlude()
            .text_color(hex(0x2b261c, 1.)).font_family(SERIF).text_size(px(13.)).line_height(relative(1.35))
            .shadow(vec![
                BoxShadow { color: c(0, 0, 0, 0.55), offset: point(px(0.), px(20.)), blur_radius: px(56.), spread_radius: px(0.), inset: false },
                BoxShadow { color: c(43, 38, 28, 0.35), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: false },
            ])
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(body)
    }
}

/// One radio control: GET /action on the background executor, then re-read /state 350 ms later (office.html act()).
fn run_cmd<V: 'static>(cmd: MediaCmd, cx: &mut Context<V>, sel: fn(&mut V) -> &mut Objects) {
    let q = cmd.query();
    cx.spawn(async move |this, cx| {
        let bg = cx.background_executor().clone();
        bg.spawn(async move { http_get(&q, Duration::from_secs(4)) }).await;
        bg.timer(Duration::from_millis(350)).await;
        let m = bg.spawn(async move { fetch_media() }).await;
        let _ = this.update(cx, |v, _| sel(v).set_media(m));
    }).detach();
}

// ---------- small painters ----------
/// canvas radial gradient (inner radius r0 at alpha a0, linear to 0 at r1) as stacked circles: per-band alphas are
/// solved so the composite matches the linear falloff (14 bands; steps ≤ a0/14, invisible at these alphas)
fn glow(window: &mut Window, v: &View, x: f32, y: f32, r0: f32, r1: f32, col: (u8, u8, u8), a0: f32) {
    const N: usize = 14;
    if a0 <= 0.001 { return; }
    let mut prev = 0f32;
    for k in 0..N {
        let r = r1 - (r1 - r0) * k as f32 / N as f32;
        let target = a0 * (k as f32 + 0.5) / N as f32;
        let a = 1. - (1. - target) / (1. - prev);
        prev = target;
        window.paint_quad(fill(v.circle(x, y, r), c(col.0, col.1, col.2, a)).corner_radii(px(r * v.s)));
    }
    if r0 > 0.5 { let a = 1. - (1. - a0) / (1. - prev); window.paint_quad(fill(v.circle(x, y, r0), c(col.0, col.1, col.2, a)).corner_radii(px(r0 * v.s))); }
}
/// a flat ellipse as a stadium quad (contact shadows; rx >> ry so the difference is invisible)
fn ellipse(window: &mut Window, v: &View, x: f32, y: f32, rx: f32, ry: f32, col: Hsla) {
    window.paint_quad(fill(v.rect(x - rx, y - ry, 2. * rx, 2. * ry), col).corner_radii(px(ry * v.s)));
}
fn run(text: &str, f: gpui::Font, color: Hsla) -> [TextRun; 1] {
    [TextRun { len: text.len(), font: f, color, background_color: None, underline: None, strikethrough: None }]
}
fn sign_font(w: FontWeight) -> gpui::Font { let mut f = font(SIGN); f.weight = w; f }
fn shaped_width(window: &mut Window, v: &View, text: SharedString, w: FontWeight, size_pl: f32) -> f32 {
    let r = run(&text, sign_font(w), gpui::black());
    f32::from(window.text_system().shape_line(text, px(size_pl * v.s), &r, None).width()) / v.s
}
/// canvas fillText with textBaseline 'top' (plate coords)
fn text_top(window: &mut Window, cx: &mut App, v: &View, text: SharedString, w: FontWeight, size_pl: f32, color: Hsla, x: f32, y: f32) {
    let r = run(&text, sign_font(w), color);
    let fs = px(size_pl * v.s);
    let line = window.text_system().shape_line(text, fs, &r, None);
    let lh = fs * 1.2;
    let _ = line.paint(point(px(v.x(x)), px(v.y(y)) - (lh - fs) / 2.), lh, TextAlign::Left, None, window, cx);
}
/// canvas fillText with textBaseline 'middle', textAlign 'center'
fn text_center(window: &mut Window, cx: &mut App, v: &View, text: &'static str, mut f: gpui::Font, w: FontWeight, size_pl: f32, color: Hsla, x: f32, y: f32) {
    f.weight = w;
    let r = run(text, f, color);
    let fs = px(size_pl * v.s);
    let line = window.text_system().shape_line(SharedString::new_static(text), fs, &r, None);
    let lh = fs * 1.2;
    let _ = line.paint(point(px(v.x(x)) - line.width() / 2., px(v.y(y)) - lh / 2.), lh, TextAlign::Left, None, window, cx);
}
/// canvas fillText with textBaseline 'middle', textAlign 'start'
fn text_left(window: &mut Window, cx: &mut App, v: &View, text: SharedString, mut f: gpui::Font, w: FontWeight, size_pl: f32, color: Hsla, x: f32, y: f32) {
    f.weight = w;
    let r = run(&text, f, color);
    let fs = px(size_pl * v.s);
    let line = window.text_system().shape_line(text, fs, &r, None);
    let lh = fs * 1.2;
    let _ = line.paint(point(px(v.x(x)), px(v.y(y)) - lh / 2.), lh, TextAlign::Left, None, window, cx);
}

#[derive(Clone, Copy)]
enum Icon { Prev, Play, Pause, Next }
/// ⏮ ▶ ⏸ ⏭ drawn, not set in type (no font fallback needed)
fn paint_icon(window: &mut Window, b: Bounds<Pixels>, icon: Icon, col: Hsla) {
    let (cx, cy) = (f32::from(b.origin.x) + f32::from(b.size.width) / 2., f32::from(b.origin.y) + f32::from(b.size.height) / 2.);
    let p = |x: f32, y: f32| point(px(cx + x * 0.75), px(cy + y * 0.75));
    let tri = |window: &mut Window, pts: [(f32, f32); 3]| {
        let mut pb = PathBuilder::fill();
        pb.move_to(p(pts[0].0, pts[0].1)); pb.line_to(p(pts[1].0, pts[1].1)); pb.line_to(p(pts[2].0, pts[2].1)); pb.close();
        if let Ok(path) = pb.build() { window.paint_path(path, col); }
    };
    let bar = |window: &mut Window, x: f32, y: f32, w: f32, h: f32| window.paint_quad(fill(Bounds { origin: p(x, y), size: size(px(w * 0.75), px(h * 0.75)) }, col));
    match icon {
        Icon::Play => tri(window, [(-4., -6.5), (6.5, 0.), (-4., 6.5)]),
        Icon::Pause => { bar(window, -5., -6.5, 3.6, 13.); bar(window, 1.4, -6.5, 3.6, 13.); }
        Icon::Prev => { bar(window, -7., -5.5, 2., 11.); tri(window, [(0., -5.5), (-5., 0.), (0., 5.5)]); tri(window, [(6., -5.5), (1., 0.), (6., 5.5)]); }
        Icon::Next => { tri(window, [(-6., -5.5), (-1., 0.), (-6., 5.5)]); tri(window, [(0., -5.5), (5., 0.), (0., 5.5)]); bar(window, 5., -5.5, 2., 11.); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn board_rows_like_the_web() {
        let o = json!({
            "fabric.gnome.gingerjarv": {"state": "blocked", "sessions": [{"name": "a", "state": "working"}, {"name": "b", "state": "blocked"}, {"name": "c", "state": "done"}]},
            "fabric.bell.ask": {"pending": [{"who": "GingerJarv", "name": "b", "needs": "say yes", "since": "2026-11-30T13:44:57"}], "source": "s", "evidence": "OBSERVED", "freshness_s": 0.0},
            "fabric.gnome.jarv": {"state": "idle"},
            "fabric.gnome.bluejarv": {"state": "absent", "processes": 0}
        });
        let r = task_rows(&o);
        let v: Vec<(&str, &str, &str)> = r.iter().map(|r| (r.who.as_ref(), r.st.as_ref(), r.nm.as_ref())).collect();
        assert_eq!(v, vec![("GingerJarv", "blocked", "b"), ("GingerJarv", "working", "a"), ("Jarv", "idle", "Codex open, nothing running")]);
        assert_eq!(r[0].nd.as_ref(), "say yes");
        assert_eq!(r[0].word.as_ref(), "needs you");
        let a = ask_card(o.get("fabric.bell.ask").unwrap());
        assert_eq!(a.title.as_ref(), "1 open ask");
        assert_eq!(a.items[0].since.as_ref(), "since 2026-11-30 13:44:57");
        assert!(a.foot.contains("observed 0 s ago · OBSERVED"));
    }
    #[test]
    fn flap_row_matches_draw_board() {
        let bd = json!({"rows": [{"local": "03:16:27", "operation": "shell_exec", "phase": "result", "ok": true}]});
        assert_eq!(flap_text(Some(&bd)), (format!("{:<26}", "03:16 SHELL_EXEC RESULT OK"), false));
        let bd = json!({"rows": [{"at": "2026-12-01T00:16:27.731Z", "operation": "çek/ı", "phase": "x", "ok": false}]});
        let (t, f) = flap_text(Some(&bd));
        assert_eq!(t, format!("{:<26}", "00:16  EK I X FAILED"));    // ç → space (outside the flap alphabet), ı → I, / → space
        assert!(f);
        assert_eq!(flap_text(None).0, format!("{:<26}", "NO READING"));
    }
    #[test]
    fn media_parse_and_clock() {
        let m = parse_media(&json!({"title": "(44) Anasayfa / X", "artist": "New4 Media", "status": "Paused", "position": 170.9, "length": 170.9, "volume": 54})).unwrap();
        assert!(m.live() && !m.playing());
        assert_eq!(m.volume, 54);
        assert_eq!(mmss(3725.), "1:02:05");
        assert_eq!(mmss(65.9), "1:05");
        assert_eq!(MediaCmd::Seek(12.345).query(), "/action?cmd=seek&value=12.3");
    }
    #[test]
    fn pilot_needs_newer_message_than_ack() {
        let mut o = Objects::new();
        o.ack = "2026-11-28 04:18:55".into();
        o.set_scene(Some(&json!({"jarvdot.radio": {"messages": [{"t": "2026-11-28 04:18:55", "app": "Gmail", "summary": "x"}]}})));
        assert!(!o.jd_unread());
        o.set_scene(Some(&json!({"jarvdot.radio": {"messages": [{"t": "2026-11-29 00:00:00", "app": "Gmail", "summary": "y"}]}})));
        assert!(o.jd_unread());
        o.set_scene(None);
        assert!(!o.jd_unread());
    }
}
