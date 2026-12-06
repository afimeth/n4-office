//! The mail owl (owner 2026-12-01): "mail adresim ve onun bildirimleri animasyonlu olarak kapıdan owl tarafından
//! gelsin, bildirim mini pencerede popup olsun, 3-5 saniye sonra kapansın" + "owl mektup olarak zarf getirsin,
//! ağzından bırakınca açılsın".
//! A tawny owl flies in from the street through the street door (objects.rs SDOOR) with an envelope in its beak,
//! lands on the radio, drops the envelope onto the counter, the flap opens, the letter rises out and unfolds into
//! a small paper window (sender, subject, snippet; several mails at once = one bundle letter), ~4 s later it folds
//! back, the owl picks the envelope up and flies out the door again. Click the letter: the Gmail inbox opens in the
//! default browser (and the letter folds at once). Never takes the keyboard.
//! Data: <data>/mail.json written by n4-termwall/mailwatch.py (Gmail notifications on the Oppo, read-only). Only
//! ids this run has not seen, from a fresh (<150 s) and reachable feed, first noticed by the watcher < 10 min ago;
//! the first reading only seeds (no replay). Stale / unreachable / missing feed = no owl, never a fake one.
//! Sprites: tools/bake_owl.mjs -> assets/owl (same toon bake as the dwarfs). The room's light: silhouettes in the
//! night floor colour over the sprites inside (like dwarfs.rs), the letter's paper shaded at its place.
//! Per frame: arithmetic, Arc/SharedString clones; text is wrapped once per trip; the feed is read off-thread.
use gpui::{
    App, Bounds, BoxShadow, Div, FontWeight, Hsla, ObjectFit, RenderImage, SharedString, StyledImage,
    TextAlign, TextRun, Window, canvas, div, fill, font, img, point, prelude::*, px, rgba, size,
};
use image::Frame;
use serde_json::Value;
use std::{collections::{HashSet, VecDeque}, path::Path, sync::Arc, time::{Instant, SystemTime, UNIX_EPOCH}};
use crate::lights::Maps;
use crate::objects::DoorWalker;
use crate::overlays::Geom;

const SERIF: &str = "Liberation Serif";
const OSWALD: &str = "Oswald";
const TOP_K: f32 = 0.77;
const SIL: (u8, u8, u8) = (12, 18, 22);

// painting coordinates
const STREET: (f32, f32) = (575., 890.);       // where it comes from / goes back to (low over the pavement, left)
const DOOR: (f32, f32) = (712., 527.);         // the street door, above the task board
const PERCH: (f32, f32) = (858., 646.);        // feet on the radio's top
const ENV_AT: (f32, f32) = (884., 698.);       // the envelope's bottom centre on the counter, in front of the radio
const CARD: (f32, f32, f32, f32) = (686., 450., 236., 148.);   // the unfolded letter
/// where a trip perches, drops the envelope and unfolds the letter (+ the flight curve's control point)
#[derive(Clone, Copy)]
struct Spot { perch: (f32, f32), env: (f32, f32), card: (f32, f32, f32, f32), ctrl: (f32, f32) }
const RADIO_SPOT: Spot = Spot { perch: PERCH, env: ENV_AT, card: CARD, ctrl: (790., 455.) };
/// Kasım is lying on the radio (or on his way up): the owl takes the top edge of the wall screen instead and drops
/// the envelope onto the counter below it, right of the bell
const SCREEN_SPOT: Spot = Spot { perch: (1205., 486.), env: (1205., 698.), card: CARD, ctrl: (960., 405.) };
const K_OUT: f32 = 1.6;                       // owl scale on the street / inside
const K_IN: f32 = 1.0;
const K_CARRY: f32 = 0.55;                     // the envelope in its beak, relative to the owl scale

