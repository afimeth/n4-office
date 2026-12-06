//! Kasım (owner 2026-12-01): the owner's cat, who has passed away; this office is his memorial. A large ginger-and-
//! white cat who lives on the counter: he wanders along it, sits with a slow blink, loafs, curls up and sleeps for
//! long stretches, stretches, head-boops the man's arm, now and then pats the typewriter keys or sprawls across the
//! machine ("arada yazsın"), and a few times an hour hops onto the radio and lies there - and sometimes the man turns
//! and pets him. Hover: a small name plate with his name.
//! WHICH CAT (owner 2026-12-03): Kasım is the owner's own and lives only on his machines; the New4 product's office cat
//! is Neo (a black longhair, assets/neo). `cat_id()`: N4_CAT, else ~/.config/n4-office/cat ("kasim" / "neo"), else neo;
//! a cat whose assets are missing falls back to the other one. FRIENDS (owner 2026-12-03, "make it live as kasım's
//! friend"): "kasim+neo" = Kasım on the counter as ever, and Neo living out on the pavement as his friend (street.rs
//! `make_resident`): he never comes in (the counter is Kasım's), strolls, sits, plays yarn with the dwarfs, and when
//! Kasım comes out the two of them go and sit together. Same atlas schema, same code; the name comes from
//! atlas.json "name". (Code names stay `Kasim` / `kasim_*`: the code was his first.)
//! Sprites: assets/kasim (a Fable designer's bake: atlas.json + kasim_r.png / kasim_l.png + shadow.png; the man's
//! petting cells pet_body.png / pet_arm.png are loaded by typist.rs). Every rect, anchor, fps, root motion and
//! placement is read from atlas.json at startup; nothing about the cells is hard-coded here.
//! Behaviour: a small queue of steps planned by a schedule (internal xorshift PRNG): radio visits every ~12-22 min
//! (the man pets him on about half of them: only when the owner has been idle a few seconds, or as a short interrupt
//! at most every 10 min), keys every ~15-20 min, sleep most of the rest. N4_NO_KASIM=1 disables him;
//! N4_KASIM_FORCE=radio_pet|type|sprawl|walk|sleep|sit|loaf|boop pins one activity for screenshots.
//! Two offices (kasim_link.rs): with a link configured he lives on msi OR on monster, never both. Every ~25-60 min
//! (never while petted / typing / an owl is due) he walks to the edge facing the other screen (msi: right, behind
//! the storefront pillar; monster: left, over the radio and behind the wall), waits there looking across until the
//! peer answers, leaps out (atlas clip leap_out, else he trots off) and is gone here; the peer plays leap_in (else
//! he trots in) from its edge. No answer: he sits a moment and walks back. N4_KASIM_VISIT=<s> = first visit after s.
//! Light: the room's darkness as a floor-coloured silhouette (like the dwarfs inside), the banker's lamp's warm pool
//! as a warm silhouette fading up from his feet. Per frame: arithmetic and Arc clones only (no IO, no allocation
//! beyond the elements themselves; the step queue has fixed capacity).
use gpui::{BoxShadow, Div, FontWeight, Hsla, Pixels, Point, RenderImage, div, point, prelude::*, px, rgba};
use image::imageops;
use serde_json::Value;
use std::{collections::VecDeque, path::Path, sync::Arc};
use crate::kasim_link::{self, Arrive, Edge, Shared};
use crate::lights::{Maps, rgba_image};
use crate::overlays::Geom;
use crate::typist::inset;

mod street;
pub use street::{Mate, MateReq, MatePose, Mates};

/// which cat lives in this office (see the module docs)
pub fn cat_id() -> String { cat_ids().0 }
/// "kasim+neo" = (kasim, Some(neo)): the second one lives on the street as the first one's friend
pub fn cat_ids() -> (String, Option<String>) {
    let raw = cat_raw();
    let mut it = raw.split('+').map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let a = it.next().unwrap_or_else(|| "neo".into());
    let b = it.next().filter(|b| *b != a);
    (a, b)
}
fn cat_raw() -> String {
    if let Ok(v) = std::env::var("N4_CAT") && !v.trim().is_empty() { return v.trim().to_lowercase(); }
    let home = std::env::var("HOME").unwrap_or_default();
    let cfg = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::Path::new(&home).join(".config"));
    std::fs::read_to_string(cfg.join("n4-office/cat")).ok().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).unwrap_or_else(|| "neo".into())
}
/// the friend's asset folder (cat "a+b"), only when it is there
pub fn friend_dir(assets: &Path) -> Option<std::path::PathBuf> {
    let b = cat_ids().1?;
    assets.join(&b).join("atlas.json").is_file().then(|| assets.join(b))
}
/// his asset folder: assets/<cat_id>, or the other cat's when that one is not there
pub fn cat_dir(assets: &Path) -> std::path::PathBuf {
    let want = cat_id();
    let ok = |id: &str| assets.join(id).join("atlas.json").is_file();
    if ok(&want) { return assets.join(want); }
    for id in ["neo", "kasim"] { if ok(id) { return assets.join(id); } }
    assets.join(want)
}

const R: usize = 0;
const L: usize = 1;
const SERIF: &str = "Liberation Serif";
const QCAP: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum C { Stand, Walk, Trot, SitDown, Sit, SitBlink, LoafDown, Loaf, CurlDown, Sleep, Stretch, HopUp, HopDown, Type, SprawlDown,
         Sprawl, Boop, Turn, RadioSettle, RadioLie, PetIn, Pet, PetOut, LeapOut, LeapIn, LookSide, JumpUp, JumpDown }
const NAMES: [&str; 28] = ["stand", "walk", "trot", "sit_down", "sit", "sit_blink", "loaf_down", "loaf", "curl_down", "sleep", "stretch",
                           "hop_up", "hop_down", "type", "sprawl_down", "sprawl", "boop", "turn", "radio_settle", "radio_lie", "pet_in", "pet", "pet_out",
                           "leap_out", "leap_in", "look_side", "jump_up", "jump_down"];
const ALL: [C; 28] = [C::Stand, C::Walk, C::Trot, C::SitDown, C::Sit, C::SitBlink, C::LoafDown, C::Loaf, C::CurlDown, C::Sleep, C::Stretch,
                      C::HopUp, C::HopDown, C::Type, C::SprawlDown, C::Sprawl, C::Boop, C::Turn, C::RadioSettle, C::RadioLie, C::PetIn, C::Pet, C::PetOut,
                      C::LeapOut, C::LeapIn, C::LookSide, C::JumpUp, C::JumpDown];
/// atlas v5 clips: used when present, else he trots off / onto the edge and stands to look across
/// (jump_up / jump_down: counter <-> floor; without them he never goes out to the street)
const OPTIONAL: [C; 5] = [C::LeapOut, C::LeapIn, C::LookSide, C::JumpUp, C::JumpDown];
/// the clips he uses out on the street: these also keep a sharper copy for the street's bigger scale
const STREET_CLIPS: [C; 14] = [C::Stand, C::Walk, C::Trot, C::SitDown, C::Sit, C::SitBlink, C::LoafDown, C::Loaf, C::Stretch,
                               C::HopUp, C::Type, C::Turn, C::LookSide, C::Boop];
/// the crossing edges (plate x): msi's right = the storefront pillar left of the X display; monster's left = the
/// wall left of the back cabinet beside the radio. While he crosses, everything of him beyond the line is hidden.
const RIGHT_CLIP: f32 = 1705.;
const LEFT_CLIP: f32 = 790.;
/// the back cabinet's top left of the radio, where he lands hopping down off it to the left
const CABINET_X: f32 = 823.;
/// past the line by this much he is fully hidden (his widest cell reaches ~110 plate px from the anchor)
const HIDE: f32 = 150.;

/// where he is drawn in the paint order (main.rs): `Counter` = on the counter behind the typist (before the lamp, the
/// machine, the man and the mullion); `Machine` = at the typewriter (after the machine and the man's arm, before the
/// lamp again, the man's body and the mullion); `Radio` = on the radio (after the props, before the man's coat again)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layer { Counter, Machine, Radio }

/// the man's petting pose this frame (typist.rs): body 0 turn0, 1 turn1, 2+i pet<i>; behind 0 rest_r, 1 wd0, 2 wd1;
/// front 0..3 reach<i>, 4+i pet<i>
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ManPose { pub body: u8, pub behind: u8, pub front: Option<u8> }

/// what the room tells him this frame
#[derive(Clone, Copy, Debug, Default)]
pub struct Ctx {
    pub man_idle: bool,      // the typist stands with his hands off the keys
    pub idle_s: f32,         // seconds since the owner's last activity (0 while the seat is in use)
    pub owner_busy: bool,    // activity right now
    pub owl_busy: bool,      // a mail owl trip is on / due
    pub can_pet: bool,       // the man's petting cells are loaded
    pub mates: street::Mates, // the dwarfs out on the street who could play now (dwarfs.rs, last frame)
    pub pal: Option<street::Pal>, // the other cat, when both of them are out on the pavement
}

