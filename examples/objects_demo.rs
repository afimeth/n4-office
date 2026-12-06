//! objects_demo: the plate + src/objects.rs alone (door, task board, radio + pilot + card, bell + ASK card, fascia),
//! wired the way the integrator will wire them into main.rs.
//! N4_DATA=dir (scene.json, polled every 3 s)   N4_ISLAND_URL=http://127.0.0.1:PORT (Media Island, or a fake)
//! N4_OBJ_OPEN=radio|ask|board (open that object at 2 s; headless sway has no pointer)
//! N4_OBJ_DOOR=1 (a fake dwarf walks in and out past the door every 6 s)   N4_FPS_LOG=1 (fps every 2 s)
#[path = "../src/objects.rs"]
mod objects;

use gpui::{App, Bounds, Context, KeyDownEvent, Window, WindowBounds, WindowOptions, div, img, point, prelude::*, px, rgb, size};
use gpui_platform::application;
use objects::{DoorWalker, Hit, Objects, View};
use serde_json::Value;
use std::{path::PathBuf, time::{Duration, Instant}};

const VIEW: (f32, f32, f32, f32) = (598., 300., 1290., 726.);
fn assets() -> PathBuf { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets") }
fn data_dir() -> PathBuf { std::env::var("N4_DATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Projects/n4-termwall")) }
fn scene_objects(v: &Value) -> Option<Value> {
    // fresh = generated in the last 15 s (office.html); N4_OBJ_ANYAGE=1 accepts an old file (test fixtures)
    let t = chrono::NaiveDateTime::parse_from_str(v.get("generated_at")?.as_str()?.get(0..19)?, "%Y-%m-%dT%H:%M:%S").ok()?
        .and_local_timezone(chrono::Local).earliest()?;
    let age = (chrono::Local::now() - t).num_seconds();
    if age > 15 && std::env::var_os("N4_OBJ_ANYAGE").is_none() { return None; }
    v.get("objects").cloned()
}

struct Demo { objects: Objects, t0: Instant, last: Instant, frames: u32, at: Instant, opened: bool }

impl Demo {
    fn new(cx: &mut Context<Self>) -> Self {
        Objects::start(cx, |d: &mut Demo| &mut d.objects);
        cx.spawn(async move |this, cx| loop {
            let sc = cx.background_executor().spawn(async move {
                std::fs::read(data_dir().join("scene.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| scene_objects(&v))
            }).await;
            if this.update(cx, |d, _| d.objects.set_scene(sc.as_ref())).is_err() { break; }
            cx.background_executor().timer(Duration::from_secs(3)).await;
        }).detach();
        Self { objects: Objects::new(), t0: Instant::now(), last: Instant::now(), frames: 0, at: Instant::now(), opened: false }
    }
}

impl Render for Demo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        window.request_animation_frame();
        self.frames += 1;
        if self.at.elapsed().as_secs_f32() >= 2. {
            if std::env::var_os("N4_FPS_LOG").is_some() { eprintln!("objects_demo fps {:.1}", self.frames as f32 / self.at.elapsed().as_secs_f32()); }
            self.frames = 0; self.at = Instant::now();
        }
        let t = self.t0.elapsed().as_secs_f32();
        let dt = self.last.elapsed().as_secs_f32(); self.last = Instant::now();
        let vp = window.viewport_size();
        let (w, h) = (f32::from(vp.width), f32::from(vp.height));
        let s = (w / VIEW.2).max(h / VIEW.3);
        let (ox, oy) = ((w - VIEW.2 * s) / 2. - VIEW.0 * s, (h - VIEW.3 * s) / 2. - VIEW.1 * s);
        let v = View { ox, oy, s, w, h };

        // a fake dwarf for the door: walks to the door, through it, and back out (x 712 ± 80, passing while within)
        let walkers = if std::env::var_os("N4_OBJ_DOOR").is_some() {
            let ph = (t % 6.) / 6.;
            [DoorWalker { x: 712. + 120. * (ph * std::f32::consts::TAU).cos(), passing: true }]
        } else { [DoorWalker::default()] };
        self.objects.tick(dt, t, &walkers);
        if !self.opened && t > 2. {
            self.opened = true;
            match std::env::var("N4_OBJ_OPEN").as_deref() {
                Ok("radio") => { if let Some(a) = self.objects.click(Hit::Radio) { eprintln!("objects_demo: ack {a}"); } }
                Ok("ask") => { self.objects.click(Hit::Bell); }
                Ok("board") => { self.objects.click(Hit::TaskBoard); }
                _ => {}
            }
        }

        let mut root = div().size_full().relative().bg(rgb(0x0a1110)).overflow_hidden()
            .on_key_down(cx.listener(|d, ev: &KeyDownEvent, _, _| { if ev.keystroke.key == "escape" { d.objects.escape(); } }))
            .child(img(assets().join("plate-native.png")).absolute().left(px(ox)).top(px(oy)).w(px(1920. * s)).h(px(1080. * s)))
            .child(img(assets().join("glow.png")).absolute().left(px(ox)).top(px(oy)).w(px(1920. * s)).h(px(1080. * s)));
        root = root.child(self.objects.fascia(v));
        root = root.child(self.objects.props(v));
        root = root.child(img(assets().join("vignette.png")).absolute().left_0().top_0().size_full());
        root = self.objects.layer_mid(root, v, cx, |d: &mut Demo| &mut d.objects);
        root = self.objects.layer_top(root, v, cx, |d: &mut Demo| &mut d.objects);
        root
    }
}

fn main() {
    application().run(|cx: &mut App| {
        for f in ["Oswald-500.ttf", "Oswald-600.ttf"] {
            if let Ok(b) = std::fs::read(assets().join("fonts").join(f)) { let _ = cx.text_system().add_fonts(vec![b.into()]); }
        }
        let options = WindowOptions {
            titlebar: None,
            focus: false,
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.), px(0.)), size: size(px(1920.), px(1080.)) })),
            app_id: Some("n4-objects-demo".into()),
            inactive_frame_interval: None,
            low_power_frame_interval: None,
            ..Default::default()
        };
        cx.open_window(options, |_, cx| cx.new(Demo::new)).expect("open the demo window");
    });
}