// timeline (s from the start of a trip); everything after the hold is relative to `hold_end`
const T_DOOR: f64 = 1.3;
const T_PERCH: f64 = 2.7;
const T_DROP: f64 = 3.05;      // drop starts
const T_LAND: f64 = 3.45;      // envelope on the counter
const T_OPEN: f64 = 3.8;       // flap open
const T_RISE: f64 = 4.25;      // letter out of the pocket
const T_UNF: f64 = 4.65;       // letter unfolded
const HOLD: f64 = 4.0;
const D_FOLD: f64 = 0.4;
const D_CLOSE: f64 = 0.25;
const D_PICK: f64 = 0.4;
const D_OUT1: f64 = 1.3;
const D_OUT2: f64 = 1.1;

fn c(r: u8, g: u8, b: u8, a: f32) -> Hsla { rgba(((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | ((a.clamp(0., 1.) * 255.) as u32)).into() }
fn lerp(a: f32, b: f32, k: f32) -> f32 { a + (b - a) * k }
fn ease(x: f32) -> f32 { let x = x.clamp(0., 1.); if x < 0.5 { 2. * x * x } else { 1. - (-2. * x + 2.).powi(2) / 2. } }
fn unix_now() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.) }
fn bez(p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), k: f32) -> (f32, f32) {
    let u = 1. - k;
    (u * u * p0.0 + 2. * u * k * p1.0 + k * k * p2.0, u * u * p0.1 + 2. * u * k * p1.1 + k * k * p2.1)
}

// ---- the feed ------------------------------------------------------------------------------------------------
#[derive(Clone, Debug)]
pub struct Mail { pub id: String, pub from: String, pub subject: String, pub snippet: String, pub seen_at: f64 }
#[derive(Debug)]
pub struct Feed { pub generated_at: f64, pub reachable: bool, pub items: Vec<Mail> }

/// mail.json -> Feed (call off the UI thread)
pub fn read_feed(path: &Path) -> Option<Feed> {
    let v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let s = |m: &Value, k: &str| m.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let items = v.get("items")?.as_array()?.iter().filter_map(|m| {
        Some(Mail { id: m.get("id")?.as_str()?.to_string(), from: s(m, "from"), subject: s(m, "subject"),
                    snippet: s(m, "snippet"), seen_at: m.get("seen_at").and_then(|x| x.as_f64()).unwrap_or(0.) })
    }).collect();
    Some(Feed { generated_at: v.get("generated_at")?.as_f64()?, reachable: v.get("reachable").and_then(|x| x.as_bool()).unwrap_or(false), items })
}

// ---- sprites ---------------------------------------------------------------------------------------------------
struct Sheet { img: Vec<[Arc<RenderImage>; 2]>, sil: Vec<[Arc<RenderImage>; 2]>, cw: f32, ch: f32, ax: f32, ay: f32 }
fn mk(mut m: image::RgbaImage) -> Arc<RenderImage> {
    for p in m.chunks_exact_mut(4) { p.swap(0, 2); }
    Arc::new(RenderImage::new(vec![Frame::new(m)]))
}
/// `glow`: the owl's amber eyes stay out of the silhouette, so they glow softly when the room goes dark
fn sheet(im: &image::RgbaImage, meta: &Value, names: &[&str], ppu: f32, glow: bool) -> Option<Sheet> {
    let (cw, ch) = (meta["cell"][0].as_u64()? as u32, meta["cell"][1].as_u64()? as u32);
    let (mut img, mut sil) = (Vec::new(), Vec::new());
    for n in names {
        let xy = meta["cells"].get(*n)?;
        let a = image::imageops::crop_imm(im, xy[0].as_u64()? as u32, xy[1].as_u64()? as u32, cw, ch).to_image();
        let b = image::imageops::flip_horizontal(&a);
        let s = |m: &image::RgbaImage| {
            let mut s = m.clone();
            for p in s.pixels_mut() {
                if glow && p[0] > 190 && p[1] > 115 && p[2] < 80 { p[3] = (p[3] as f32 * 0.25) as u8; }
                p[0] = SIL.0; p[1] = SIL.1; p[2] = SIL.2;
            }
            mk(s)
        };
        sil.push([s(&a), s(&b)]);
        img.push([mk(a), mk(b)]);
    }
    Some(Sheet { img, sil, cw: cw as f32 / ppu, ch: ch as f32 / ppu, ax: meta["anchor"][0].as_f64()? as f32 / ppu, ay: meta["anchor"][1].as_f64()? as f32 / ppu })
}