struct Fr {
    img: Arc<RenderImage>, sil: Option<Arc<RenderImage>>, warm: Option<Arc<RenderImage>>,
    hi: Option<Arc<RenderImage>>,              // street clips: drawn street::K times bigger out there, so baked denser
    ox: f32, oy: f32, w: f32, h: f32,          // plate offset of the rect from the anchor, plate size
    root: (f32, f32), head: (f32, f32), head_top: (f32, f32), paw: bool,
    eyes: Vec<(f32, f32, f32)>,                // open eyes (x, y, r) from the anchor, plate px (assets/kasim/eyes.json)
    mask: Vec<bool>, mw: usize, mh: usize,     // 1/4-res opacity mask (hover)
}
struct Clip { fps: f32, n: usize, frames: [Vec<Fr>; 2], height: f32, stride: f32 }
impl Clip {
    fn fr(&self, face: usize, i: usize) -> &Fr {
        let v = if self.frames[face].is_empty() { &self.frames[R] } else { &self.frames[face] };
        &v[i.min(v.len() - 1)]
    }
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Play { c: C, rev: bool, hs: f32 },   // one pass; the last frame's root motion (y scaled by hs) lands in the anchor
    Loop { c: C, secs: f32 },
    Walk { to: f32, trot: bool },        // turns first if he faces the other way
    Face(usize),
    TypeAt { secs: f32 },                // patting the keys beside the machine; a key per paw-down frame
    Sprawl { secs: f32 },                // across the machine; ends early (after 12 s) when the owner is busy
    RadioLie { secs: f32 },
    PetMaybe { wait: f32, n: u8 },       // lying on the radio, asking for a pet (rules: Kasim::pet_rule)
    PetWait { n: u8 },                   // the man lets go of the keys first
    Pet { n: u8 },                       // n loops of the 12-frame stroke
    Ask,                                 // at the edge, looking across: the peer's answer (kasim_link) decides the rest
    Cross(bool),                         // the edge clip on / off
    Gone,                                // off-screen: the lease goes to the peer
    Layer(Layer), Hold(bool), Claim(bool), Strikes(u32), Woke,
    // out on the street (street.rs)
    Place(Place),                        // where he is drawn from now on (and at which scale)
    Lane { to_x: f32, to_y: f32, to_k: f32, hop: Option<C> }, // ledge <-> pavement: a walk, or a jump clip, the scale easing with depth
    Watch { secs: f32 },                 // sitting, eyes on his playmate: over when the ball flies (or after secs)
    Chase,                               // a trot after the yarn ball; over at it, or to turn round
    Bat { secs: f32 },                   // sitting at the ball, patting it; the last pat sends it rolling
}

/// where he is: on the counter (and the radio), on the shop floor in front of it, or out on the pavement
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place { Counter, Floor, Street }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Force { RadioPet, Type, Sprawl, Walk, Sleep, Sit, Loaf, Boop, Out }

#[derive(Clone, Copy, Debug)]
struct Shown { c: C, i: usize, root: (f32, f32) }

