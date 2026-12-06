//! The man at the counter, alive: he types on a typewriter while the owner (or a wall terminal) is busy.
//! Sprites are baked offline (tools/typist_plate.py -> bake_typist.mjs -> typist_compose.py): his painted body cut out
//! of the plate and warped pose by pose, the typewriter / carriage / paper / his sleeves and hands from three.js.
//! Signal = crate::activity (real events only). He types while there was activity in the last ~1.2 s, a little
//! faster when the events come faster; every keystroke frame steps the carriage; Enter / a newline burst / the end of
//! the line = a carriage return with his left hand and a line feed on the paper. Otherwise he stands and breathes.
//! Per frame: atomic loads, arithmetic and Arc clones only.
use gpui::{Div, ObjectFit, RenderImage, StyledImage, div, img, prelude::*, px};
use image::{Frame, imageops};
use serde_json::Value;
use std::{path::Path, sync::Arc};
use crate::{activity, kasim::ManPose, lights::Maps};

/// one sprite, cropped to its opaque box plus a 2-px transparent margin: plate position (top-left) and size in plate
/// units; three variants tinted for the ceiling lights on / half / off (lights.rs)
#[derive(Clone)]
pub(crate) struct Sprite { img: [Arc<RenderImage>; 3], x: f32, y: f32, w: f32, h: f32 }
/// gpui packs sprites into its atlas with no gap and samples them linearly: a sprite whose opaque pixels touch its
/// box edge picks up a 1-px line of its atlas neighbour (the flickering dark line at the coat edge, v1). Every
/// sprite gets this much transparent margin.
const PAD: u32 = 2;

const CHARS: f32 = 24.;            // keystrokes per line (carriage travel / step)
const HOLD: u64 = 1200;            // ms of quiet before he stops
const LEAN: f32 = 0.16;            // s to settle onto / off the keys
const CR_T: f32 = 0.78;            // s for a carriage return
const FEED_MIN: f32 = 0.4;         // carriage position from which a PTY newline is worth a return

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode { Idle, Lean { t: f32, on: bool }, Typing, Cr { t: f32, c0: f32, fed: bool } }

pub struct Typist {
    base: Vec<Sprite>, carriage: Sprite, paper: Vec<Sprite>,
    arm_idle: Sprite, arm_reach: Sprite, arm_type: Vec<Sprite>, arm_cr: Vec<Sprite>,
    body_idle: Vec<Sprite>, body_lean: Vec<Sprite>, body_type: Vec<Sprite>, body_cr: Vec<Sprite>,
    mullion: Sprite, lamp: Option<Sprite>,
    pet: Option<PetSprites>,             // Kasım on the radio, the man pets him (assets/kasim pet_body + pet_arm)
    travel: (f32, f32), #[allow(dead_code)] cr_c: [f32; 8], down: [bool; 8],
    #[allow(dead_code)] pub shoulder: (f32, f32), #[allow(dead_code)] pub head: (f32, f32),   // for the lever arm / notes (main.rs, overlays.rs use the same numbers)
    // state
    seen: (u32, u32, u32), pending: f32, cr_pending: bool, rate: f32,
    mode: Mode, phase: f32, frame: usize, car: f32, paper_n: usize, strike_left: f32, base_k: usize, rng: u32, t: f32,
    pub strikes: u64, pub returns: u64,
    /// Kasım (kasim.rs): `hold` = the cat is on / at the machine or being petted: the man does not type (his hands
    /// come off the keys, pending keystrokes wait); `man` = his pet pose this frame (replaces his arm + body cells)
    pub hold: bool, pub man: Option<ManPose>,
    cat_pending: u32, cat_t: f32,        // keys the cat pressed, struck one by one
}

