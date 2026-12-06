//! Phase 4 overlays, native ports of the web wallpaper's paper things (n4-termwall office.html + dwarfs.js):
//!  1) notifications: "the door brings them to the man" (office.html drawNotify): notify.json polled every 2 s,
//!     only items newer than the first reading are shown (no replay), one at a time from a queue; light leaks
//!     from the back door (DOOR 1712,600), a lit note flies along a curve to the man's head (HEAD 986,572),
//!     then a paper speech bubble pops up-left of his head, holds 6..14 s by text length and fades.
//!  2) the quota paper (dwarfs.js #quotaPaper / fill()): click a dwarf, he lifts his board and a paper unrolls
//!     above it with his real usage (quota.json read fresh on the click), closes on a second click, a click
//!     elsewhere, Esc or after 15 s; plus the hover nameplate (name — state · seen N ago · click: usage board).
//!  3) the dwarf chat bubbles already live in dwarfs.rs: not duplicated here.
//!  4) the mini dwarfs (dwarfs.js miniAt / fillMini): hover "<label> — <Parent>'s subagent / <doing> · click: details",
//!     click -> the same paper with what it is, whose it is, what it is doing (from scene.json, no IO on the click).
//! Read-only: nothing here writes anywhere. Files are read on the background executor; the per-frame path is
//! arithmetic, Arc clones and text that the text system caches; strings are built when their data changes.
use gpui::{
    App, Bounds, BoxShadow, Context, Div, FontWeight, Hsla, ObjectFit, PathBuilder, Pixels, Point, RenderImage,
    SharedString, TextAlign, TextRun, Window, canvas, div, fill, font, img, point, prelude::*, px, rgba, size,
};
use image::Frame;
use serde_json::Value;
use std::{collections::VecDeque, path::PathBuf, sync::Arc, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

// ---- shared geometry -------------------------------------------------------------------------------------------
const VIEW: (f32, f32, f32, f32) = (598., 300., 1290., 726.);   // office.html VIEW
const SERIF: &str = "Liberation Serif";                           // what Chrome draws for Georgia, "Times New Roman" here (no Georgia installed)
const OSWALD: &str = "Oswald";

/// how the painting maps onto the window: screen = o + plate * s. `k` = CSS px of the web layer -> this window
/// (1.0 on a 1920x1080 output), for the overlays that the web sizes in CSS px rather than painting units.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub struct Geom { pub ox: f32, pub oy: f32, pub s: f32, pub w: f32, pub h: f32, pub k: f32 }
impl Geom {
    pub fn new(w: f32, h: f32) -> Self {
        let s = (w / VIEW.2).max(h / VIEW.3);
        Geom { ox: (w - VIEW.2 * s) / 2. - VIEW.0 * s, oy: (h - VIEW.3 * s) / 2. - VIEW.1 * s, s, w, h, k: s / (1920. / 1290.) }
    }
    fn sx(&self, x: f32) -> f32 { self.ox + x * self.s }
    fn sy(&self, y: f32) -> f32 { self.oy + y * self.s }
}

/// Where a dwarf stands this frame (from dwarfs.rs, see `Dwarfs::poses` in the integration notes).
/// x = plate x, lane = plate y of his feet, cs = his drawn scale (scale * inside shrink), seated = at his desk.
#[derive(Clone, Copy, Debug, Default)]
pub struct DwarfPose { pub x: f32, pub lane: f32, pub cs: f32, pub seated: bool }

/// one worker as scene.py writes it (strings built on the scene timer, never in the paint path)
#[derive(Debug, PartialEq)]
pub struct Worker {
    pub id: SharedString, pub parent: usize, pub worker: bool, pub label: SharedString, pub doing: SharedString,
    pub session: SharedString, pub phase: SharedString, pub model: SharedString, pub age_s: Option<f64>,
}
impl Worker {
    pub fn parse(v: &Value, parent: usize) -> Option<Self> {
        let s = |k: &str| -> SharedString { v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string().into() };
        let id = v.get("id")?.as_str()?;
        Some(Worker { id: id.to_string().into(), parent, worker: v.get("kind").and_then(|x| x.as_str()) == Some("worker"),
            label: s("label"), doing: s("doing"), session: s("session"), phase: s("phase"), model: s("model"),
            age_s: v.get("age_s").and_then(|x| x.as_f64()) })
    }
}

/// overlays.rs: where a mini is this frame (for the hover tip, the click and its paper)
#[derive(Clone)]
pub struct MiniPose { pub x: f32, pub lane: f32, pub cs: f32, pub dying: bool, pub w: Arc<Worker> }

/// the three dwarfs, same order as dwarfs.rs
use crate::dwarfs::{N, NAMES, QKEYS, SIDS};

fn c(r: u8, g: u8, b: u8, a: f32) -> Hsla { rgba(((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | ((a.clamp(0., 1.) * 255.) as u32)).into() }
fn unix_now() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.) }
fn data_dir() -> PathBuf {
    std::env::var("N4_DATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Projects/n4-termwall"))
}
fn read_json(name: &str) -> Option<Value> { serde_json::from_slice(&std::fs::read(data_dir().join(name)).ok()?).ok() }
fn ease(x: f32) -> f32 { let x = x.clamp(0., 1.); if x < 0.5 { 2. * x * x } else { 1. - (-2. * x + 2.).powi(2) / 2. } }

/// CSS cubic-bezier(x1, y1, x2, y2) at progress x (0..1); y may overshoot like the browser's
fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    let bx = |t: f32| 3. * (1. - t).powi(2) * t * x1 + 3. * (1. - t) * t * t * x2 + t * t * t;
    let by = |t: f32| 3. * (1. - t).powi(2) * t * y1 + 3. * (1. - t) * t * t * y2 + t * t * t;
    let (mut lo, mut hi) = (0f32, 1f32);
    for _ in 0..24 { let m = (lo + hi) / 2.; if bx(m) < x { lo = m } else { hi = m } }
    by((lo + hi) / 2.)
}
/// CSS `ease`
#[cfg(test)]
fn css_ease(x: f32) -> f32 { bezier(0.25, 0.1, 0.25, 1., x) }

/// a CSS-like transition of one number: retargeting starts from wherever it is now
#[derive(Clone, Copy)]
struct Tr { from: f32, to: f32, t0: f64, dur: f64, curve: (f32, f32, f32, f32) }
impl Tr {
    fn new(v: f32, dur: f64, curve: (f32, f32, f32, f32)) -> Self { Tr { from: v, to: v, t0: 0., dur, curve } }
    fn at(&self, t: f64) -> f32 {
        let u = (((t - self.t0) / self.dur) as f32).clamp(0., 1.);
        let (a, b, cc, d) = self.curve;
        self.from + (self.to - self.from) * bezier(a, b, cc, d, u)
    }
    fn set(&mut self, to: f32, t: f64) { if to != self.to { self.from = self.at(t); self.to = to; self.t0 = t; } }
}