pub struct Kasim {
    clips: Vec<Clip>,
    ppu: f32,
    shadow: Option<(Arc<RenderImage>, f32, f32)>,
    // places (plate), all from atlas.json
    radio: (f32, f32), radio_foot: f32, counter_y: f32, xmin: f32, xmax: f32,
    type_x: f32, sprawl: (f32, f32), boop_x: f32,
    // state
    x: f32, y: f32, face: usize,
    q: VecDeque<Step>, cur: Option<Step>, st: f32, dist: f32,
    mark: Layer, hold_mark: bool, claim: bool, strikes_out: u32,
    clock: f64, next_radio: f64, next_type: f64, awake_since: f64, awake_budget: f64, last_interrupt: f64, first_radio: bool,
    rng: u32, px: f32, force: Option<Force>, log: bool, last_small: u8,
    shown: Shown,
    hover: bool, hover_a: f32,
    pub pets: u32, pub radio_visits: u32,
    // two offices (kasim_link.rs)
    link: Option<Arc<Shared>>, present: bool, cross: bool, edge: Edge, departing: Option<f64>, next_visit: f64,
    pub crossings: u32,
    // the street (street.rs)
    place: Place, k: f32, next_out: f64, out: Option<street::Outing>, yarn: street::Yarn, mates: street::Mates,
    lane0: (f32, f32, f32), chase_wait: bool, yarn_imgs: Vec<Arc<RenderImage>>,
    /// the friend who lives on the pavement (street.rs make_resident); the other cat out there with him
    resident: bool, pal: Option<street::Pal>,
    /// how big he is next to the other cat (atlas.json "size"; Kasım 1, Neo smaller: owner 2026-12-03 "neo irl was smaller")
    size: f32, pal_size: f32,
    pub outings: u32,
    /// his name (atlas.json "name") and the dwarfs' lines with it, made once
    name: &'static str, lines: [&'static [&'static str]; 2],
}

fn f32_of(v: &Value) -> Option<f32> { v.as_f64().map(|x| x as f32) }
fn pair(v: &Value) -> Option<(f32, f32)> { Some((f32_of(&v[0])?, f32_of(&v[1])?)) }

impl Kasim {
    pub fn new(assets: &Path, maps: Option<&Maps>) -> Option<Self> { Self::new_in(&cat_dir(assets), maps) }
    pub fn new_in(dir: &Path, maps: Option<&Maps>) -> Option<Self> {
        let meta: Value = serde_json::from_slice(&std::fs::read(dir.join("atlas.json")).ok()?).ok()?;
        let ppu = f32_of(&meta["ppu"])?;
        let name: &'static str = Box::leak(meta["name"].as_str().unwrap_or("Kasım").to_string().into_boxed_str());
        let ims = [image::open(dir.join(meta["files"]["R"].as_str()?)).ok()?.into_rgba8(),
                   image::open(dir.join(meta["files"]["L"].as_str()?)).ok()?.into_rgba8()];
        let to8 = |c: [f32; 3]| [0, 1, 2].map(|i| (c[i] * 255. + 0.5).clamp(0., 255.) as u8);
        let floor = maps.map(|m| to8(m.floor));
        let warm_c = maps.map(|m| to8(m.warm_rgb));
        // eye positions per frame (tools/kasim_eyes.py); missing file = no night eye-shine, nothing else changes
        let eyes_meta: Value = std::fs::read(dir.join("eyes.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
        let mut clips = Vec::with_capacity(ALL.len());
        for (k, name) in NAMES.iter().enumerate() {
            let cm = &meta["clips"][*name];
            let on_radio = matches!(ALL[k], C::RadioSettle | C::RadioLie | C::PetIn | C::Pet | C::PetOut);
            let street = STREET_CLIPS.contains(&ALL[k]) && std::env::var_os("N4_KASIM_NO_HI").is_none();
            let mut frames: [Vec<Fr>; 2] = [Vec::new(), Vec::new()];
            for (fi, key) in ["R", "L"].iter().enumerate() {
                let Some(list) = cm["frames"].get(*key).and_then(|v| v.as_array()) else { continue };
                for (fidx, f) in list.iter().enumerate() {
                    let g = |k: &str| f.get(k).and_then(|v| v.as_f64());
                    let (x, y, w, h) = (g("x")? as u32, g("y")? as u32, g("w")? as u32, g("h")? as u32);
                    let im = &ims[fi];
                    if w == 0 || h == 0 || x + w > im.width() || y + h > im.height() { return None; }
                    let full = imageops::crop_imm(im, x, y, w, h).to_image();
                    let a = crate::lights::shrink(full.clone(), ppu);
                    let hi = street.then(|| crate::lights::shrink_k(full.clone(), ppu, street::K)).filter(|h| h.width() > a.width()).map(rgba_image);
                    let (ox, oy) = (g("ox")? as f32, g("oy")? as f32);
                    let sil = floor.map(|fl| {
                        let mut s = a.clone();
                        for p in s.pixels_mut() { p[0] = fl[0]; p[1] = fl[1]; p[2] = fl[2]; }
                        rgba_image(s)
                    });
                    // the lamp's pool lies on the counter top: strongest at his feet, gone ~30 plate px up (half res)
                    let warm = if on_radio { None } else { warm_c.map(|wc| {
                        let (hw, hh) = ((a.width() / 2).max(1), (a.height() / 2).max(1));
                        let mut s = imageops::resize(&a, hw, hh, imageops::FilterType::Triangle);
                        let k = (h as f32 / ppu) / hh as f32;
                        for (yy, row) in s.rows_mut().enumerate() {
                            let dy = oy + (yy as f32 + 0.5) * k;
                            let gk = (1. + dy / 30.).clamp(0., 1.);
                            for p in row { p[0] = wc[0]; p[1] = wc[1]; p[2] = wc[2]; p[3] = (p[3] as f32 * gk) as u8; }
                        }
                        rgba_image(s)
                    }) };
                    let (mw, mh) = ((w as usize).div_ceil(4), (h as usize).div_ceil(4));
                    let mut mask = vec![false; mw * mh];
                    for (px_, py_, p) in full.enumerate_pixels() { if p[3] > 110 { mask[(py_ as usize / 4) * mw + px_ as usize / 4] = true; } }
                    let marks = &f["marks"];
                    let down = &f["down"];
                    frames[fi].push(Fr {
                        sil, warm, hi, ox, oy, w: w as f32 / ppu, h: h as f32 / ppu,
                        root: pair(&f["root"]).unwrap_or((0., 0.)),
                        head: pair(&marks["head"]).unwrap_or((0., -50.)), head_top: pair(&marks["headTop"]).unwrap_or((0., -60.)),
                        paw: down.as_array().is_some_and(|d| d.iter().any(|v| v.as_u64() == Some(1))),
                        eyes: eyes_meta["eyes"][*name][*key][fidx].as_array().map(|v| v.iter().filter_map(|e| Some((f32_of(&e[0])?, f32_of(&e[1])?, f32_of(&e[2])?))).collect()).unwrap_or_default(),
                        mask, mw, mh, img: rgba_image(a),
                    });
                }
            }
            if frames[R].is_empty() && frames[L].is_empty() {
                if OPTIONAL.contains(&ALL[k]) { clips.push(Clip { fps: 1., n: 0, frames, height: 0., stride: 0. }); continue; }
                eprintln!("n4-office: kasim atlas has no clip {name}"); return None;
            }
            let n = frames[R].len().max(frames[L].len());
            clips.push(Clip { fps: f32_of(&cm["fps"]).unwrap_or(8.).max(1.), n, frames, height: f32_of(&cm["height"]).unwrap_or(40.),
                              stride: f32_of(&cm["stride"]).unwrap_or(27.6) });
        }
        let shadow = (|| {
            let s = &meta["shadow"];
            let im = image::open(dir.join(s["file"].as_str()?)).ok()?.into_rgba8();
            Some((rgba_image(im), f32_of(&s["w"])?, f32_of(&s["h"])?))
        })();
        let sg = &meta["suggest"];
        let radio = pair(&meta["radio"]["anchor"]).unwrap_or((852., 646.));
        let counter_y = f32_of(&sg["counter_y"]).unwrap_or(686.);
        let hop = &clips[C::HopUp as usize];
        let hop_dx = hop.fr(L, hop.n - 1).root.0.abs();
        let radio_foot = radio.0 + hop_dx;
        let walk = pair(&sg["walk_x"]).unwrap_or((935., 1860.));
        // the right end: the storefront pillar at plate x ~1700 (the X display behind it) - he stays left of it
        let xmax = walk.1.min(1640.);
        // the suggested spot (1118) leaves his paw (marks.key) on the lamp's foot, 12 px short of the machine: he sits
        // with the paw on the machine's right-hand keys instead (the typewriter ends at plate x ~1080)
        let type_x = pair(&sg["type"]["anchor"]).map(|p| p.0).unwrap_or(1118.) - 20.;
        let sprawl = pair(&sg["sprawl_on_keys"]["anchor"]).unwrap_or((1052., 675.));
        let seed = std::env::var("N4_KASIM_SEED").ok().and_then(|s| s.parse::<u32>().ok())
            .unwrap_or_else(|| (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u32).unwrap_or(1)) | 1);
        let force = match std::env::var("N4_KASIM_FORCE").as_deref() {
            Ok("radio_pet") | Ok("radio") => Some(Force::RadioPet), Ok("type") => Some(Force::Type), Ok("sprawl") => Some(Force::Sprawl),
            Ok("walk") => Some(Force::Walk), Ok("sleep") => Some(Force::Sleep), Ok("sit") => Some(Force::Sit), Ok("loaf") => Some(Force::Loaf),
            Ok("boop") => Some(Force::Boop), Ok("out") => Some(Force::Out), _ => None,
        };
        let x0 = std::env::var("N4_KASIM_X").ok().and_then(|s| s.parse::<f32>().ok());
        let mut k = Self {
            clips, ppu, shadow, radio, radio_foot, counter_y, xmin: radio_foot, xmax, type_x, sprawl,
            boop_x: 1068., x: 0., y: counter_y, face: L,
            q: VecDeque::with_capacity(QCAP), cur: None, st: 0., dist: 0.,
            mark: Layer::Counter, hold_mark: false, claim: false, strikes_out: 0,
            clock: 0., next_radio: 0., next_type: 0., awake_since: 0., awake_budget: 0., last_interrupt: f64::NEG_INFINITY, first_radio: true,
            rng: seed, px: 0., force, last_small: 9, log: std::env::var_os("N4_KASIM_LOG").is_some(),
            shown: Shown { c: C::Stand, i: 0, root: (0., 0.) }, hover: false, hover_a: 0., pets: 0, radio_visits: 0,
            link: None, present: true, cross: false, edge: Edge::Right, departing: None, next_visit: 0., crossings: 0,
            place: Place::Counter, k: 1., next_out: 0., out: None, yarn: street::Yarn::default(), mates: [None; crate::dwarfs::N], outings: 0,
            lane0: (0., 0., 1.), chase_wait: false, yarn_imgs: street::bake_yarn(), resident: false, pal: None, size: f32_of(&meta["size"]).unwrap_or(1.).clamp(0.5, 1.5), pal_size: 1.,
            name, lines: street::lines(name),
        };
        k.next_visit = std::env::var("N4_KASIM_VISIT").ok().and_then(|s| s.parse::<f64>().ok()).unwrap_or_else(|| k.mood_gap());
        k.next_out = std::env::var("N4_KASIM_OUT").ok().and_then(|s| s.parse::<f64>().ok()).unwrap_or_else(|| k.out_gap());
        k.x = x0.unwrap_or_else(|| k.rr(1260., 1560.)).clamp(k.xmin, k.xmax);
        k.face = if k.rf() < 0.5 { L } else { R };
        // the first radio visit a few minutes in (with a pet, when the man is free), the keys later
        // (after a restart the owner is usually looking: the first awake stretch holds a radio visit and the keys)
        k.next_radio = k.rr(80., 140.) as f64;
        k.next_type = k.rr(330., 450.) as f64;
        k.awake_budget = k.rr(480., 560.) as f64;
        if k.force.is_none() {
            k.px = k.x;
            let s = k.rr(18., 30.);
            k.sit(s);
        }
        Some(k)
    }

    // ---- PRNG ------------------------------------------------------------------------------------------------------
    fn rand(&mut self) -> u32 { let mut x = self.rng; x ^= x << 13; x ^= x >> 17; x ^= x << 5; self.rng = x; x }
    fn rf(&mut self) -> f32 { (self.rand() >> 8) as f32 / (1u32 << 24) as f32 }
    /// owner 2026-12-01: "random attitude" - he goes to the other office whenever he likes. A mood per stay:
    /// restless (1.5-5 min), curious (6-18 min) or settled (20-50 min).
    fn mood_gap(&mut self) -> f64 {
        let m = self.rf();
        (if m < 0.25 { self.rr(90., 300.) } else if m < 0.70 { self.rr(360., 1080.) } else { self.rr(1200., 3000.) }) as f64
    }
    fn rr(&mut self, a: f32, b: f32) -> f32 { a + (b - a) * self.rf() }

    // ---- what main.rs / typist.rs / owl.rs read ------------------------------------------------------------------
    /// the man must keep his hands off the keys (the cat is at / on the machine, or he pets him)
    pub fn hold_man(&self) -> bool { self.present && self.hold_mark || matches!(self.cur, Some(Step::PetWait { .. }) | Some(Step::Pet { .. })) }
    /// the radio is his (on it or on the way): the owl perches elsewhere
    pub fn radio_claimed(&self) -> bool { self.present && self.claim }
    /// keys his paws pressed since the last call
    pub fn take_strikes(&mut self) -> u32 { std::mem::take(&mut self.strikes_out) }
    pub fn layer(&self) -> Layer { if self.y + self.shown.root.1 <= self.radio.1 + 2. { Layer::Radio } else { self.mark } }
    pub fn on_radio(&self) -> bool { self.present && self.layer() == Layer::Radio }

    pub fn state(&self) -> &'static str {
        if !self.present { return "away"; }
        match self.cur {
            None => "-", Some(Step::Walk { .. }) => "walk", Some(Step::TypeAt { .. }) => "type", Some(Step::Sprawl { .. }) => "sprawl",
            Some(Step::RadioLie { .. }) => "radio_lie", Some(Step::PetMaybe { .. }) => "radio_ask", Some(Step::PetWait { .. }) => "pet_wait",
            Some(Step::Pet { .. }) => "pet", Some(Step::Ask) => "ask",
            Some(Step::Lane { .. }) => "door", Some(Step::Watch { .. }) => "watch", Some(Step::Chase) => "chase", Some(Step::Bat { .. }) => "bat", Some(Step::Play { c, .. }) | Some(Step::Loop { c, .. }) => NAMES[c as usize], _ => "-",
        }
    }
    pub fn x(&self) -> f32 { self.x }
    /// the man's pose while he pets him
    pub fn man_pose(&self) -> Option<ManPose> {
        let Some(Step::Pet { n }) = self.cur else { return None };
        let k = (self.st * self.pet_fps()) as usize;
        let e = 6 + 12 * n as usize;
        Some(match k {
            0 => ManPose { body: 0, behind: 1, front: None },
            1 => ManPose { body: 0, behind: 2, front: None },
            2..=5 => ManPose { body: if k < 3 { 0 } else { 1 }, behind: 0, front: Some((k - 2) as u8) },
            _ if k < e => { let i = ((k - 6) % 12) as u8; ManPose { body: 2 + i, behind: 0, front: Some(4 + i) } }
            _ if k < e + 4 => ManPose { body: if k < e + 3 { 1 } else { 0 }, behind: 0, front: Some((3 - (k - e)) as u8) },
            _ if k == e + 4 => ManPose { body: 0, behind: 2, front: None },
            _ => ManPose { body: 0, behind: 1, front: None },
        })
    }
    fn pet_fps(&self) -> f32 { self.clips[C::Pet as usize].fps }

