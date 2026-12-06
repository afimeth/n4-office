//! The man at the counter takes a smoke break now and then (owner 2026-12-02: "arada bir sigara ve pot içebilir mi").
//! Only while he stands idle. Between drags the cigarette hangs at his hip with a thin wisp; a drag lifts it to the
//! side of his face (he has his back to us, so only the ember shows past his cheek), then he exhales a cloud above
//! his head. One break in three is a joint: thicker, slightly green-grey clouds, slower drags, a longer break.
//! Positions calibrated on screen 2026-12-02 (lever pin + ember, s≈1.49). Plate units throughout (the same as SHOULDER in main.rs); `N4_SMOKE_TEST=1` starts the first break after 5 s.

const HIP: (f32, f32) = (1004., 700.);     // the cigarette in his hanging right hand
const CHEEK: (f32, f32) = (981., 590.);   // the ember past his right cheek while he draws
const MOUTH: (f32, f32) = (975., 563.);    // where the exhaled cloud starts (above/in front of his head)

#[derive(Clone, Copy)]
pub struct Puff { pub x: f32, pub y: f32, vx: f32, vy: f32, pub r: f32, grow: f32, age: f32, life: f32, pub pot: bool }
impl Puff {
    /// 0..1 opacity: quick fade in, long fade out
    pub fn alpha(&self) -> f32 { let u = self.age / self.life; (u / 0.12).min(1.) * (1. - u).max(0.).powf(1.6) }
}

struct Break { t: f32, dur: f32, pot: bool, next_drag: f32, drag: f32, wisp: f32, mouth: bool }

pub struct Smoke { rng: u32, wait: f32, brk: Option<Break>, pub puffs: Vec<Puff> }

impl Smoke {
    pub fn new(seed: u32) -> Self {
        let test = std::env::var("N4_SMOKE_TEST").is_ok();
        let mut s = Smoke { rng: seed | 1, wait: 0., brk: None, puffs: Vec::new() };
        s.wait = if test { 5. } else { s.range(240., 540.) };
        s
    }
    fn rand(&mut self) -> f32 { let mut x = self.rng; x ^= x << 13; x ^= x >> 17; x ^= x << 5; self.rng = x; (x >> 8) as f32 / (1u32 << 24) as f32 }
    fn range(&mut self, a: f32, b: f32) -> f32 { a + (b - a) * self.rand() }
    pub fn active(&self) -> bool { self.brk.is_some() }
    pub fn is_pot(&self) -> bool { self.brk.as_ref().is_some_and(|b| b.pot) }

    fn puff(&mut self, x: f32, y: f32, pot: bool, big: bool) {
        let (r, life) = if big { (self.range(2.2, 4.2) * if pot { 1.35 } else { 1. }, self.range(3., 5.5) * if pot { 1.35 } else { 1. }) }
                        else { (self.range(1.6, 2.6), self.range(2.5, 4.)) };
        let p = Puff { x: x + self.range(-2.5, 2.5), y: y + self.range(-1.5, 1.5), vx: self.range(-5., 8.) + if big { 2.5 } else { 1.2 },
                       vy: -self.range(8., 15.) * if big { 1.15 } else { 1. }, r, grow: if big { self.range(2., 4.) } else { self.range(1.2, 2.4) },
                       age: 0., life, pot };
        self.puffs.push(p);
    }

    /// `idle`: he stands idle (cigarette in his hand, drags lift it); busy at the machine: it hangs from his mouth.
    /// `held`: Kasım has him (pet pose) - no new break, a running one pauses.
    pub fn tick(&mut self, dt: f32, idle: bool, held: bool) {
        for p in &mut self.puffs { p.age += dt; p.x += p.vx * dt; p.y += p.vy * dt; p.vy *= 1. - 0.25 * dt; p.vx += 1.2 * dt; p.r += p.grow * dt; }
        self.puffs.retain(|p| p.age < p.life);
        if self.brk.is_none() {
            if held { return; }
            self.wait -= dt;
            if self.wait > 0. { return; }
            let pot = self.rand() < 0.34;
            let dur = if pot { self.range(70., 100.) } else { self.range(40., 60.) };
            eprintln!("n4-office: smoke break ({}, {:.0} s)", if pot { "joint" } else { "cigarette" }, dur);
            self.brk = Some(Break { t: 0., dur, pot, next_drag: 2.5, drag: 0., wisp: 0., mouth: !idle });
        }
        let mut b = self.brk.take().unwrap();
        if held { self.brk = Some(b); return; }                       // Kasım's moment: everything waits
        // his right hand never leaves the typewriter in any atlas pose, so the cigarette lives in his mouth
        b.mouth = true; let _ = idle;
        b.t += dt; b.wisp -= dt;
        if b.wisp <= 0. && b.drag <= 0. {
            b.wisp = self.range(0.25, 0.45); let pot = b.pot;
            let (wx, wy) = if b.mouth { (CHEEK.0 + 2., CHEEK.1 - 2.) } else { (HIP.0, HIP.1 - 3.) };
            self.puff(wx, wy, pot, false);
        }
        if b.drag > 0. {
            b.drag -= dt;
            if b.drag <= 0. {                                          // exhale: a cloud above his head
                let n = if b.pot { 22 } else { 13 };
                for i in 0..n { let pot = b.pot; let y = MOUTH.1 - i as f32 * 0.5; self.puff(MOUTH.0 + i as f32 * 0.45, y, pot, true); }
                b.next_drag = if b.pot { self.range(9., 13.) } else { self.range(6.5, 9.5) };
            }
        } else {
            b.next_drag -= dt;
            if b.next_drag <= 0. && b.t < b.dur - 3. { b.drag = if b.pot { 2.4 } else { 1.6 }; }
        }
        if b.t >= b.dur && b.drag <= 0. { self.wait = self.range(240., 540.); return; }   // break over (stub put out)
        self.brk = Some(b);
    }

    /// where the cigarette is and how bright its ember is (None: no break). (x, y, ember 0..1, at_face)
    pub fn cig(&self) -> Option<(f32, f32, f32, bool)> {
        let b = self.brk.as_ref()?;
        if b.drag > 0. {
            let full = if b.pot { 2.4 } else { 1.6 };
            let u = 1. - b.drag / full;                                // 0..1 through the drag
            let glow = (u * 3.).min(1.) * (1. - ((u - 0.85).max(0.) / 0.15));
            Some((CHEEK.0, CHEEK.1, 0.35 + 0.65 * glow, true))
        } else if b.mouth { Some((CHEEK.0, CHEEK.1, 0.22, true)) }
        else { Some((HIP.0, HIP.1, 0.3, false)) }
    }
}