/// a soft round light (canvas radialGradient from r0 to the edge, alpha 1 -> 0), baked once
fn glow(r: u8, g: u8, b: u8, r0: f32) -> Arc<RenderImage> {
    const N: u32 = 96;
    let mut im = image::RgbaImage::new(N, N);
    for (x, y, p) in im.enumerate_pixels_mut() {
        let d = (((x as f32 + 0.5) / N as f32 - 0.5).hypot((y as f32 + 0.5) / N as f32 - 0.5)) * 2.;
        let a = (1. - (d - r0) / (1. - r0)).clamp(0., 1.);
        *p = image::Rgba([b, g, r, (a * 255.).round() as u8]);       // BGRA, straight alpha (as dwarfs.rs)
    }
    Arc::new(RenderImage::new(vec![Frame::new(im)]))
}

fn left(t: f64) -> String {
    let s = (t - unix_now()).max(0.) as i64;
    let (d, h, m) = (s / 86400, (s % 86400) / 3600, (s % 3600) / 60);
    if d > 0 { format!("{d}d {h}h") } else if h > 0 { format!("{h}h {m}m") } else { format!("{m}m") }
}
fn ago(f: f64) -> String {
    if f < 90. { format!("{} s", f.round() as i64) } else if f < 5400. { format!("{} min", (f / 60.).round() as i64) } else { format!("{} h", (f / 3600.).round() as i64) }
}
fn hhmm(at: f64) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_opt(at as i64, 0).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_else(|| "—".into())
}

// ---- 1) notifications ------------------------------------------------------------------------------------------
const DOOR: (f32, f32) = (1712., 600.);
const HEAD: (f32, f32) = (958., 572.);   // typist: the man stands 28 px left of where he was painted (atlas.json dx)
const BW: f32 = 330.;
const PAD: f32 = 12.;
const RAD: f32 = 10.;
/// canvas textBaseline 'top' -> baseline offset, as a fraction of the font size (calibrated against Chrome)
const TOP_K: f32 = 0.77;

#[derive(Clone)]
struct Note { app: SharedString, summary: String, body: String }
/// how many recent notifications THE MACHINE's notices look through
const NOTICES_N: usize = 12;
struct Showing {
    n: Note, t0: f64, hold: f64,
    /// wrapped lines (painting units, measured once when it starts)
    sum: Vec<SharedString>, body: Vec<SharedString>,
}

// ---- 2) quota paper --------------------------------------------------------------------------------------------
struct Win { label: SharedString, pct: SharedString, used: Option<f32>, hot: bool, rs: SharedString }
struct Paper {
    k: SharedString, h3: SharedString, plan: SharedString, wins: Vec<Win>, foot: Option<SharedString>,
    /// a mini's paper: session / phase / model rows (dwarfs.js fillMini row()), no bars
    rows: Option<Vec<(SharedString, SharedString)>>,
    /// bars start growing 0.35 s after the fill, over 0.9 s (dwarfs.js .bar i transition)
    filled_at: f64,
}
impl Paper {
    /// content height in CSS px (every block has a fixed height, so the unroll knows where the top is)
    fn height(&self) -> f32 {
        if let Some(rows) = &self.rows {                            // .plan margin-bottom 10, rows 3+17.6+3 (margins collapse), .foot
            let r = rows.len() as f32;
            return 74. + 10. + if r > 0. { r * 17.6 + (r - 1.) * 3. + 3. + 7. } else { 0. } + 1. + 7. + 15. + 14.;
        }
        let n = self.wins.len() as f32;
        let head = 16. + 10. + 4. + 24. + 2. + 18.;                 // padding, .k, h3 (margins 4/2), .plan (measured in Chrome)
        if self.foot.is_none() { return head + 14.; }
        head + 10. + n * W_H + (n - 1.).max(0.) * 10. + 10. + 1. + 7. + 15. + 14.
    }
}
const W_H: f32 = 24. + 4. + 10. + 3. + 16.;     // row + bar margin + bar + bar margin + "N% left" line = 57 (Chrome offsetHeight)
const PAPER_W: f32 = 376.;                        // 340 content + 2 x 18 padding (dwarfs.js width is content-box)

/// i = the dwarf (or, for a mini, its parent); mini = the mini's worker id (no board goes up then)
struct Open { i: usize, seq: u64, opened: f64, ready_at: Option<f64>, mini: Option<SharedString> }

/// what a click on the wallpaper did (call `on_mouse_down` before the root's own click handling)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Click { Dwarf(usize), Mini, Closed, Miss }

pub struct Overlays {
    t0: Instant,
    // notify
    seen: Option<u64>,
    queue: VecDeque<Note>,
    cur: Option<Showing>,
    history: VecDeque<(Note, Instant)>,  // newest first, for the NOTICES dock
    door_glow: Arc<RenderImage>,
    note_glow: Arc<RenderImage>,
    // paper
    poses: [DwarfPose; N],
    open: Option<Open>,
    paper: Option<Paper>,
    seq: u64,
    paper_i: usize,   // whose paper it is (it keeps following him while it rolls back)
    sy: Tr,           // unroll (dwarfs.js transform .55s cubic-bezier(.2,.9,.25,1.15))
    op: Tr,           // opacity .25s ease
    board: [Tr; N],   // the board each dwarf lifts (0 = down, 1 = up)
    board_was: [f32; N],
    // hover nameplate
    mouse: Option<Point<Pixels>>,
    tip: Option<(usize, [SharedString; 4])>,     // dwarf, [name, " — words extra", " · seen N ago", "click: usage board"]
    tip_a: Tr,
    // the minis this frame (dwarfs.rs mini_poses) and where the open mini's paper points
    minis: Vec<MiniPose>,
    anchor: (f32, f32, f32),
}

impl Default for Overlays { fn default() -> Self { Self::new() } }

impl Overlays {
    pub fn new() -> Self {
        Overlays {
            t0: Instant::now(), seen: None, queue: VecDeque::new(), cur: None, history: VecDeque::new(),
            door_glow: glow(255, 226, 160, 4. / 120.), note_glow: glow(255, 240, 200, 1. / 26.),
            poses: [DwarfPose::default(); N], open: None, paper: None, seq: 0, paper_i: 0,
            sy: Tr::new(0., 0.55, (0.2, 0.9, 0.25, 1.15)), op: Tr::new(0., 0.25, (0.25, 0.1, 0.25, 1.)),
            board: [Tr::new(0., 0.6, (0.0, 0.0, 0.58, 1.0)); N], board_was: [0.; N],
            mouse: None, tip: None, tip_a: Tr::new(0., 0.2, (0.25, 0.1, 0.25, 1.)),
            minis: Vec::with_capacity(32), anchor: (0., 0., 0.),
        }
    }
    fn now(&self) -> f64 { self.t0.elapsed().as_secs_f64() }