    // ---- planning --------------------------------------------------------------------------------------------------
    fn push(&mut self, s: Step) { if self.q.len() < QCAP { self.q.push_back(s); } }
    fn walk(&mut self, to: f32) {
        let to = to.clamp(self.xmin, self.xmax);
        let trot = (to - self.px).abs() > 330. && self.rf() < 0.3;
        self.push(Step::Walk { to, trot });
        self.px = to;
    }
    fn sit(&mut self, secs: f32) {
        self.push(Step::Play { c: C::SitDown, rev: false, hs: 1. });
        let mut left = secs;
        while left > 0.5 && self.q.len() < QCAP - 4 {
            let a = self.rr(6., 14.).min(left);
            self.push(Step::Loop { c: C::Sit, secs: a });
            left -= a;
            if left > 1. { self.push(Step::Play { c: C::SitBlink, rev: false, hs: 1. }); }
        }
        self.push(Step::Play { c: C::SitDown, rev: true, hs: 1. });
    }
    fn loaf(&mut self, secs: f32) {
        self.push(Step::Play { c: C::SitDown, rev: false, hs: 1. });
        let a = self.rr(2., 4.);
        self.push(Step::Loop { c: C::Sit, secs: a });
        self.push(Step::Play { c: C::LoafDown, rev: false, hs: 1. });
        self.push(Step::Loop { c: C::Loaf, secs });
        self.push(Step::Play { c: C::LoafDown, rev: true, hs: 1. });
        self.push(Step::Play { c: C::SitBlink, rev: false, hs: 1. });
        self.push(Step::Loop { c: C::Sit, secs: 2. });
        self.push(Step::Play { c: C::SitDown, rev: true, hs: 1. });
    }
    fn sleep(&mut self, secs: f32) {
        self.push(Step::Play { c: C::SitDown, rev: false, hs: 1. });
        let a = self.rr(3., 6.);
        self.push(Step::Loop { c: C::Sit, secs: a });
        self.push(Step::Play { c: C::LoafDown, rev: false, hs: 1. });
        let b = self.rr(8., 20.);
        self.push(Step::Loop { c: C::Loaf, secs: b });
        self.push(Step::Play { c: C::CurlDown, rev: false, hs: 1. });
        self.push(Step::Loop { c: C::Sleep, secs });
        self.push(Step::Play { c: C::CurlDown, rev: true, hs: 1. });
        let d = self.rr(4., 10.);
        self.push(Step::Loop { c: C::Loaf, secs: d });
        self.push(Step::Play { c: C::LoafDown, rev: true, hs: 1. });
        self.push(Step::Play { c: C::SitBlink, rev: false, hs: 1. });
        let e = self.rr(2., 4.);
        self.push(Step::Loop { c: C::Sit, secs: e });
        self.push(Step::Play { c: C::SitDown, rev: true, hs: 1. });
        self.push(Step::Play { c: C::Stretch, rev: false, hs: 1. });
        self.push(Step::Woke);
    }
    /// off the left part of the counter (behind the man / the machine) to the open counter right of the bell
    /// (the Counter <-> Machine layer switch happens out here, where his frame overlaps neither the lamp nor the machine)
    fn to_open(&mut self) { if self.px < 1190. { let x = self.rr(1195., 1250.); self.walk(x); } }
    fn plan_radio(&mut self, pet: bool, lie: f32) {
        self.radio_visits += 1;
        self.push(Step::Claim(true));
        self.push(Step::Layer(Layer::Counter));
        let foot = self.radio_foot;
        self.walk(foot);
        self.push(Step::Face(L));
        let a = self.rr(0.8, 1.6);
        self.push(Step::Loop { c: C::Stand, secs: a });      // a look up at it first
        self.push(Step::Play { c: C::HopUp, rev: false, hs: 1. });
        self.push(Step::Face(R));
        self.push(Step::Play { c: C::RadioSettle, rev: false, hs: 1. });
        let first = self.rr(15., 40.);
        self.push(Step::RadioLie { secs: first });
        if pet { let n = 3 + (self.rand() % 3) as u8; self.push(Step::PetMaybe { wait: 90., n }); }
        self.push(Step::RadioLie { secs: lie });
        self.push(Step::Play { c: C::RadioSettle, rev: true, hs: 1. });
        self.push(Step::Loop { c: C::Stand, secs: 1.2 });
        self.push(Step::Play { c: C::HopDown, rev: false, hs: 1. });
        self.push(Step::Claim(false));
        self.px = foot + 24.;
        let x = self.rr(1180., 1480.);
        self.walk(x);
    }
    fn plan_type(&mut self, secs: f32) {
        self.push(Step::Layer(Layer::Counter));
        self.to_open();
        self.push(Step::Layer(Layer::Machine));
        let tx = self.type_x;
        self.walk(tx);
        self.push(Step::Face(L));
        self.push(Step::Hold(true));
        self.push(Step::Play { c: C::SitDown, rev: false, hs: 1. });
        self.push(Step::TypeAt { secs });
        self.push(Step::Hold(false));
        let a = self.rr(3., 7.);
        self.push(Step::Loop { c: C::Sit, secs: a });
        self.push(Step::Play { c: C::SitBlink, rev: false, hs: 1. });
        self.push(Step::Play { c: C::SitDown, rev: true, hs: 1. });
        self.walk(1195.);
        self.push(Step::Layer(Layer::Counter));
        let x = self.rr(1240., 1560.);
        self.walk(x);
    }
    fn plan_sprawl(&mut self, secs: f32) {
        self.push(Step::Layer(Layer::Counter));
        self.to_open();
        self.push(Step::Layer(Layer::Machine));
        let hop = &self.clips[C::HopUp as usize];
        let (dx, hh) = (hop.fr(L, hop.n - 1).root.0.abs(), hop.height);
        let (sx, sy) = self.sprawl;
        let hs = ((self.counter_y - sy) / hh).max(0.);
        self.walk(sx + dx);
        self.push(Step::Face(L));
        self.push(Step::Hold(true));
        self.push(Step::Play { c: C::HopUp, rev: false, hs });
        self.push(Step::Play { c: C::SprawlDown, rev: false, hs: 1. });
        self.push(Step::Strikes(3));
        self.push(Step::Sprawl { secs });
        self.push(Step::Play { c: C::SprawlDown, rev: true, hs: 1. });
        self.push(Step::Face(R));
        let hd = self.clips[C::HopDown as usize].height;
        self.push(Step::Play { c: C::HopDown, rev: false, hs: (self.counter_y - sy) / hd });
        self.push(Step::Hold(false));
        let ddx = { let c = &self.clips[C::HopDown as usize]; c.fr(R, c.n - 1).root.0 };
        self.px = sx + ddx;
        self.walk(1195.);
        self.push(Step::Layer(Layer::Counter));
        let x = self.rr(1240., 1560.);
        self.walk(x);
    }
    fn plan_boop(&mut self) {
        self.push(Step::Layer(Layer::Counter));
        self.to_open();
        self.push(Step::Layer(Layer::Machine));
        let bx = self.boop_x;
        self.walk(bx);
        self.push(Step::Face(L));
        self.push(Step::Play { c: C::Boop, rev: false, hs: 1. });
        if self.rf() < 0.5 { self.push(Step::Play { c: C::Boop, rev: false, hs: 1. }); }
        let a = self.rr(1., 2.5);
        self.push(Step::Loop { c: C::Stand, secs: a });
        self.walk(1195.);
        self.push(Step::Layer(Layer::Counter));
    }
    fn wander_target(&mut self) -> f32 {
        for _ in 0..6 {
            let x = self.rr(1160., self.xmax);
            if (x - self.px).abs() > 70. { return x; }
        }
        if self.px > 1400. { 1200. } else { 1550. }
    }