/// the man's petting cells (atlas.json "pet"): body turn0, turn1, pet0..11; arm behind rest_r, wd0, wd1; arm in front
/// reach0..3, pet0..11
struct PetSprites { body: Vec<Sprite>, behind: Vec<Sprite>, front: Vec<Sprite> }
/// one cell of pet_arm.png: rect x, y, w, h (atlas px) drawn with its top-left at plate (px, py)
fn arm_cell(at: &image::RgbaImage, sec: &Value, name: &str, maps: Option<&Maps>, levels: [f32; 3]) -> Option<Sprite> {
    let ppu = sec.get("ppu")?.as_f64()? as f32;
    let c = sec["cells"].get(name)?;
    let g = |k: &str| c.get(k).and_then(|v| v.as_f64());
    let (x, y, w, h) = (g("x")? as u32, g("y")? as u32, g("w")? as u32, g("h")? as u32);
    if x + w > at.width() || y + h > at.height() || w == 0 || h == 0 { return None; }
    let im = padded(&imageops::crop_imm(at, x, y, w, h).to_image());
    let (px_, py_) = (g("px")? as f32 - PAD as f32 / ppu, g("py")? as f32 - PAD as f32 / ppu);
    let (sw, sh) = (im.width() as f32 / ppu, im.height() as f32 / ppu);
    Some(Sprite { img: variants(im, px_, py_, ppu, maps, levels, Lit::Room), x: px_, y: py_, w: sw, h: sh })
}
fn load_pet(assets: &Path, maps: Option<&Maps>, levels: [f32; 3]) -> Option<PetSprites> {
    let dir = crate::kasim::cat_dir(assets);              // the man pets whichever cat lives here (Kasım / Neo)
    let meta: Value = serde_json::from_slice(&std::fs::read(dir.join("atlas.json")).ok()?).ok()?;
    let pet = &meta["pet"];
    let bd = image::open(dir.join(pet["body"]["file"].as_str()?)).ok()?.into_rgba8();
    let ar = image::open(dir.join(pet["arm"]["file"].as_str()?)).ok()?.into_rgba8();
    let b = |n: &str| cell(&bd, &pet["body"], n, maps, levels, Lit::Backlit);
    let a = |n: &str| arm_cell(&ar, &pet["arm"], n, maps, levels);
    let mut body = vec![b("turn0")?, b("turn1")?];
    for i in 0..12 { body.push(b(&format!("pet{i}"))?); }
    let behind = vec![a("rest_r")?, a("wd0")?, a("wd1")?];
    let mut front = Vec::new();
    for i in 0..4 { front.push(a(&format!("reach{i}"))?); }
    for i in 0..12 { front.push(a(&format!("pet{i}"))?); }
    Some(PetSprites { body, behind, front })
}

