//! Kasım out on the street (owner 2026-12-03: "keyfine göre davransın ... bazen dışarı da çıkıp dwarflarla takılabilir
//! ve orada oyun da oynayabilir olsun" - he goes as he pleases; now and then out to the dwarfs, to play there).
//! Now and then (his mood, ~20-70 min apart, never while he is on the radio / typing / called away) he jumps off the
//! open counter onto the shop floor, walks to the street door and out onto the pavement, drawn bigger out there (the
//! pavement is nearer: the dwarfs shrink to IN_K going in, he grows by K coming out). Out there:
//!  - a dwarf strolling outside (not working, not waiting at the bell) may come and play: he stops a little way off,
//!    pulls out a yarn ball and tosses it; Kasım runs after it, pounces, pats it and sends it rolling back; the dwarf
//!    catches it. 2-5 rounds, a line or two in the dwarfs' speech bubble. A dwarf called in to work just goes: the
//!    ball stays with Kasım for a pat or two and fades.
//!  - otherwise he strolls the pavement, sits, loafs, sits beside a dwarf looking in the window, stretches.
//! After 3-9 min (or when the other office calls him) he walks back in, jumps up onto the counter and carries on.
//! Test: N4_KASIM_FORCE=out (out and back over and over), N4_KASIM_OUT=<s> (first outing after s), N4_KASIM_OUT_SECS=<s>
//! (stay out that long), N4_KASIM_LOG=1.
use super::*;

/// his scale on the pavement (the dwarfs' 1 / IN_K = 1.61 at their lanes would make him as tall as they are; a
/// little less reads better next to them, and he is still a big tom)
pub const K: f32 = 1.45;
/// the shop floor in front of the counter (atlas suggest.floor_y: the jump clips' height from the counter top)
const FLOOR_Y: f32 = 798.;
/// his lane on the pavement: in front of the dwarfs' (900..922)
const STREET_Y: f32 = 936.;
/// the take-off spot on the open counter (right of the bell); jump_down lands 55 to the left, on the floor
const JUMP_X: f32 = 1215.;
/// on the floor by the street door / on the pavement in front of it (objects.rs SDOOR 676..748)
const DOOR_IN: f32 = 770.;
const DOOR_OUT: f32 = 704.;
/// where he may go on the pavement (the camera shows plate x 598..1888)
const SX0: f32 = 690.;
const SX1: f32 = 1830.;
/// the yarn ball: radius (plate px on the pavement), rolling friction, its ground line
const BALL_R: f32 = 11.;
const DECEL: f32 = 150.;
const BALL_Y: f32 = STREET_Y + 4.;
/// the pounce carries him hop_up's root x forward; the pat reaches ~34 px in front of his feet (both x K)
const PAW: f32 = 34.;