const OWL_NAMES: [&str; 17] = ["fly0", "fly1", "fly2", "fly3", "fly4", "fly5", "fly6", "fly7", "glide", "land0", "land1",
                               "perch", "perchL", "perchR", "blink", "perchDown", "ruffle"];
const GLIDE: usize = 8; const LAND0: usize = 9; const LAND1: usize = 10; const PERCH_C: usize = 11; const PERCH_L: usize = 12;
const PERCH_R: usize = 13; const BLINK: usize = 14; const DOWN: usize = 15; const RUFFLE: usize = 16;
const ENV_NAMES: [&str; 5] = ["closed", "open1", "open2", "open3", "pocket"];
const POCKET: usize = 4;

struct Trip {
    t0: f64,
    spot: Spot,
    mails: Vec<Mail>,
    hold_end: f64,                 // when the letter starts folding (moved earlier by a click)
    text: Option<Text>,            // wrapped on the first frame that shows the letter
}
struct Text { head: SharedString, mark: SharedString, lines: Vec<(SharedString, u8)> }   // style: 0 from, 1 subject, 2 snippet, 3 bundle row, 4 more

pub struct Owl {
    owl: Sheet,
    env: Sheet,
    beak: Vec<(f32, f32)>,         // beak tip per owl cell, painting units from the cell's top-left (unflipped)
    env_h: f32,                    // envelope height (painting units at scale 1)
    seen: HashSet<String>,
    seeded: bool,
    queue: VecDeque<Mail>,
    trip: Option<Trip>,
    last_start: f64,
    clock: Instant,
    card_box: Option<(f32, f32, f32, f32)>,   // window px of the letter while it can be clicked
    radio_taken: bool,                       // Kasım has the radio (kasim.rs): perch on the screen's top edge
    pub trips: u32,
}

impl Owl {
    pub fn new(assets: &Path) -> Option<Self> {
        let dir = assets.join("owl");
        let meta: Value = serde_json::from_slice(&std::fs::read(dir.join("atlas.json")).ok()?).ok()?;
        let ppu = meta["ppu"].as_f64()? as f32;
        let oi = image::open(dir.join("owl.png")).ok()?.into_rgba8();
        let ei = image::open(dir.join("envelope.png")).ok()?.into_rgba8();
        let owl = sheet(&oi, &meta["owl"], &OWL_NAMES, ppu, true)?;
        let env = sheet(&ei, &meta["envelope"], &ENV_NAMES, ppu, false)?;
        let beak = OWL_NAMES.iter().map(|n| {
            let b = &meta["owl"]["beak"][*n];
            (b[0].as_f64().unwrap_or(0.) as f32 / ppu, b[1].as_f64().unwrap_or(0.) as f32 / ppu)
        }).collect();
        let env_h = meta["envelope"]["size"][1].as_f64()? as f32 / ppu;
        Some(Self { owl, env, beak, env_h, seen: HashSet::new(), seeded: false, queue: VecDeque::new(), trip: None,
                    last_start: f64::NEG_INFINITY, clock: Instant::now(), card_box: None, radio_taken: false, trips: 0 })
    }
    fn now(&self) -> f64 { self.clock.elapsed().as_secs_f64() }
    /// a trip is on or about to start (Kasım does not go up to the radio then)
    pub fn busy(&self) -> bool { self.trip.is_some() || !self.queue.is_empty() }
    /// Kasım has the radio: the next trip perches elsewhere (a trip already flying keeps its spot)
    pub fn set_radio_taken(&mut self, taken: bool) { self.radio_taken = taken; }