    /// start the notify.json poller (every 2 s, read on the background executor). `get` reaches the overlays
    /// inside the view, e.g. `Overlays::start(cx, |o: &mut Office| &mut o.overlays)`.
    pub fn start<V: 'static>(cx: &mut Context<V>, get: fn(&mut V) -> &mut Overlays) {
        cx.spawn(async move |this, cx| {
            loop {
                let v = cx.background_executor().spawn(async move { read_json("notify.json") }).await;
                if this.update(cx, |o, _| get(o).feed_notify(v.as_ref())).is_err() { break; }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        }).detach();
    }

    /// one notify.json reading (office.html pollNotify): the first one only sets the baseline, later ones queue
    /// what is newer. A failed read changes nothing.
    pub fn feed_notify(&mut self, v: Option<&Value>) {
        let Some(items) = v.and_then(|v| v.get("items")).and_then(|v| v.as_array()) else { return };
        let id = |i: &Value| i.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
        let max = items.iter().map(id).max().unwrap_or(0);
        let Some(seen) = self.seen else { self.seen = Some(max); return };   // don't replay what came before
        for i in items.iter().filter(|i| id(i) > seen) {
            let s = |k: &str| i.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
            self.queue.push_back(Note { app: s("app").into(), summary: s("summary"), body: s("body") });
        }
        self.seen = Some(seen.max(max));
    }

    /// the dwarf holding his board up (dwarfs.js state 'board'): he stops, faces you, and no chat starts
    pub fn held(&self) -> Option<usize> { self.open.as_ref().filter(|o| o.mini.is_none()).map(|o| o.i) }
    /// some paper is open (a dwarf's or a mini's)
    pub fn is_open(&self) -> bool { self.open.is_some() }
    /// this frame's minis (call with the dwarfs' poses). The open mini's paper closes when its mini starts to go.
    pub fn set_minis(&mut self, f: impl FnOnce(&mut Vec<MiniPose>)) {
        f(&mut self.minis);
        if let Some(id) = self.open.as_ref().and_then(|o| o.mini.clone()) {
            match self.minis.iter().find(|m| m.w.id == id && !m.dying) {
                Some(m) => self.anchor = (m.x, m.lane, m.cs),
                None => self.close(),
            }
        }
    }
    /// dwarfs.js miniAt(): the mini under the pointer (its box, 4 px slack), dying ones don't count
    fn mini_hit(&self, pos: Point<Pixels>, g: Geom) -> Option<usize> {
        let (mx, my) = (f32::from(pos.x), f32::from(pos.y));
        self.minis.iter().position(|m| {
            if m.dying || m.cs <= 0.01 { return false; }
            let (ax, ay, bx, by) = (g.sx(m.x - 34. * m.cs), g.sy(m.lane - 150. * m.cs), g.sx(m.x + 34. * m.cs), g.sy(m.lane));
            mx > ax - 4. && mx < bx + 4. && my > ay - 4. && my < by + 2.
        })
    }

    /// this frame's dwarf positions (call before painting and before handling the frame's events)
    pub fn set_poses(&mut self, p: [DwarfPose; N]) { self.poses = p; }

    fn hit(&self, pos: Point<Pixels>, g: Geom) -> Option<usize> {
        let (mx, my) = (f32::from(pos.x), f32::from(pos.y));
        (0..N).find(|&i| {
            let d = self.poses[i];
            if d.cs <= 0. { return false; }
            let (ax, ay, bx, by) = (g.sx(d.x - 30. * d.cs), g.sy(d.lane - 150. * d.cs), g.sx(d.x + 30. * d.cs), g.sy(d.lane));
            mx > ax && mx < bx && my > ay && my < by
        })
    }

