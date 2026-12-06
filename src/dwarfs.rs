//! Phase 3: the dwarfs (GingerJarv, Jarv, BlueJarv; Hermes and OpenCode since 2026-12-03), native. Sprites are baked from the web dwarfs
//! (tools/bake_dwarfs.mjs renders n4-termwall's three.js builder pose by pose); the behaviour mirrors
//! n4-termwall/dwarfs.js: pavement stroll, the bell when blocked, in through the door to a desk while working,
//! a wave when two pass and now and then one line each from real data (quota.json / scene.json).
//! Read-only: nothing here writes anywhere. The per-frame path only does arithmetic and Arc clones.
use gpui::{Div, FontWeight, Hsla, ObjectFit, RenderImage, SharedString, StyledImage, div, img, prelude::*, px, rgba};
use image::{Frame, imageops};
use serde_json::Value;
use std::{path::Path, sync::Arc, time::{SystemTime, UNIX_EPOCH}};
use crate::overlays::{MiniPose, Worker};

// painting coordinates, same constants as dwarfs.js
const X0: f32 = 650.;
const X1: f32 = 1840.;
const BELL_X: f32 = 1153.;                // the service bell (objects.rs BELL centre; moved right of the lamp 2026-12-01)
const DOOR_X: f32 = 712.;
const IN_LANE: f32 = 806.;
const SILL: f32 = 797.;
const IN_K: f32 = 0.62;
const CHAT_LINE: f64 = 2.5;
const CHAT_COOL: f64 = 90.;
const TAU: f32 = std::f32::consts::TAU;
const SIL: (u8, u8, u8) = (12, 18, 22);
/// how many dwarfs, and who: atlas id, scene.json object, quota.json key ("" = no quota feed: the board shows scene.json)
pub const N: usize = 5;
pub const IDS: [&str; N] = ["gingerjarv", "jarv", "bluejarv", "hermes", "opencode"];
pub const NAMES: [&str; N] = ["GingerJarv", "Jarv", "BlueJarv", "Hermes", "OpenCode"];
pub const SIDS: [&str; N] = ["fabric.gnome.gingerjarv", "fabric.gnome.jarv", "fabric.gnome.bluejarv", "fabric.gnome.hermes", "fabric.gnome.opencode"];
pub const QKEYS: [&str; N] = ["claude", "codex", "gemini", "", ""];   // = assets/lights/lights.json floor (the dark room's colour)

// atlas cell order (tools/bake_dwarfs.html CELLS)
const WALK: usize = 0;
const WAVEWALK: usize = 8;
const INWALK: usize = 16;
const AWAY: usize = 24;
const TOWARD: usize = 32;
const LOOK: usize = 41;
const SIDE: usize = 42;
const SIT: usize = 43;
const DESK: usize = 46;
const SHADOW: usize = 47;
const FRONT: usize = 40;
const CELL_NAMES: [&str; 48] = [
    "walk0", "walk1", "walk2", "walk3", "walk4", "walk5", "walk6", "walk7",
    "wavewalk0", "wavewalk1", "wavewalk2", "wavewalk3", "wavewalk4", "wavewalk5", "wavewalk6", "wavewalk7",
    "inwalk0", "inwalk1", "inwalk2", "inwalk3", "inwalk4", "inwalk5", "inwalk6", "inwalk7",
    "away0", "away1", "away2", "away3", "away4", "away5", "away6", "away7",
    "toward0", "toward1", "toward2", "toward3", "toward4", "toward5", "toward6", "toward7",
    "front", "look", "side", "sit0", "sit1", "sit2", "desk", "shadow",
];

/// One cell cropped to its opaque box (offset/size in painting units, from the cell's top-left).
/// sil: the same shape in the room's night floor colour, for the cells drawn inside the shop (lights.rs): drawn over
/// the sprite at opacity a * level it darkens him exactly like the room around him
struct Cell { img: [Arc<RenderImage>; 2], sil: [Option<Arc<RenderImage>>; 2], ox: f32, oy: f32, w: f32, h: f32 }
/// One dwarf's sprites: every cell decoded once into a GPU-ready image, plus its mirror (facing left).
struct Atlas { cells: Vec<Cell> }
/// cell size and feet anchor in painting units (shared by all atlases)
struct Geo { cw: f32, ax: f32, ay: f32 }