    /// a new reading of mail.json (None = missing/unreadable). The first good reading only seeds.
    pub fn feed(&mut self, f: Option<Feed>) {
        let Some(f) = f else { return };
        if !self.seeded {
            self.seeded = true;
            for m in &f.items { self.seen.insert(m.id.clone()); }
            if std::env::var_os("N4_OWL_LOG").is_some() { eprintln!("n4-office owl: seeded {} (reachable {})", f.items.len(), f.reachable); }
            return;
        }
        let now = unix_now();
        if !f.reachable || (now - f.generated_at).abs() > 150. { return; }      // stale / phone gone: nothing
        for m in f.items {
            if self.seen.contains(&m.id) { continue; }
            self.seen.insert(m.id.clone());
            if now - m.seen_at > 600. { continue; }                               // old news (e.g. msi was asleep)
            self.queue.push_back(m);
        }
    }

    /// the owl near the door counts as a walker (objects.rs opens the door for it)
    pub fn door_walker(&self) -> DoorWalker {
        let Some(tr) = &self.trip else { return DoorWalker::default() };
        let e = self.now() - tr.t0;
        let out = tr.hold_end + D_FOLD + D_CLOSE + D_PICK + D_OUT1;
        let near = (T_DOOR - 0.45..T_DOOR + 0.45).contains(&e) || (out - 0.45..out + 0.45).contains(&e);
        DoorWalker { x: DOOR.0, passing: near }
    }

    /// window px box of the letter while it is open (the caller puts a click target there)
    pub fn card_box(&self) -> Option<(f32, f32, f32, f32)> { self.card_box }
    /// test hook (N4_TEST_OWL_CLICK, headless compositor without a pointer): the letter has been open for 1 s, unclicked
    pub fn test_click_due(&self) -> bool {
        self.trip.as_ref().is_some_and(|tr| tr.hold_end == T_UNF + HOLD && self.now() - tr.t0 > T_UNF + 1.)
    }
    /// the letter was clicked: fold it now (the caller opens the inbox)
    pub fn clicked(&mut self) {
        let now = self.now();
        if let Some(tr) = self.trip.as_mut() { let e = now - tr.t0; if e < tr.hold_end { tr.hold_end = e.max(T_UNF); } }
        self.card_box = None;
    }

    fn start_if_due(&mut self) {
        if self.trip.is_some() || self.queue.is_empty() { return; }
        let now = self.now();
        if now - self.last_start < 6. { return; }
        let mails: Vec<Mail> = self.queue.drain(..).collect();
        if std::env::var_os("N4_OWL_LOG").is_some() { eprintln!("n4-office owl: trip with {} letter(s)", mails.len()); }
        self.trips += 1;
        self.last_start = now;
        let spot = if self.radio_taken { SCREEN_SPOT } else { RADIO_SPOT };
        self.trip = Some(Trip { t0: now, spot, mails, hold_end: T_UNF + HOLD, text: None });
    }