    /// a left click somewhere on the wallpaper (dwarfs.js click handler). Clicks on the paper itself never get
    /// here (the paper stops them). `objects` = scene.json objects when fresh (BlueJarv's model on his paper).
    pub fn on_mouse_down<V: 'static>(&mut self, pos: Point<Pixels>, g: Geom, objects: Option<&Value>,
                                     cx: &mut Context<V>, get: fn(&mut V) -> &mut Overlays) -> Click {
        if let Some(j) = self.mini_hit(pos, g) {                     // minis first (they run in front of their dwarf)
            let w = self.minis[j].w.clone();
            let t = self.now();
            self.tip_a.set(0., t);
            if self.open.as_ref().is_some_and(|o| o.mini.as_ref() == Some(&w.id)) { self.close(); return Click::Closed; }
            self.close();
            self.seq += 1;
            self.open = Some(Open { i: w.parent, seq: self.seq, opened: t, ready_at: Some(t + 0.12), mini: Some(w.id.clone()) });
            self.anchor = (self.minis[j].x, self.minis[j].lane, self.minis[j].cs);
            self.paper_i = w.parent;
            self.paper = Some(mini_paper(&w, t));
            return Click::Mini;
        }
        let Some(i) = self.hit(pos, g) else { let was = self.open.is_some(); self.close(); return if was { Click::Closed } else { Click::Miss } };
        if self.open.as_ref().is_some_and(|o| o.i == i && o.mini.is_none()) { self.close(); return Click::Closed; }
        self.close();
        self.seq += 1;
        let (seq, t) = (self.seq, self.now());
        self.open = Some(Open { i, seq, opened: t, ready_at: None, mini: None });
        self.tip = None; self.tip_a.set(0., t);
        if QKEYS[i].is_empty() {                 // no quota feed (Hermes, OpenCode): the board shows what scene.json saw
            let o = objects.and_then(|o| o.get(SIDS[i]));
            if let Some(op) = self.open.as_mut() { op.ready_at = Some(t + 0.45); }
            self.paper_i = i;
            self.anchor = (0., 0., -1.);
            self.paper = Some(scene_paper(i, o, t));
            return Click::Dwarf(i);
        }
        let model = if i == 2 { objects.and_then(|o| o.get(SIDS[2])).and_then(|o| o.get("model")).and_then(|v| v.as_str()).map(String::from) } else { None };
        // dwarfs.js fill(): quota.json read fresh on every click, on the background executor
        cx.spawn(async move |this, cx| {
            let q = cx.background_executor().spawn(async move { read_json("quota.json") }).await;
            let _ = this.update(cx, |v, _| get(v).fill(seq, i, q.as_ref(), model.as_deref()));
        }).detach();
        Click::Dwarf(i)
    }

    fn fill(&mut self, seq: u64, i: usize, quota: Option<&Value>, model: Option<&str>) {
        let t = self.now();
        let Some(o) = self.open.as_mut().filter(|o| o.seq == seq) else { return };
        o.ready_at = Some(t + 0.45);            // the board is up by then; the paper unrolls
        self.paper_i = i;
        self.anchor = (0., 0., -1.);
        let q = quota.and_then(|q| q.get(QKEYS[i])).filter(|q| q.get("windows").is_some_and(|w| w.is_array()));
        let s = |q: &Value, k: &str| q.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        self.paper = Some(match q {
            None => Paper { k: NAMES[i].to_uppercase().into(), h3: "No reading yet".into(), plan: "The quota feed hasn't answered.".into(), wins: vec![], foot: None, rows: None, filled_at: t },
            Some(q) => {
                let mut plan = s(q, "plan");
                if let Some(m) = model.filter(|m| !m.is_empty()) { plan.push_str(" · "); plan.push_str(m); }
                if q.get("limitReached").and_then(|v| v.as_bool()) == Some(true) { plan.push_str(" — limit reached"); }
                let wins = q["windows"].as_array().map(|a| a.iter().map(|w| {
                    let used = w.get("used").and_then(|v| v.as_f64()).filter(|u| u.is_finite()).map(|u| u as f32);
                    let resets = w.get("resets").and_then(|v| v.as_f64());
                    Win {
                        label: s(w, "label").into(),
                        pct: used.map(|u| format!("{}%", u.round() as i64)).unwrap_or_else(|| "?".into()).into(),
                        used, hot: used.is_some_and(|u| u >= 85.),
                        // unknown stays unknown: a window without a number says so instead of NaN
                        rs: match used {
                            Some(u) => format!("{}% left · {}", (100. - u).round() as i64, resets.map(|r| format!("resets in {}", left(r))).unwrap_or_else(|| "quota available".into())),
                            None => "no reading for this window".into(),
                        }.into(),
                    }
                }).collect()).unwrap_or_default();
                let foot = match q.get("at").and_then(|v| v.as_f64()) {
                    Some(at) => format!("{}{}", if q.get("ok").and_then(|v| v.as_bool()) == Some(false) { "stale — last read " } else { "read " }, hhmm(at)),
                    None => "no reading time".into(),
                };
                Paper { k: format!("{} · usage", s(q, "who")).to_uppercase().into(), h3: s(q, "service").into(), plan: plan.into(), wins, foot: Some(foot.into()), rows: None, filled_at: t }
            }
        });
    }

    /// close the paper (dwarfs.js close()): the board comes down, the paper rolls back
    pub fn close(&mut self) {
        let t = self.now();
        if self.open.take().is_some() { self.sy.set(0., t); self.op.set(0., t); }
    }
    /// Esc (dwarfs.js keydown): true if it closed something
    pub fn on_escape(&mut self) -> bool { let was = self.open.is_some(); self.close(); was }

    /// pointer moved (dwarfs.js mousemove): the nameplate follows it over a dwarf. `objects` = fresh scene.json
    /// objects or None when stale (then the state reads "unknown" and no age is claimed).
    pub fn on_mouse_move(&mut self, pos: Point<Pixels>, g: Geom, objects: Option<&Value>) {
        let t = self.now();
        self.mouse = Some(pos);
        // a mini (not the open one): "<label> — <Parent>'s subagent" / "<doing> · click: details"
        if let Some(j) = self.mini_hit(pos, g) && self.open.as_ref().is_none_or(|o| o.mini.as_ref() != Some(&self.minis[j].w.id)) {
            let w = &self.minis[j].w;
            let mid = format!(" — {}'s {}", NAMES[w.parent], if w.worker { "worker" } else { "subagent" });
            let low = format!("{} · click: details", if w.doing.is_empty() { "busy" } else { w.doing.as_ref() });
            let same = self.tip.as_ref().is_some_and(|(k, s)| *k == 100 + j && s[0] == w.label && s[1].as_ref() == mid && s[3].as_ref() == low);
            if !same { self.tip = Some((100 + j, [w.label.clone(), mid.into(), SharedString::default(), low.into()])); }
            self.tip_a.set(1., t);
            return;
        }
        let d = self.hit(pos, g).filter(|&i| self.open.as_ref().is_none_or(|o| o.i != i || o.mini.is_some()));   // no nameplate over a raised board
        let Some(i) = d else { self.tip_a.set(0., t); return };
        let o = objects.and_then(|o| o.get(SIDS[i]));
        let state = o.and_then(|o| o.get("state")).and_then(|v| v.as_str()).unwrap_or("unknown");
        let words = match state { "working" => "working", "blocked" => "waiting on you", "idle" => "idle", "done" => "done", "absent" => "not in the office", "unknown" => "unknown", s => s };
        let fresh = o.and_then(|o| o.get("freshness_s")).and_then(|v| v.as_f64());
        let age = fresh.map(|f| format!(" · seen {} ago", ago(f))).unwrap_or_default();
        let extra = match o.and_then(|o| o.get("sessions")).and_then(|v| v.as_array()) {
            Some(ss) => format!(" ({} session{})", ss.len(), if ss.len() == 1 { "" } else { "s" }),
            None if o.and_then(|o| o.get("codex_present")).and_then(|v| v.as_bool()) == Some(true) => " (Codex here; ChatGPT unseen)".into(),
            None => String::new(),
        };
        let mid = format!(" — {words}{extra}");
        let same = self.tip.as_ref().is_some_and(|(j, s)| *j == i && s[1].as_ref() == mid && s[2].as_ref() == age);
        if !same { self.tip = Some((i, [NAMES[i].into(), mid.into(), age.into(), "click: usage board".into()])); }
        self.tip_a.set(1., t);
    }

    // ---- painting ----------------------------------------------------------------------------------------------

    /// the raised board in the dwarf's hands (dwarfs.js board group: wooden frame 78x52, paper face 70x44, a post),
    /// drawn right after the dwarfs, before the vignette. Grows from nothing like the web (lerp k = dt*5).
    pub fn paint_board(&mut self, mut root: Div, g: Geom) -> Div {
        let t = self.now();
        for i in 0..N {
            let up = self.open.as_ref().is_some_and(|o| o.i == i && o.mini.is_none());
            // web: scale += (target - scale) * min(1, dt*5) per frame -> exponential approach, time constant 0.2 s
            let tr = &mut self.board[i];
            if (up && tr.to != 1.) || (!up && tr.to != 0.) { tr.from = self.board_was[i]; tr.to = if up { 1. } else { 0. }; tr.t0 = t; }
            let e = (t - tr.t0) as f32;
            let v = tr.to + (tr.from - tr.to) * (-5. * e).exp();
            self.board_was[i] = v;
            if v < 0.01 { continue; }
            let d = self.poses[i];
            let k = d.cs * v;
            // board centre: body lean 0.16 rad puts (0,128,14) at ~124 painting units over the feet; seated = body 20 lower
            let (cx, cy) = (d.x, d.lane - (124. - if d.seated { 20. } else { 0. }) * d.cs);
            let r = |x: f32, y: f32, w: f32, h: f32, col: Hsla| div().absolute().left(px(g.sx(x))).top(px(g.sy(y))).w(px(w * g.s)).h(px(h * g.s)).bg(col);
            root = root
                .child(r(cx - 1.5 * k, cy + 24. * k, 3. * k, 40. * k, c(78, 50, 30, 1.)))                 // the post
                .child(r(cx - 39. * k, cy - 25.7 * k, 78. * k, 51.4 * k, c(86, 56, 33, 1.)).shadow(vec![BoxShadow {
                    color: c(5, 8, 7, 0.35), offset: point(px(0.), px(2. * g.s)), blur_radius: px(4. * g.s), spread_radius: px(0.), inset: false }]))
                .child(r(cx - 35. * k, cy - 21.7 * k, 70. * k, 43.4 * k, c(230, 224, 203, 1.)));     // #e9e1c6 under the dwarf layer's saturate(.88)
        }
        root
    }

    /// THE MACHINE's notices (objects.rs): the apps that notified lately, newest first, one each; true = within 10 min
    pub fn notice_flags(&self) -> Vec<(SharedString, bool)> {
        let mut out: Vec<(SharedString, bool)> = Vec::new();
        for (n, at) in &self.history {
            let app: SharedString = n.app.to_uppercase().into();
            if out.iter().any(|(a, _)| *a == app) { continue; }
            out.push((app, at.elapsed() < Duration::from_secs(600)));
            if out.len() == 3 { break; }
        }
        out
    }

    /// the notification: door light, the note's flight and the speech bubble. Painting coordinates; drawn after the
    /// vignette and before a grown pane (office.html draws it last on the fg canvas, z 2; zoomed panes are z 4).
    pub fn paint_notify(&mut self, root: Div, window: &mut Window, g: Geom) -> Div {
        let t = self.now();
        // the same notification again within 90 s (an app updating its own, e.g. "Spectacle is Recording"): no new
        // bubble, just the notices' time (owner's QA 2026-12-03: one recording kept the bubble over the board 30 s)
        while self.cur.is_none() && let Some(n) = self.queue.front()
            && let Some((h, at)) = self.history.iter_mut().find(|(h, _)| h.app == n.app && h.summary == n.summary && h.body == n.body)
            && at.elapsed() < Duration::from_secs(90) {
            *at = Instant::now();
            let _ = h;
            self.queue.pop_front();
        }
        if self.cur.is_none() && let Some(n) = self.queue.pop_front() {
            let hold = (6. + (n.summary.chars().count() + n.body.chars().count()) as f64 / 30.).min(14.);
            let measure = |s: &str, size: f32, w: f32| -> Vec<SharedString> { wrap(window, s, size, w, 2) };
            let first = if n.summary.is_empty() { n.app.to_string() } else { n.summary.clone() };
            let sum = measure(&first, 15., BW - PAD * 2.);
            let body = if n.body.is_empty() { vec![] } else { measure(&n.body, 13., BW - PAD * 2.) };
            self.history.push_front((n.clone(), Instant::now()));
            self.history.truncate(NOTICES_N);
            self.cur = Some(Showing { n, t0: t, hold, sum, body });
        }
        let Some(cur) = &self.cur else { return root };
        let e = t - cur.t0;
        const T_DOOR: f64 = 0.7; const T_WALK: f64 = 2.5; const T_POP: f64 = 2.8;
        let t_end = T_POP + cur.hold; let t_gone = t_end + 0.7;
        if e > t_gone { self.cur = None; return root; }
        let mut layer = div().absolute().left_0().top_0().size_full();
        // light leaking from the door as it opens
        let da = if e < T_DOOR { e / T_DOOR } else { (1. - (e - T_DOOR) / 1.4).max(0.) } as f32;
        if da > 0. {
            layer = layer.child(img(self.door_glow.clone()).object_fit(ObjectFit::Fill).absolute()
                .left(px(g.sx(DOOR.0 - 120.))).top(px(g.sy(DOOR.1 - 120.))).w(px(240. * g.s)).h(px(240. * g.s)).opacity(0.45 * da));
        }
        // the note travelling to him (a quadratic curve over the counter)
        if e > T_DOOR && e < T_POP + 0.15 {
            let k = ease(((e - T_DOOR) / (T_WALK - T_DOOR)).min(1.) as f32);
            let (cx, cy) = (1420., 520.);
            let x = (1. - k).powi(2) * DOOR.0 + 2. * (1. - k) * k * cx + k * k * (HEAD.0 + 18.);
            let y = (1. - k).powi(2) * (DOOR.1 + 20.) + 2. * (1. - k) * k * cy + k * k * (HEAD.1 - 10.);
            let a = if e < T_WALK { 1. } else { (1. - (e - T_WALK) / 0.4).max(0.) as f32 };
            layer = layer
                .child(img(self.note_glow.clone()).object_fit(ObjectFit::Fill).absolute()
                    .left(px(g.sx(x - 26.))).top(px(g.sy(y - 26.))).w(px(52. * g.s)).h(px(52. * g.s)).opacity(0.9 * a))
                .child(div().absolute().left(px(g.sx(x - 5.))).top(px(g.sy(y - 3.5))).w(px(10. * g.s)).h(px(7. * g.s)).bg(c(245, 236, 210, a)));
        }
        if e < T_WALK { return root.child(layer); }
        // the speech bubble, up-left of his head, popping from a point by his mouth
        let pop = ((e - T_WALK) / (T_POP - T_WALK)).min(1.) as f32;
        let fade = if e > t_end { (1. - (e - t_end) / 0.7) as f32 } else { 1. };
        let a = (ease(pop) * fade).clamp(0., 1.);
        let sc = 0.85 + 0.15 * ease(pop);
        let (ns, nb) = (cur.sum.len() as f32, cur.body.len() as f32);
        let hh = PAD + 14. + ns * 18. + if nb > 0. { 4. + nb * 16. } else { 0. } + PAD;
        let bx = (VIEW.0 + 14.).max(HEAD.0 - 40. - BW);
        let by = HEAD.1 - 34. - hh;
        let (px0, py0) = (HEAD.0 - 20., HEAD.1 - 24.);                 // the pop's pivot
        let (ss, ox, oy) = (g.s * sc, g.ox, g.oy);
        let sp = move |x: f32, y: f32| point(px(ox + (px0 + (x - px0) * sc) * g.s), px(oy + (py0 + (y - py0) * sc) * g.s));
        let app: SharedString = cur.n.app.to_uppercase().into();
        let (sum, body) = (cur.sum.clone(), cur.body.clone());
        let bubble = canvas(|_, _, _| (), move |_, _, window: &mut Window, cx: &mut App| {
            let paper = c(239, 232, 207, a);
            let b = Bounds { origin: sp(bx, by), size: size(px(BW * ss), px(hh * ss)) };
            window.paint_drop_shadows(b, (RAD * ss).into(), &[BoxShadow { color: c(0, 0, 0, 0.35 * a), offset: point(px(0.), px(4. * g.s)), blur_radius: px(7. * g.s), spread_radius: px(0.), inset: false }]);
            window.paint_quad(fill(b, paper).corner_radii(px(RAD * ss)));
            let mut tail = PathBuilder::fill();
            tail.move_to(sp(bx + BW - 46., by + hh - 1.)); tail.line_to(sp(HEAD.0 - 18., HEAD.1 - 22.)); tail.line_to(sp(bx + BW - 18., by + hh - 1.)); tail.close();
            if let Ok(p) = tail.build() { window.paint_path(p, paper); }
            let ib = Bounds { origin: sp(bx + 0.5, by + 0.5), size: size(px((BW - 1.) * ss), px((hh - 1.) * ss)) };
            window.paint_quad(gpui::outline(ib, c(43, 38, 28, 0.55 * a), gpui::BorderStyle::Solid).corner_radii(px(RAD * ss)).border_widths(px(g.s.max(1.))));
            window.paint_quad(fill(Bounds { origin: sp(bx + BW - 45., by + hh - 2.), size: size(px(26. * ss), px(3. * ss)) }, paper));   // the seam under the tail
            let mut text = |s: &SharedString, family: &'static str, weight: FontWeight, size_u: f32, col: Hsla, x: f32, y_top: f32| {
                let mut f = font(family); f.weight = weight;
                let run = TextRun { len: s.len(), font: f, color: col, background_color: None, underline: None, strikethrough: None };
                let fs = px(size_u * ss);
                let line = window.text_system().shape_line(s.clone(), fs, &[run], None);
                let (asc, desc) = (line.ascent, line.descent);
                let o = sp(x, y_top);
                let origin = point(o.x, o.y + px(TOP_K * size_u * ss) - asc);
                let _ = line.paint(origin, asc + desc, TextAlign::Left, None, window, cx);
            };
            text(&app, OSWALD, FontWeight::MEDIUM, 11., c(122, 103, 72, a), bx + PAD, by + PAD);
            for (i, l) in sum.iter().enumerate() { text(l, SERIF, FontWeight::NORMAL, 15., c(43, 38, 28, a), bx + PAD, by + PAD + 16. + i as f32 * 18.); }
            for (i, l) in body.iter().enumerate() { text(l, SERIF, FontWeight::NORMAL, 13., c(74, 66, 50, a), bx + PAD, by + PAD + 18. + ns * 18. + 2. + i as f32 * 16.); }
        }).absolute().left_0().top_0().size_full();
        root.child(layer.child(bubble))
    }

    /// the quota paper and the hover nameplate: on top of everything (web z 6), after a grown pane.
    pub fn paint_top(&mut self, mut root: Div, g: Geom) -> Div {
        let t = self.now();
        if let Some(o) = &self.open {
            if t - o.opened > 15. { self.close(); }                                   // closeT: 15 s
            else if o.ready_at.is_some_and(|r| t >= r) { self.sy.set(1., t); self.op.set(1., t); }
        }
        let (sy, op) = (self.sy.at(t).max(0.), self.op.at(t).clamp(0., 1.));
        if let Some(p) = &self.paper && op > 0.005 && sy > 0.005 {
            let k = g.k;
            // follows the dwarf whose board it is (the open one; while rolling back, the last one)
            let i = self.open.as_ref().map(|o| o.i).unwrap_or(self.paper_i);
            let d = self.poses[i];
            // just above the board; a mini's paper: just above the mini (dwarfs.js placePaper: lane - 200 * cs)
            let (x, lane, cs) = if p.rows.is_some() && self.anchor.2 >= 0. { self.anchor } else { (d.x, d.lane, d.cs) };   // rows alone ≠ a mini: Hermes / OpenCode papers have rows too (anchor cs -1 = a dwarf's)
            let (ax, ay) = (g.sx(x), g.sy(lane - 200. * cs));
            let full = p.height() * k;
            let l = (ax - 170. * k).max(10.).min(g.w - 350. * k);
            let top = (ay - full - 6. * k).max(10.);
            let bottom = top + full;
            let vis = full * sy.min(1.);
            let lift = 20. * k * (1. - sy.min(1.)) * sy.min(1.) + full * (sy - 1.).max(0.) * 0.15;   // translateY(20px) shrinking, a little overshoot bounce
            let pt = bottom - vis - lift;
            let ink = c(43, 38, 28, 1.);
            let txt = |s: &SharedString, size: f32, lh: f32, col: Hsla| div().h(px(lh * k)).flex().items_center().text_size(px(size * k)).line_height(px(lh * k)).text_color(col).whitespace_nowrap().overflow_hidden().child(s.clone());
            let mut inner = div().absolute().left_0().top_0().w_full().h(px(full)).flex().flex_col().pt(px(16. * k)).px(px(18. * k)).font_family(SERIF)
                .child(txt(&p.k, 10., 10., c(122, 103, 72, 1.)).font_family(OSWALD).font_weight(FontWeight::SEMIBOLD))
                .child(txt(&p.h3, 22., 24., ink).mt(px(4. * k)).mb(px(2. * k)).font_family(OSWALD).font_weight(FontWeight::SEMIBOLD))
                .child(txt(&p.plan, 13., 18., c(90, 80, 64, 1.)));
            if let Some(rows) = &p.rows {
                let mut list = div().mt(px(10. * k)).flex().flex_col().gap(px(3. * k));
                for (key, val) in rows {
                    list = list.child(div().h(px(17.6 * k)).flex().justify_between().items_center().text_size(px(13. * k)).line_height(px(17.6 * k)).whitespace_nowrap()
                        .child(div().text_color(c(122, 103, 72, 1.)).child(key.clone()))
                        .child(div().ml(px(12. * k)).overflow_hidden().text_color(ink).child(val.clone())));
                }
                if !rows.is_empty() { inner = inner.child(list); }
            }
            let bar_k = bezier(0.2, 0.8, 0.2, 1., (((t - p.filled_at - 0.35) / 0.9) as f32).clamp(0., 1.));
            let bw = (PAPER_W - 36.) * k;
            for w in &p.wins {
                let fillw = w.used.map(|u| u.clamp(0., 100.) / 100.).unwrap_or(0.) * bw * bar_k;
                inner = inner.child(div().mt(px(10. * k)).flex().flex_col()
                    .child(div().h(px(24. * k)).flex().justify_between().items_start()
                        .child(div().mt(px(6. * k)).h(px(18. * k)).text_size(px(13. * k)).line_height(px(18. * k)).text_color(ink).child(w.label.clone()))
                        .child(div().text_size(px(20. * k)).line_height(px(20. * k)).font_family(OSWALD).font_weight(FontWeight::SEMIBOLD).text_color(ink).child(w.pct.clone())))
                    .child(div().mt(px(4. * k)).mb(px(3. * k)).h(px(10. * k)).w_full().rounded(px(2. * k)).bg(c(216, 207, 176, 1.)).overflow_hidden()
                        .child(div().h_full().w(px(fillw)).bg(if w.hot { c(154, 58, 30, 1.) } else { c(90, 58, 34, 1.) })))
                    .child(txt(&w.rs, 11.5, 16., c(122, 103, 72, 1.))));
            }
            if let Some(f) = &p.foot {
                inner = inner.child(div().mt(px(10. * k)).border_t_1().border_color(c(43, 38, 28, 0.15)).pt(px(7. * k)).child(txt(f, 11., 15., c(138, 122, 90, 1.))));
            }
            // the ruled lines of the paper (repeating-linear-gradient 0deg: 1 px every 24 px from the bottom)
            let mut rules = div().absolute().left_0().top_0().w_full().h(px(full));
            let mut yy = full - 1. * k;
            while yy > 0. { rules = rules.child(div().absolute().left_0().top(px(yy)).w_full().h(px(k.max(1.))).bg(c(120, 100, 60, 0.05))); yy -= 24. * k; }
            let paper = div().absolute().left(px(l)).top(px(pt)).w(px(PAPER_W * k)).h(px(vis)).overflow_hidden().rounded(px(4. * k))
                .bg(c(239, 232, 207, 1.)).border_1().border_color(c(43, 38, 28, 0.3))
                .shadow(vec![BoxShadow { color: c(0, 0, 0, 0.55), offset: point(px(0.), px(22. * k)), blur_radius: px(30. * k), spread_radius: px(0.), inset: false }])
                .occlude()
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())   // a click on the paper is not a click elsewhere
                .child(rules).child(inner);
            // the pointer under it (a 16 px square turned 45°: 11.3 px down, 22.6 px wide)
            let (tx, tb, tw) = (l + PAPER_W * k / 2., pt + vis, 11.3 * k);
            let tail = canvas(|_, _, _| (), move |_, _, window: &mut Window, _| {
                let mut pb = PathBuilder::fill();
                pb.move_to(point(px(tx - tw), px(tb - 0.5))); pb.line_to(point(px(tx + tw), px(tb - 0.5))); pb.line_to(point(px(tx), px(tb + tw))); pb.close();
                if let Ok(p) = pb.build() { window.paint_path(p, c(239, 232, 207, 1.)); }
            }).absolute().left_0().top_0().size_full();
            root = root.child(div().absolute().left_0().top_0().size_full().opacity(op).child(tail).child(paper));
        } else if self.open.is_none() && op <= 0.005 {
            self.paper = self.paper.take().filter(|_| false);                         // rolled away: drop the strings
        }
        // the nameplate (follows the pointer; only moves on pointer motion, like the web)
        let ta = self.tip_a.at(t);
        if ta > 0.005 && let (Some((_, s)), Some(m)) = (&self.tip, self.mouse) {
            let k = g.k;
            let grey = c(138, 122, 90, 1.);
            root = root.child(div().absolute().left(m.x + px(14. * k)).top(m.y - px(46. * k)).opacity(ta)
                .px(px(9. * k)).py(px(5. * k)).rounded(px(4. * k)).bg(c(239, 232, 207, 1.))
                .shadow(vec![BoxShadow { color: c(0, 0, 0, 0.45), offset: point(px(0.), px(8. * k)), blur_radius: px(12. * k), spread_radius: px(0.), inset: false }])
                .font_family(SERIF).text_size(px(12. * k)).line_height(px(15.6 * k)).text_color(c(43, 38, 28, 1.)).whitespace_nowrap()
                .child(div().flex()
                    .child(div().font_weight(FontWeight::BOLD).child(s[0].clone()))
                    .child(div().child(s[1].clone()))
                    .child(div().text_color(grey).child(s[2].clone())))
                .child(div().text_size(px(11. * k)).text_color(grey).child(s[3].clone())));
        } else if ta <= 0.005 && self.tip_a.to == 0. {
            self.tip = None;
        }
        root
    }
}

