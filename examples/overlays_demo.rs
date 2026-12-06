//! overlays_demo: src/overlays.rs on the painting, with three fixed stand-in dwarfs (hit boxes outlined), so the
//! notification bubble, the quota paper and the nameplate can be checked without the office.
//! Data: N4_DATA (notify.json / quota.json / scene.json), read-only.
//! Scripted input for headless runs (no pointer there): N4_OV_HOVER=secs:dwarf  N4_OV_CLICK=secs:dwarf[,secs:dwarf...]
//! N4_OV_ESC=secs.  Real pointer works too (N4_WINDOWED-style normal window). Logs fps every 2 s.
#[path = "../src/overlays.rs"]
mod overlays;

use gpui::{App, Bounds, Context, MouseButton, MouseMoveEvent, Window, WindowBounds, WindowOptions, div, img, point, prelude::*, px, rgba, size};
use gpui_platform::application;
use overlays::{DwarfPose, Geom, Overlays};
use serde_json::Value;
use std::{path::PathBuf, time::Instant};

struct Demo { ov: Overlays, t0: Instant, frames: u32, at: Instant, script: Vec<(f32, char, usize)>, done: usize, scene: Option<Value> }

fn assets() -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets") }
fn data(name: &str) -> Option<Value> {
    let d = std::env::var("N4_DATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Projects/n4-termwall"));
    serde_json::from_slice(&std::fs::read(d.join(name)).ok()?).ok()
}
const POSES: [DwarfPose; 3] = [
    DwarfPose { x: 900., lane: 922., cs: 1.2, seated: false },
    DwarfPose { x: 1250., lane: 900., cs: 1.1, seated: false },
    DwarfPose { x: 1500., lane: 911., cs: 1.15, seated: false },
];

impl Render for Demo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.request_animation_frame();
        self.frames += 1;
        if self.at.elapsed().as_secs_f32() >= 2. {
            eprintln!("overlays_demo fps {:.1}", self.frames as f32 / self.at.elapsed().as_secs_f32());
            self.frames = 0; self.at = Instant::now();
        }
        let vp = window.viewport_size();
        let g = Geom::new(f32::from(vp.width), f32::from(vp.height));
        self.ov.set_poses(POSES);
        let objects = self.scene.as_ref().and_then(|s| s.get("objects")).cloned();
        // scripted pointer
        let t = self.t0.elapsed().as_secs_f32();
        while self.done < self.script.len() && t >= self.script[self.done].0 {
            let (_, what, i) = self.script[self.done]; self.done += 1;
            let d = POSES[i.min(2)];
            let pos = point(px(g.ox + d.x * g.s), px(g.oy + (d.lane - 70. * d.cs) * g.s));
            match what {
                'h' => self.ov.on_mouse_move(pos, g, objects.as_ref()),
                'c' => { let r = self.ov.on_mouse_down(pos, g, objects.as_ref(), cx, |d: &mut Demo| &mut d.ov); eprintln!("click {i}: {r:?}"); }
                'e' => { self.ov.on_escape(); }
                _ => {}
            }
        }
        let (sw, sh) = (1920. * g.s, 1080. * g.s);
        let mut root = div().size_full().relative().overflow_hidden().bg(rgba(0x0a1110ff))
            .on_mouse_move(cx.listener(move |d, ev: &MouseMoveEvent, _, _| { let o = d.scene.as_ref().and_then(|s| s.get("objects")).cloned(); d.ov.on_mouse_move(ev.position, g, o.as_ref()); }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |d, ev: &gpui::MouseDownEvent, _, cx| {
                let o = d.scene.as_ref().and_then(|s| s.get("objects")).cloned();
                d.ov.on_mouse_down(ev.position, g, o.as_ref(), cx, |d: &mut Demo| &mut d.ov);
            }))
            .child(img(assets().join("plate-native.png")).absolute().left(px(g.ox)).top(px(g.oy)).w(px(sw)).h(px(sh)));
        // stand-in dwarfs: their hit boxes
        for d in POSES {
            root = root.child(div().absolute().left(px(g.ox + (d.x - 30. * d.cs) * g.s)).top(px(g.oy + (d.lane - 150. * d.cs) * g.s))
                .w(px(60. * d.cs * g.s)).h(px(150. * d.cs * g.s)).border_1().border_color(rgba(0xe0dcc480)));
        }
        root = self.ov.paint_board(root, g);
        root = root.child(img(assets().join("vignette.png")).absolute().left_0().top_0().size_full());
        root = self.ov.paint_notify(root, window, g);
        self.ov.paint_top(root, g)
    }
}

fn main() {
    let mut script = Vec::new();
    for (var, ch) in [("N4_OV_HOVER", 'h'), ("N4_OV_CLICK", 'c'), ("N4_OV_ESC", 'e')] {
        if let Ok(v) = std::env::var(var) {
            for p in v.split(',') {
                let (a, b) = p.split_once(':').unwrap_or((p, "0"));
                if let (Ok(a), Ok(b)) = (a.parse::<f32>(), b.parse::<usize>()) { script.push((a, ch, b)); }
            }
        }
    }
    script.sort_by(|a, b| a.0.total_cmp(&b.0));
    application().run(move |cx: &mut App| {
        for f in ["Oswald-500.ttf", "Oswald-600.ttf"] {
            if let Ok(b) = std::fs::read(assets().join("fonts").join(f)) { let _ = cx.text_system().add_fonts(vec![b.into()]); }
        }
        let opts = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.), px(0.)), size: size(px(1920.), px(1080.)) })),
            app_id: Some("n4-office".into()), focus: false, inactive_frame_interval: None, low_power_frame_interval: None, ..Default::default() };
        cx.open_window(opts, move |_, cx| cx.new(move |cx| {
            Overlays::start(cx, |d: &mut Demo| &mut d.ov);
            Demo { ov: Overlays::new(), t0: Instant::now(), frames: 0, at: Instant::now(), script, done: 0, scene: data("scene.json") }
        })).expect("window");
    });
}