    fn plan(&mut self, ctx: &Ctx) {
        self.px = self.x;
        if self.place != Place::Counter { self.plan_street(); return; }
        if let Some(f) = self.force { self.plan_forced(f); return; }
        let now = self.clock;
        // the other office: called over there, or his own time for a visit (only with the peer up and able to host him)
        if let Some(l) = self.link.clone() {
            if l.take_want_leave() { self.plan_leave(); return; }
            if now >= self.next_visit && !ctx.owl_busy {
                if l.peer_ok() { self.plan_leave(); return; }
                self.next_visit = now + self.rr(300., 600.) as f64;
            }
        }
        // `n4-office kasim-out`: the owner invites him out to the street now (to meet Neo, say)
        let inv = crate::kasim_link::state_dir().join("kasim-out");
        if !self.resident && inv.exists() { let _ = std::fs::remove_file(&inv); self.next_out = now; }
        // out to the street now and then, when he feels like it (owner 2026-12-03: "keyfine göre")
        if now >= self.next_out && !ctx.owl_busy && self.can_go_out() {
            self.next_out = now + self.out_gap();
            self.plan_out();
            return;
        }
        if now >= self.next_radio && !ctx.owl_busy {
            self.next_radio = now + self.rr(720., 1320.) as f64;
            let pet = self.first_radio || self.rf() < 0.5;
            self.first_radio = false;
            let lie = self.rr(60., 200.);
            self.plan_radio(pet, lie);
            return;
        }
        if now >= self.next_type {
            self.next_type = now + self.rr(900., 1200.) as f64;
            if self.rf() < 0.35 { let s = self.rr(20., 45.); self.plan_sprawl(s); } else { let s = self.rr(8., 16.); self.plan_type(s); }
            return;
        }
        if now - self.awake_since >= self.awake_budget {
            let x = self.wander_target();
            self.walk(x);
            let s = self.rr(240., 600.);
            self.sleep(s);
            self.awake_since = f64::INFINITY;              // Woke resets it
            return;
        }
        // a small thing, not the same one twice in a row (sit, get up, sit again looks mechanical)
        let mut r = self.rf();
        let kind = |r: f32| -> u8 { if r < 0.36 { 0 } else if r < 0.62 { 1 } else if r < 0.74 { 2 } else if r < 0.84 { 3 } else if r < 0.90 { 4 } else { 5 } };
        for _ in 0..4 { if kind(r) != self.last_small || kind(r) == 0 { break; } r = self.rf(); }
        self.last_small = kind(r);
        if r < 0.36 {
            let x = self.wander_target();
            self.walk(x);
            let s = self.rr(2., 6.);
            self.push(Step::Loop { c: C::Stand, secs: s });
        } else if r < 0.62 {
            let s = self.rr(15., 50.);
            self.sit(s);
        } else if r < 0.74 {
            let s = self.rr(30., 100.);
            self.loaf(s);
        } else if r < 0.84 {
            self.plan_boop();
        } else if r < 0.90 {
            self.push(Step::Play { c: C::Stretch, rev: false, hs: 1. });
        } else {
            let f = if self.face == R { L } else { R };
            self.push(Step::Face(f));
            let s = self.rr(2., 5.);
            self.push(Step::Loop { c: C::Stand, secs: s });
        }
    }
    // ---- two offices (kasim_link.rs) ------------------------------------------------------------------------------
    /// hook up the link (main.rs): he is here at the start only if this office holds the lease
    pub fn set_link(&mut self, sh: Arc<Shared>) {
        self.edge = sh.edge;
        self.present = sh.holds();
        if !self.present { self.q.clear(); self.cur = None; self.reset_marks(); }
        self.link = Some(sh);
    }
    fn reset_marks(&mut self) {
        self.hold_mark = false; self.claim = false; self.cross = false; self.mark = Layer::Counter; self.departing = None;
        self.place = Place::Counter; self.k = 1.; self.out = None; self.yarn = street::Yarn::default();
    }
    fn has(&self, c: C) -> bool { self.clips[c as usize].n > 0 }
    fn clip_x(&self) -> f32 { if self.edge == Edge::Right { RIGHT_CLIP } else { LEFT_CLIP } }
    fn hidden_x(&self) -> f32 { if self.edge == Edge::Right { RIGHT_CLIP + HIDE } else { LEFT_CLIP - HIDE } }
    /// at the edge, facing the other screen (msi: the right end of the counter; monster: up on the radio, facing left)
    fn plan_leave(&mut self) {
        self.push(Step::Layer(Layer::Counter));
        match self.edge {
            Edge::Right => {
                let x = self.xmax;
                self.walk(x);
                self.push(Step::Face(R));
            }
            Edge::Left => {
                self.push(Step::Claim(true));
                let foot = self.radio_foot;
                self.walk(foot);
                self.push(Step::Face(L));
                let a = self.rr(0.8, 1.4);
                self.push(Step::Loop { c: C::Stand, secs: a });
                self.push(Step::Play { c: C::HopUp, rev: false, hs: 1. });     // onto the radio, still facing left
            }
        }
        self.push(Step::Ask);
    }
    /// the peer said READY: out over the edge (monster: down off the radio onto the back cabinet first)
    fn queue_out(&mut self) {
        self.push(Step::Cross(true));
        if self.edge == Edge::Left { self.push(Step::Play { c: C::HopDown, rev: false, hs: 1. }); }
        if self.has(C::LeapOut) { self.push(Step::Play { c: C::LeapOut, rev: false, hs: 1. }); }
        let to = self.hidden_x();
        self.push(Step::Walk { to, trot: true });
        self.push(Step::Gone);
    }
    /// no answer / no room over there: a moment looking across, then back to the room
    fn queue_give_up(&mut self) {
        self.push(Step::Play { c: C::SitDown, rev: false, hs: 1. });
        let a = self.rr(3., 6.);
        self.push(Step::Loop { c: C::Sit, secs: a });
        self.push(Step::Play { c: C::SitBlink, rev: false, hs: 1. });
        self.push(Step::Play { c: C::SitDown, rev: true, hs: 1. });
        self.px = self.x;
        if self.edge == Edge::Left {
            self.push(Step::Face(R));
            self.push(Step::Play { c: C::HopDown, rev: false, hs: 1. });
            self.push(Step::Claim(false));
            let c = &self.clips[C::HopDown as usize];
            self.px = self.x + c.fr(R, c.n - 1).root.0;
        }
        let x = self.rr(1180., 1480.);
        self.walk(x);
        self.next_visit = self.clock + self.rr(300., 900.) as f64;
    }
    /// he comes in from this office's edge (Leap: leap_in, else a trot; WalkIn: reclaimed, he walks in)
    fn plan_arrive(&mut self, how: Arrive) {
        self.q.clear(); self.cur = None; self.reset_marks();
        self.present = true;
        if how == Arrive::Appear {
            // this office started with him: he is just there on the counter, as without a link
            self.y = self.counter_y;
            self.x = self.rr(1260., 1560.).clamp(self.xmin, self.xmax);
            self.px = self.x;
            let s = self.rr(18., 30.);
            self.sit(s);
            return;
        }
        self.cross = true;
        self.awake_since = self.clock; self.awake_budget = self.rr(200., 400.) as f64;
        self.next_visit = self.clock + self.mood_gap();
        self.face = if self.edge == Edge::Right { L } else { R };
        let land = if self.edge == Edge::Right { self.xmax - 40. } else { CABINET_X };
        let hidden = self.hidden_x();
        self.x = hidden; self.y = self.counter_y;
        if how == Arrive::Leap && self.has(C::LeapIn) {
            let cl = &self.clips[C::LeapIn as usize];
            let r = cl.fr(self.face, cl.n - 1).root;
            let (sx, sy) = (land - r.0, self.counter_y - r.1);
            // the take-off spot is past the line already (he leaps in from behind it); else a trot to it first
            let inside = if self.edge == Edge::Right { sx < hidden } else { sx > hidden };
            self.y = sy;
            if inside { self.push(Step::Walk { to: sx, trot: true }); } else { self.x = sx; }
            self.push(Step::Play { c: C::LeapIn, rev: false, hs: 1. });
        } else {
            self.push(Step::Walk { to: land, trot: how == Arrive::Leap });
        }
        match self.edge {
            Edge::Right => {
                self.push(Step::Cross(false));
                if self.has(C::LookSide) { self.push(Step::Play { c: C::LookSide, rev: false, hs: 1. }); }
                else { let a = self.rr(1., 2.); self.push(Step::Loop { c: C::Stand, secs: a }); }
                self.px = land;
                let s = self.rr(10., 25.);
                self.sit(s);
            }
            Edge::Left => {
                // up onto the radio from the cabinet, then down onto the counter like after a radio visit
                self.push(Step::Claim(true));
                self.push(Step::Play { c: C::HopUp, rev: false, hs: 1. });
                self.push(Step::Cross(false));
                let a = self.rr(0.8, 1.5);
                self.push(Step::Loop { c: C::Stand, secs: a });
                self.push(Step::Play { c: C::HopDown, rev: false, hs: 1. });
                self.push(Step::Claim(false));
                self.px = self.radio_foot + 24.;
                let x = self.rr(1180., 1480.);
                self.walk(x);
            }
        }
        if self.log { eprintln!("n4-office kasim arrives {how:?} at the {:?} edge", self.edge); }
    }
    fn vanish(&mut self) {
        if self.log { eprintln!("n4-office kasim: the lease is the peer's - hidden here"); }
        self.q.clear(); self.cur = None; self.reset_marks(); self.present = false; self.hover = false; self.hover_a = 0.;
    }
    /// reconcile with the lease every frame (atomics only): never shown without it, never missing with it
    fn follow_link(&mut self) {
        let Some(l) = self.link.clone() else { return };
        let holds = l.holds();
        if let Some(t) = self.departing {
            // gone from here: wait for the link to hand the lease over (a few ms); if it never does, he comes back
            if !holds { self.departing = None; } else if self.clock - t > 6. { self.departing = None; self.plan_arrive(Arrive::WalkIn); }
            return;
        }
        if self.present && !holds { self.vanish(); }
        else if !self.present && holds { let k = l.arrive_kind(); self.plan_arrive(k); }
        // called to the other office: break off a quiet moment on the counter (not petting, typing, the radio)
        if self.present && self.force.is_none() && l.want_leave_pending() && self.interruptible() {
            l.take_want_leave();
            let getup: &[C] = match self.cur {
                Some(Step::Loop { c: C::Sit, .. }) => &[C::SitDown],
                Some(Step::Loop { c: C::Loaf, .. }) => &[C::LoafDown, C::SitDown],
                Some(Step::Loop { c: C::Sleep, .. }) => &[C::CurlDown, C::LoafDown, C::SitDown],
                _ => &[],
            };
            self.q.clear(); self.cur = None;
            for c in getup { self.push(Step::Play { c: *c, rev: true, hs: 1. }); }
            if self.awake_since.is_infinite() { self.awake_since = self.clock; self.awake_budget = self.rr(90., 240.) as f64; }
            self.px = self.x;
            self.plan_leave();
        }
    }
    fn interruptible(&self) -> bool {
        self.place == Place::Counter && !self.hold_mark && !self.claim && self.mark == Layer::Counter && self.layer() == Layer::Counter && !self.cross
            && match self.cur { None | Some(Step::Walk { .. }) => true, Some(Step::Loop { c, .. }) => matches!(c, C::Sit | C::Stand | C::Loaf | C::Sleep), _ => false }
    }

    /// test hook: one activity over and over (N4_KASIM_FORCE)
    fn plan_forced(&mut self, f: Force) {
        match f {
            Force::RadioPet => {
                if self.claim && self.layer() == Layer::Radio {
                    self.push(Step::RadioLie { secs: 3. });
                    self.push(Step::PetMaybe { wait: 0., n: 3 });
                } else {
                    // up, then the loop above (the tail of plan_radio is cut off)
                    self.plan_radio(false, 1.);
                    while self.q.len() > 9 { self.q.pop_back(); }
                }
            }
            Force::Type => self.plan_type(600.),
            Force::Sprawl => self.plan_sprawl(600.),
            Force::Walk => { let x = if self.x > 1400. { 1180. } else { 1600. }; self.walk(x); self.push(Step::Loop { c: C::Stand, secs: 1.5 }); }
            Force::Sleep => { self.sleep(3600.); }
            Force::Sit => self.sit(600.),
            Force::Loaf => self.loaf(600.),
            Force::Boop => self.plan_boop(),
            Force::Out => if self.can_go_out() { self.plan_out() } else { self.push(Step::Loop { c: C::Stand, secs: 2. }) },
        }
    }