/// dwarfs.js fillMini(): whose it is, what it is, what it is doing; rows only for what scene.json knows
/// the board of a dwarf without a quota feed: who he is, what scene.json saw, and his runs / workers as rows
fn scene_paper(i: usize, o: Option<&Value>, t: f64) -> Paper {
    let st = |k: &str| o.and_then(|o| o.get(k)).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let state = st("state");
    let words = match state.as_str() { "working" => "working", "blocked" => "waiting on you", "idle" => "idle", "absent" => "not in the office", "" => "no reading yet", s => s };
    let mut rows: Vec<(SharedString, SharedString)> = Vec::new();
    for r in o.and_then(|o| o.get("runs")).and_then(|v| v.as_array()).into_iter().flatten().take(3) {
        let g = |k: &str| r.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let secs = r.get("seconds").and_then(|v| v.as_u64()).map(|s| format!(" · {s} s")).unwrap_or_default();
        let ok = match r.get("ok").and_then(|v| v.as_bool()) { Some(true) => " · ok", Some(false) => " · failed", None => "" };
        rows.push(("run".into(), format!("{}{}{secs}{ok}", g("id").trim_start_matches("hm-"), if g("model").is_empty() { String::new() } else { format!(" · {}", g("model")) }).into()));
    }
    for w in o.and_then(|o| o.get("workers")).and_then(|v| v.as_array()).into_iter().flatten().take(4) {
        let m = w.get("model").and_then(|v| v.as_str()).unwrap_or("model unknown");
        rows.push(("worker".into(), m.to_string().into()));
    }
    let h3 = { let a = st("agent"); if a.is_empty() { NAMES[i].to_string() } else { a } };
    let age = o.and_then(|o| o.get("freshness_s")).and_then(|v| v.as_f64()).map(|f| format!("seen {} ago · ", ago(f))).unwrap_or_default();
    Paper { k: NAMES[i].to_uppercase().into(), h3: h3.into(), plan: words.to_string().into(), wins: vec![],
            foot: Some(format!("{age}from scene.json · read only").into()), rows: Some(rows), filled_at: t }
}