fn load(dir: &Path, ids: &[&str; N]) -> Option<(Geo, Vec<Atlas>)> {
    let meta: Value = serde_json::from_slice(&std::fs::read(dir.join("atlas.json")).ok()?).ok()?;
    let ppu = meta.get("ppu")?.as_f64()? as f32;
    let (cw, ch) = (meta["cell"][0].as_u64()? as u32, meta["cell"][1].as_u64()? as u32);
    let (ax, ay) = (meta["anchor"][0].as_f64()? as f32, meta["anchor"][1].as_f64()? as f32);
    let mut out = Vec::new();
    for id in ids {
        let im = image::open(dir.join(format!("{id}.png"))).ok()?.into_rgba8();
        let mut cells = Vec::with_capacity(CELL_NAMES.len());
        for n in CELL_NAMES {
            let xy = meta["cells"].get(n)?;
            let (x, y) = (xy[0].as_u64()? as u32, xy[1].as_u64()? as u32);
            // tight box around the visible pixels: most of a cell is empty, so this keeps memory and fill small
            let (mut x0, mut y0, mut x1, mut y1) = (cw, ch, 0, 0);
            for yy in 0..ch { for xx in 0..cw { if im.get_pixel(x + xx, y + yy)[3] > 0 { x0 = x0.min(xx); y0 = y0.min(yy); x1 = x1.max(xx + 1); y1 = y1.max(yy + 1); } } }
            if x1 <= x0 { (x0, y0, x1, y1) = (0, 0, 1, 1); }
            let a = crate::lights::shrink(imageops::crop_imm(&im, x + x0, y + y0, x1 - x0, y1 - y0).to_image(), ppu);
            let b = imageops::flip_horizontal(&a);
            let mk = |mut m: image::RgbaImage| {
                for p in m.chunks_exact_mut(4) { p.swap(0, 2); }          // gpui wants BGRA, straight alpha
                Arc::new(RenderImage::new(vec![Frame::new(m)]))
            };
            // silhouettes only where a dwarf can be inside: walking in (both ways), the door passage, seated, desk
            let ci = cells.len();
            let inside = (INWALK..INWALK + 8).contains(&ci) || (AWAY..TOWARD + 8).contains(&ci) || (SIT..=DESK).contains(&ci);
            let flips = (INWALK..INWALK + 8).contains(&ci);
            let sil = |m: &image::RgbaImage| {
                let mut s = m.clone();
                for p in s.pixels_mut() { p[0] = SIL.0; p[1] = SIL.1; p[2] = SIL.2; }
                mk(s)
            };
            let sl = [inside.then(|| sil(&a)), (inside && flips).then(|| sil(&b))];
            cells.push(Cell { img: [mk(a), mk(b)], sil: sl, ox: x0 as f32 / ppu, oy: y0 as f32 / ppu, w: (x1 - x0) as f32 / ppu, h: (y1 - y0) as f32 / ppu });
        }
        out.push(Atlas { cells });
    }
    Some((Geo { cw: cw as f32 / ppu, ax: ax / ppu, ay: ay / ppu }, out))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Real { Working, Blocked, Other }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode { Out, ToDoor, Enter, Exit, InWalk, InBack, Seat }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum St { Walk, Look, Chat, Board, Play }

struct Dwarf {
    upper: SharedString, tag: Hsla, scale: f32, home: f32, speed: f32, tag_y: f32,
    sid: &'static str, qkey: &'static str, seat_x: f32, in_lane: f32,
    x: f32, lane: f32, dir: f32, phase: f32, t: f32, next: f32, look_t: f32, go_bell: bool,
    mode: Mode, st: St, real: Real, want_in: bool, want_at: f64, greeted_until: f64, wave_until: f64, tag_a: f32,
    cat_wave: f64,     // when he last waved at Kasım passing on the pavement
    pm: bool,          // playing with Kasım and walking to his spot
}

struct Chat { a: usize, b: usize, t0: f64, lines: [SharedString; 2] }

pub struct Dwarfs {
    light: Option<(Arc<crate::lights::Maps>, f32)>,   // the room's darkness map + level now (lights.rs)
    geo: Geo,
    atlas: Vec<Atlas>,
    d: [Dwarf; N],
    chat: Option<Chat>,
    last_chat: [[f64; N]; N],
    rng: u32,
    board: bool,      // some dwarf has his board up (the quota paper is open): no chat starts, a running one ends
    minis: Vec<Mini>, // their subagents / workers (scene.json objects[sid].workers), at most MINI_MAX each
    // Kasım out on the pavement (kasim/street.rs): where he is, what his playmate should do, the playmate's line
    cat_x: [Option<f32>; 2], req: Option<crate::kasim::MateReq>, said: u32, say: Option<(usize, f64, SharedString)>,
}

// ---- mini dwarfs (dwarfs.js "mini dwarfs"): each one is a real subagent / worker of a big dwarf, scurrying around
// him in his colours. Data = scene.json objects[sid].workers; no data, no minis. Drawn with the parent's sprites.
const MINI_K: f32 = 0.42;
const MINI_MAX: usize = 8;


struct Mini {
    w: Arc<Worker>,
    ox: f32, ol: f32, tx: f32, tl: f32, retarget: f32, phase: f32, grow: f32, dying: bool,
    dir: f32, moving: bool,
    // this frame, painting coordinates
    x: f32, lane: f32, cs: f32,
}


/// how the painting maps onto the window: screen = o + plate * s
#[derive(Clone, Copy)]
pub struct View { pub ox: f32, pub oy: f32, pub s: f32, pub w: f32 }

fn c(r: u8, g: u8, b: u8, a: f32) -> Hsla { rgba(((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | ((a * 255.) as u32)).into() }
fn lerp(a: f32, b: f32, k: f32) -> f32 { a + (b - a) * k }
fn unix_now() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.) }

impl Dwarfs {
    pub fn new(assets: &Path) -> Option<Self> {
        let (geo, atlas) = load(&assets.join("dwarfs"), &IDS)?;
        let mk = |name: &'static str, tag: Hsla, scale: f32, lane: f32, x: f32, dir: f32, speed: f32, tag_y: f32, sid, qkey, seat_x, i: f32, next| Dwarf {
            upper: name.to_uppercase().into(), tag, scale, home: lane, speed, tag_y, sid, qkey, seat_x, in_lane: IN_LANE + (i - 1.) * 2.,
            x, lane, dir, phase: i * 2.1, t: 0., next, look_t: 0., go_bell: false,
            mode: Mode::Out, st: St::Walk, real: Real::Other, want_in: false, want_at: 0., greeted_until: 0., wave_until: 0., tag_a: 0.,
            cat_wave: f64::NEG_INFINITY, pm: false,
        };
        Some(Self {
            light: None, geo, atlas,
            d: [
                mk("GingerJarv", c(240, 178, 122, 1.), 1.2, 922., 760., 1., 34., 160., "fabric.gnome.gingerjarv", "claude", 1160., 0., 9.),
                mk("Jarv", c(168, 224, 208, 1.), 1.1, 900., 1620., -1., 30., 182., "fabric.gnome.jarv", "codex", 1278., 1., 13.),
                mk("BlueJarv", c(169, 200, 245, 1.), 1.15, 911., 1250., 1., 32., 204., "fabric.gnome.bluejarv", "gemini", 1396., 2., 7.),
                // owner 2026-12-03: Hermes (Hermes Agent on monster) and OpenCode (the opencode workers); desks re-spaced
                // 1160 .. 1632 step 118 (the seated hat tips stay below the panes; the last desk ends at ~1656, clear of the X display)
                mk("Hermes", c(214, 192, 242, 1.), 1.12, 915., 1000., -1., 31., 170., "fabric.gnome.hermes", "", 1514., 3., 11.),
                mk("OpenCode", c(222, 222, 214, 1.), 1.05, 905., 1480., 1., 33., 194., "fabric.gnome.opencode", "", 1632., 4., 5.),
            ],
            chat: None, last_chat: [[f64::NEG_INFINITY; N]; N], rng: 0x9e37_79b9, board: false,
            minis: Vec::with_capacity(N * MINI_MAX + 8),
            cat_x: [None; 2], req: None, said: 0, say: None,
        })
    }
    fn rand(&mut self) -> f32 {
        let mut x = self.rng; x ^= x << 13; x ^= x >> 17; x ^= x << 5; self.rng = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }
    /// overlays.rs: where each dwarf stands and how big he is drawn (dwarfs.js d.x / d.lane / d.cs)
    pub fn poses(&self) -> [crate::overlays::DwarfPose; N] {
        std::array::from_fn(|i| {
            let d = &self.d[i];
            let p = ((d.home - d.lane) / (d.home - d.in_lane)).clamp(0., 1.);
            crate::overlays::DwarfPose { x: d.x, lane: d.lane, cs: d.scale * lerp(1., IN_K, p), seated: d.mode == Mode::Seat }
        })
    }
    /// overlays.rs held(): that dwarf lifts his board (stops, faces you); the others are released (dwarfs.js close()).
    /// `paper` = some paper is open (a dwarf's or a mini's): no chat starts while it is (dwarfs.js `!open`).
    pub fn hold(&mut self, who: Option<usize>, paper: bool) {
        self.board = who.is_some() || paper;
        for i in 0..N {
            if Some(i) == who { self.d[i].st = St::Board; }
            else if self.d[i].st == St::Board { let r = self.rand(); self.d[i].st = St::Walk; self.d[i].next = 8. + r * 10.; }
        }
    }
    /// kasim/street.rs: who could play with Kasım now - out on the pavement, not on his way in to work, not waiting at
    /// the bell, not holding his board up for you (the one already playing stays on the list while that holds)
    pub fn mates(&self) -> crate::kasim::Mates {
        std::array::from_fn(|i| {
            let d = &self.d[i];
            let free = d.mode == Mode::Out && !d.want_in && d.real != Real::Blocked && !d.go_bell
                && matches!(d.st, St::Walk | St::Look | St::Play);
            free.then(|| crate::kasim::Mate { x: d.x, lane: d.lane, sc: d.scale, looking: d.st == St::Look })
        })
    }
    /// kasim/street.rs, each frame before tick: Kasım's x on the pavement (None = not out there) and his playmate's part
    pub fn set_cat(&mut self, x: [Option<f32>; 2], req: Option<crate::kasim::MateReq>, now: f64) {
        self.cat_x = x;
        if let Some(r) = req && let Some((id, line)) = r.say && id != self.said && r.i < N {
            self.said = id;
            self.say = Some((r.i, now, SharedString::from(line)));
        }
        self.req = req.filter(|r| r.i < N);
    }
    /// objects.rs: the street door opens while one of them passes it (office.html drawDoor: mode not out/seat/inWalk)
    pub fn door_walkers(&self) -> [crate::objects::DoorWalker; N] {
        self.d.each_ref().map(|d| crate::objects::DoorWalker { x: d.x, passing: matches!(d.mode, Mode::ToDoor | Mode::Enter | Mode::Exit | Mode::InBack) })
    }
    /// the scene timer's reading (dwarfs.js tickMinis sync): `objects` = fresh scene.json objects, None when stale
    /// (then every mini shrinks away: unknown is not "still working"). New ids grow in, missing ones shrink out.
    pub fn set_workers(&mut self, objects: Option<&Value>) {
        for m in &mut self.minis { m.dying = true; }
        for (p, sid) in Self::sids().iter().enumerate() {
            let Some(ws) = objects.and_then(|o| o.get(*sid)).and_then(|o| o.get("workers")).and_then(|v| v.as_array()) else { continue };
            for w in ws.iter().filter_map(|v| Worker::parse(v, p)).take(MINI_MAX) {
                if let Some(m) = self.minis.iter_mut().find(|m| m.w.id == w.id) {
                    if *m.w != w { m.w = Arc::new(w); }
                    m.dying = false;
                } else {
                    let (r0, r1, r2) = (self.rand(), self.rand(), self.rand());
                    let ox = (r0 - 0.5) * 60.;
                    let ol = 4. + r1 * 14.;
                    let d = &self.d[p];
                    self.minis.push(Mini { w: Arc::new(w), ox, ol, tx: ox, tl: ol, retarget: 0., phase: r2 * 6., grow: 0., dying: false,
                        dir: 1., moving: false, x: d.x, lane: d.lane, cs: 0. });
                }
            }
        }
    }
    /// overlays.rs: the minis this frame (cleared and refilled, no allocation once the Vec has grown)
    pub fn mini_poses(&self, out: &mut Vec<MiniPose>) {
        out.clear();
        out.extend(self.minis.iter().map(|m| MiniPose { x: m.x, lane: m.lane, cs: m.cs, dying: m.dying, w: m.w.clone() }));
    }
    fn tick_minis(&mut self, dt: f32) {
        let mut i = 0;
        while i < self.minis.len() {
            let (r0, r1, r2) = (self.rand(), self.rand(), self.rand());
            let m = &mut self.minis[i];
            let pd = &self.d[m.w.parent];
            let p = ((pd.home - pd.lane) / (pd.home - pd.in_lane)).clamp(0., 1.);
            let k = lerp(1., IN_K, p);                                   // shrink with him when he is inside
            m.grow = (m.grow + if m.dying { -dt * 2. } else { dt * 2.5 }).clamp(0., 1.);
            if m.dying && m.grow <= 0. { self.minis.swap_remove(i); continue; }
            m.retarget -= dt;
            if m.retarget < 0. {                                         // a new errand every half second or so
                m.retarget = 0.35 + r0 * 1.1;
                let seated = pd.mode == Mode::Seat;
                m.tx = (r1 - 0.5) * if seated { 110. } else { 150. };
                m.tl = if seated { 3. } else { 4. } + r2 * 16.;
            }
            let ddx = m.tx - m.ox;
            m.moving = ddx.abs() > 2.;
            if ddx != 0. { m.ox += ddx.signum() * ddx.abs().min(150. * k * dt); }
            if m.moving { m.dir = ddx.signum(); }
            m.ol += (m.tl - m.ol) * (dt * 3.).min(1.);
            m.phase += dt * if m.moving { 26. } else { 4. };
            if m.phase > TAU * 64. { m.phase -= TAU * 64.; }
            m.x = pd.x + m.ox * k; m.lane = pd.lane + m.ol * k; m.cs = pd.scale * MINI_K * k * m.grow;
            i += 1;
        }
    }

    pub fn sids() -> [&'static str; N] { SIDS }

    /// advance the walk by dt seconds. `now` = seconds on a monotonic clock; `reals` from scene.json (Other when stale);
    /// `objects` and `quota` are only touched when a chat starts.
    pub fn tick(&mut self, dt: f32, now: f64, reals: [Real; N], objects: Option<&Value>, quota: Option<&Value>) {
        let dt = dt.clamp(0., 0.1);
        // who is crowded (another outside within 50) and who is right behind another walking the same way (within 40)
        let mut crowd = [false; N];
        let mut tailing = [false; N];
        for i in 0..N { for j in 0..N {
            if i == j { continue; }
            let (a, b) = (&self.d[i], &self.d[j]);
            if a.mode != Mode::Out || b.mode != Mode::Out { continue; }
            let dx = b.x - a.x;
            if dx.abs() < 50. { crowd[i] = true; }
            if a.st == St::Walk && b.dir == a.dir && dx * a.dir > 0. && dx * a.dir < 40. && b.st != St::Chat { tailing[i] = true; }
        }}
        let req = self.req;
        for i in 0..N {
            let r0 = self.rand(); let r1 = self.rand();
            let d = &mut self.d[i];
            // Kasım's playmate (kasim/street.rs): out of a stroll / a look into the window into the game, and back
            let mine = req.filter(|r| r.i == i);
            if mine.is_some() && d.mode == Mode::Out && matches!(d.st, St::Walk | St::Look) && !d.want_in && d.real != Real::Blocked { d.st = St::Play; }
            if d.st == St::Play && mine.is_none() { d.st = St::Walk; d.next = 6. + r0 * 8.; }
            d.pm = false;
            d.t += dt; d.next -= dt;
            d.real = reals[i];
            let want_in = d.real == Real::Working;
            if want_in != d.want_in { d.want_in = want_in; d.want_at = now; }
            let settled = now - d.want_at > 3.;                  // a 3 s flicker in the feed doesn't send him walking
            let held = d.st == St::Chat || d.st == St::Board;
            if !held {
                d.mode = match (d.mode, want_in, settled) {
                    (Mode::Out, true, true) => { d.st = St::Walk; d.go_bell = false; d.look_t = 0.; Mode::ToDoor }
                    (Mode::ToDoor, false, _) => Mode::Out,
                    (Mode::InWalk | Mode::Seat, false, true) => Mode::InBack,
                    (Mode::InBack, true, _) => Mode::InWalk,
                    (Mode::Enter, false, true) => Mode::Exit,
                    (Mode::Exit, true, true) => Mode::Enter,
                    (m, _, _) => m,
                };
            }
            let step = |d: &mut Dwarf, to: f32, v: f32| -> bool {
                let dx = to - d.x;
                if dx.abs() <= v * dt { d.x = to; return true; }
                d.dir = dx.signum(); d.x += d.dir * v * dt; false
            };
            match d.mode {
                _ if d.st == St::Board => {}                     // holding the board up for you: he stands still (dwarfs.js 'board')
                Mode::ToDoor => { if step(d, DOOR_X, d.speed * 1.5) { d.mode = Mode::Enter; } d.phase += dt * d.speed * 1.5 / 7.; }
                Mode::Enter => { d.lane = (d.lane - 24. * dt).max(d.in_lane); if d.lane == d.in_lane { d.mode = Mode::InWalk; } d.phase += dt * 24. / 5.; }
                Mode::Exit => {
                    d.lane = (d.lane + 24. * dt).min(d.home);
                    if d.lane == d.home { d.mode = Mode::Out; d.st = St::Walk; d.dir = 1.; d.next = 8.; }
                    d.phase += dt * 24. / 5.;
                }
                Mode::InWalk | Mode::InBack => {
                    let to = if d.mode == Mode::InWalk { d.seat_x } else { DOOR_X };
                    if step(d, to, d.speed * 0.9) { d.mode = if d.mode == Mode::InWalk { Mode::Seat } else { Mode::Exit }; }
                    d.phase += dt * d.speed * 0.9 / 5.;
                }
                Mode::Seat => {}
                Mode::Out if d.st == St::Chat => {}
                Mode::Out if d.st == St::Play && d.real != Real::Blocked => {
                    if let Some(r) = mine {
                        if step(d, r.to, d.speed * 1.3) { d.dir = if r.face < d.x { -1. } else { 1. }; }
                        else { d.pm = true; d.phase += dt * d.speed * 1.3 / 7.; }
                    }
                }
                Mode::Out => {
                    if d.real == Real::Blocked {                 // waiting on the owner: go stand by the bell
                        if (d.x - BELL_X).abs() > 6. { d.st = St::Walk; d.dir = if d.x < BELL_X { 1. } else { -1. }; d.go_bell = true; }
                        else { d.st = St::Look; d.look_t = 1e9; d.go_bell = false; }
                    } else if d.go_bell || d.look_t > 1e8 { d.go_bell = false; d.st = St::Walk; d.look_t = 0.; d.next = 8.; }
                    if d.st == St::Walk {
                        d.x += d.dir * d.speed * dt;
                        if d.go_bell && (d.x - BELL_X).abs() < 4. { d.x = BELL_X; }
                        if d.x > X1 { d.dir = -1.; } else if d.x < X0 { d.dir = 1.; }
                        if !d.go_bell && d.next < 0. && d.x > 700. && d.x < 1800. && !crowd[i] { d.st = St::Look; d.look_t = 3. + r0 * 3.; }
                        // personal space (owner's QA 2026-12-03: three of them stacked on one spot): close behind
                        // another one going the same way -> stop and look into the window for a moment
                        if tailing[i] && !d.go_bell { d.st = St::Look; d.look_t = 1.5 + r0 * 2.5; d.next = 6. + r1 * 8.; }
                        d.phase += dt * d.speed / 7.;
                    } else {                                     // stopped: look into the shop window
                        d.look_t -= dt as f64 as f32;
                        if d.look_t < 0. { d.st = St::Walk; d.next = 10. + r0 * 18.; if r1 < 0.4 { d.dir = -d.dir; } }
                    }
                }
            }
            if d.phase > TAU * 64. { d.phase -= TAU * 64.; }
            let walking = d.st != St::Board && (matches!(d.mode, Mode::ToDoor | Mode::Enter | Mode::Exit | Mode::InWalk | Mode::InBack) || (d.mode == Mode::Out && d.st == St::Walk) || d.pm);
            let show_tag = d.mode == Mode::Out && !walking && d.st != St::Board && d.st != St::Chat && d.st != St::Play;   // the bubble carries the name (dwarfs.js)
            d.tag_a = lerp(d.tag_a, if show_tag { 0.9 } else { 0. }, (dt * 3.).min(1.));
        }
        // a wave for Kasım when one of them strolls past him on the pavement (once a minute each)
        for cx in self.cat_x.into_iter().flatten() {
            for d in self.d.iter_mut() {
                if d.mode == Mode::Out && d.st == St::Walk && (d.x - cx).abs() < 45. && now - d.cat_wave > 60. { d.cat_wave = now; d.wave_until = now + 1.6; }
            }
        }
        if self.say.as_ref().is_some_and(|s| now - s.1 > CHAT_LINE + 0.6) { self.say = None; }
        // greet when passing; now and then (cooldown per pair) one line each, from real data
        for i in 0..N { for j in i + 1..N {
            let (a, b) = (&self.d[i], &self.d[j]);
            if (a.x - b.x).abs() < 40. && a.mode == Mode::Out && b.mode == Mode::Out && a.st == St::Walk && b.st == St::Walk
                && a.dir != b.dir && now > a.greeted_until && now > b.greeted_until {
                let chat_ok = self.chat.is_none() && !self.board && !a.go_bell && !b.go_bell && !a.want_in && !b.want_in && now - self.last_chat[i][j] >= CHAT_COOL;
                for k in [i, j] { self.d[k].greeted_until = now + 4.; self.d[k].wave_until = now + 0.7; }
                if chat_ok {
                    self.last_chat[i][j] = now;
                    let la = self.line_for(i, objects, quota); let lb = self.line_for(j, objects, quota);
                    self.d[i].st = St::Chat; self.d[j].st = St::Chat;
                    self.chat = Some(Chat { a: i, b: j, t0: now, lines: [la.into(), lb.into()] });
                }
            }
        }}
        self.tick_minis(dt);
        if let Some(ch) = &self.chat {
            let e = now - ch.t0;
            if self.board || self.d[ch.a].st != St::Chat || self.d[ch.b].st != St::Chat || e > CHAT_LINE * 2. + 0.3 {
                let (a, b) = (ch.a, ch.b);
                for k in [a, b] { if self.d[k].st == St::Chat { let r = self.rand(); self.d[k].st = St::Walk; self.d[k].next = 6. + r * 8.; } }
                self.chat = None;
            }
        }
    }

    fn line_for(&mut self, i: usize, objects: Option<&Value>, quota: Option<&Value>) -> String {
        let (r0, r1) = (self.rand(), self.rand());
        let d = &self.d[i];
        let ql = quota.filter(|_| !d.qkey.is_empty()).and_then(|q| q.get(d.qkey)).and_then(|q| quota_line(q, d.qkey, r1));
        let sl = objects.and_then(|o| o.get(d.sid)).map(scene_lines).unwrap_or_default();
        if let Some(q) = ql { if r0 < 0.6 || sl.is_empty() { return q; } }
        if !sl.is_empty() { return sl[((r1 * sl.len() as f32) as usize).min(sl.len() - 1)].clone(); }
        ["evening.", "quiet night.", "hm."][((r1 * 3.) as usize).min(2)].into()   // nothing real to say: no numbers
    }

    /// the ceiling lights now: the darkness map and its level (0 on .. 1 off); inside the shop they sit in that light
    pub fn set_light(&mut self, maps: Arc<crate::lights::Maps>, level: f32) { self.light = Some((maps, level)); }

    /// paint all dwarfs onto `root` (painting coordinates mapped through `v`). Call after the shop, before the vignette.
    /// `cat` = Kasım off the counter (kasim/street.rs): his lane and how to draw him, put into the street's depth order
    pub fn paint<'a>(&self, mut root: Div, v: View, now: f64, cats: Vec<(f32, Box<dyn FnOnce(Div) -> Div + 'a>)>) -> Div {
        let lanes: Vec<f32> = cats.iter().map(|c| c.0).collect();
        let mut cats: Vec<Option<Box<dyn FnOnce(Div) -> Div + 'a>>> = cats.into_iter().map(|c| Some(c.1)).collect();
        let g = &self.geo;
        // a sprite with its feet at (x, y), drawn k times its baked size
        let sprite = |a: &Atlas, cell: usize, flip: bool, x: f32, y: f32, k: f32, alpha: f32| {
            let c = &a.cells[cell];
            let lx = if flip { g.cw - c.ox - c.w - (g.cw - g.ax) } else { c.ox - g.ax };   // box left, relative to the feet
            img(c.img[flip as usize].clone()).object_fit(ObjectFit::Fill).absolute()
                .left(px(v.ox + (x + lx * k) * v.s)).top(px(v.oy + (y + (c.oy - g.ay) * k) * v.s))
                .w(px(c.w * k * v.s)).h(px(c.h * k * v.s)).opacity(alpha)
        };
        // the room's darkness over an inside sprite: its silhouette at a * level (a sampled at mid-body), times `inside`
        let sil = |a: &Atlas, cell: usize, flip: bool, x: f32, y: f32, k: f32, inside: f32| {
            let (maps, level) = self.light.as_ref()?;
            let c = &a.cells[cell];
            let im = c.sil[flip as usize].clone()?;
            let op = maps.dark_at(x, y - 40. * k) * level * inside;
            if op < 0.01 { return None; }
            let lx = if flip { g.cw - c.ox - c.w - (g.cw - g.ax) } else { c.ox - g.ax };
            Some(img(im).object_fit(ObjectFit::Fill).absolute()
                .left(px(v.ox + (x + lx * k) * v.s)).top(px(v.oy + (y + (c.oy - g.ay) * k) * v.s))
                .w(px(c.w * k * v.s)).h(px(c.h * k * v.s)).opacity(op.min(1.)))
        };
        // a full-window layer cut at plate y = clip (the window sill hides feet once inside)
        let clip_layer = |clip: f32| div().absolute().left_0().top_0().w(px(v.w)).h(px(v.oy + clip * v.s)).overflow_hidden();
        let frame = |d: &Dwarf| ((d.phase.rem_euclid(TAU) / TAU * 8.) as usize).min(7);
        let p_of = |d: &Dwarf| ((d.home - d.lane) / (d.home - d.in_lane)).clamp(0., 1.);

        // 1) inside walkers and the door passage (behind the desks)
        for (i, d) in self.d.iter().enumerate() {
            let cell = match d.mode { Mode::InWalk | Mode::InBack => INWALK + frame(d), Mode::Enter => AWAY + frame(d), Mode::Exit => TOWARD + frame(d), _ => continue };
            let p = p_of(d); let k = lerp(1., IN_K, p);
            let flip = matches!(d.mode, Mode::InWalk | Mode::InBack) && d.dir < 0.;
            let mut layer = clip_layer(SILL.max(d.lane + 8.));
            if p < 1. { layer = layer.child(sprite(&self.atlas[i], SHADOW, false, d.x, d.lane, k, 1. - p)); }
            root = root.child(layer.child(sprite(&self.atlas[i], cell, flip, d.x, d.lane, k, 1.)).children(sil(&self.atlas[i], cell, flip, d.x, d.lane, k, p)));
        }
        // 2) the empty desks, 3) dwarfs at their desks (desk baked in front of them)
        let mut desks = clip_layer(SILL);
        for (i, d) in self.d.iter().enumerate() {
            if d.mode == Mode::Seat {
                let ty = (d.t * 11.).sin();
                let cell = SIT + if ty > 0.33 { 0 } else if ty < -0.33 { 1 } else { 2 };
                desks = desks.child(sprite(&self.atlas[i], cell, false, d.seat_x, d.in_lane, IN_K, 1.)).children(sil(&self.atlas[i], cell, false, d.seat_x, d.in_lane, IN_K, 1.));
            } else {
                desks = desks.child(sprite(&self.atlas[i], DESK, false, d.seat_x, IN_LANE, IN_K, 1.)).children(sil(&self.atlas[i], DESK, false, d.seat_x, IN_LANE, IN_K, 1.));
            }
        }
        root = root.child(desks);
        // a mini: the parent's sprites at MINI_K x his inside scale; fast legs while it runs, a small bob when it stops
        let mini = |m: &Mini| {
            let pd = &self.d[m.w.parent];
            let a = &self.atlas[m.w.parent];
            let inside = p_of(pd) > 0.5;
            let k = m.cs / pd.scale;
            let f = ((m.phase.rem_euclid(TAU) / TAU * 8.) as usize).min(7);
            let (cell, flip, bob) = if m.moving { (if inside { INWALK } else { WALK } + f, m.dir < 0., 0.) }
                                    else if inside { (INWALK, m.dir < 0., m.phase.sin().abs() * 1.5 * m.cs) }
                                    else { (FRONT, false, m.phase.sin().abs() * 1.5 * m.cs) };
            sprite(a, cell, flip, m.x, m.lane - bob, k, 1.)
        };
        // 3b) minis of a dwarf who is (partly) inside: behind the street, in front of the desks, cut by his sill line
        for (i, d) in self.d.iter().enumerate() {
            if p_of(d) <= 0. || !self.minis.iter().any(|m| m.w.parent == i && m.cs > 0.001) { continue; }
            let clip = SILL + (d.lane - d.in_lane) * (d.home + 10. - SILL) / (d.home - d.in_lane);
            let mut layer = clip_layer(clip);
            for m in self.minis.iter().filter(|m| m.w.parent == i && m.cs > 0.001) {
                layer = layer.child(mini(m));
                // inside (and not running on the street sprites): the room's light over it too
                if p_of(d) > 0.5 {
                    let f = ((m.phase.rem_euclid(TAU) / TAU * 8.) as usize).min(7);
                    let (cell, flip) = if m.moving { (INWALK + f, m.dir < 0.) } else { (INWALK, m.dir < 0.) };
                    let bob = if m.moving { 0. } else { m.phase.sin().abs() * 1.5 * m.cs };
                    layer = layer.children(sil(&self.atlas[i], cell, flip, m.x, m.lane - bob, m.cs / d.scale, p_of(d)));
                }
            }
            root = root.child(layer);
        }
        // 4) the street, far lane first: the three of them and the minis of whoever is outside, one depth order
        let mut order = [(0f32, 0u8, 0u8); N + N * MINI_MAX + 8];
        let mut n = 0;
        for (i, d) in self.d.iter().enumerate() { order[n] = (d.lane, 0, i as u8); n += 1; }
        for (j, m) in self.minis.iter().enumerate() {
            if n == order.len() { break; }
            if m.cs > 0.001 && p_of(&self.d[m.w.parent]) <= 0. { order[n] = (m.lane + 0.5, 1, j as u8); n += 1; }
        }
        for (ci, &l) in lanes.iter().enumerate() { if n < order.len() { order[n] = (l, 2, ci as u8); n += 1; } }
        order[..n].sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        for &(_, kind, i) in &order[..n] {
            let i = i as usize;
            if kind == 2 { if let Some(f) = cats.get_mut(i).and_then(|c| c.take()) { root = f(root); } continue; }
            if kind == 1 {
                let m = &self.minis[i];
                let pd = &self.d[m.w.parent];
                // shadow only while the parent is out on the street (dwarfs.js)
                if pd.mode == Mode::Out { root = root.child(sprite(&self.atlas[m.w.parent], SHADOW, false, m.x, m.lane, m.cs / pd.scale, m.grow)); }
                root = root.child(mini(m));
                continue;
            }
            let d = &self.d[i];
            if !matches!(d.mode, Mode::Out | Mode::ToDoor) { continue; }
            let (cell, flip) = match (d.mode, d.st) {
                (Mode::Out, St::Look) => (LOOK, false),
                (Mode::Out, St::Play) if d.pm => (WALK + frame(d), d.dir < 0.),
                (Mode::Out, St::Play) => match self.req.map(|r| r.pose) {
                    Some(crate::kasim::MatePose::Throw) => (WAVEWALK + 2, d.dir < 0.),
                    Some(crate::kasim::MatePose::Catch) => (FRONT, false),
                    _ => (SIDE, d.dir < 0.),
                },
                (_, St::Board) => (FRONT, false),
                (Mode::Out, St::Chat) => {
                    let other = self.chat.as_ref().map(|c| if c.a == i { c.b } else { c.a }).map(|o| self.d[o].x).unwrap_or(d.x + d.dir);
                    (SIDE, other < d.x)
                }
                _ => (if now < d.wave_until { WAVEWALK } else { WALK } + frame(d), d.dir < 0.),
            };
            root = root.child(sprite(&self.atlas[i], SHADOW, false, d.x, d.lane, 1., 1.))
                       .child(sprite(&self.atlas[i], cell, flip, d.x, d.lane, 1., 1.));
        }
        for f in cats.iter_mut().filter_map(|c| c.take()) { root = f(root); }
        // name tags while they stand outside: just over the hat (measured from the sprite, so every dwarf's tag sits
        // the same gap above his own head; owner's QA 2026-12-03: the fixed heights left Hermes' on the X display and
        // others floating at the counter), and stepped up when two tags would overlap
        let mut placed: Vec<(f32, f32)> = Vec::with_capacity(N);
        let mut order: Vec<usize> = (0..N).filter(|&i| self.d[i].tag_a >= 0.02).collect();
        order.sort_by(|&a, &b| self.d[b].lane.total_cmp(&self.d[a].lane));      // near lane first: it keeps its place
        for i in order {
            let d = &self.d[i];
            let a = &self.atlas[i];
            let head = g.ay - a.cells[LOOK].oy.min(a.cells[FRONT].oy);          // feet to hat tip, painting units
            let fs = 11.2 * d.scale;
            let mut cy = d.lane - head - 9.;
            while placed.iter().any(|&(x, y)| (x - d.x).abs() < 70. && (y - cy).abs() < fs * 1.25) { cy -= fs * 1.3; }
            placed.push((d.x, cy));
            let cx = d.x;
            let _ = d.tag_y;
            let tag = |dx: f32, dy: f32, col: Hsla| div().absolute().left(px(v.ox + (cx - 60. + dx) * v.s)).top(px(v.oy + (cy - fs * 0.75 + dy) * v.s))
                .w(px(120. * v.s)).flex().justify_center().text_size(px(fs * v.s)).font_family("Oswald").font_weight(FontWeight::SEMIBOLD)
                .text_color(col).whitespace_nowrap().child(d.upper.clone());
            root = root.child(tag(0.4, 0.4, c(10, 14, 12, 0.55 * d.tag_a))).child(tag(0., 0., Hsla { a: d.tag_a, ..d.tag }));
        }
        // a speech bubble over a dwarf's hat: his name, one line; a = fade (0..1)
        let bubble = |root: Div, i: usize, line: SharedString, a: f32| {
            let d = &self.d[i];
            let k = v.s / (1920. / 1290.);                    // CSS px in the web layer -> this window
            let sx = (v.ox + d.x * v.s).clamp(130. * k, v.w - 130. * k);
            let sy = v.oy + (d.lane - 158. * d.scale) * v.s + 6. * (1. - a) * k;   // just over the hat tip like the web (lane - 158*cs): below the panes; slides up 6 px as it fades in
            let b = div().flex().flex_col().items_center()
                .child(div().flex().items_baseline().px(px(10. * k)).pt(px(5. * k)).pb(px(6. * k)).rounded(px(9. * k))
                    .bg(c(239, 232, 207, a)).border_1().border_color(c(43, 38, 28, 0.25 * a)).shadow_md().whitespace_nowrap()
                    .child(div().mr(px(6. * k)).text_size(px(9.5 * k)).font_family("Oswald").font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(122, 103, 72, a)).child(d.upper.clone()))
                    .child(div().text_size(px(12.5 * k)).font_family("Liberation Serif").italic().text_color(c(43, 38, 28, a)).child(line)))
                .child(div().w(px(9. * k)).h(px(5. * k)).bg(c(239, 232, 207, a)));
            root.child(div().absolute().left(px(sx - 300. * k)).top(px(sy - 80. * k)).w(px(600. * k)).h(px(80. * k))
                .flex().flex_col().justify_end().items_center().child(b))
        };
        // the chat: one line each, wall-clock timed, fading in and out
        if let Some(ch) = &self.chat {
            let e = now - ch.t0;
            for (n, &i) in [ch.a, ch.b].iter().enumerate() {
                let (t0, t1) = (CHAT_LINE * n as f64, CHAT_LINE * (n + 1) as f64);
                let a = (((e - t0) / 0.35).min((t1 - e) / 0.35)).clamp(0., 1.) as f32;
                if a <= 0. { continue; }
                root = bubble(root, i, ch.lines[n].clone(), a);
            }
        }
        // Kasım's playmate says something (kasim/street.rs)
        if let Some((i, t0, line)) = &self.say && self.chat.as_ref().is_none_or(|c| c.a != *i && c.b != *i) {
            let e = now - t0;
            let a = ((e / 0.35).min((CHAT_LINE + 0.4 - e) / 0.35)).clamp(0., 1.) as f32;
            if a > 0. { root = bubble(root, *i, line.clone(), a); }
        }
        root
    }
}