fn mk(im: image::RgbaImage) -> Arc<RenderImage> {
    let mut m = im;
    for p in m.chunks_exact_mut(4) { p.swap(0, 2); }                   // gpui wants BGRA, straight alpha
    Arc::new(RenderImage::new(vec![Frame::new(m)]))
}
/// how a sprite takes the room's light (lights.rs)
#[derive(Clone, Copy)]
enum Lit { Room, Backlit, Lamp }
/// the man's back: ambient sampled here (plate), warm rim right of this x
const AMB_AT: (f32, f32) = (960., 640.);
const RIM_X: f32 = 985.;
const RIM_Y: (f32, f32) = (612., 688.);      // shoulders .. counter top
/// the three light variants of a padded sprite at plate (x, y)
fn variants(im: image::RgbaImage, x: f32, y: f32, ppu: f32, maps: Option<&Maps>, levels: [f32; 3], lit: Lit) -> [Arc<RenderImage>; 3] {
    let Some(m) = maps else { let a = mk(im); return [a.clone(), a.clone(), a]; };
    if let Lit::Lamp = lit { let a = mk(im); return [a.clone(), a.clone(), a]; }   // the lamp is its own light
    levels.map(|l| {
        let mut c = im.clone();
        match lit { Lit::Backlit => m.tint_backlit(&mut c, x, y, ppu, l, AMB_AT, RIM_X, RIM_Y), _ => m.tint(&mut c, x, y, ppu, l) }
        mk(c)
    })
}
/// a sprite at window rect (l, t, w, h), clipped 1 px inside its box. The box edge is the PAD margin (transparent),
/// but gpui samples the shared atlas linearly with no gutter: when a sprite is magnified (the ppu-1 body and
/// mullion: 1.49 screen px per texel) the outermost screen column still takes ~16 % of the atlas neighbour's edge
/// texel. When that neighbour is opaque (a live VNC frame lands next to it now and then) a dark 1-px line flickers at
/// the box edge, above his shoulder and down the coat (v1 bug). The clip drops that column; the pad keeps it empty.
pub(crate) fn inset(im: &Arc<RenderImage>, l: f32, t: f32, w: f32, h: f32) -> gpui::Div {
    const I: f32 = 1.;
    div().absolute().left(px(l + I)).top(px(t + I)).w(px((w - 2. * I).max(0.))).h(px((h - 2. * I).max(0.))).overflow_hidden()
        .child(img(im.clone()).object_fit(ObjectFit::Fill).absolute().left(px(-I)).top(px(-I)).w(px(w)).h(px(h)))
}
fn padded(im: &image::RgbaImage) -> image::RgbaImage {
    let (w, h) = im.dimensions();
    let mut out = image::RgbaImage::new(w + 2 * PAD, h + 2 * PAD);
    imageops::replace(&mut out, im, PAD as i64, PAD as i64);
    out
}
/// cut cell `name` out of an atlas, tight around its visible pixels
fn cell(at: &image::RgbaImage, sec: &Value, name: &str, maps: Option<&Maps>, levels: [f32; 3], lit: Lit) -> Option<Sprite> {
    let ppu = sec.get("ppu")?.as_f64()? as f32;
    let (cw, ch) = (sec["cell"][0].as_u64()? as u32, sec["cell"][1].as_u64()? as u32);
    let (ox, oy) = (sec["origin"][0].as_f64()? as f32, sec["origin"][1].as_f64()? as f32);
    let xy = sec["cells"].get(name)?;
    let (x, y) = (xy[0].as_u64()? as u32, xy[1].as_u64()? as u32);
    let (mut x0, mut y0, mut x1, mut y1) = (cw, ch, 0, 0);
    for yy in 0..ch { for xx in 0..cw { if at.get_pixel(x + xx, y + yy)[3] > 0 { x0 = x0.min(xx); y0 = y0.min(yy); x1 = x1.max(xx + 1); y1 = y1.max(yy + 1); } } }
    if x1 <= x0 { (x0, y0, x1, y1) = (0, 0, 1, 1); }
    let im = padded(&imageops::crop_imm(at, x + x0, y + y0, x1 - x0, y1 - y0).to_image());
    let (px_, py_) = (ox + (x0 as f32 - PAD as f32) / ppu, oy + (y0 as f32 - PAD as f32) / ppu);
    let (w, h) = (im.width() as f32 / ppu, im.height() as f32 / ppu);
    Some(Sprite { img: variants(im, px_, py_, ppu, maps, levels, lit), x: px_, y: py_, w, h })
}