    /// The owl (+ the envelope in its beak). After the dwarfs/props/typist, before the vignette.
    pub fn paint_owl(&mut self, mut root: Div, g: Geom, light: Option<(&Maps, f32)>) -> Div {
        self.start_if_due();
        let now = self.now();
        let Some(tr) = &self.trip else { return root };
        let e = now - tr.t0;
        let he = tr.hold_end;
        let t_pick = he + D_FOLD + D_CLOSE;
        let t_off = t_pick + D_PICK;
        let t_door = t_off + D_OUT1;
        let t_end = t_door + D_OUT2;
        if e > t_end {
            self.trip = None; self.card_box = None;
            return root;
        }
        let beat = ((e * 2.6 * 8.).rem_euclid(8.)) as usize;
        let sp_ = tr.spot;
        let perch_body = (sp_.perch.0, sp_.perch.1 - 17.5 * K_IN);
        // (body centre x, y, scale, cell, flipped, inside 0..1, carrying)
        let (x, y, k, cell, flip, inside, carry) = if e < T_DOOR {
            let q = (e / T_DOOR) as f32;
            let (x, y) = bez(STREET, (600., 610.), DOOR, ease(q * 0.85 + 0.15 * q * q));
            (x, y, lerp(K_OUT, K_IN, q), beat, false, if q > 0.9 { (q - 0.9) * 10. } else { 0. }, true)
        } else if e < T_PERCH {
            let q = ((e - T_DOOR) / (T_PERCH - T_DOOR)) as f32;
            let (x, y) = bez(DOOR, sp_.ctrl, perch_body, ease(q));
            let cell = if q > 0.86 { LAND1 } else if q > 0.7 { LAND0 } else if (0.38..0.6).contains(&q) { GLIDE } else { beat };
            (x, y, K_IN, cell, false, 1., true)
        } else if e < t_off {
            let idle = e - T_PERCH;
            let cell = if e < T_PERCH + 0.18 { RUFFLE }
                       else if (T_DROP - 0.15..T_LAND).contains(&e) || e > t_pick { DOWN }
                       else {
                           let slot = (idle / 1.7) as u32;
                           let f = ((idle / 1.7).fract()) as f32;
                           if f > 0.93 { BLINK } else { [PERCH_C, PERCH_L, PERCH_C, PERCH_R, PERCH_L][(slot % 5) as usize] }
                       };
            (perch_body.0, perch_body.1, K_IN, cell, false, 1., e < T_DROP || e > t_pick + D_PICK * 0.9)
        } else if e < t_door {
            let q = ((e - t_off) / D_OUT1) as f32;
            let (x, y) = bez(perch_body, sp_.ctrl, DOOR, ease(q));
            (x, y, K_IN, if q < 0.15 { LAND0 } else { beat }, true, 1., true)
        } else {
            let q = ((e - t_door) / D_OUT2) as f32;
            let (x, y) = bez(DOOR, (600., 610.), STREET, ease(q));
            (x, y, lerp(K_IN, K_OUT, q), beat, true, if q < 0.1 { 1. - q * 10. } else { 0. }, true)
        };
        let shade = |x: f32, y: f32| light.map(|(m, lv)| (m.dark_at(x, y) * lv * inside).min(1.)).unwrap_or(0.);
        let sp = |sh: &Sheet, i: usize, flip: bool, x: f32, y: f32, k: f32, sil: f32| -> Vec<gpui::Img> {
            let mut v = Vec::with_capacity(2);
            let (l, t, w, h) = (g.ox + (x - sh.ax * k) * g.s, g.oy + (y - sh.ay * k) * g.s, sh.cw * k * g.s, sh.ch * k * g.s);
            let im = |a: Arc<RenderImage>| img(a).object_fit(ObjectFit::Fill).absolute().left(px(l)).top(px(t)).w(px(w)).h(px(h));
            v.push(im(sh.img[i][flip as usize].clone()));
            if sil > 0.01 { v.push(im(sh.sil[i][flip as usize].clone()).opacity(sil)); }
            v
        };
        let op = shade(x, y);
        root = root.children(sp(&self.owl, cell, flip, x, y, k, op));
        if carry {
            let (bx, by) = self.beak[cell];
            let bx = if flip { self.owl.cw - bx } else { bx };
            let (wx, wy) = (x + (bx - self.owl.ax) * k, y + (by - self.owl.ay) * k);
            let ek = k * K_CARRY;
            // picking it back up: the envelope rises from the counter into the beak
            let (ex, ey) = if e > t_pick && e < t_pick + D_PICK {
                let q = ease(((e - t_pick) / D_PICK) as f32);
                (lerp(sp_.env.0, wx, q), lerp(sp_.env.1, wy + self.env_h * ek - 1., q))
            } else { (wx, wy + self.env_h * ek - 1.) };
            root = root.children(sp(&self.env, 0, false, ex, ey, ek, op));
        }
        root
    }

