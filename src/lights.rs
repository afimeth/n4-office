//! The office lights (owner 2026-12-01): the white ceiling tubes stay, but get modes ON / HALF / OFF behind a wall
//! switch in the shop; a green banker's lamp on the counter is always on; the wall terminals throw a soft screen
//! glow that follows their real activity. Hopper's "Nighthawks" mood: OFF = the room lit only by the lamp, the
//! screens and the street.
//!
//! Cheap layered overlays, no shaders (tools/bake_lights.py bakes them once):
//!  - dark.png, source-over right after the plate: plate * (1 - a) + floor * a. Drawn at opacity = level
//!    (0 on, HALF half, 1 off), so the whole room dims with one quad and the lamp / X display / pavement keep their
//!    own light through the holes in a.
//!  - warm.png: the lamp's warm pool, opacity per mode with a very small flicker.
//!  - tglow.png: one soft blob per wall pane on the counter under it, opacity from the mode and real pane activity.
//! Everything drawn later and inside the room gets the same light: the typist's sprites are tinted with the same
//! numbers at load (three variants, typist.rs), the dwarfs inside get a silhouette at opacity a * level (dwarfs.rs),
//! the code-drawn props (lever, radio, bell, task board) a matching dark shape (`dim_at`).
//! The mode is persisted in $XDG_STATE_HOME/n4-office/lights (written off the UI thread).
//! Per frame: arithmetic and Arc clones only.
use gpui::{Div, Hsla, ObjectFit, RenderImage, StyledImage, div, img, prelude::*, px, rgba};
use image::Frame;
use serde_json::Value;
use std::{path::{Path, PathBuf}, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode { On, Half, Off }
impl Mode {
    pub fn name(self) -> &'static str { match self { Mode::On => "on", Mode::Half => "half", Mode::Off => "off" } }
    fn parse(s: &str) -> Option<Mode> { match s.trim() { "on" => Some(Mode::On), "half" => Some(Mode::Half), "off" => Some(Mode::Off), _ => None } }
    /// the switch's order: on -> half -> off -> on
    pub fn next(self) -> Mode { match self { Mode::On => Mode::Half, Mode::Half => Mode::Off, Mode::Off => Mode::On } }
}

/// The darkness alpha (dark.png) and the warm pool alpha (warm.png) on the CPU, plate coordinates, for tinting
/// sprites at load (typist) and sampling a dwarf's light per frame.
pub struct Maps {
    dark: Vec<u8>, dw: usize, dh: usize,                // dark.png alpha, full res
    warm: Vec<u8>, wx: f32, wy: f32, ww: usize, wh: usize,
    pub floor: [f32; 3], pub warm_rgb: [f32; 3], pub half: f32,
}
impl Maps {
    fn px(v: &[u8], w: usize, h: usize, x: f32, y: f32) -> f32 {
        if w == 0 || h == 0 { return 0.; }
        let (x, y) = (x.clamp(0., (w - 1) as f32), y.clamp(0., (h - 1) as f32));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let g = |xx: usize, yy: usize| v[yy * w + xx] as f32 / 255.;
        (g(x0, y0) * (1. - fx) + g(x1, y0) * fx) * (1. - fy) + (g(x0, y1) * (1. - fx) + g(x1, y1) * fx) * fy
    }
    /// darkness alpha at plate (x, y) when the lights are fully off
    pub fn dark_at(&self, x: f32, y: f32) -> f32 { Self::px(&self.dark, self.dw, self.dh, x, y) }
    /// the lamp's warm pool alpha at plate (x, y) at full strength
    pub fn warm_at(&self, x: f32, y: f32) -> f32 {
        let (u, v) = (x - self.wx, y - self.wy);
        if u < 0. || v < 0. || u >= self.ww as f32 || v >= self.wh as f32 { return 0.; }
        Self::px(&self.warm, self.ww, self.wh, u, v)
    }
    /// warm pool opacity for a darkness level (0 on .. 1 off)
    pub fn warm_op(level: f32) -> f32 { 0.35 + 0.65 * level.clamp(0., 1.) }
    /// The man: he has his back to us and the lamp in front of him, so the lamp does not light the side we see. He
    /// gets the room's ambient darkness (sampled at `amb`) uniformly, plus a thin warm rim on his right-hand contour
    /// (pixels right of plate x `rim_x` whose right neighbours are transparent, between plate y rim_y.0 and rim_y.1 =
    /// the counter top) where the lamp grazes him.
    pub fn tint_backlit(&self, im: &mut image::RgbaImage, x0: f32, y0: f32, ppu: f32, level: f32, amb: (f32, f32), rim_x: f32, rim_y: (f32, f32)) {
        let a = self.dark_at(amb.0, amb.1) * level;
        let k_rim = 0.32 * level.clamp(0., 1.);
        let src = im.clone();
        let (w, h) = src.dimensions();
        let reach = (2. * ppu).ceil() as u32;
        let ytop = rim_y;
        for y in 0..h {
            // the counter hides him from the lamp below its top; the rim fades in over his shoulders
            let py = y0 + y as f32 / ppu;
            let vy = ((py - (ytop.0 - 12.)) / 12.).clamp(0., 1.) * ((ytop.1 - py) / 6.).clamp(0., 1.);
            for x in 0..w {
                let p = *src.get_pixel(x, y);
                if p[3] == 0 { continue; }
                // how open the next `reach` px to the right are (soft: averaged alpha, so the cut-out's stair steps
                // do not light up one by one)
                let mut rim = 0.;
                if vy > 0. && x0 + x as f32 / ppu > rim_x {
                    let mut open = 0.;
                    for d in 1..=reach { open += 1. - if x + d >= w { 0. } else { src.get_pixel(x + d, y)[3] as f32 / 255. }; }
                    rim = (open / reach as f32) * (p[3] as f32 / 255.) * vy;
                }
                let q = im.get_pixel_mut(x, y);
                for c in 0..3 {
                    let mut f = p[c] as f32 / 255.;
                    f = f * (1. - a) + self.floor[c] * a;
                    let k = k_rim * rim;
                    f = f * (1. - k) + self.warm_rgb[c] * k;
                    q[c] = (f * 255. + 0.5).clamp(0., 255.) as u8;
                }
            }
        }
    }
    /// Tint an RGBA sprite (straight alpha) whose top-left sits at plate (x0, y0), `ppu` pixels per plate px, as if it
    /// stood in the room at darkness `level`: the same two source-over layers the room gets.
    pub fn tint(&self, im: &mut image::RgbaImage, x0: f32, y0: f32, ppu: f32, level: f32) {
        let wop = Self::warm_op(level);
        let (w, _) = im.dimensions();
        for (i, p) in im.pixels_mut().enumerate() {
            if p[3] == 0 { continue; }
            let (u, v) = ((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
            let (x, y) = (x0 + u / ppu, y0 + v / ppu);
            let a = self.dark_at(x, y) * level;
            let k = self.warm_at(x, y) * wop;
            for c in 0..3 {
                let mut f = p[c] as f32 / 255.;
                f = f * (1. - a) + self.floor[c] * a;
                f = f * (1. - k) + self.warm_rgb[c] * k;
                p[c] = (f * 255. + 0.5).clamp(0., 255.) as u8;
            }
        }
    }
}

/// Sprite pixels per plate unit the screen needs (set once at startup from the primary display; 1 on a 1080p panel).
/// Atlases baked at a higher ppu are scaled down when loaded: same look at 1:1, a quarter of the memory at ppu 2.
static SPRITE_PPU: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
pub fn set_sprite_ppu(v: f32) { let _ = SPRITE_PPU.set(v.max(0.5)); }
/// like `shrink`, for a sprite drawn `k` times its baked size (Kasım on the street): keeps k times the screen's density
pub fn shrink_k(im: image::RgbaImage, src_ppu: f32, k: f32) -> image::RgbaImage {
    let Some(&t) = SPRITE_PPU.get() else { return im };
    shrink_to(im, src_ppu, t * k)
}
/// `im` baked at `src_ppu`, scaled to the screen's need (premultiplied, so transparent edges stay clean)
pub fn shrink(im: image::RgbaImage, src_ppu: f32) -> image::RgbaImage {
    let Some(&t) = SPRITE_PPU.get() else { return im };
    shrink_to(im, src_ppu, t)
}
fn shrink_to(im: image::RgbaImage, src_ppu: f32, t: f32) -> image::RgbaImage {
    let f = src_ppu / t;
    if f <= 1.05 { return im; }
    let (w, h) = (((im.width() as f32 / f).round() as u32).max(1), ((im.height() as f32 / f).round() as u32).max(1));
    let mut pm = im;
    for p in pm.pixels_mut() { let a = p[3] as u32; for c in 0..3 { p[c] = ((p[c] as u32 * a + 127) / 255) as u8; } }
    let mut out = image::imageops::resize(&pm, w, h, image::imageops::FilterType::CatmullRom);
    for p in out.pixels_mut() { let a = p[3] as u32; if a > 0 { for c in 0..3 { p[c] = ((p[c] as u32 * 255 + a / 2) / a).min(255) as u8; } } }
    out
}
pub fn rgba_image(mut m: image::RgbaImage) -> Arc<RenderImage> {
    for p in m.chunks_exact_mut(4) { p.swap(0, 2); }                   // gpui wants BGRA, straight alpha
    Arc::new(RenderImage::new(vec![Frame::new(m)]))
}

fn state_path() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state"));
    base.join("n4-office/lights")
}
/// write the mode (call from the background executor)
pub fn save_mode(m: Mode) {
    let p = state_path();
    if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, m.name()).is_ok() { let _ = std::fs::rename(&tmp, &p); }
}

/// fluorescent start: (seconds, lit?) steps after the switch goes to a brighter mode
const STRIKE: [(f32, bool); 8] = [(0.00, true), (0.05, false), (0.16, true), (0.20, false), (0.37, true), (0.42, false), (0.50, true), (0.62, true)];

pub struct Lights {
    pub maps: Arc<Maps>,
    dark: Option<Arc<RenderImage>>,
    warm: Option<Arc<RenderImage>>,
    tglow: Option<Arc<RenderImage>>,
    mode: Mode,
    from: f32,            // level when the switch was turned
    t_sw: f32,            // seconds since the switch was turned
    level: f32,           // current darkness level: 0 on, HALF half, 1 off
    knob: f32,            // switch pointer, animated (-1 on, 0 half, 1 off)
    t: f32,
    pub flips: u64,       // switch turns this run (test log)
}

impl Lights {
    pub fn new(assets: &Path) -> Self {
        let dir = assets.join("lights");
        let meta: Value = std::fs::read(dir.join("lights.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
        let f3 = |v: &Value, d: [f32; 3]| -> [f32; 3] {
            v.as_array().filter(|a| a.len() == 3).map(|a| [0, 1, 2].map(|i| a[i].as_f64().unwrap_or(0.) as f32 / 255.)).unwrap_or(d)
        };
        let floor = f3(&meta["floor"], [12. / 255., 18. / 255., 22. / 255.]);
        let warm_rgb = f3(&meta["warm"], [1., 186. / 255., 104. / 255.]);
        let half = meta["half"].as_f64().unwrap_or(0.55) as f32;
        let (wx, wy) = (meta["warm_origin"][0].as_f64().unwrap_or(0.) as f32, meta["warm_origin"][1].as_f64().unwrap_or(0.) as f32);
        let load = |n: &str| image::open(dir.join(n)).ok().map(|i| i.into_rgba8());
        let (dark_im, warm_im, tg) = (load("dark.png"), load("warm.png"), load("tglow.png"));
        if dark_im.is_none() { eprintln!("n4-office: no lighting layers in {} (tools/bake_lights.py): lights stay on", dir.display()); }
        let alpha = |im: &Option<image::RgbaImage>| im.as_ref().map(|m| (m.pixels().map(|p| p[3]).collect::<Vec<u8>>(), m.width() as usize, m.height() as usize)).unwrap_or_default();
        let (dark, dw, dh) = alpha(&dark_im);
        let (warm, ww, wh) = alpha(&warm_im);
        let maps = Arc::new(Maps { dark, dw, dh, warm, wx, wy, ww, wh, floor, warm_rgb, half });
        let mode = std::fs::read_to_string(state_path()).ok().and_then(|s| Mode::parse(&s)).unwrap_or(Mode::On);
        let mut me = Self {
            dark: dark_im.map(rgba_image), warm: warm_im.map(rgba_image), tglow: tg.map(rgba_image),
            maps, mode, from: 0., t_sw: 10., level: 0., knob: 0., t: 0., flips: 0,
        };
        me.level = me.target(); me.from = me.level; me.knob = me.knob_target();
        me
    }
    pub fn available(&self) -> bool { self.dark.is_some() }
    pub fn mode(&self) -> Mode { self.mode }
    fn target(&self) -> f32 { if self.dark.is_none() { return 0.; } match self.mode { Mode::On => 0., Mode::Half => self.maps.half, Mode::Off => 1. } }
    fn knob_target(&self) -> f32 { match self.mode { Mode::On => -1., Mode::Half => 0., Mode::Off => 1. } }
    /// the switch was turned: next mode (the caller persists it off the UI thread)
    pub fn cycle(&mut self) -> Mode {
        self.from = self.level; self.t_sw = 0.; self.mode = self.mode.next(); self.flips += 1;
        self.mode
    }

    pub fn tick(&mut self, dt: f32, t: f32) {
        let dt = dt.clamp(0., 0.1);
        self.t = t; self.t_sw += dt;
        let to = self.target();
        self.level = if to < self.from {
            // brighter: the tubes strike (a few blinks), then hold
            let lit = STRIKE.iter().rev().find(|(s, _)| self.t_sw >= *s).map(|(_, l)| *l).unwrap_or(true);
            if self.t_sw >= STRIKE[STRIKE.len() - 1].0 { to } else if lit { to } else { self.from }
        } else {
            // darker: a quick fade (the tubes die in ~0.12 s)
            let k = (self.t_sw / 0.12).clamp(0., 1.);
            self.from + (to - self.from) * k * k * (3. - 2. * k)
        };
        let kt = self.knob_target();
        self.knob += (kt - self.knob) * (dt * 18.).min(1.);
    }
    /// darkness level now (0 on .. 1 off)
    pub fn level(&self) -> f32 { self.level }
    /// which tinted sprite variant matches the room now: 0 on, 1 half, 2 off
    pub fn variant(&self) -> usize {
        let h = self.maps.half;
        if self.level < h * 0.5 { 0 } else if self.level < (h + 1.) * 0.5 { 1 } else { 2 }
    }
    /// the levels the variants are tinted for
    pub fn variant_levels(&self) -> [f32; 3] { [0., self.maps.half, 1.] }
    /// the lamp: very small flicker (two slow beats + a rare short dip), as a factor around 1
    fn flicker(&self) -> f32 {
        let t = self.t;
        let beat = 0.5 + 0.5 * (t * 7.3).sin() * (t * 12.9 + 1.).sin();
        let slot = (t * 2.).floor();
        let h = ((slot * 12.9898).sin() * 43758.545).fract().abs();
        let dip = if h > 0.986 { let f = (t * 2.).fract(); (1. - (f - 0.2).abs() / 0.2).max(0.) } else { 0. };
        1. - 0.03 * beat - 0.10 * dip
    }
    /// the dark shape over a code-drawn prop at plate (x, y): its colour and opacity (0 = nothing to draw)
    pub fn dim_at(&self, x: f32, y: f32) -> (Hsla, f32) {
        let a = if self.level > 0.002 { self.maps.dark_at(x, y) * self.level } else { 0. };
        (self.floor(), a)
    }
    pub fn floor(&self) -> Hsla {
        let [r, g, b] = self.maps.floor;
        rgba(((r * 255.) as u32) << 24 | ((g * 255.) as u32) << 16 | ((b * 255.) as u32) << 8 | 0xff).into()
    }
    /// a colour as it looks at plate (x, y) under the current light (for the code-drawn lever)
    pub fn shade(&self, c: Hsla, x: f32, y: f32) -> Hsla {
        let a = if self.level > 0.002 { self.maps.dark_at(x, y) * self.level } else { 0. };
        if a <= 0. { return c; }
        let r = c.to_rgb();
        let [fr, fg, fb] = self.maps.floor;
        gpui::Rgba { r: r.r * (1. - a) + fr * a, g: r.g * (1. - a) + fg * a, b: r.b * (1. - a) + fb * a, a: r.a }.into()
    }

    /// the room's light layers, right after the plate (and the exterior): darkness, then the lamp's pool
    pub fn paint_room(&self, mut root: Div, ox: f32, oy: f32, s: f32) -> Div {
        if self.level > 0.003 && let Some(d) = &self.dark {
            root = root.child(img(d.clone()).object_fit(ObjectFit::Fill).absolute().left(px(ox)).top(px(oy)).w(px(1920. * s)).h(px(1080. * s)).opacity(self.level.min(1.)));
        }
        if let Some(w) = &self.warm {
            let m = &self.maps;
            root = root.child(img(w.clone()).object_fit(ObjectFit::Fill).absolute()
                .left(px(ox + m.wx * s)).top(px(oy + m.wy * s)).w(px(m.ww as f32 * s)).h(px(m.wh as f32 * s))
                .opacity((Maps::warm_op(self.level) * self.flicker()).clamp(0., 1.)));
        }
        root
    }
    /// glow strength of a wall pane: the mode (barely visible with the tubes on) x its real activity (0..1)
    pub fn pane_glow(&self, act: f32) -> f32 { (0.12 + 0.88 * self.level.min(1.)) * (0.4 + 0.6 * act.clamp(0., 1.)) }
    /// the soft screen glow of one pane (plate rect x, y, w, h) on the counter under it; call before the panes.
    /// The blob's top line sits on the counter top (`counter_y`), not under the pane: the panes end above the
    /// counter (wall::PANES), the glow still falls where the light lands.
    pub fn paint_pane_glow(&self, root: Div, ox: f32, oy: f32, s: f32, r: (f32, f32, f32, f32), counter_y: f32, op: f32) -> Div {
        let Some(g) = &self.tglow else { return root };
        if op < 0.01 { return root; }
        let (x, _, w, _) = r;
        let (bw, bh) = (w * 1.5, 150.);
        let (bx, by) = (x + w / 2. - bw / 2., counter_y + 2. - bh * 20. / 128.);
        root.child(img(g.clone()).object_fit(ObjectFit::Fill).absolute().left(px(ox + bx * s)).top(px(oy + by * s)).w(px(bw * s)).h(px(bh * s)).opacity(op.min(1.)))
    }

    /// the wall switch (plate rect `r`): a brass plate, a black rotary knob, its pointer at ON / ½ / OFF.
    /// Drawn before the darkness (it is on the wall); `paint_pilot` after it.
    pub fn paint_switch(&self, root: Div, ox: f32, oy: f32, s: f32, r: (f32, f32, f32, f32)) -> Div {
        let (x, y, w, h) = r;
        let knob = self.knob;
        root.child(gpui::canvas(|_, _, _| (), move |_, _, window, _| {
            use gpui::{Bounds, PathBuilder, fill, point, size};
            let sp = |px_: f32, py_: f32| point(px(ox + px_ * s), px(oy + py_ * s));
            let rect = |x: f32, y: f32, w: f32, h: f32| Bounds { origin: sp(x, y), size: size(px(w * s), px(h * s)) };
            let col = |r: u8, g: u8, b: u8, a: f32| -> Hsla { rgba(((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | ((a.clamp(0., 1.) * 255.) as u32)).into() };
            // plate + shadow
            window.paint_quad(fill(rect(x + 0.8, y + 1.2, w, h), col(40, 34, 20, 0.35)).corner_radii(px(1.6 * s)));
            window.paint_quad(fill(rect(x, y, w, h), col(168, 136, 72, 1.)).corner_radii(px(1.6 * s)));
            window.paint_quad(fill(rect(x + 0.8, y + 0.6, w - 1.6, 1.), col(240, 214, 150, 0.6)));
            for sy in [y + 2.2, y + h - 2.8] {                                          // two screws
                window.paint_quad(fill(rect(x + w / 2. - 0.8, sy, 1.6, 1.6), col(96, 74, 38, 1.)).corner_radii(px(0.8 * s)));
            }
            // three ticks: ON (upper left) ½ (up) OFF (upper right)
            let (cx, cy, rk) = (x + w / 2., y + h / 2. + 1., w * 0.36);
            for (i, a) in [-0.85f32, 0., 0.85].into_iter().enumerate() {
                let (tx, ty) = (cx + (rk + 1.6) * a.sin(), cy - (rk + 1.6) * a.cos());
                let c = if i == 0 { col(250, 236, 200, 0.9) } else { col(70, 52, 26, 0.9) };
                window.paint_quad(fill(rect(tx - 0.55, ty - 0.55, 1.1, 1.1), c).corner_radii(px(0.55 * s)));
            }
            // knob: black bakelite disc with a cream pointer
            window.paint_quad(fill(rect(cx - rk, cy - rk, 2. * rk, 2. * rk), col(22, 18, 14, 1.)).corner_radii(px(rk * s)));
            window.paint_quad(fill(rect(cx - rk * 0.55 - 0.6, cy - rk * 0.7, rk * 0.7, rk * 0.5), col(255, 255, 255, 0.12)).corner_radii(px(rk * 0.3 * s)));
            let a = knob * 0.85;
            let mut p = PathBuilder::stroke(px(1.1 * s));
            p.move_to(sp(cx, cy)); p.line_to(sp(cx + rk * 0.92 * a.sin(), cy - rk * 0.92 * a.cos()));
            if let Ok(p) = p.build() { window.paint_path(p, col(232, 220, 190, 1.)); }
        }).absolute().size_full())
    }
    /// the switch's neon pilot (a period illuminated switch): a faint orange dot that finds it in the dark; and the
    /// hover ring (drawn after the darkness so it shows in any mode)
    pub fn paint_pilot(&self, mut root: Div, ox: f32, oy: f32, s: f32, r: (f32, f32, f32, f32), hover: bool) -> Div {
        let (x, y, w, h) = r;
        if hover {
            root = root.child(div().absolute().left(px(ox + (x - 1.5) * s)).top(px(oy + (y - 1.5) * s)).w(px((w + 3.) * s)).h(px((h + 3.) * s))
                .rounded(px(2. * s)).border_1().border_color(Hsla::from(rgba(0xffe6a0e0))));
        }
        let a = (self.level - 0.3).max(0.) / 0.7;
        if a < 0.02 { return root; }
        let (cx, cy) = (x + w / 2., y + h - 2.6);
        let d = |rr: f32, al: f32, c: u32| div().absolute().left(px(ox + (cx - rr) * s)).top(px(oy + (cy - rr) * s)).w(px(2. * rr * s)).h(px(2. * rr * s)).rounded_full()
            .bg(Hsla::from(rgba(c << 8 | (al.clamp(0., 1.) * 255.) as u32)));
        root.child(d(3.2, 0.10 * a, 0xff8a3c)).child(d(1.9, 0.22 * a, 0xff9a4a)).child(d(0.9, 0.85 * a, 0xffc070))
    }
}
