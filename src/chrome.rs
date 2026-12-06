//! Pane chrome (owner 2026-12-05: "hover ui için window control ui iconları hover olarak gelen ekleyelim ... glass"):
//! a frosted-glass pill that fades in over a wall pane's top edge while the pointer is on the pane (or the pill),
//! with vector-drawn controls: back / forward / reload / home for browsers (the X display adds the X <-> LinkedIn
//! flip), grow-shrink and close for every pane. Icons are paths, not glyphs, so no font fallback decides their look.
//! Hover state lives here (`Hover`); the office owns one per pane id and steps it every frame.
use gpui::{App, Bounds, BoxShadow, Div, Hsla, MouseButton, MouseDownEvent, PathBuilder, Pixels, Window, canvas, div,
    linear_color_stop, linear_gradient, point, prelude::*, px, rgba};
use std::time::{Duration, Instant};

fn c(r: u8, g: u8, b: u8, a: f32) -> Hsla { rgba(((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | ((a.clamp(0., 1.) * 255.) as u32)).into() }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon { Back, Fwd, Reload, Home, Flip, Grow, Shrink, Close }

/// the pointer left both the pane and the pill this long ago: start fading out (lets it travel pane -> pill)
const GRACE: Duration = Duration::from_millis(450);
const FADE_IN: f32 = 0.12;
const FADE_OUT: f32 = 0.22;

#[derive(Clone, Copy)]
pub struct Hover { pub pane: bool, pub bar: bool, left: Instant, pub a: f32 }
impl Default for Hover { fn default() -> Self { Self { pane: false, bar: false, left: Instant::now() - GRACE * 4, a: 0. } } }
impl Hover {
    pub fn set_pane(&mut self, on: bool) { if self.pane && !on { self.left = Instant::now(); } self.pane = on; }
    pub fn set_bar(&mut self, on: bool) { if self.bar && !on { self.left = Instant::now(); } self.bar = on; }
    /// one frame: returns true while it is still fading (the office keeps drawing every frame)
    pub fn step(&mut self, dt: f32, pinned: bool) -> bool {
        let want = pinned || self.pane || self.bar || self.left.elapsed() < GRACE;
        let dt = dt.min(0.05);
        self.a = if want { (self.a + dt / FADE_IN).min(1.) } else { (self.a - dt / FADE_OUT).max(0.) };
        (want && self.a < 1.) || (!want && self.a > 0.) || (!want && !pinned && self.left.elapsed() < GRACE)
    }
}

/// one icon, drawn as strokes in a 14x14 box (scaled to `sz`)
pub fn icon(which: Icon, col: Hsla, sz: f32) -> impl IntoElement {
    canvas(|_, _, _| (), move |b: Bounds<Pixels>, _, window: &mut Window, _| {
        let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
        let k = sz / 14.;
        let p = |x: f32, y: f32| point(px(x0 + x * k), px(y0 + y * k));
        let w = 1.55 * k;
        let mut line = |pts: &[(f32, f32)]| {
            let mut pb = PathBuilder::stroke(px(w));
            for (i, (x, y)) in pts.iter().enumerate() { if i == 0 { pb.move_to(p(*x, *y)) } else { pb.line_to(p(*x, *y)) } }
            if let Ok(path) = pb.build() { window.paint_path(path, col); }
        };
        match which {
            Icon::Back => line(&[(8.8, 3.), (4.6, 7.), (8.8, 11.)]),
            Icon::Fwd => line(&[(5.2, 3.), (9.4, 7.), (5.2, 11.)]),
            Icon::Reload => {
                // an open ring, 300 degrees, with the arrowhead at its end
                let (cx0, cy0, r) = (7., 7.3, 4.3);
                let (a0, a1) = (-50f32.to_radians(), 250f32.to_radians());
                let n = 20;
                let ring: Vec<(f32, f32)> = (0..=n).map(|i| { let a = a0 + (a1 - a0) * i as f32 / n as f32; (cx0 + r * a.cos(), cy0 - r * a.sin()) }).collect();
                line(&ring);
                let (ex, ey) = (cx0 + r * a0.cos(), cy0 - r * a0.sin());
                line(&[(ex - 3.1, ey - 0.6), (ex, ey), (ex + 0.5, ey - 3.0)]);
            }
            Icon::Home => { line(&[(2.2, 7.4), (7., 2.8), (11.8, 7.4)]); line(&[(3.9, 6.)  , (3.9, 11.6), (10.1, 11.6), (10.1, 6.)]); line(&[(6., 11.6), (6., 8.6), (8., 8.6), (8., 11.6)]); }
            Icon::Flip => { line(&[(2.4, 5.), (11.2, 5.)]); line(&[(8.8, 2.6), (11.2, 5.), (8.8, 7.4)]); line(&[(11.6, 9.4), (2.8, 9.4)]); line(&[(5.2, 7.), (2.8, 9.4), (5.2, 11.8)]); }
            Icon::Grow => { line(&[(8.4, 2.4), (11.6, 2.4), (11.6, 5.6)]); line(&[(11.6, 2.4), (7.9, 6.1)]); line(&[(5.6, 11.6), (2.4, 11.6), (2.4, 8.4)]); line(&[(2.4, 11.6), (6.1, 7.9)]); }
            Icon::Shrink => { line(&[(8., 2.6), (8., 6.), (11.4, 6.)]); line(&[(8., 6.), (11.8, 2.2)]); line(&[(6., 11.4), (6., 8.), (2.6, 8.)]); line(&[(6., 8.), (2.2, 11.8)]); }
            Icon::Close => { line(&[(3.6, 3.6), (10.4, 10.4)]); line(&[(10.4, 3.6), (3.6, 10.4)]); }
        }
    }).w(px(sz)).h(px(sz))
}

pub type OnClick = Box<dyn Fn(&MouseDownEvent, &mut Window, &mut App) + 'static>;
pub type OnHover = Box<dyn Fn(&bool, &mut Window, &mut App) + 'static>;

/// The glass pill, centred on (cx, top), faded by `a`. Buttons: (icon, accent for its hover tint, click).
/// `None` in place of a button = a hairline divider between groups.
#[allow(non_snake_case)]
pub fn bar(id: impl Into<gpui::ElementId>, cx: f32, top: f32, max_w: f32, a: f32, buttons: Vec<Option<(Icon, Option<Hsla>, OnClick)>>, on_hover: OnHover) -> Div {
    // full size where it fits; on a narrow pane (the portrait X display) the whole pill scales down to fit
    let full = 10. + buttons.iter().map(|b| if b.is_some() { 26. } else { 9. }).sum::<f32>();
    let k = (max_w / full).clamp(0.62, 1.);
    let (BW, BH, DIV, PAD, ISZ) = (26. * k, 24. * k, 9. * k, 5. * k, (14. * k).max(10.));
    let w = full * k;
    let e = 1. - (1. - a).powi(3);
    let dy = (1. - e) * 6.;                                     // drifts down into place as it appears
    let ink = c(246, 240, 226, 0.92);
    let mut row = div().absolute().left_0().top_0().size_full().flex().items_center().px(px(PAD));
    for b in buttons {
        match b {
            None => { row = row.child(div().w(px(DIV)).h(px(BH)).flex().justify_center().items_center().child(div().w(px(1.)).h(px(13. * k)).bg(c(255, 255, 255, 0.22)))); }
            Some((ic, accent, f)) => {
                let tint = accent.unwrap_or(c(255, 255, 255, 0.18));
                row = row.child(div().w(px(BW)).h(px(BH)).rounded(px(BH / 2.)).flex().items_center().justify_center().cursor_pointer()
                    .hover(move |s| s.bg(tint))
                    .on_mouse_down(MouseButton::Left, move |ev, w, cx| { cx.stop_propagation(); f(ev, w, cx); })
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(icon(ic, ink, ISZ)));
            }
        }
    }
    let pill = div().id(id).absolute().left(px(cx - w / 2.)).top(px(top - BH / 2. - 2. + dy)).w(px(w)).h(px(BH + 4.)).opacity(e)
        .rounded(px((BH + 4.) / 2.)).overflow_hidden()
        // smoked glass: a dark tint so it reads over a white page, light gradient on top, a lit rim
        .bg(c(14, 18, 17, 0.52))
        .border_1().border_color(c(255, 255, 255, 0.26))
        .shadow(vec![
            BoxShadow { color: c(0, 0, 0, 0.45 * e), offset: point(px(0.), px(6.)), blur_radius: px(18.), spread_radius: px(0.), inset: false },
            BoxShadow { color: c(255, 236, 200, 0.07 * e), offset: point(px(0.), px(0.)), blur_radius: px(10.), spread_radius: px(1.), inset: false },
        ])
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_hover(move |h, w, cx| on_hover(h, w, cx))
        .child(div().absolute().left_0().top_0().size_full().bg(linear_gradient(180., linear_color_stop(c(255, 255, 255, 0.20), 0.), linear_color_stop(c(255, 255, 255, 0.04), 0.62))))
        .child(div().absolute().left(px(12.)).top(px(1.)).w(px((w - 24.).max(0.))).h(px(1.)).bg(c(255, 255, 255, 0.38)))
        .child(row);
    div().absolute().left_0().top_0().child(pill)
}

// X keysyms the browser controls send down the pane's VNC connection
pub const ALT: u32 = 0xffe9;
pub const LEFT: u32 = 0xff51;
pub const RIGHT: u32 = 0xff53;
pub const F5: u32 = 0xffc2;
pub const HOME: u32 = 0xff50;
pub const ESC: u32 = 0xff1b;

/// press the keys in order, release them in reverse (a chord)
pub fn chord(client: &crate::vnc::VncClient, keys: &[u32]) {
    for k in keys { client.key(*k, true); }
    for k in keys.iter().rev() { client.key(*k, false); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hover_fades_in_and_out() {
        let mut h = Hover::default();
        assert!(!h.step(0.016, false) && h.a == 0.);
        h.set_pane(true);
        for _ in 0..20 { h.step(0.016, false); }
        assert_eq!(h.a, 1.);
        h.set_pane(false);
        // inside the grace period it stays fully visible
        h.step(0.016, false);
        assert_eq!(h.a, 1.);
        h.left = Instant::now() - GRACE * 2;
        for _ in 0..30 { h.step(0.016, false); }
        assert_eq!(h.a, 0.);
        // pinned (the grown pane) keeps it on without the pointer
        for _ in 0..20 { h.step(0.016, true); }
        assert_eq!(h.a, 1.);
    }
}