    /// The envelope on the counter and the letter. Drawn late (after the vignette, before a grown pane).
    pub fn paint_letter(&mut self, root: Div, window: &mut Window, g: Geom, light: Option<(&Maps, f32)>) -> Div {
        let now = self.now();
        let Some(tr) = self.trip.as_mut() else { self.card_box = None; return root };
        let e = now - tr.t0;
        let he = tr.hold_end;
        let t_close = he + D_FOLD;
        let t_pick = t_close + D_CLOSE;
        if e < T_DROP || e > t_pick { self.card_box = None; return root; }
        if tr.text.is_none() { tr.text = Some(build_text(window, &tr.mails)); }
        let text = tr.text.as_ref().unwrap();
        let shade = |x: f32, y: f32| light.map(|(m, lv)| (m.dark_at(x, y) * lv).min(1.)).unwrap_or(0.);
        let mut layer = div().absolute().left_0().top_0().size_full();
        let sp = |sh: &Sheet, i: usize, x: f32, y: f32, k: f32, sil: f32| -> Vec<gpui::Img> {
            let (l, t, w, h) = (g.ox + (x - sh.ax * k) * g.s, g.oy + (y - sh.ay * k) * g.s, sh.cw * k * g.s, sh.ch * k * g.s);
            let im = |a: Arc<RenderImage>| img(a).object_fit(ObjectFit::Fill).absolute().left(px(l)).top(px(t)).w(px(w)).h(px(h));
            let mut v = vec![im(sh.img[i][0].clone())];
            if sil > 0.01 { v.push(im(sh.sil[i][0].clone()).opacity(sil)); }
            v
        };
        // 1) the envelope: falling from the beak with a small bounce, then the flap opens (and closes again)
        let Spot { perch, env: env_at, card, .. } = tr.spot;
        let perch_body = (perch.0, perch.1 - 17.5 * K_IN);
        let (bx, by) = self.beak[DOWN];
        let beak = (perch_body.0 + (bx - self.owl.ax) * K_IN, perch_body.1 + (by - self.owl.ay) * K_IN);
        let ek_air = K_IN * K_CARRY;
        let (ex, ey, ek) = if e < T_LAND {
            let q = ((e - T_DROP) / (T_LAND - T_DROP)) as f32;
            let y0 = beak.1 + self.env_h * ek_air;
            let fall = if q < 0.75 { let u = q / 0.75; lerp(y0, env_at.1, u * u) } else { let u = (q - 0.75) / 0.25; env_at.1 - 3.5 * (u * std::f32::consts::PI).sin() };
            (lerp(beak.0, env_at.0, q.min(1.)), fall, lerp(ek_air, K_IN, ease(q)))
        } else { (env_at.0, env_at.1, K_IN) };
        let open = if e < T_LAND { 0. } else if e < T_OPEN { ((e - T_LAND) / (T_OPEN - T_LAND)) as f32 }
                   else if e < t_close { 1. } else { 1. - ((e - t_close) / D_CLOSE).min(1.) as f32 };
        let ecell = if open < 0.15 { 0 } else if open < 0.45 { 1 } else if open < 0.8 { 2 } else { 3 };
        let es = shade(ex, ey - 6.) * 0.85;
        layer = layer.children(sp(&self.env, ecell, ex, ey, ek, es));
        // 2) the letter: rises out of the pocket (small), unfolds into the card, holds, folds back in
        let (env_w, env_top) = (26. * K_IN, env_at.1 - self.env_h * K_IN);
        let small_in = (env_at.0 - env_w * 0.4, env_top + 2., env_w * 0.8, self.env_h * K_IN * 0.8);
        let small_out = (small_in.0, env_top - small_in.3 * 0.85, small_in.2, small_in.3);
        let (rect, unf, in_pocket) = if e < T_OPEN || e > t_close { (None, 0., true) }
            else if e < T_RISE { let q = ease(((e - T_OPEN) / (T_RISE - T_OPEN)) as f32); (Some(lerp4(small_in, small_out, q)), 0., true) }
            else if e < T_UNF { let q = ease(((e - T_RISE) / (T_UNF - T_RISE)) as f32); (Some(lerp4(small_out, card, q)), q, false) }
            else if e < he { (Some(card), 1., false) }
            else {
                let q = ((e - he) / D_FOLD) as f32;
                if q < 0.6 { let u = ease(q / 0.6); (Some(lerp4(card, small_out, u)), 1. - u, false) }
                else { let u = ease((q - 0.6) / 0.4); (Some(lerp4(small_out, small_in, u)), 0., true) }
            };
        let mut top_letter = None;
        if let Some(r) = rect {
            let a_dark = shade(r.0 + r.2 / 2., r.1 + r.3 / 2.) * 0.45;
            let letter = letter_canvas(r, unf, g, a_dark, text);
            if in_pocket {
                layer = layer.child(letter);
                layer = layer.children(sp(&self.env, POCKET, ex, ey, ek, es));
            } else { top_letter = Some(letter); }
            self.card_box = (unf > 0.9).then(|| (g.ox + r.0 * g.s, g.oy + r.1 * g.s, r.2 * g.s, r.3 * g.s));
        } else { self.card_box = None; }
        let mut root = root.child(layer);
        if let Some(l) = top_letter { root = root.child(l); }
        root
    }
}