    // ---- running -----------------------------------------------------------------------------------------------
    fn begin(&mut self, s: Step) { self.cur = Some(s); self.st = 0.; self.dist = 0.; if self.log { eprintln!("n4-office kasim {:.1}s x {:.0} y {:.0} {:?}", self.clock, self.x, self.y, s); } }
    fn turn_to(&self, f: usize) -> Step { Step::Play { c: C::Turn, rev: f == R, hs: 1. } }
    fn start_next(&mut self, ctx: &Ctx) {
        for _ in 0..(QCAP * 2) {
            let Some(s) = self.q.pop_front() else {
                self.plan(ctx);
                if self.q.is_empty() { self.q.push_back(Step::Loop { c: C::Stand, secs: 2. }); }
                continue;
            };
            match s {
                Step::Layer(l) => self.mark = l,
                Step::Hold(h) => self.hold_mark = h,
                Step::Claim(c) => self.claim = c,
                Step::Strikes(n) => self.strikes_out += n,
                Step::Woke => { self.awake_since = self.clock; self.awake_budget = self.rr(90., 240.) as f64; }
                Step::Cross(c) => self.cross = c,
                Step::Place(p) => {
                    self.place = p;
                    if p == Place::Counter { self.k = 1.; self.out = None; self.yarn = street::Yarn::default(); }
                    if self.log { eprintln!("n4-office kasim {:.1}s now on the {p:?} at x {:.0} y {:.0}", self.clock, self.x, self.y); }
                }
                Step::Gone => {
                    // off this screen: the link writes the peer's lease and sends COMMIT; the peer plays him in
                    if self.log { eprintln!("n4-office kasim {:.1}s gone over the {:?} edge", self.clock, self.edge); }
                    self.q.clear(); self.cur = None; self.reset_marks();
                    self.present = false; self.departing = Some(self.clock); self.crossings += 1;
                    if let Some(l) = &self.link { l.commit(); }
                    return;
                }
                Step::Ask => { if let Some(l) = &self.link { l.ask_leave(); } self.begin(s); return; }
                Step::Face(f) => if self.face != f { let t = self.turn_to(f); self.begin(t); return; },
                Step::Walk { to, .. } => {
                    if (to - self.x).abs() < 0.5 { continue; }
                    // out over the edge: a leap that carried him past the hiding point already needs no walk back
                    if self.cross && to == self.hidden_x() && (if self.edge == Edge::Right { self.x >= to } else { self.x <= to }) { continue; }
                    let dir = if to < self.x { L } else { R };
                    if dir != self.face { self.q.push_front(s); let t = self.turn_to(dir); self.begin(t); return; }
                    self.begin(s); return;
                }
                _ => { self.begin(s); return; }
            }
        }
    }

    /// advance the current step by dt; true = it is over
    fn update(&mut self, dt: f32, ctx: &Ctx) -> bool {
        let Some(s) = self.cur else { return true };
        let prev_st = self.st;
        self.st += dt;
        match s {
            Step::Play { c, rev, hs } => {
                let cl = &self.clips[c as usize];
                if self.st * cl.fps >= cl.n as f32 {
                    if !rev { let r = cl.fr(self.face, cl.n - 1).root; self.x += r.0 * self.k; self.y += r.1 * hs * self.k; }
                    if c == C::Turn { self.face = if rev { R } else { L }; }
                    return true;
                }
                false
            }
            Step::Loop { secs, .. } | Step::RadioLie { secs } => self.st >= secs,
            Step::Walk { to, trot } => {
                let cl = &self.clips[if trot { C::Trot } else { C::Walk } as usize];
                let v = cl.stride / cl.n as f32 * cl.fps * self.k;
                let d = (v * dt).min((to - self.x).abs());
                self.x += if to < self.x { -d } else { d };
                self.dist += d;
                if (to - self.x).abs() < 0.25 { self.x = to; return true; }
                false
            }
            Step::TypeAt { secs } => {
                let cl = &self.clips[C::Type as usize];
                let (a, b) = ((prev_st * cl.fps) as usize % cl.n, (self.st * cl.fps) as usize % cl.n);
                if a != b && cl.fr(self.face, b).paw { self.strikes_out += 1; }
                self.st >= secs
            }
            Step::Sprawl { secs } => self.st >= secs || (self.force.is_none() && self.st >= 12. && ctx.owner_busy),
            Step::PetMaybe { wait, n } => {
                if !ctx.can_pet { return true; }
                if ctx.owl_busy && self.force.is_none() { return self.st >= wait + 30.; }
                let calm = ctx.idle_s >= 8. && !ctx.owner_busy;
                let interrupt = self.clock - self.last_interrupt >= 600.;
                if calm || interrupt || self.force.is_some() {
                    let n = if calm || self.force.is_some() { n } else { self.last_interrupt = self.clock; 2 };
                    self.begin(Step::PetWait { n });
                    return false;
                }
                self.st >= wait
            }
            Step::PetWait { n } => {
                if ctx.man_idle { self.pets += 1; self.begin(Step::Pet { n }); return false; }
                self.st >= 5.
            }
            Step::Pet { n } => self.st * self.pet_fps() >= (12 + 12 * n as usize) as f32,
            Step::Lane { .. } | Step::Watch { .. } | Step::Chase | Step::Bat { .. } => self.update_street(s, prev_st, dt),
            Step::Ask => {
                // a look across first (>= 1.5 s), then whatever the peer said; no answer within 12 s = unreachable
                let Some(l) = self.link.clone() else { self.queue_give_up(); return true };
                let r = l.leave_state();
                if self.st < 1.5 || (r == kasim_link::LEAVE_PENDING && self.st < 12.) { return false; }
                if r == kasim_link::LEAVE_READY { self.queue_out(); } else {
                    if self.log { eprintln!("n4-office kasim: the peer did not take him ({r}) - back to the room"); }
                    l.abort(); self.queue_give_up();
                }
                true
            }
            _ => true,
        }
    }

    /// which cell shows now
    fn compute_shown(&self) -> Shown {
        let gl = |c: C| -> usize { let cl = &self.clips[c as usize]; (self.clock as f32 * cl.fps) as usize % cl.n };
        let Some(s) = self.cur else { return Shown { c: C::Stand, i: gl(C::Stand), root: (0., 0.) } };
        match s {
            Step::Play { c, rev, hs } => {
                let cl = &self.clips[c as usize];
                let i = ((self.st * cl.fps) as usize).min(cl.n - 1);
                let i = if rev { cl.n - 1 - i } else { i };
                let r = if rev { (0., 0.) } else { cl.fr(self.face, i).root };
                Shown { c, i, root: (r.0, r.1 * hs) }
            }
            Step::Loop { c, .. } => Shown { c, i: gl(c), root: (0., 0.) },
            Step::Walk { trot, .. } => {
                let c = if trot { C::Trot } else { C::Walk };
                let cl = &self.clips[c as usize];
                Shown { c, i: (self.dist / (cl.stride * self.k / cl.n as f32)) as usize % cl.n, root: (0., 0.) }
            }
            Step::TypeAt { .. } => { let cl = &self.clips[C::Type as usize]; Shown { c: C::Type, i: (self.st * cl.fps) as usize % cl.n, root: (0., 0.) } }
            Step::Sprawl { .. } => Shown { c: C::Sprawl, i: gl(C::Sprawl), root: (0., 0.) },
            Step::Ask => { let c = if self.has(C::LookSide) { C::LookSide } else { C::Stand }; Shown { c, i: gl(c), root: (0., 0.) } }
            Step::Chase if self.chase_wait => Shown { c: C::Stand, i: gl(C::Stand), root: (0., 0.) },
            Step::Lane { hop: Some(c), .. } => {
                let cl = &self.clips[c as usize];
                Shown { c, i: ((self.st * cl.fps) as usize).min(cl.n - 1), root: (0., 0.) }
            }
            Step::Lane { .. } | Step::Chase => {
                let c = if matches!(s, Step::Chase) { C::Trot } else { C::Walk };
                let cl = &self.clips[c as usize];
                Shown { c, i: (self.dist / (cl.stride * self.k / cl.n as f32)) as usize % cl.n, root: (0., 0.) }
            }
            Step::Watch { .. } => Shown { c: C::Sit, i: gl(C::Sit), root: (0., 0.) },
            Step::Bat { .. } => { let cl = &self.clips[C::Type as usize]; Shown { c: C::Type, i: (self.st * cl.fps) as usize % cl.n, root: (0., 0.) } }
            Step::RadioLie { .. } | Step::PetMaybe { .. } | Step::PetWait { .. } => Shown { c: C::RadioLie, i: gl(C::RadioLie), root: (0., 0.) },
            Step::Pet { n } => {
                let k = (self.st * self.pet_fps()) as usize;
                let e = 6 + 12 * n as usize;
                let (c, i) = if k < 3 { (C::RadioLie, gl(C::RadioLie)) } else if k < 6 { (C::PetIn, k - 3) }
                             else if k < e { (C::Pet, (k - 6) % 12) } else if k < e + 3 { (C::PetOut, k - e) } else { (C::RadioLie, gl(C::RadioLie)) };
                Shown { c, i, root: (0., 0.) }
            }
            _ => Shown { c: C::Stand, i: gl(C::Stand), root: (0., 0.) },
        }
    }

    pub fn tick(&mut self, dt: f32, ctx: Ctx) {
        let dt = dt.clamp(0., 0.1);
        self.clock += dt as f64;
        self.follow_link();
        if !self.present { return; }
        self.mates = ctx.mates;
        self.pal = ctx.pal;
        self.tick_street(dt);
        if self.cur.is_none() { self.start_next(&ctx); }
        if !self.present { return; }
        if self.update(dt, &ctx) { self.cur = None; self.start_next(&ctx); }
        if !self.present { return; }
        self.shown = self.compute_shown();
        let to = if self.hover { 1. } else { 0. };
        self.hover_a += (to - self.hover_a) * (dt * 9.).min(1.);
    }