fn left(t: f64) -> String {
    let s = (t - unix_now()).max(0.) as i64;
    let (d, h, m) = (s / 86400, (s % 86400) / 3600, (s % 3600) / 60);
    if d > 0 { format!("{d}d {h}h") } else if h > 0 { format!("{h}h {m}m") } else { format!("{m}m") }
}

/// dwarfs.js quotaLine(): the real meter, or that it isn't answering; never a made-up number.
fn quota_line(q: &Value, qkey: &str, r: f32) -> Option<String> {
    let svc_full = q.get("service").and_then(|v| v.as_str()).unwrap_or(qkey);
    let svc = match svc_full.find('(') { Some(i) => svc_full[..i].trim(), None => svc_full.trim() };
    let at = q.get("at").and_then(|v| v.as_f64());
    if q.get("ok").and_then(|v| v.as_bool()) == Some(false) || at.is_none_or(|a| unix_now() - a > 3600.) {
        return Some(format!("my {svc} meter isn't answering."));
    }
    if q.get("limitReached").and_then(|v| v.as_bool()) == Some(true) { return Some(format!("{svc} limit reached.")); }
    let ws: Vec<(&str, f64, Option<f64>)> = q.get("windows")?.as_array()?.iter().filter_map(|w| {
        let used = w.get("used")?.as_f64().filter(|u| u.is_finite())?;
        Some((w.get("label").and_then(|v| v.as_str()).unwrap_or(""), used, w.get("resets").and_then(|v| v.as_f64())))
    }).collect();
    if ws.is_empty() { return None; }
    let top = *ws.iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let w = if top.1 > 0. { top } else { ws[((r * ws.len() as f32) as usize).min(ws.len() - 1)] };
    let name = match w.0.find('·') {
        Some(i) => format!("{} {}", w.0[..i].trim_end(), w.0[i + '·'.len_utf8()..].trim_start()),
        None => format!("{svc} {}", w.0),
    };
    let name = match (name.find("Weekly"), name.find("5-hour")) {
        (Some(a), b) if b.is_none_or(|b| a < b) => name.replacen("Weekly", "weekly", 1),
        _ => name,
    };
    let resets = w.2.map(|t| format!(", resets in {}", left(t))).unwrap_or_default();
    Some(format!("{name} at {}%{resets}.", w.1.round() as i64))
}