pub type Mates = [Option<Mate>; crate::dwarfs::N];
/// the other cat out on the pavement (lib.rs, from Kasim::pal_of): where he is, and whether he has settled
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pal { pub x: f32, pub settled: bool, pub playing: bool, pub size: f32 }
/// a dwarf out on the pavement who could play now (dwarfs.rs Dwarfs::mates): feet x, lane, drawn scale, looking in the window
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Mate { pub x: f32, pub lane: f32, pub sc: f32, pub looking: bool }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatePose { Stand, Throw, Catch }
/// what Kasım's playmate should do this frame (dwarfs.rs Dwarfs::set_cat): go to `to`, face `face`, hold `pose`;
/// `say` = a speech-bubble line, shown once per new id
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MateReq { pub i: usize, pub to: f32, pub face: f32, pub pose: MatePose, pub say: Option<(u32, &'static str)> }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum YSt { #[default] Gone, Held, Fly, Roll, Rest }
/// the yarn ball: x on the pavement, h above it, v rolling speed, spin (radians), a = opacity
#[derive(Clone, Copy, Debug, Default)]
pub struct Yarn { st: YSt, x: f32, h: f32, v: f32, spin: f32, a: f32, fly: (f32, f32, f32, f32), ft: f32, by_cat: bool, fade: bool }
impl Yarn {
    fn loose(&self) -> bool { matches!(self.st, YSt::Fly | YSt::Roll | YSt::Rest) && !self.fade }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum G { Gather, Hold, Throw, Loose, End }
#[derive(Clone, Copy, Debug)]
struct Game { i: usize, g: G, t: f32, rounds: u8, stand: f32, pose: MatePose, pose_t: f32 }
#[derive(Clone, Copy, Debug)]
pub struct Outing { until: f64, games: u8, game: Option<Game>, say: Option<(u32, &'static str)>, says: u32, solo: u8, met: u8, pal_at: f64 }

fn lerp(a: f32, b: f32, k: f32) -> f32 { a + (b - a) * k }
fn sgn(v: f32) -> f32 { if v < 0. { -1. } else { 1. } }

/// the dwarfs' lines with the cat's name in them: [hello, goodbye] (made once; tiny, kept for the process)
pub fn lines(name: &str) -> [&'static [&'static str]; 2] {
    let lk = |v: Vec<String>| -> &'static [&'static str] { Box::leak(v.into_iter().map(|s| &*Box::leak(s.into_boxed_str())).collect::<Vec<_>>().into_boxed_slice()) };
    [lk(vec![format!("{name}!"), format!("hey, {name}"), "look what I've got".into()]),
     lk(vec![format!("that's it, {name}"), "good game, buddy".into(), "enough for now".into()])]
}

/// the yarn ball, baked once: a coral wool ball with wound strands and a loose end, 8 turns of a quarter circle
pub fn bake_yarn() -> Vec<Arc<RenderImage>> {
    const N: u32 = 56;
    let c = (N as f32 - 1.) / 2.;
    let r = c - 3.;
    (0..8).map(|f| {
        let rot = f as f32 / 8. * std::f32::consts::FRAC_PI_2 * 4. / 4.;
        let (sn, cs) = rot.sin_cos();
        let mut im = image::RgbaImage::new(N, N);
        for y in 0..N { for x in 0..N {
            let (dx, dy) = ((x as f32 - c) / r, (y as f32 - c) / r);
            let d2 = dx * dx + dy * dy;
            // the loose end: a thin curl leaving the ball low on the right (turns with it)
            let (ux, uy) = (dx * cs + dy * sn, -dx * sn + dy * cs);
            if d2 > 1. {
                let t = ux - 0.62;
                let curl = 0.78 + 0.22 * (t * 6.).sin() - uy;
                if t > 0. && t < 0.42 && curl.abs() < 0.07 && d2 < 1.9 {
                    im.put_pixel(x, y, image::Rgba([176, 62, 52, 235]));
                }
                continue;
            }
            let nz = (1. - d2).sqrt();
            // light from the street lamp: up and to the left
            let lam = (-0.45 * dx - 0.55 * dy + 0.7 * nz).max(0.);
            // the windings: three bands of strands round different axes (in the ball's own turn)
            let (px_, py_, pz_) = (ux, uy, nz);
            let band = |ax: (f32, f32, f32), f: f32| { let p = px_ * ax.0 + py_ * ax.1 + pz_ * ax.2; ((p * f).sin()).abs() };
            let g = band((0.8, 0.6, 0.), 15.).min(band((-0.3, 0.9, 0.3), 13.)).min(band((0.2, -0.4, 0.89), 17.));
            let groove = (1. - g * 3.).clamp(0., 1.) * 0.45;
            let k = (0.38 + 0.72 * lam) * (1. - groove);
            let (br, bg, bb) = (206., 78., 64.);
            let edge = ((1. - d2.sqrt()) * r * 1.4).clamp(0., 1.);
            let rim = 1. - (1. - nz).powf(3.) * 0.35;
            im.put_pixel(x, y, image::Rgba([(br * k * rim).min(255.) as u8, (bg * k * rim).min(255.) as u8, (bb * k * rim).min(255.) as u8, (255. * edge) as u8]));
        }}
        rgba_image(im)
    }).collect()
}

impl Kasim {
    pub(super) fn out_gap(&mut self) -> f64 { self.rr(1200., 4200.) as f64 }
    /// the friend: he lives out on the pavement from the start and never goes in (the counter is the other cat's)
    pub fn make_resident(&mut self) {
        self.resident = true;
        self.q.clear(); self.cur = None; self.st = 0.; self.dist = 0.;
        self.place = Place::Street; self.k = K * self.size; self.y = STREET_Y - 6.; self.mark = Layer::Counter;
        self.x = self.rr(SX0 + 320., SX1 - 120.); self.px = self.x;
        self.next_out = self.rr(60., 240.) as f64;              // his first game with a dwarf (then every few minutes)
        self.out = Some(Outing { until: f64::INFINITY, games: 0, game: None, say: None, says: 0, solo: 0, met: 0, pal_at: 0. });
        let s = self.rr(10., 25.);
        self.sit(s);
    }
    /// what the other cat sees of him: on the pavement (not in the doorway), settled = sitting / loafing
    pub fn pal_of(&self) -> Option<Pal> {
        if !self.present || self.place != Place::Street || matches!(self.cur, Some(Step::Lane { .. })) { return None; }
        let settled = matches!(self.cur, Some(Step::Loop { c: C::Sit | C::Loaf | C::Sleep, .. }));
        Some(Pal { x: self.x, settled, playing: self.out.is_some_and(|o| o.game.is_some()), size: self.size })
    }
    /// he can go out from here: the jump clips are baked, he is on the counter, nobody is calling him away
    pub(super) fn can_go_out(&self) -> bool {
        self.has(C::JumpDown) && self.has(C::JumpUp) && self.place == Place::Counter
            && !self.link.as_ref().is_some_and(|l| l.want_leave_pending())
    }
    /// where he is drawn among the dwarfs (dwarfs.rs depth order), when he is off the counter
    pub fn out_lane(&self) -> Option<f32> { (self.present && self.place != Place::Counter).then_some(self.y) }
    /// his x on the pavement (the dwarfs wave when they pass him)
    pub fn street_x(&self) -> Option<f32> { (self.present && self.place == Place::Street).then_some(self.x) }
    /// objects.rs: the street door opens while he goes through it
    pub fn door_walker(&self) -> crate::objects::DoorWalker {
        let passing = self.present && (matches!(self.cur, Some(Step::Lane { .. })) || (self.place == Place::Floor && self.x < 830.));
        crate::objects::DoorWalker { x: self.x, passing }
    }
    /// his playmate's part this frame (dwarfs.rs)
    pub fn mate_req(&self) -> Option<MateReq> {
        let o = self.out.as_ref()?;
        let g = o.game?;
        if !self.present { return None; }
        let face = if self.yarn.loose() { self.yarn.x } else { self.x };
        Some(MateReq { i: g.i, to: g.stand, face, pose: g.pose, say: o.say })
    }
    fn pick<'a>(&mut self, v: &[&'a str]) -> &'a str { v[(self.rand() as usize) % v.len()] }
    fn swalk(&mut self, to: f32) {
        let to = to.clamp(SX0, SX1);
        let trot = (to - self.px).abs() > 260. && self.rf() < 0.35;
        self.push(Step::Walk { to, trot });
        self.px = to;
    }

    // ---- out and back in -----------------------------------------------------------------------------------------
    pub(super) fn plan_out(&mut self) {
        self.outings += 1;
        if self.log { eprintln!("n4-office kasim {:.1}s goes out to the street", self.clock); }
        self.push(Step::Layer(Layer::Counter));
        self.to_open();
        self.walk(JUMP_X);
        self.push(Step::Face(L));
        let a = self.rr(0.8, 1.8);
        self.push(Step::Loop { c: C::Stand, secs: a });            // a look down first
        let hs = (FLOOR_Y - self.counter_y) / self.clips[C::JumpDown as usize].height;
        self.push(Step::Play { c: C::JumpDown, rev: false, hs });
        self.push(Step::Place(Place::Floor));
        self.push(Step::Walk { to: DOOR_IN, trot: false });
        let b = self.rr(0.4, 1.0);
        self.push(Step::Loop { c: C::Stand, secs: b });
        // down off the window ledge by the open door, onto the pavement
        let hop = self.has(C::JumpDown).then_some(C::JumpDown);
        self.push(Step::Lane { to_x: DOOR_OUT, to_y: STREET_Y, to_k: K * self.size, hop });
        self.push(Step::Place(Place::Street));
        if self.has(C::LookSide) { self.push(Step::Play { c: C::LookSide, rev: false, hs: 1. }); }
        let c = self.rr(1., 2.5);
        self.push(Step::Loop { c: C::Stand, secs: c });
        self.px = DOOR_OUT;
        let stay = self.rr(180., 540.) as f64;
        let until = self.clock + std::env::var("N4_KASIM_OUT_SECS").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(stay);
        self.out = Some(Outing { until, games: 0, game: None, say: None, says: 0, solo: 0, met: 0, pal_at: 0. });
    }
    fn plan_home(&mut self) {
        if self.log { eprintln!("n4-office kasim {:.1}s heads back in", self.clock); }
        if let Some(o) = self.out.as_mut() { o.game = None; }
        if self.yarn.st != YSt::Gone { self.yarn.fade = true; }
        self.swalk(DOOR_OUT);
        self.push(Step::Face(R));
        let hop = self.has(C::JumpUp).then_some(C::JumpUp);
        self.push(Step::Lane { to_x: DOOR_IN, to_y: FLOOR_Y, to_k: 1., hop });
        self.push(Step::Place(Place::Floor));
        let jr = { let c = &self.clips[C::JumpUp as usize]; c.fr(R, c.n - 1).root.0 };
        self.push(Step::Walk { to: JUMP_X - jr, trot: false });
        self.push(Step::Face(R));
        let a = self.rr(0.6, 1.4);
        self.push(Step::Loop { c: C::Stand, secs: a });             // a look up at the counter
        let hs = (FLOOR_Y - self.counter_y) / self.clips[C::JumpUp as usize].height;
        self.push(Step::Play { c: C::JumpUp, rev: false, hs });
        self.push(Step::Place(Place::Counter));
        self.px = JUMP_X;
        let x = self.rr(1260., 1520.);
        self.walk(x);
        let s = self.rr(10., 25.);
        self.sit(s);
    }

    // ---- the street planner (plan() hands over while he is off the counter) ---------------------------------------
    pub(super) fn plan_street(&mut self) {
        if self.place == Place::Floor || self.out.is_none() { self.plan_home(); return; }
        let Some(o) = self.out else { return };
        let me = self.x;
        // the ball is his to chase: thrown by his mate, or left with him
        if self.yarn.loose() && (!self.yarn.by_cat || o.game.is_none()) {
            if o.game.is_none() && o.solo >= 2 { self.yarn.fade = true; } else { self.plan_ball(); return; }
        }
        if let Some(g) = o.game {
            // the game is on: sit and watch his mate (the throw ends the watch)
            let to = self.mates[g.i].map(|m| m.x).unwrap_or(g.stand);
            self.push(Step::Face(if to < me { L } else { R }));
            self.push(Step::Play { c: C::SitDown, rev: false, hs: 1. });
            self.push(Step::Watch { secs: 40. });
            self.push(Step::Play { c: C::SitDown, rev: true, hs: 1. });
            return;
        }
        let leaving = self.link.as_ref().is_some_and(|l| l.want_leave_pending());
        if !self.resident && (leaving || self.clock >= o.until) { self.plan_home(); return; }
        // his friend is out here too: go and sit with him (the friend comes over more readily; once in a while again)
        // (the friend who lives out here does the walking, to the other one once he has settled; the visitor stays
        // put when his friend has come and sat by him)
        if let Some(p) = self.pal && !p.playing && self.clock >= o.pal_at {
            let near = (p.x - me).abs() < 64. * K + 40.;
            self.pal_size = p.size;
            let want = if self.resident {
                if !p.settled { 0. } else if o.met == 0 { 0.95 } else { 0.3 }
            } else if near && p.settled { 0.85 } else { 0. };
            if self.rf() < want { self.plan_pal(p); return; }
        }
        // somebody to play with? (the friend who lives out here: a game every few minutes)
        let may_play = if self.resident { self.clock >= self.next_out } else { o.games < 2 };
        if may_play && self.rf() < 0.7 {
            let mut best: Option<(usize, f32)> = None;
            for (i, m) in self.mates.iter().enumerate() {
                if let Some(m) = m { let d = (m.x - me).abs(); if best.is_none_or(|b| d < b.1) { best = Some((i, d)); } }
            }
            if let Some((i, _)) = best {
                if self.resident { self.next_out = self.clock + self.rr(240., 720.) as f64; }
                self.start_game(i); return;
            }
        }
        // a quiet thing on the pavement
        let r = self.rf();
        let looking = self.mates.iter().flatten().find(|m| m.looking).copied();
        if let (Some(m), true) = (looking, r < 0.2) {
            // beside a dwarf who looks into the shop window, looking in too
            let side = if m.x + 60. < SX1 { 1. } else { -1. };
            self.swalk(m.x + side * 58.);
            self.push(Step::Face(if side > 0. { L } else { R }));
            let s = self.rr(8., 20.);
            self.sit(s);
        } else if r < 0.5 {
            let mut x = self.rr(SX0 + 30., SX1 - 30.);
            if (x - me).abs() < 120. { x = if me > 1250. { me - 260. } else { me + 260. }; }
            self.swalk(x);
            let s = self.rr(1., 3.);
            self.push(Step::Loop { c: C::Stand, secs: s });
        } else if r < 0.72 {
            let s = self.rr(8., 25.);
            self.sit(s);
        } else if r < 0.87 {
            let s = self.rr(15., 45.);
            self.loaf(s);
        } else if r < 0.94 {
            self.push(Step::Play { c: C::Stretch, rev: false, hs: 1. });
        } else {
            let f = if self.face == R { L } else { R };
            self.push(Step::Face(f));
            let s = self.rr(1.5, 4.);
            self.push(Step::Loop { c: C::Stand, secs: s });
        }
    }
    /// over to his friend: beside him a little way off, turned to him (a slow blink), then side by side looking out
    fn plan_pal(&mut self, p: Pal) {
        let me = self.x;
        let gap = 64. * K * (self.size + self.pal_size) / 2.;
        let mut side = sgn(me - p.x);
        if !(SX0..=SX1).contains(&(p.x + side * gap)) { side = -side; }
        // the visitor stays where he is (his friend came to him); the friend walks over
        let to = if self.resident { p.x + side * gap } else { me };
        if let Some(o) = self.out.as_mut() { o.met = o.met.saturating_add(1); o.pal_at = self.clock + 90.; }
        if self.log { eprintln!("n4-office {} {:.1}s goes to sit with his friend at {:.0}", self.name, self.clock, p.x); }
        if (to - me).abs() > 6. { self.swalk(to); }
        let toward = if side > 0. { L } else { R };
        self.push(Step::Face(toward));
        self.push(Step::Play { c: C::SitDown, rev: false, hs: 1. });
        let a = self.rr(2.5, 5.);
        self.push(Step::Loop { c: C::Sit, secs: a });
        self.push(Step::Play { c: C::SitBlink, rev: false, hs: 1. });
        let b = self.rr(4., 9.);
        self.push(Step::Loop { c: C::Sit, secs: b });
        if self.rf() < 0.45 {
            // and a long loaf together
            let s = self.rr(25., 70.);
            self.push(Step::Play { c: C::LoafDown, rev: false, hs: 1. });
            self.push(Step::Loop { c: C::Loaf, secs: s });
            self.push(Step::Play { c: C::LoafDown, rev: true, hs: 1. });
        } else {
            self.push(Step::Play { c: C::SitBlink, rev: false, hs: 1. });
            let c = self.rr(8., 20.);
            self.push(Step::Loop { c: C::Sit, secs: c });
        }
        self.push(Step::Play { c: C::SitDown, rev: true, hs: 1. });
    }
    fn start_game(&mut self, i: usize) {
        let Some(m) = self.mates[i] else { return };
        let me = self.x;
        let d = self.rr(170., 240.);
        let mut stand = me + sgn(m.x - me) * d;
        if !(SX0 + 20. ..=SX1 - 20.).contains(&stand) { stand = me - sgn(m.x - me) * d; }
        let rounds = 2 + (self.rand() % 4) as u8;
        if self.log { eprintln!("n4-office kasim {:.1}s plays with dwarf {i} ({rounds} rounds), mate to {stand:.0}", self.clock); }
        if let Some(o) = self.out.as_mut() {
            o.games += 1;
            o.game = Some(Game { i, g: G::Gather, t: 0., rounds, stand: stand.clamp(SX0, SX1), pose: MatePose::Stand, pose_t: 0. });
        }
        self.push(Step::Face(if stand < me { L } else { R }));
        self.push(Step::Play { c: C::SitDown, rev: false, hs: 1. });
        self.push(Step::Watch { secs: 40. });
        self.push(Step::Play { c: C::SitDown, rev: true, hs: 1. });
    }
    /// after the ball: to its far side from his mate (or this side, alone), turn to it, pounce, pat it, send it back
    fn plan_ball(&mut self) {
        let (bx, me) = (self.yarn.x, self.x);
        let side = self.ball_side();
        let target = (bx + side * self.reach()).clamp(SX0, SX1);
        let slow = self.yarn.st == YSt::Rest || self.yarn.v.abs() < 25.;
        if (target - me).abs() > 4. || !slow {
            self.push(Step::Face(if target < me { L } else { R }));
            self.push(Step::Chase);
            return;
        }
        // there: face the ball, a wiggle, the pounce, the pats
        self.push(Step::Face(if bx < me { L } else { R }));
        let a = self.rr(0.3, 0.9);
        self.push(Step::Loop { c: C::Stand, secs: a });
        self.push(Step::Play { c: C::HopUp, rev: false, hs: 0. });
        self.push(Step::Play { c: C::SitDown, rev: false, hs: 1. });
        let b = self.rr(0.9, 2.2);
        self.push(Step::Bat { secs: b });
        if let Some(o) = self.out.as_mut() && o.game.is_none() { o.solo += 1; }
        self.push(Step::Watch { secs: if self.out.is_some_and(|o| o.game.is_some()) { 30. } else { 3. } });
        self.push(Step::Play { c: C::SitDown, rev: true, hs: 1. });
    }
    /// which side of the ball he wants to be: beyond it, seen from his mate (alone: the side he is on)
    fn ball_side(&self) -> f32 {
        let mate = self.out.and_then(|o| o.game).and_then(|g| self.mates[g.i]);
        match mate { Some(m) => sgn(self.yarn.x - m.x), None => sgn(self.x - self.yarn.x) }
    }
    /// from his feet to the ball before the pounce: the pounce's stride plus the pat's reach
    fn reach(&self) -> f32 {
        let hop = &self.clips[C::HopUp as usize];
        (hop.fr(R, hop.n - 1).root.0.abs() + PAW) * self.k
    }

    // ---- per frame: the street steps, the ball, the game --------------------------------------------------------
    pub(super) fn update_street(&mut self, s: Step, prev_st: f32, dt: f32) -> bool {
        match s {
            Step::Lane { to_x, to_y, to_k, hop: Some(c) } => {
                // a jump: the clip's poses over the move, a small arc on top (its own root motion is not used)
                if prev_st == 0. { self.lane0 = (self.x, self.y, self.k); }
                let (x0, y0, k0) = self.lane0;
                let cl = &self.clips[c as usize];
                let dur = cl.n as f32 / cl.fps;
                let u = (self.st / dur).min(1.);
                let e = u * u * (3. - 2. * u);
                self.x = lerp(x0, to_x, e); self.k = lerp(k0, to_k, e);
                self.y = lerp(y0, to_y, e) - 4. * 26. * u * (1. - u);
                if u >= 1. { self.y = to_y; }
                u >= 1.
            }
            Step::Lane { to_x, to_y, to_k, hop: None } => {
                if prev_st == 0. { self.lane0 = (self.x, self.y, self.k); }
                let (x0, y0, k0) = self.lane0;
                let total = (to_x - x0).hypot(to_y - y0).max(1.);
                let cl = &self.clips[C::Walk as usize];
                let v = cl.stride / cl.n as f32 * cl.fps * self.k * 0.8;
                self.dist += v * dt;
                let u = (self.dist / total).min(1.);
                self.x = lerp(x0, to_x, u); self.y = lerp(y0, to_y, u); self.k = lerp(k0, to_k, u);
                u >= 1.
            }
            Step::Watch { secs } => {
                let thrown = self.yarn.st == YSt::Fly && !self.yarn.by_cat;
                let over = self.out.is_none_or(|o| o.game.is_none()) && self.st > 2.;
                // keep his eyes on the ball / his mate (a sitting cat turns his head; this one turns round)
                thrown || over || self.st >= secs
            }
            Step::Chase => {
                if !self.yarn.loose() { self.chase_wait = false; return true; }
                let side = self.ball_side();
                let target = (self.yarn.x + side * self.reach()).clamp(SX0, SX1);
                let f = if self.face == R { 1. } else { -1. };
                let dx = target - self.x;
                // the ball got behind him: stop and let the planner turn him round
                if dx * f < -6. && (self.yarn.x - self.x) * f < 0. { self.chase_wait = false; return true; }
                let cl = &self.clips[C::Trot as usize];
                let v = cl.stride / cl.n as f32 * cl.fps * self.k;
                let moving = dx * f > 1.;
                if moving { let d = (v * dt).min(dx.abs()); self.x += f * d; self.dist += d; }
                self.chase_wait = !moving;
                let slow = self.yarn.st == YSt::Rest || self.yarn.v.abs() < 25.;
                if !moving && slow { self.chase_wait = false; return true; }
                self.st > 25.
            }
            Step::Bat { secs } => {
                let cl = &self.clips[C::Type as usize];
                let (a, b) = ((prev_st * cl.fps) as usize % cl.n, (self.st * cl.fps) as usize % cl.n);
                let f = if self.face == R { 1. } else { -1. };
                let near = (self.yarn.x - (self.x + f * PAW * self.k)).abs() < 26. * self.k;
                if a != b && cl.fr(self.face, b).paw && near && !self.yarn.fade {
                    // a pat: the ball shivers a little way
                    self.yarn.st = YSt::Roll; self.yarn.v = f * self.rr(8., 22.) * if self.rf() < 0.3 { -1. } else { 1. };
                }
                if self.st >= secs {
                    // the last pat sends it: back to his mate, or anywhere when he is alone
                    let mate = self.out.and_then(|o| o.game).and_then(|g| self.mates[g.i]);
                    let v = match mate {
                        Some(m) => { let d = (m.x - self.yarn.x).abs(); sgn(m.x - self.yarn.x) * (2. * DECEL * (d + 16.)).sqrt() }
                        None => f * self.rr(50., 120.),
                    };
                    if !self.yarn.fade && self.yarn.st != YSt::Gone { self.yarn.st = YSt::Roll; self.yarn.v = v; self.yarn.by_cat = true; }
                    return true;
                }
                false
            }
            _ => true,
        }
    }

    pub(super) fn tick_street(&mut self, dt: f32) {
        // the ball
        let mate_of = |o: &Option<Outing>, mates: &Mates| o.and_then(|o| o.game).and_then(|g| mates[g.i].map(|m| (g, m)));
        let gm = mate_of(&self.out, &self.mates);
        let y = &mut self.yarn;
        if y.fade { y.a -= dt * 1.4; if y.a <= 0. { *y = Yarn::default(); } }
        else if y.st != YSt::Gone && y.a < 1. { y.a = (y.a + dt * 2.).min(1.); }
        match y.st {
            YSt::Gone => {}
            YSt::Held => {
                if let Some((g, m)) = gm {
                    let side = sgn(self.x - m.x);
                    y.x = m.x + side * 15. * m.sc;
                    y.h = if g.pose == MatePose::Throw { 96. * m.sc } else { 50. * m.sc };
                    y.v = 0.;
                } else { y.fade = true; }
            }
            YSt::Fly => {
                let (x0, h0, x1, dur) = y.fly;
                y.ft += dt;
                let u = (y.ft / dur).min(1.);
                let nx = lerp(x0, x1, u);
                y.spin += (nx - y.x) / BALL_R;
                y.x = nx;
                y.h = lerp(h0, 0., u) + 4. * 46. * u * (1. - u);
                if u >= 1. { y.st = YSt::Roll; y.h = 0.; y.v = sgn(x1 - x0) * (90. + 60. * ((y.ft * 7.3).sin() * 0.5 + 0.5)); }
            }
            YSt::Roll => {
                y.x += y.v * dt;
                y.spin += y.v * dt / BALL_R;
                if y.x < SX0 { y.x = SX0; y.v = y.v.abs() * 0.4; }
                if y.x > SX1 { y.x = SX1; y.v = -y.v.abs() * 0.4; }
                let dv = DECEL * dt;
                y.v = if y.v.abs() <= dv { 0. } else { y.v - sgn(y.v) * dv };
                if y.v.abs() < 3. { y.v = 0.; y.st = YSt::Rest; }
            }
            YSt::Rest => {}
        }
        // the game
        let Some(mut o) = self.out else { return };
        let Some(mut g) = o.game else { return };
        let Some(m) = self.mates[g.i] else {
            // called away (to work, to the bell, your click): the ball goes with him if he has it
            if self.log { eprintln!("n4-office kasim {:.1}s: his playmate had to go", self.clock); }
            if self.yarn.st == YSt::Held { self.yarn.fade = true; }
            o.game = None; self.out = Some(o);
            return;
        };
        g.pose_t -= dt;
        if g.pose_t <= 0. && g.g != G::Throw { g.pose = MatePose::Stand; }
        let watching = matches!(self.cur, Some(Step::Watch { .. }));
        match g.g {
            G::Gather => {
                if (m.x - g.stand).abs() < 4. {
                    self.yarn = Yarn { st: YSt::Held, a: 0., ..Yarn::default() };
                    g.g = G::Hold; g.t = self.rr(1.2, 2.5);
                    let l = self.pick(self.lines[0]);
                    o.says += 1; o.say = Some((o.says, l));
                }
            }
            G::Hold => {
                g.t -= dt;
                if g.t <= 0. && watching && self.yarn.a > 0.9 { g.g = G::Throw; g.pose = MatePose::Throw; g.pose_t = 0.45; }
            }
            G::Throw => {
                if g.pose_t <= 0. {
                    let dir = sgn(self.x - m.x);
                    let x1 = (m.x + dir * self.rr(120., 330.)).clamp(SX0 + 70., SX1 - 70.);
                    let dur = self.rr(0.55, 0.8);
                    let y = &mut self.yarn;
                    y.fly = (y.x, y.h, x1, dur); y.ft = 0.; y.st = YSt::Fly; y.by_cat = false;
                    g.g = G::Loose; g.pose = MatePose::Stand; g.pose_t = 0.;
                }
            }
            G::Loose => {
                let y = self.yarn;
                if y.by_cat && matches!(y.st, YSt::Roll | YSt::Rest) {
                    if (y.x - m.x).abs() < 18. {
                        // caught
                        self.yarn.st = YSt::Held; self.yarn.v = 0.;
                        g.rounds = g.rounds.saturating_sub(1);
                        g.pose = MatePose::Catch; g.pose_t = 0.8; g.stand = m.x;
                        if g.rounds == 0 {
                            g.g = G::End; g.t = 2.8;
                            let l = self.pick(self.lines[1]);
                            o.says += 1; o.say = Some((o.says, l));
                        } else {
                            g.g = G::Hold; g.t = self.rr(1.5, 3.5);
                            // the game drifts after the ball: he steps back in when Kasım ends up far off
                            if (self.x - m.x).abs() > 300. {
                                let to = self.x - sgn(self.x - m.x) * self.rr(190., 240.);
                                g.stand = to.clamp(SX0 + 20., SX1 - 20.);
                            }
                            if self.rf() < 0.4 { let l = self.pick(&["nice one!", "good boy", "again?", "ha!"]); o.says += 1; o.say = Some((o.says, l)); }
                        }
                    } else if y.st == YSt::Rest {
                        g.stand = y.x;                       // it stopped short: he walks over to it
                    }
                }
            }
            G::End => {
                g.t -= dt;
                if g.t < 1.2 && self.yarn.st == YSt::Held { self.yarn.fade = true; }   // into his pocket
                if g.t <= 0. { o.game = None; self.out = Some(o); return; }
            }
        }
        o.game = Some(g);
        self.out = Some(o);
    }

    // ---- painting ------------------------------------------------------------------------------------------------
    /// off the counter: drawn by dwarfs.rs at his lane (the floor: behind the street, with the room's light; the
    /// pavement: among the dwarfs), the yarn ball with him
    pub fn paint_out(&self, mut root: Div, g: Geom, light: Option<(&Maps, f32)>) -> Div {
        if !self.present || self.place == Place::Counter { return root; }
        let indoors = self.place == Place::Floor && !matches!(self.cur, Some(Step::Lane { .. }));
        root = self.paint_in(root, g, if indoors { light } else { None });
        let y = &self.yarn;
        if y.st == YSt::Gone || y.a < 0.01 { return root; }
        let r = BALL_R;
        // its shadow on the pavement, smaller and fainter as it rises
        let hk = (1. - y.h / 140.).clamp(0.3, 1.);
        let (sw, sh) = (r * 2.2 * hk, r * 0.55 * hk);
        root = root.child(div().absolute().left(px(g.ox + (y.x - sw / 2.) * g.s)).top(px(g.oy + (BALL_Y - sh / 2.) * g.s))
            .w(px(sw * g.s)).h(px(sh * g.s)).rounded_full().bg(c(0, 0, 0, 0.35 * y.a * hk)));
        let n = self.yarn_imgs.len();
        if n == 0 { return root; }
        let f = ((y.spin.rem_euclid(std::f32::consts::FRAC_PI_2) / std::f32::consts::FRAC_PI_2) * n as f32) as usize % n;
        let d = r * 2. * 56. / 50.;                                  // the baked image has a margin for the loose end
        let (cx, cy) = (y.x, BALL_Y - r - y.h);
        root.child(inset(&self.yarn_imgs[f], g.ox + (cx - d / 2.) * g.s, g.oy + (cy - d / 2.) * g.s, d * g.s, d * g.s).opacity(y.a))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn assets() -> std::path::PathBuf { std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets") }
    fn ctx(m: Mates) -> Ctx { Ctx { man_idle: true, idle_s: 100., owner_busy: false, owl_busy: false, can_pet: true, mates: m, pal: None } }

    /// a stand-in for dwarfs.rs: one dwarf strolling, who follows the request
    fn step_mate(m: &mut Mate, req: Option<MateReq>, dt: f32) {
        if let Some(r) = req { let dx = r.to - m.x; m.x += dx.signum() * (40. * dt).min(dx.abs()); }
    }

    #[test]
    fn goes_out_plays_and_comes_back() {
        let Some(mut k) = Kasim::new(&assets(), None) else { panic!("atlas") };
        if !k.has(C::JumpDown) { eprintln!("no jump clips: skipped"); return; }
        k.q.clear(); k.cur = None; k.px = k.x; k.next_out = f64::INFINITY;
        k.plan_out();
        let mut mate = Mate { x: 1300., lane: 915., sc: 1.15, looking: false };
        let (mut street, mut thrown, mut caught, mut bats) = (false, 0, 0, 0);
        let mut prev = "";
        let mut was_held = false;
        for _ in 0..(900 * 30) {
            let req = k.mate_req();
            step_mate(&mut mate, req, 1. / 30.);
            k.tick(1. / 30., ctx([Some(mate), None, None, None, None]));
            if k.place == Place::Street && !matches!(k.cur, Some(Step::Lane { .. })) { street = true; assert!((k.y - STREET_Y).abs() < 0.6 && (k.k - K).abs() < 0.01); }
            if k.place == Place::Floor && !matches!(k.cur, Some(Step::Lane { .. }) | Some(Step::Play { .. })) { assert!((k.y - FLOOR_Y).abs() < 0.6); }
            assert!(k.x > 600. && k.x < 1900., "x {}", k.x);
            if k.yarn.st == YSt::Fly && !k.yarn.by_cat && prev != "fly" { thrown += 1; }
            prev = if k.yarn.st == YSt::Fly { "fly" } else { "" };
            let held = k.yarn.st == YSt::Held;
            if held && !was_held && k.yarn.by_cat { caught += 1; }
            was_held = held;
            if k.state() == "bat" && k.st < 1. / 29. { bats += 1; }
            if street && k.place == Place::Counter { break; }
        }
        eprintln!("street {street} thrown {thrown} caught {caught} bats {bats} outings {}", k.outings);
        assert!(street && thrown >= 1 && caught >= 1 && bats >= 1);
        assert!(k.place == Place::Counter && (k.y - k.counter_y).abs() < 0.6 && (k.k - 1.).abs() < 1e-3, "home: {} {} k {}", k.x, k.y, k.k);
        assert!(k.x >= k.xmin - 1. && k.x <= k.xmax + 1.);
    }

    #[test]
    fn alone_he_strolls_and_comes_back() {
        let Some(mut k) = Kasim::new(&assets(), None) else { panic!("atlas") };
        if !k.has(C::JumpDown) { return; }
        k.q.clear(); k.cur = None; k.px = k.x; k.next_out = f64::INFINITY;
        k.plan_out();
        let mut out = false;
        for _ in 0..(900 * 30) {
            k.tick(1. / 30., ctx([None; crate::dwarfs::N]));
            if k.place == Place::Street { out = true; assert!(k.x >= SX0 - 1. && k.x <= SX1 + 1.); }
            if out && k.place == Place::Counter { break; }
        }
        assert!(out && k.place == Place::Counter && k.out.is_none() && k.yarn.st == YSt::Gone);
    }

    #[test]
    fn the_mate_leaves_mid_game() {
        let Some(mut k) = Kasim::new(&assets(), None) else { panic!("atlas") };
        if !k.has(C::JumpDown) { return; }
        k.q.clear(); k.cur = None; k.px = k.x; k.next_out = f64::INFINITY;
        k.plan_out();
        let mut mate = Mate { x: 1000., lane: 915., sc: 1.1, looking: false };
        let mut gone_at = None;
        for n in 0..(900 * 30) {
            let req = k.mate_req();
            step_mate(&mut mate, req, 1. / 30.);
            // he is called in to work once the ball has flown
            if k.yarn.st == YSt::Fly && gone_at.is_none() { gone_at = Some(n); }
            let m = if gone_at.is_some() { None } else { Some(mate) };
            k.tick(1. / 30., ctx([m, None, None, None, None]));
            if gone_at.is_some() { assert!(k.mate_req().is_none()); }
            if gone_at.is_some() && k.place == Place::Counter { break; }
        }
        assert!(gone_at.is_some() && k.place == Place::Counter && k.yarn.st == YSt::Gone);
    }
}