impl Typist {
    /// `maps` = the room's light layers (None: one untinted variant); `levels` = darkness of the three variants
    pub fn new(assets: &Path, maps: Option<&Maps>, levels: [f32; 3]) -> Option<Self> {
        let dir = assets.join("typist");
        let meta: Value = serde_json::from_slice(&std::fs::read(dir.join("atlas.json")).ok()?).ok()?;
        let tw = image::open(dir.join(meta["tw"]["file"].as_str()?)).ok()?.into_rgba8();
        let bd = image::open(dir.join(meta["body"]["file"].as_str()?)).ok()?.into_rgba8();
        let (ts, bs) = (&meta["tw"], &meta["body"]);
        let t = |n: &str| cell(&tw, ts, n, maps, levels, Lit::Room);
        let b = |n: &str| cell(&bd, bs, n, maps, levels, Lit::Backlit);
        let many = |f: &dyn Fn(&str) -> Option<Sprite>, pre: &str, n: usize| (0..n).map(|i| f(&format!("{pre}{i}"))).collect::<Option<Vec<_>>>();
        let mu = image::open(dir.join(meta["mullion"]["file"].as_str()?)).ok()?.into_rgba8();
        let mu = padded(&mu);
        let (mw, mh) = mu.dimensions();
        let (mx, my) = (meta["mullion"]["origin"][0].as_f64()? as f32 - PAD as f32, meta["mullion"]["origin"][1].as_f64()? as f32 - PAD as f32);
        let mullion = Sprite { img: variants(mu, mx, my, 1., maps, levels, Lit::Room), x: mx, y: my, w: mw as f32, h: mh as f32 };
        let f = |v: &Value| v.as_f64().unwrap_or(0.) as f32;
        let mut cr_c = [0.; 8];
        for (i, c) in cr_c.iter_mut().enumerate() { *c = f(&meta["cr_carriage"][format!("cr{i}")]); }
        let mut down = [false; 8];
        for (i, d) in down.iter_mut().enumerate() { *d = meta["r_down"][i].as_u64() == Some(1) || meta["l_down"][i].as_u64() == Some(1); }
        Some(Self {
            base: many(&t, "base", 7)?, carriage: t("carriage")?, paper: many(&t, "paper", 8)?,
            arm_idle: t("idle")?, arm_reach: t("reach")?, arm_type: many(&t, "type", 8)?, arm_cr: many(&t, "cr", 8)?,
            body_idle: many(&b, "idle", 12)?, body_lean: many(&b, "lean", 2)?, body_type: many(&b, "type", 8)?, body_cr: many(&b, "cr", 8)?,
            mullion, lamp: cell(&tw, ts, "lamp", maps, levels, Lit::Lamp),
            pet: if std::env::var_os("N4_NO_KASIM").is_some() { None } else { load_pet(assets, maps, levels) },
            travel: (f(&meta["travel"][0]), f(&meta["travel"][1])), cr_c, down,
            shoulder: (f(&meta["shoulder_r"][0]), f(&meta["shoulder_r"][1])), head: (f(&meta["head"][0]), f(&meta["head"][1])),
            seen: (0, 0, 0), pending: 0., cr_pending: false, rate: 0.,
            mode: Mode::Idle, phase: 0., frame: 0, car: 0., paper_n: 0, strike_left: 0., base_k: 0, rng: 0x2545_f491, t: 0.,
            strikes: 0, returns: 0, hold: false, man: None, cat_pending: 0, cat_t: 0.,
        })
    }
    fn rand(&mut self) -> u32 { let mut x = self.rng; x ^= x << 13; x ^= x >> 17; x ^= x << 5; self.rng = x; x }
    /// standing at the counter, hands off the keys (Kasım may start petting / take the machine)
    pub fn is_idle(&self) -> bool { self.mode == Mode::Idle }
    /// the petting cells loaded (assets/kasim pet block)
    pub fn can_pet(&self) -> bool { self.pet.is_some() }
    /// Kasım's paw (or belly) pressed a key: the machine clacks and the carriage steps, like a stroke of the man's
    pub fn cat_strike(&mut self, n: u32) { self.cat_pending = (self.cat_pending + n).min(6); }
    pub fn state(&self) -> &'static str {
        match self.mode { Mode::Idle => "idle", Mode::Lean { .. } => "lean", Mode::Typing => "typing", Mode::Cr { .. } => "return" }
    }

    pub fn tick(&mut self, dt: f32) {
        let dt = dt.clamp(0., 0.1);
        self.t += dt;
        let s = activity::snap();
        let dk = s.keys.wrapping_sub(self.seen.0); let dr = s.returns.wrapping_sub(self.seen.1); let df = s.feeds.wrapping_sub(self.seen.2);
        self.seen = (s.keys, s.returns, s.feeds);
        if dk > 0 { self.pending = (self.pending + dk as f32).min(12.); }
        // Enter from the owner = a return; a PTY newline only once a good part of the line is typed (a burst of
        // output lines must not turn into a return every frame)
        if dr > 0 || (df > 0 && self.car >= FEED_MIN) { self.cr_pending = true; }
        // strokes/s, smoothed over ~1 s (HID gives no count: it stays at the base speed)
        self.rate += (dk as f32 / dt.max(1e-3) - self.rate) * (dt * 1.5).min(1.);
        let active = (s.since_ms < HOLD || s.hid) && !self.hold;
        self.strike_left = (self.strike_left - dt).max(0.);
        // the cat's keys: one every ~0.11 s, only while the man's hands are off the machine
        self.cat_t = (self.cat_t - dt).max(0.);
        if self.cat_pending > 0 && self.cat_t <= 0. && self.mode == Mode::Idle {
            self.cat_pending -= 1; self.cat_t = 0.11;
            self.car = (self.car + 1. / CHARS).min(1.);
            self.base_k = 1 + (self.rand() % 6) as usize;
            self.strike_left = 0.07;
        }
        self.mode = match self.mode {
            Mode::Idle => if active || (self.cr_pending && !self.hold) { Mode::Lean { t: 0., on: true } } else { Mode::Idle },
            Mode::Lean { t, on } => {
                let t = t + dt;
                if t < LEAN { Mode::Lean { t, on } } else if on { self.phase = 0.; Mode::Typing } else { Mode::Idle }
            }
            Mode::Typing => {
                if self.hold {
                    Mode::Lean { t: 0., on: false }
                } else if self.cr_pending || self.car >= 1. {
                    self.cr_pending = false; Mode::Cr { t: 0., c0: self.car.min(1.), fed: false }
                } else if !active && self.pending < 1. {
                    Mode::Lean { t: 0., on: false }
                } else {
                    // 9..16 pose frames a second (5..10 keystrokes), faster with the event rate
                    let fps = 9. + 7. * (self.rate / 14.).clamp(0., 1.);
                    self.phase += dt * fps;
                    let f = (self.phase as usize) % 8;
                    if f != self.frame {
                        self.frame = f;
                        if self.down[f] {
                            self.car = (self.car + 1. / CHARS).min(1.);
                            self.pending = (self.pending - 1.).max(0.);
                            self.base_k = 1 + (self.rand() % 6) as usize;
                            self.strike_left = 0.07;
                            self.strikes += 1;
                        }
                    }
                    if self.phase > 8000. { self.phase -= 8000.; }
                    Mode::Typing
                }
            }
            Mode::Cr { t, c0, mut fed } => {
                let t = t + dt;
                let k = ((t - 0.27) / 0.42).clamp(0., 1.);
                self.car = c0 * (1. - k * k * (3. - 2. * k));
                if !fed && t > 0.62 { fed = true; self.paper_n = (self.paper_n + 1) % 8; self.returns += 1; }
                if t < CR_T { Mode::Cr { t, c0, fed } }
                else { self.car = 0.; if !self.hold && (active || self.pending >= 1.) { self.phase = 0.; Mode::Typing } else { Mode::Lean { t: 0., on: false } } }
            }
        };
    }

    /// this frame's arm and body cells
    fn pose(&self) -> (&Sprite, &Sprite) {
        if let (Some(m), Some(p)) = (self.man, self.pet.as_ref()) {
            return (&p.behind[(m.behind as usize).min(p.behind.len() - 1)], &p.body[(m.body as usize).min(p.body.len() - 1)]);
        }
        match self.mode {
            Mode::Idle => (&self.arm_idle, &self.body_idle[((self.t / 0.4) as usize) % 12]),
            Mode::Lean { t, on } => {
                let half = (t / LEAN < 0.5) == on;                           // going on: lean0 then lean1; off: reversed
                (&self.arm_reach, &self.body_lean[if half { 0 } else { 1 }])
            }
            Mode::Typing => (&self.arm_type[self.frame], &self.body_type[self.frame]),
            Mode::Cr { t, .. } => { let f = ((t / CR_T * 8.) as usize).min(7); (&self.arm_cr[f], &self.body_cr[f]) }
        }
    }

    /// his body again, clipped to `clip` (plate x, y, w, h): the radio stands on the counter behind him, but the
    /// props layer (radio, bell, door) is painted over everything inside; this puts his coat back over the radio only
    /// `cat`: Kasım is on the radio and was just drawn: his arm in front (petting) and the mullion go over him too
    pub fn paint_over(&self, root: Div, ox: f32, oy: f32, s: f32, clip: (f32, f32, f32, f32), v: usize, cat: bool) -> Div {
        let (_, b) = self.pose();
        let (cx, cy, cw, ch) = clip;
        let v = v.min(2);
        let mut root = root.child(div().absolute().left(px(ox + cx * s)).top(px(oy + cy * s)).w(px(cw * s)).h(px(ch * s)).overflow_hidden()
            .child(inset(&b.img[v], (b.x - cx) * s, (b.y - cy) * s, b.w * s, b.h * s)));
        if cat {
            let put = |sp: &Sprite| inset(&sp.img[v], ox + sp.x * s, oy + sp.y * s, sp.w * s, sp.h * s);
            if let (Some(m), Some(p)) = (self.man, self.pet.as_ref()) && let Some(f) = m.front {
                root = root.child(put(&p.front[(f as usize).min(p.front.len() - 1)]));
            }
            root = root.child(put(&self.mullion));
        }
        root
    }

    /// paint the lamp, him, his machine and the mullion in front of him onto `root` (screen = o + plate * s),
    /// `v` = the light variant (lights.rs Lights::variant)
    #[allow(dead_code)]
    pub fn paint(&self, root: Div, ox: f32, oy: f32, s: f32, v: usize) -> Div {
        let root = self.paint_back(root, ox, oy, s, v);
        self.paint_front(root, ox, oy, s, v, false)
    }
    /// the lamp, the machine (base, paper, carriage) and his arm cell: everything of his behind Kasım when the cat is
    /// at the machine (kasim.rs Layer::Machine)
    pub fn paint_back(&self, mut root: Div, ox: f32, oy: f32, s: f32, v: usize) -> Div {
        let v = v.min(2);
        let put = |sp: &Sprite, dx: f32, dy: f32| inset(&sp.img[v], ox + (sp.x + dx) * s, oy + (sp.y + dy) * s, sp.w * s, sp.h * s);
        let (cx, cy) = (self.travel.0 * self.car, self.travel.1 * self.car);
        let jig = if self.strike_left > 0. { 0.35 } else { 0. };           // the clack: the paper shivers on a strike
        let k = if self.strike_left > 0. { self.base_k } else { 0 };
        let (arm, _) = self.pose();
        if let Some(l) = &self.lamp { root = root.child(put(l, 0., 0.)); }
        root.child(put(&self.base[k], 0., 0.))
            .child(put(&self.paper[self.paper_n], cx, cy + jig))
            .child(put(&self.carriage, cx, cy))
            .child(put(arm, 0., 0.))
    }
    /// his body and the mullion in front of him; `lamp_again`: the banker's lamp once more (Kasım sits behind it)
    pub fn paint_front(&self, mut root: Div, ox: f32, oy: f32, s: f32, v: usize, lamp_again: bool) -> Div {
        let v = v.min(2);
        let put = |sp: &Sprite| inset(&sp.img[v], ox + sp.x * s, oy + sp.y * s, sp.w * s, sp.h * s);
        if lamp_again && let Some(l) = &self.lamp { root = root.child(put(l)); }
        let (_, body) = self.pose();
        root.child(put(body)).child(put(&self.mullion))
    }
}