fn lerp4(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32), k: f32) -> (f32, f32, f32, f32) {
    (lerp(a.0, b.0, k), lerp(a.1, b.1, k), lerp(a.2, b.2, k), lerp(a.3, b.3, k))
}

const PADX: f32 = 11.;
fn build_text(window: &Window, mails: &[Mail]) -> Text {
    let w = CARD.2 - PADX * 2. - 4.;
    let t = chrono::Local::now().format("%H:%M").to_string();
    let mut lines = Vec::new();
    let head: SharedString;
    if mails.len() == 1 {
        let m = &mails[0];
        head = "A LETTER FOR YOU".into();
        lines.extend(crate::overlays::wrap(window, &m.from, 12., w - 40., 1).into_iter().map(|l| (l, 0)));
        let subj = if m.subject.is_empty() { "(no subject)" } else { m.subject.as_str() };
        lines.extend(crate::overlays::wrap(window, subj, 14.5, w, 2).into_iter().map(|l| (l, 1)));
        if !m.snippet.is_empty() { lines.extend(crate::overlays::wrap(window, &m.snippet, 12., w, 3).into_iter().map(|l| (l, 2))); }
    } else {
        head = format!("{} NEW LETTERS", mails.len()).into();
        for m in mails.iter().rev().take(4) {
            let row = if m.subject.is_empty() { m.from.clone() } else { format!("{} — {}", m.from, m.subject) };
            lines.extend(crate::overlays::wrap(window, &row, 12.5, w, 1).into_iter().map(|l| (l, 3)));
        }
        if mails.len() > 4 { lines.push((format!("+{} more", mails.len() - 4).into(), 4)); }
    }
    Text { head, mark: format!("N4 POST · {t}").into(), lines }
}

