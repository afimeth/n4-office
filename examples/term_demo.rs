//! term_demo: one TermPane over an every-frame animation, like the office will host it.
//! N4_TERM_SESSION=name (default n4test-term)  N4_TERM_UNCACHED=1 (no view cache, A/B)
//! N4_TERM_RESIZE=1 (toggle pane size every 4 s)  N4_TERM_FOCUS=1 (focus the pane at start)
//! Logs fps + pane stats every 2 s to stderr.
#[path = "../src/term.rs"]
mod term;

use gpui::{App, Focusable, Bounds, Context, Entity, StyleRefinement, Window, WindowBounds, WindowOptions, div, point, prelude::*, px, rgb, size};
use gpui_platform::application;
use std::time::Instant;
use term::{TermEvent, TermPane};

struct Demo { pane: Entity<TermPane>, t0: Instant, frames: u32, at: Instant, fps: f32, uncached: bool, resize: bool, focus_once: bool, wheeled: bool, closed: bool }

impl Render for Demo {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        window.request_animation_frame();
        if self.focus_once { self.focus_once = false; let h = self.pane.read(_cx).focus_handle(_cx); window.focus(&h, _cx); }
        self.frames += 1;
        let el = self.at.elapsed().as_secs_f32();
        if el >= 2. {
            self.fps = self.frames as f32 / el; self.frames = 0; self.at = Instant::now();
            let st = self.pane.read(_cx).stats();
            eprintln!("term_demo fps {:.1} grid {}x{} prepares {} last prepare {} us ({} rows reshaped) last paint {} us",
                self.fps, st.cols, st.rows, st.prepares, st.prepare_us, st.reshaped_rows, st.paint_us);
        }
        let t = self.t0.elapsed().as_secs_f32();
        // N4_TERM_WHEEL=1: at 3 s, scroll up 5 lines through the same path the wheel uses (headless sway has no pointer)
        if std::env::var_os("N4_TERM_WHEEL").is_some() && t > 3. && !self.wheeled { self.wheeled = true; self.pane.update(_cx, |p, _| p.scroll_lines(5, (5, 5))); }
        let big = !self.resize || ((t / 4.) as u32) % 2 == 0;
        let (mut w, mut h) = if big { (900., 560.) } else { (560., 300.) };
        // N4_TERM_SIZE=WxH: a fixed pane size (office panes are ~280x280 logical px)
        if let Some((a, b)) = std::env::var("N4_TERM_SIZE").ok().and_then(|v| v.split_once('x').map(|(a, b)| (a.parse().unwrap_or(w), b.parse().unwrap_or(h)))) { w = a; h = b; }
        // N4_TERM_CLOSE_AT=secs: call close() then (the attach client must go, the session must stay)
        if let Some(at) = std::env::var("N4_TERM_CLOSE_AT").ok().and_then(|v| v.parse::<f32>().ok()) && t > at && !self.closed {
            self.closed = true; self.pane.update(_cx, |p, _| p.close()); eprintln!("term_demo close() called");
        }
        let mut style = StyleRefinement::default();
        style = style.size_full();
        let pane_el = if self.uncached { div().size_full().child(self.pane.clone()).into_any_element() } else { self.pane.clone().cached(style).into_any_element() };
        div().size_full().relative().bg(rgb(0x14201a))
            // something that moves every frame, like the dwarfs
            .child(div().absolute().left(px(40. + 300. * (0.5 + 0.5 * (t * 1.3).sin()))).top(px(20.)).w(px(60.)).h(px(20.)).bg(rgb(0xd8c27a)))
            .child(div().absolute().left(px(10.)).top(px(50.)).text_color(rgb(0xe6edc8)).child(format!("{:.0} fps", self.fps)))
            .child(div().absolute().left(px(40.)).top(px(80.)).w(px(w)).h(px(h)).child(pane_el))
    }
}

fn main() {
    application().run(|cx: &mut App| {
        let session = std::env::var("N4_TERM_SESSION").unwrap_or_else(|_| "n4test-term".into());
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: point(px(0.), px(0.)), size: size(px(1000.), px(700.)) })),
            app_id: Some("n4-term-demo".into()),
            inactive_frame_interval: None,
            low_power_frame_interval: None,
            ..Default::default()
        };
        cx.open_window(opts, |window, cx| {
            let theme = std::env::var("N4_TERM_FONT").ok().and_then(|v| v.parse::<f32>().ok()).map(|fs| term::TermTheme { font_size: fs, ..Default::default() });
            let pane = cx.new(|cx| TermPane::new(&session, theme, window, cx));
            cx.new(|cx| {
                cx.subscribe(&pane, |_, _, e: &TermEvent, _| eprintln!("term_demo event {e:?}")).detach();
                Demo { pane, t0: Instant::now(), frames: 0, at: Instant::now(), fps: 0., uncached: std::env::var_os("N4_TERM_UNCACHED").is_some(),
                       resize: std::env::var_os("N4_TERM_RESIZE").is_some(), focus_once: std::env::var_os("N4_TERM_FOCUS").is_some(), wheeled: false, closed: false }
            })
        }).expect("open demo window");
        cx.activate(true);
    });
}