/// dwarfs.js sceneLines(): what scene.json says about him.
fn scene_lines(o: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let ss = o.get("sessions").and_then(|v| v.as_array());
    let n = |st: &str| ss.map(|a| a.iter().filter(|s| s.get("state").and_then(|v| v.as_str()) == Some(st)).count()).unwrap_or(0);
    let state = o.get("state").and_then(|v| v.as_str()).unwrap_or("unknown");
    let w = n("working");
    if w > 0 { out.push(format!("{w} session{} working.", if w == 1 { "" } else { "s" })); }
    if state == "blocked" || n("blocked") > 0 { out.push("waiting on the owner.".into()); }
    match state { "idle" => out.push("nothing on my desk.".into()), "absent" => out.push("not clocked in tonight.".into()),
                  "done" => out.push("all done.".into()), _ => {} }
    if let Some(m) = o.get("model").and_then(|v| v.as_str()).filter(|m| !m.is_empty()) { out.push(format!("on {m}.")); }
    let p = o.get("processes").and_then(|v| v.as_u64()).unwrap_or(0);
    if p > 0 && o.get("workers").is_some() { out.push(format!("{p} worker{} running.", if p == 1 { "" } else { "s" })); }
    if let Some(r) = o.get("runs").and_then(|v| v.as_array()).and_then(|a| a.first()) {
        let secs = r.get("seconds").and_then(|v| v.as_u64());
        out.push(match secs { Some(s) => format!("last run took {s} s."), None => "ran a job lately.".into() });
    }
    out
}

pub fn real_of(o: Option<&Value>) -> Real {
    match o.and_then(|o| o.get("state")).and_then(|v| v.as_str()) { Some("working") => Real::Working, Some("blocked") => Real::Blocked, _ => Real::Other }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quota_lines_are_real_or_silent() {
        let now = unix_now();
        let q: Value = serde_json::json!({"service": "Gemini (agy)", "ok": true, "at": now,
            "windows": [{"label": "Gemini · Weekly", "used": 30.1, "resets": null}, {"label": "Gemini · 5-hour", "used": 0.0}]});
        assert_eq!(quota_line(&q, "gemini", 0.).unwrap(), "Gemini weekly at 30%.");
        let stale: Value = serde_json::json!({"service": "Claude", "ok": false, "at": now, "windows": []});
        assert_eq!(quota_line(&stale, "claude", 0.).unwrap(), "my Claude meter isn't answering.");
        let empty: Value = serde_json::json!({"service": "Codex", "ok": true, "at": now, "windows": [{"label": "5-hour", "used": null}]});
        assert!(quota_line(&empty, "codex", 0.).is_none());
    }
}