    // ---- pointer ---------------------------------------------------------------------------------------------------
    fn frame(&self) -> &Fr { self.clips[self.shown.c as usize].fr(self.face, self.shown.i) }
    fn anchor(&self) -> (f32, f32) { (self.x + self.shown.root.0 * self.k, self.y + self.shown.root.1 * self.k) }
    /// is the pointer on him (his opaque pixels, not the box)?
    pub fn hit(&self, pos: Point<Pixels>, g: Geom) -> bool {
        if !self.present { return false; }
        let (x, y) = ((f32::from(pos.x) - g.ox) / g.s, (f32::from(pos.y) - g.oy) / g.s);
        if self.cross && (if self.edge == Edge::Right { x >= RIGHT_CLIP } else { x <= LEFT_CLIP }) { return false; }
        let f = self.frame();
        let (ax, ay) = self.anchor();
        let (u, v) = ((x - ax - f.ox * self.k) / self.k * self.ppu / 4., (y - ay - f.oy * self.k) / self.k * self.ppu / 4.);
        if u < 0. || v < 0. { return false; }
        let (u, v) = (u as usize, v as usize);
        u < f.mw && v < f.mh && f.mask[v * f.mw + u]
    }
    pub fn on_mouse_move(&mut self, pos: Point<Pixels>, g: Geom) { self.hover = self.hit(pos, g); }
    /// a click on him: a slow blink (sitting / standing / loafing); asleep, walking or on the radio he carries on
    pub fn click(&mut self) {
        let Some(Step::Loop { c, secs }) = self.cur else { return };
        if self.q.len() + 5 >= QCAP { return; }
        let left = (secs - self.st).max(0.5);
        let blink = Step::Play { c: C::SitBlink, rev: false, hs: 1. };
        let mut seq = [blink; 5];
        let n = match c {
            C::Sit => { seq[1] = Step::Loop { c: C::Sit, secs: left }; 2 }
            C::Stand => {
                seq[0] = Step::Play { c: C::SitDown, rev: false, hs: 1. }; seq[2] = Step::Loop { c: C::Sit, secs: 3. };
                seq[3] = Step::Play { c: C::SitDown, rev: true, hs: 1. }; seq[4] = Step::Loop { c: C::Stand, secs: left }; 5
            }
            C::Loaf => {
                seq[0] = Step::Play { c: C::LoafDown, rev: true, hs: 1. }; seq[2] = Step::Play { c: C::LoafDown, rev: false, hs: 1. };
                seq[3] = Step::Loop { c: C::Loaf, secs: left }; 4
            }
            _ => return,
        };
        for s in seq[..n].iter().rev() { self.q.push_front(*s); }
        self.cur = None;
        self.st = 0.;
        let first = self.q.pop_front();
        if let Some(s) = first { self.begin(s); }
        self.shown = self.compute_shown();
    }

    // ---- painting ----------------------------------------------------------------------------------------------
    /// draw him if he is in `layer` now. `light` = the room's maps and darkness level (lights.rs)
    pub fn paint(&self, root: Div, g: Geom, layer: Layer, light: Option<(&Maps, f32)>) -> Div {
        if !self.present || self.place != Place::Counter || self.layer() != layer { return root; }
        if !self.cross { return self.paint_in(root, g, light); }
        // crossing: drawn inside a box that ends at the edge line (behind the pillar / the wall)
        let lx = g.ox + self.clip_x() * g.s;
        let (cl, cw) = if self.edge == Edge::Right { (0., lx.max(0.)) } else { (lx.max(0.), (g.w - lx).max(0.)) };
        let gg = Geom { ox: g.ox - cl, ..g };
        root.child(self.paint_in(div().absolute().left(px(cl)).top_0().w(px(cw)).h(px(g.h)).overflow_hidden(), gg, light))
    }
    fn paint_in(&self, mut root: Div, g: Geom, light: Option<(&Maps, f32)>) -> Div {
        let f = self.frame();
        let (ax, ay) = self.anchor();
        let c = self.shown.c;
        // the shadow under him (not in the air)
        let airborne = self.shown.root.1.abs() > 0.5;
        if !airborne && let Some((sh, sw, shh)) = &self.shadow {
            let k = match c { C::Sit | C::SitBlink | C::Type | C::SitDown => 0.8, C::Loaf | C::LoafDown | C::Sleep | C::CurlDown => 0.88,
                              C::Sprawl | C::SprawlDown => 0.95, _ => 1. };
            let (w, h) = (sw * k * self.k, *shh * self.k);
            root = root.child(inset(sh, g.ox + (ax - w / 2.) * g.s, g.oy + (ay - h / 2. + self.k) * g.s, w * g.s, h * g.s));
        }
        let z = self.k;
        let (l, t, w, h) = (g.ox + (ax + f.ox * z) * g.s, g.oy + (ay + f.oy * z) * g.s, f.w * z * g.s, f.h * z * g.s);
        let im = if z > 1.05 { f.hi.as_ref().unwrap_or(&f.img) } else { &f.img };
        root = root.child(inset(im, l, t, w, h));
        if let Some((m, lv)) = light {
            // the room's darkness where his body is (just above the support: the lamp's hole in dark.png reaches the
            // counter top, so near the lamp he is as dark as the machine beside him, not as the wall behind his head)
            let a = m.dark_at(ax, ay - 8.) * lv;
            if a > 0.01 && let Some(s) = &f.sil { root = root.child(inset(s, l, t, w, h).opacity(a.min(1.))); }
            // the pool as a flat warm wash would bury his shading (the plate's counter takes it at full strength): 0.6
            let wk = m.warm_at(ax, ay - 2.) * Maps::warm_op(lv) * 0.6;
            if wk > 0.01 && let Some(s) = &f.warm { root = root.child(inset(s, l, t, w, h).opacity(wk.min(1.))); }
            root = self.paint_eyes(root, g, f, (ax, ay), m, lv);
        }
        root
    }

    /// night eye-shine (owner, 1 Dec 2026): when the room goes dark his open eyes catch the lamp and the screens
    /// and shine green (tapetum), with a soft halo and a small glare. Nothing while the lights are on; faint at
    /// half; full when off. Closed eyes (sleep, blink, petting) have no entries in eyes.json, so they never shine.
    fn paint_eyes(&self, mut root: Div, g: Geom, f: &Fr, (ax, ay): (f32, f32), m: &Maps, lv: f32) -> Div {
        if f.eyes.is_empty() { return root; }
        let ss = |a: f32, b: f32, x: f32| { let t = ((x - a) / (b - a)).clamp(0., 1.); t * t * (3. - 2. * t) };
        let z = self.k;
        let (hx, hy) = (ax + f.head.0 * z, ay + f.head.1 * z);
        // the room's darkness at his head, not the whole room: next to the lamp the shine is weaker
        let dark = (m.dark_at(hx, hy) * lv).clamp(0., 1.);
        let a = ss(0.3, 0.85, lv) * (0.55 + 0.45 * ss(0.2, 0.8, dark));
        if a < 0.02 { return root; }
        // a slow, barely-there breathing of the shine (no flicker: ~0.2 Hz, ±7 %)
        let a = a * (0.93 + 0.07 * (self.clock as f32 * 1.25).sin());
        let s = g.s;
        for &(ex, ey, r) in &f.eyes {
            let (cx, cy) = (g.ox + (ax + ex * z) * s, g.oy + (ay + ey * z) * s);
            let r = r.max(2.2) * s * z;
            let sh = |col: Hsla, blur: f32, spread: f32| vec![BoxShadow { color: col, offset: point(px(0.), px(0.)), blur_radius: px(blur), spread_radius: px(spread), inset: false }];
            // round 2 (owner: "too bright, too artificial; lower the glare, a little dark shadow and blur"):
            // 1) the lids' soft dark shadow around the eye
            root = root.child(div().absolute().left(px(cx - r * 0.8)).top(px(cy - r * 0.62)).w(px(r * 1.6)).h(px(r * 1.24)).rounded_full()
                .shadow(sh(c(0, 0, 0, 0.42 * a), r * 1.3, r * 0.15)));
            // 2) the shine itself: a muted yellow-green with no hard edge (mostly blur, little fill)
            root = root.child(div().absolute().left(px(cx - r * 0.55)).top(px(cy - r * 0.45)).w(px(r * 1.1)).h(px(r * 0.9)).rounded_full()
                .bg(c(150, 205, 110, 0.30 * a))
                .shadow(sh(c(140, 200, 105, 0.34 * a), r * 1.1, 0.)));
            // 3) a very faint halo
            root = root.child(div().absolute().left(px(cx - r * 0.3)).top(px(cy - r * 0.3)).w(px(r * 0.6)).h(px(r * 0.6)).rounded_full()
                .shadow(sh(c(120, 190, 110, 0.12 * a), r * 3., 0.)));
            // 4) glare: a small, dim catch-light up-left, slightly blurred
            let gr = (r * 0.22).max(1.);
            root = root.child(div().absolute().left(px(cx - r * 0.3 - gr / 2.)).top(px(cy - r * 0.26 - gr / 2.)).w(px(gr)).h(px(gr)).rounded_full()
                .bg(c(225, 240, 215, 0.38 * a)).shadow(sh(c(225, 240, 215, 0.2 * a), gr * 1.2, 0.)));
        }
        root
    }

