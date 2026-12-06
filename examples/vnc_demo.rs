//! vnc_demo: two VNC panes in a plain window, to test src/vnc.rs on its own.
//!   VNC_VIEW=127.0.0.1:5979   view-only pane (default: the X display; never sends input)
//!   VNC_INPUT=127.0.0.1:5990  interactive pane (optional; point it at a throwaway Xvnc only)
//!   VNC_ZRLE=1                offer ZRLE first      VNC_FPS=30   update cap
//!   VNC_ANIM=1                redraw every compositor frame (how main.rs drives it)
//!   VNC_SELFTEST="text"       after connecting, type this + Enter into the INPUT pane through the client API
//! Prints "updates/s" per pane every 2 s on stderr.
#[path = "../src/vnc.rs"]
mod vnc;

use gpui::{App, Bounds, Context, Entity, SharedString, Window, WindowBounds, WindowOptions, div, point, prelude::*, px, rgba, size};
use gpui_platform::application;
use std::time::Duration;
use vnc::{VncOptions, VncPane, VncState, char_keysym};

struct Demo { view: Entity<VncPane>, input: Option<Entity<VncPane>>, anim: bool, line: String }

impl Demo {
    fn new(cx: &mut Context<Self>) -> Self {
        let zrle = std::env::var_os("VNC_ZRLE").is_some();
        let max_fps: f32 = std::env::var("VNC_FPS").ok().and_then(|v| v.parse().ok()).unwrap_or(30.);
        let view_addr = std::env::var("VNC_VIEW").unwrap_or_else(|_| "127.0.0.1:5979".into());
        let view = cx.new(|cx| VncPane::with_options(&view_addr, VncOptions { view_only: true, zrle, max_fps, ..Default::default() }, cx));
        let input = std::env::var("VNC_INPUT").ok().map(|a| {
            cx.new(|cx| VncPane::with_options(&a, VncOptions { zrle, max_fps, ..Default::default() }, cx))
        });
        // stats every 2 s
        cx.spawn(async move |this, cx| {
            let mut last = (0u64, 0u64);
            let mut typed = false;
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let Ok(()) = this.update(cx, |d, cx| {
                    let v = d.view.read(cx).updates();
                    let i = d.input.as_ref().map(|p| p.read(cx).updates()).unwrap_or(0);
                    d.line = format!("view {:?} {:.1} upd/s   input {:.1} upd/s", d.view.read(cx).state(), (v - last.0) as f32 / 2., (i - last.1) as f32 / 2.);
                    eprintln!("vnc_demo: {}", d.line);
                    last = (v, i);
                    if !typed && let (Some(p), Ok(text)) = (&d.input, std::env::var("VNC_SELFTEST")) {
                        if matches!(p.read(cx).state(), VncState::Connected { .. }) {
                            let c = p.read(cx).client();
                            for ch in text.chars() { let k = char_keysym(ch); c.key(k, true); c.key(k, false); }
                            c.key(0xff0d, true); c.key(0xff0d, false);
                            typed = true;
                            eprintln!("vnc_demo: selftest typed {text:?}");
                        }
                    }
                    cx.notify();
                }) else { break };
            }
        }).detach();
        Self { view, input, anim: std::env::var_os("VNC_ANIM").is_some(), line: String::new() }
    }
}

impl Render for Demo {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if self.anim { window.request_animation_frame(); }
        let mut row = div().flex().flex_row().gap(px(16.)).p(px(16.))
            .child(div().w(px(300.)).h(px(466.)).bg(rgba(0x060807ff)).child(self.view.clone()));
        if let Some(i) = &self.input { row = row.child(div().w(px(640.)).h(px(400.)).bg(rgba(0x0b1510ff)).child(i.clone())); }
        div().size_full().bg(rgba(0x1a1f1cff)).text_color(rgba(0xb3d39aff)).text_size(px(13.))
            .child(div().px(px(16.)).pt(px(8.)).child(SharedString::from(self.line.clone())))
            .child(row)
    }
}

fn main() {
    application().run(|cx: &mut App| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.), px(0.)), size: size(px(1000.), px(540.)) })),
            app_id: Some("n4-vnc-demo".into()),
            focus: false,
            inactive_frame_interval: None,
            low_power_frame_interval: None,
            ..Default::default()
        };
        cx.open_window(options, |_, cx| cx.new(Demo::new)).expect("open window");
    });
}