fn mini_paper(w: &Worker, t: f64) -> Paper {
    let kind = if w.worker { "worker" } else { "subagent" };
    let doing: SharedString = if w.doing.is_empty() { (if w.worker { "running" } else { "busy" }).into() } else { w.doing.clone() };
    let rows = [("session", &w.session), ("phase", &w.phase), ("model", &w.model)].into_iter()
        .filter(|(_, v)| !v.is_empty()).map(|(k, v)| (SharedString::from(k), v.clone())).collect();
    let foot = format!("{}from scene.json · read only", w.age_s.map(|a| format!("last wrote {} s ago · ", a.round() as i64)).unwrap_or_default());
    Paper { k: format!("{} · {kind}", NAMES[w.parent]).to_uppercase().into(), h3: w.label.clone(), plan: doing, wins: vec![],
            foot: Some(foot.into()), rows: Some(rows), filled_at: t }
}

/// office.html wrap(): words onto at most `max` lines of `w` painting units, the last one ellipsised if cut.
/// Measured at the painting size (text widths scale linearly, so this is done once per notification).
pub(crate) fn wrap(window: &Window, text: &str, size_u: f32, w: f32, max: usize) -> Vec<SharedString> {
    let measure = |s: &str| -> f32 {
        if s.is_empty() { return 0.; }
        let run = TextRun { len: s.len(), font: font(SERIF), color: Hsla::default(), background_color: None, underline: None, strikethrough: None };
        f32::from(window.text_system().layout_line(s, px(size_u), &[run], None).width)
    };
    let words: Vec<&str> = text.split(' ').collect();
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for wd in &words {
        let t = if cur.is_empty() { wd.to_string() } else { format!("{cur} {wd}") };
        if measure(&t) <= w { cur = t; } else { if !cur.is_empty() { lines.push(std::mem::take(&mut cur)); } cur = wd.to_string(); }
        if lines.len() == max { break; }
    }
    if lines.len() < max && !cur.is_empty() { lines.push(cur); }
    if lines.len() == max && words.join(" ").chars().count() > lines.join(" ").chars().count() {
        let mut l = lines[max - 1].clone();
        while !l.is_empty() && measure(&format!("{l}…")) > w { l.pop(); }
        lines[max - 1] = format!("{l}…");
    }
    lines.into_iter().map(SharedString::from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notify_baseline_then_queue() {
        let mut o = Overlays::new();
        let a = serde_json::json!({"items": [{"id": 5, "app": "A", "summary": "old", "body": ""}]});
        o.feed_notify(Some(&a));
        assert!(o.queue.is_empty(), "the first reading is only the baseline");
        let b = serde_json::json!({"items": [{"id": 5, "app": "A", "summary": "old"}, {"id": 6, "app": "B", "summary": "new", "body": "x"}]});
        o.feed_notify(Some(&b)); o.feed_notify(Some(&b));
        assert_eq!(o.queue.len(), 1);
        assert_eq!(o.queue[0].summary, "new");
        o.feed_notify(None);
        assert_eq!(o.queue.len(), 1);
    }
    #[test]
    fn scene_paper_for_dwarfs_without_quota() {
        let o = serde_json::json!({"state": "idle", "agent": "Hermes (Hermes Agent on monster)", "freshness_s": 30.,
            "runs": [{"id": "hm-20261202-121936", "model": "brain", "seconds": 28, "ok": true}]});
        let p = scene_paper(3, Some(&o), 0.);
        assert_eq!((p.k.as_ref(), p.plan.as_ref()), ("HERMES", "idle"));
        assert_eq!(p.rows.unwrap()[0].1.as_ref(), "20261202-121936 · brain · 28 s · ok");
        let p = scene_paper(4, None, 0.);                           // nothing seen: says so, invents nothing
        assert_eq!((p.k.as_ref(), p.h3.as_ref(), p.plan.as_ref()), ("OPENCODE", "OpenCode", "no reading yet"));
        assert!(p.rows.unwrap().is_empty());
    }
    #[test]
    fn mini_paper_like_fill_mini() {
        let v = serde_json::json!({"id": "agent-x", "kind": "subagent", "label": "implement", "phase": null, "model": "claude-opus-5-5",
                                   "session": "wallpaper", "doing": null, "age_s": 59.9});
        let w = Worker::parse(&v, 0).unwrap();
        let p = mini_paper(&w, 0.);
        assert_eq!(p.k.as_ref(), "GINGERJARV · SUBAGENT");
        assert_eq!(p.plan.as_ref(), "busy");                       // no 'doing' yet: busy, never invented
        let rows = p.rows.unwrap();
        assert_eq!(rows.iter().map(|r| r.0.as_ref()).collect::<Vec<_>>(), ["session", "model"]);   // unknown phase: no row
        assert_eq!(p.foot.unwrap().as_ref(), "last wrote 60 s ago · from scene.json · read only");
        let ow = Worker::parse(&serde_json::json!({"id": "opencode-1", "kind": "worker", "label": "opencode worker", "age_s": null}), 0).unwrap();
        let p = mini_paper(&ow, 0.);
        assert_eq!((p.k.as_ref(), p.plan.as_ref(), p.foot.unwrap().as_ref()), ("GINGERJARV · WORKER", "running", "from scene.json · read only"));
        assert!(Worker::parse(&serde_json::json!({"label": "no id"}), 0).is_none());
    }
    #[test]
    fn bezier_ends() {
        assert!((bezier(0.2, 0.9, 0.25, 1.15, 1.) - 1.).abs() < 1e-3);
        assert!(bezier(0.2, 0.9, 0.25, 1.15, 0.6) > 1.);       // the paper overshoots a little, like the web
        assert!(css_ease(0.) < 1e-3);
    }
    #[test]
    fn paper_unknown_window_stays_unknown() {
        let mut o = Overlays::new();
        o.open = Some(Open { i: 0, seq: 1, opened: 0., ready_at: None, mini: None });
        let q = serde_json::json!({"claude": {"who": "GingerJarv", "service": "Claude", "plan": "Max", "at": unix_now(), "ok": true,
            "windows": [{"label": "5-hour", "used": null, "resets": null}, {"label": "Weekly", "used": 3.0, "resets": null}]}});
        o.fill(1, 0, Some(&q), None);
        let p = o.paper.as_ref().unwrap();
        assert_eq!(p.wins[0].pct.as_ref(), "?");
        assert_eq!(p.wins[1].rs.as_ref(), "97% left · quota available");
        assert_eq!(p.k.as_ref(), "GINGERJARV · USAGE");
    }
}