    /// the name plate over his head while the pointer is on him: a small walnut plaque with brass edges, "Kasım"
    pub fn paint_plate(&self, root: Div, g: Geom) -> Div {
        if self.hover_a < 0.01 || !self.present { return root; }
        let f = self.frame();
        let (ax, ay) = self.anchor();
        let (hx, hy) = (ax + f.head_top.0 * self.k, ay + f.head_top.1 * self.k);
        let k = g.k;
        let (pw, ph) = ((24. + 9. * self.name.chars().count() as f32) * k, 21. * k);
        let (l, t) = (g.ox + hx * g.s - pw / 2., g.oy + hy * g.s - ph - 10. * k);
        let brass = c(184, 150, 86, 1.);
        let pin = |x: f32| div().absolute().left(px(x)).top(px(ph / 2. - 1.6 * k)).w(px(3.2 * k)).h(px(3.2 * k)).rounded_full().bg(c(206, 176, 112, 0.9));
        root.child(div().absolute().left(px(l)).top(px(t)).w(px(pw)).h(px(ph)).opacity(self.hover_a)
            .rounded(px(2. * k)).bg(c(52, 37, 24, 0.95)).border(px(1.)).border_color(brass)
            .shadow(vec![BoxShadow { color: c(0, 0, 0, 0.45), offset: point(px(0.), px(3. * k)), blur_radius: px(6. * k), spread_radius: px(0.), inset: false }])
            .child(pin(4. * k)).child(pin(pw - 9.2 * k))
            .child(div().absolute().left_0().top_0().size_full().flex().items_center().justify_center()
                .font_family(SERIF).font_weight(FontWeight::BOLD).text_size(px(12.5 * k)).text_color(c(236, 218, 172, 1.))
                .child(self.name)))
    }
}

fn c(r: u8, g: u8, b: u8, a: f32) -> Hsla { rgba(((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | ((a.clamp(0., 1.) * 255.) as u32)).into() }

#[cfg(test)]
mod tests {
    use super::*;
    fn assets() -> std::path::PathBuf { std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets") }
    fn ctx() -> Ctx { Ctx { man_idle: true, idle_s: 100., owner_busy: false, owl_busy: false, can_pet: true, mates: [None; crate::dwarfs::N], pal: None } }

    #[test]
    fn loads_and_lives_an_hour() {
        let Some(mut k) = Kasim::new(&assets(), None) else { panic!("atlas") };
        k.next_out = f64::INFINITY;                     // the street has its own tests (street.rs)
        let (mut pets, mut radio_s, mut sleep_s, mut type_s) = (0, 0., 0., 0.);
        let mut prev = "";
        for _ in 0..(3600 * 30) {
            k.tick(1. / 30., ctx());
            let s = k.state();
            if s == "pet" && prev != "pet" { pets += 1; }
            prev = s;
            if k.on_radio() { radio_s += 1. / 30.; }
            if s == "sleep" { sleep_s += 1. / 30.; }
            if s == "type" || s == "sprawl" { type_s += 1. / 30.; }
            assert!(k.x >= k.xmin - 30. && k.x <= k.xmax + 30., "x {}", k.x);
            assert!(k.y > 600. && k.y <= k.counter_y + 0.5, "y {}", k.y);
            if k.man_pose().is_some() { assert!(k.hold_man()); }
        }
        eprintln!("hour: radio visits {} pets {pets} radio {radio_s:.0}s sleep {sleep_s:.0}s keys {type_s:.0}s", k.radio_visits);
        assert!(k.radio_visits >= 2 && pets >= 1 && sleep_s > 900.);
        assert!(!k.claim || k.on_radio() || k.x < 900.);
    }

    #[test]
    fn the_radio_route_lands_on_the_anchor() {
        let Some(mut k) = Kasim::new(&assets(), None) else { panic!("atlas") };
        k.q.clear(); k.cur = None; k.px = k.x;
        k.plan_radio(true, 5.);
        let mut up = false;
        for _ in 0..(400 * 30) {
            k.tick(1. / 30., ctx());
            if k.state() == "radio_lie" { up = true; assert!((k.x - k.radio.0).abs() < 0.6 && (k.y - k.radio.1).abs() < 0.6, "{} {}", k.x, k.y); }
            if up && !k.claim { break; }
        }
        assert!(up && (k.y - k.counter_y).abs() < 0.6, "back on the counter: {} {}", k.x, k.y);
    }

    #[test]
    fn sprawl_route_returns_to_the_counter() {
        let Some(mut k) = Kasim::new(&assets(), None) else { panic!("atlas") };
        k.q.clear(); k.cur = None; k.px = k.x;
        k.plan_sprawl(3.);
        let mut on = false;
        for _ in 0..(200 * 30) {
            k.tick(1. / 30., ctx());
            if k.state() == "sprawl" { on = true; assert!((k.x - k.sprawl.0).abs() < 0.6 && (k.y - k.sprawl.1).abs() < 0.6); assert!(k.hold_man()); }
            if on && k.q.is_empty() { break; }
        }
        assert!(on && (k.y - k.counter_y).abs() < 0.6 && !k.hold_mark);
    }

    // ---- two offices -------------------------------------------------------------------------------------------
    use crate::kasim_link::{LEAVE_PENDING, LEAVE_READY, LEAVE_UNREACHABLE};
    fn linked(edge: Edge, holds: bool) -> (Kasim, Arc<Shared>) {
        let Some(mut k) = Kasim::new(&assets(), None) else { panic!("atlas") };
        let sh = Arc::new(Shared::new(edge, holds));
        sh.test_set(holds, true, 0);
        k.set_link(sh.clone());
        (k, sh)
    }
    /// run until `done`, answering his OFFER with `answer`; the clip line is never crossed while he is shown uncut
    fn run(k: &mut Kasim, sh: &Shared, answer: u8, secs: f32, done: impl Fn(&Kasim) -> bool) -> bool {
        for _ in 0..(secs * 30.) as usize {
            if sh.leave_state() == LEAVE_PENDING && k.state() == "ask" { sh.test_set(true, true, answer); }
            k.tick(1. / 30., ctx());
            if k.present && !k.cross {
                let f = k.frame();
                let (ax, _) = k.anchor();
                assert!(ax + f.ox + f.w * 0.6 < RIGHT_CLIP + 5. || k.edge == Edge::Left, "uncut past the pillar at {ax}");
            }
            if done(k) { return true; }
        }
        false
    }

    #[test]
    fn leaves_over_the_right_edge_when_the_peer_is_ready() {
        let (mut k, sh) = linked(Edge::Right, true);
        k.q.clear(); k.cur = None; k.px = k.x;
        k.plan_leave();
        assert!(run(&mut k, &sh, LEAVE_READY, 120., |k| !k.present), "he never left");
        assert!(k.x >= RIGHT_CLIP + HIDE - 1. && sh.test_take_commit() && k.crossings == 1);
        assert!(!k.hold_man() && !k.radio_claimed() && !k.on_radio());
        // the link hands the lease over: he stays away
        sh.test_set(false, true, 0);
        for _ in 0..300 { k.tick(1. / 30., ctx()); }
        assert!(!k.present && k.state() == "away");
    }

    #[test]
    fn walks_back_when_the_peer_is_unreachable() {
        let (mut k, sh) = linked(Edge::Right, true);
        k.q.clear(); k.cur = None; k.px = k.x;
        k.plan_leave();
        assert!(run(&mut k, &sh, LEAVE_UNREACHABLE, 90., |k| k.state() == "ask"));
        assert!(!run(&mut k, &sh, LEAVE_UNREACHABLE, 40., |k| !k.present), "he must not vanish");
        assert!(k.present && k.x < RIGHT_CLIP - 40. && !sh.test_take_commit());
    }

    #[test]
    fn left_edge_over_the_radio_and_back_in() {
        let (mut k, sh) = linked(Edge::Left, true);
        k.q.clear(); k.cur = None; k.px = k.x;
        k.plan_leave();
        let mut on_radio = false;
        assert!(run(&mut k, &sh, LEAVE_READY, 120., |k| { if k.state() == "ask" { assert!(k.on_radio() && k.face == L); } !k.present }));
        assert!(k.x <= LEFT_CLIP - HIDE + 1. && sh.test_take_commit());
        sh.test_set(false, true, 0);
        for _ in 0..60 { k.tick(1. / 30., ctx()); }
        assert!(!k.present);
        // he comes back (leap or trot in), up the radio and down onto the counter
        sh.test_arrive(Arrive::Leap);
        for _ in 0..(60 * 30) { k.tick(1. / 30., ctx()); if k.on_radio() { on_radio = true; } if on_radio && !k.claim && !k.cross { break; } }
        assert!(on_radio && k.present && !k.cross && (k.y - k.counter_y).abs() < 0.6, "{} {}", k.x, k.y);
    }

    #[test]
    fn arrives_from_the_right_and_reconciles() {
        let (mut k, sh) = linked(Edge::Right, false);
        assert!(!k.present);
        for _ in 0..30 { k.tick(1. / 30., ctx()); }
        assert!(!k.present && !k.hit(point(px(1500.), px(500.)), Geom::new(1920., 1080.)));
        sh.test_arrive(Arrive::WalkIn);
        assert!(run(&mut k, &sh, 0, 60., |k| k.present && !k.cross));
        assert!(k.x < RIGHT_CLIP - 40. && (k.y - k.counter_y).abs() < 0.6);
        // the peer took a newer lease: hidden at once
        sh.test_lose();
        k.tick(1. / 30., ctx());
        assert!(!k.present && !k.hold_man());
    }

    #[test]
    fn called_away_from_a_nap() {
        let (mut k, sh) = linked(Edge::Right, true);
        k.q.clear(); k.cur = None; k.px = k.x; k.sleep(600.);
        for _ in 0..(60 * 30) { k.tick(1. / 30., ctx()); }
        assert_eq!(k.state(), "sleep");
        crate::kasim_link::tests_want_leave(&sh);
        assert!(run(&mut k, &sh, LEAVE_READY, 120., |k| !k.present));
    }
}