/// the letter as a canvas: paper rect r (painting units) with text faded in by `unf`; `dark` = room shade 0..1
fn letter_canvas(r: (f32, f32, f32, f32), unf: f32, g: Geom, dark: f32, text: &Text) -> impl IntoElement {
    let (x, y, w, h) = r;
    let ss = g.s * (w / CARD.2);                   // text scale: shrinks with the paper
    let ta = ((unf - 0.55) / 0.45).clamp(0., 1.);
    let head = text.head.clone(); let mark = text.mark.clone(); let lines = text.lines.clone();
    let k = w / CARD.2;
    let sh = move |col: Hsla| -> Hsla {
        if dark <= 0. { return col; }
        let r = col.to_rgb();
        let f = [SIL.0 as f32 / 255., SIL.1 as f32 / 255., SIL.2 as f32 / 255.];
        gpui::Rgba { r: r.r * (1. - dark) + f[0] * dark, g: r.g * (1. - dark) + f[1] * dark, b: r.b * (1. - dark) + f[2] * dark, a: r.a }.into()
    };
    canvas(|_, _, _| (), move |_, _, window: &mut Window, cx: &mut App| {
        let p = |px_: f32, py_: f32| point(px(g.ox + px_ * g.s), px(g.oy + py_ * g.s));
        let b = Bounds { origin: p(x, y), size: size(px(w * g.s), px(h * g.s)) };
        window.paint_drop_shadows(b, px(2. * g.s * k).into(), &[BoxShadow { color: c(0, 0, 0, 0.4), offset: point(px(0.), px(4. * g.s * k)), blur_radius: px(8. * g.s * k), spread_radius: px(0.), inset: false }]);
        window.paint_quad(fill(b, sh(c(238, 229, 203, 1.))).corner_radii(px(2. * g.s * k)));
        // the fold creases of a letter that was in an envelope: two faint horizontal lines
        for f in [0.34, 0.67] {
            window.paint_quad(fill(Bounds { origin: p(x + 2. * k, y + h * f), size: size(px((w - 4. * k) * g.s), px((0.8 * k * g.s).max(1.))) }, sh(c(196, 184, 152, 0.3))));
        }
        window.paint_quad(gpui::outline(b, sh(c(120, 100, 70, 0.55)), gpui::BorderStyle::Solid).corner_radii(px(2. * g.s * k)).border_widths(px(g.s.max(1.) * 0.8)));
        if ta <= 0. { return; }
        // the stamp (serrated: a dashed frame) with a postmark ring over its corner, top right
        let (sx, sy, sw, shh) = (x + w - PADX * k - 26. * k, y + 8. * k, 24. * k, 28. * k);
        let sb = Bounds { origin: p(sx, sy), size: size(px(sw * g.s), px(shh * g.s)) };
        window.paint_quad(fill(sb, sh(c(146, 52, 38, ta))));
        window.paint_quad(gpui::outline(sb, sh(c(238, 229, 203, ta)), gpui::BorderStyle::Dashed).border_widths(px((1.6 * k * g.s).max(1.))));
        let rb = Bounds { origin: p(sx - 14. * k, sy + 6. * k), size: size(px(26. * k * g.s), px(26. * k * g.s)) };
        window.paint_quad(gpui::outline(rb, sh(c(60, 52, 80, 0.55 * ta)), gpui::BorderStyle::Solid).corner_radii(px(13. * k * g.s)).border_widths(px((1.2 * k * g.s).max(1.))));
        let mut txt = |s: &SharedString, family: &'static str, weight: FontWeight, size_u: f32, col: Hsla, tx: f32, y_top: f32, right: bool| {
            let mut f = font(family); f.weight = weight;
            let run = TextRun { len: s.len(), font: f, color: sh(col), background_color: None, underline: None, strikethrough: None };
            let line = window.text_system().shape_line(s.clone(), px(size_u * ss), &[run], None);
            let o = p(tx, y_top);
            let ox = if right { o.x - line.width } else { o.x };
            let origin = point(ox, o.y + px(TOP_K * size_u * ss) - line.ascent);
            let _ = line.paint(origin, line.ascent + line.descent, TextAlign::Left, None, window, cx);
        };
        let lx = x + PADX * k;
        txt(&head, OSWALD, FontWeight::SEMIBOLD, 10.5, c(122, 92, 52, ta), lx, y + 8. * k, false);
        txt(&mark, OSWALD, FontWeight::MEDIUM, 8.5, c(70, 62, 92, 0.8 * ta), sx - 16. * k, y + 9. * k, true);
        let mut ly = y + 24. * k;
        let mut prev = 9u8;
        for (l, st) in lines.iter() {
            let (fam, wt, sz, col, gap) = match st {
                0 => (OSWALD, FontWeight::MEDIUM, 12., c(60, 50, 36, ta), 16.),
                1 => (SERIF, FontWeight::BOLD, 14.5, c(36, 31, 22, ta), 17.),
                2 => (SERIF, FontWeight::NORMAL, 12., c(84, 74, 56, ta), 14.5),
                3 => (SERIF, FontWeight::NORMAL, 12.5, c(43, 38, 28, ta), 16.5),
                _ => (OSWALD, FontWeight::MEDIUM, 10.5, c(122, 92, 52, ta), 14.),
            };
            if *st == 2 && prev != 2 { ly += 3. * k; }
            if *st == 3 && prev == 9 { ly += 22. * k; }          // the bundle's rows start under the stamp
            prev = *st;
            txt(l, fam, wt, sz, col, lx, ly, false);
            ly += gap * k;
        }
        txt(&SharedString::from("click: open the inbox"), OSWALD, FontWeight::MEDIUM, 8.5, c(122, 103, 72, 0.7 * ta), x + w - PADX * k, y + h - 13. * k, true);
    }).absolute().left_0().top_0().size_full()
}
