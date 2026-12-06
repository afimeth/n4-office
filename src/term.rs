//! Phase 2: a native terminal pane. A PTY runs the same attach command as ~/.local/bin/n4wall-session
//! (`tmux -f ~/.config/n4-termwall/tmux.conf -L n4wall new -A -s NAME fish`), alacritty_terminal parses
//! the output into a grid, and GPUI paints that grid in the ttyd theme with JetBrains Mono.
//!
//! Cost model: the office redraws every compositor frame, so the pane only does work when the PTY
//! produced output (or its size/focus changed). Embed it with `entity.cached(style)` and GPUI replays
//! last frame's primitives untouched while nothing changed; when something did change, only rows whose
//! content hash differs are reshaped (the others reuse their cached `ShapedLine`s).
//!
//! Closing (drop or `close()`) ends only the attach client (the PTY is hung up: SIGHUP to tmux client).
//! The tmux session itself is never killed here; the tabs API owns that decision.
#![allow(dead_code)]
#![allow(deprecated)]
use alacritty_terminal::{
    event::{Event as TermEv, EventListener, WindowSize},
    event_loop::{EventLoop, EventLoopSender, Msg},
    grid::Dimensions,
    index::{Column, Line},
    sync::FairMutex,
    term::{cell::Flags, color::Colors, Config, Term, TermMode},
    tty,
    vte::ansi::{Color, CursorShape, Rgb},
};
use futures::StreamExt;
use gpui::{
    App, Bounds, Context, EventEmitter, FocusHandle, Focusable, Font, FontStyle, FontWeight, Hsla, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseUpEvent, Pixels, ScrollEvent, ShapedLine, SharedString, StrikethroughStyle, TextAlign, TextRun,
    UnderlineStyle, Window, canvas, div, fill, font, point, prelude::*, px, size,
};
use std::{
    borrow::Cow,
    cell::Cell as StdCell,
    collections::HashMap,
    hash::{Hash, Hasher},
    rc::Rc,
    sync::Arc,
    time::Instant,
};

// ---------------------------------------------------------------------------------------------
// theme

/// Colours as 0xRRGGBB. Defaults = the ttyd unit (n4-termwall-tty) theme.
#[derive(Clone, Debug)]
pub struct TermTheme {
    pub background: u32,
    pub foreground: u32,
    pub cursor: u32,
    pub cursor_accent: u32,
    /// black red green yellow blue magenta cyan white, then the bright eight
    pub ansi: [u32; 16],
    pub font_family: SharedString,
    pub font_size: f32,
    /// inner padding in logical px
    pub padding: f32,
}

impl Default for TermTheme {
    fn default() -> Self {
        Self {
            background: 0x0b1510,
            foreground: 0xb3d39a,
            cursor: 0xd6de96,
            cursor_accent: 0x0b1510,
            ansi: [
                0x0b1510, 0xc9785a, 0x8fc47a, 0xd8c27a, 0x7fa8a0, 0xb49a7a, 0x7fc4b0, 0xb3d39a, // normal
                0x4f6a55, 0xe0957a, 0xb8e39c, 0xe8d79a, 0x9cc4bb, 0xcdb595, 0xa5dccb, 0xe6edc8, // bright
            ],
            font_family: "JetBrains Mono".into(),
            font_size: 14.,
            padding: 4.,
        }
    }
}

fn hsla(rgb: u32) -> Hsla { gpui::rgb(rgb).into() }
fn dim(rgb: u32) -> u32 {
    let f = |s: u32| ((((rgb >> s) & 0xff) as f32) * 0.66) as u32;
    (f(16) << 16) | (f(8) << 8) | f(0)
}
fn xterm256(i: u8) -> u32 {
    match i {
        16..=231 => {
            let i = i - 16;
            let l = |v: u8| if v == 0 { 0 } else { 55 + 40 * v as u32 };
            (l(i / 36) << 16) | (l((i / 6) % 6) << 8) | l(i % 6)
        }
        232..=255 => { let g = 8 + 10 * (i - 232) as u32; (g << 16) | (g << 8) | g }
        _ => 0,
    }
}

// ---------------------------------------------------------------------------------------------
// public API

/// Events a pane emits (subscribe with `cx.subscribe(&pane, ...)`).
#[derive(Clone, Debug)]
pub enum TermEvent {
    /// the attach client exited (session killed, detached with prefix-d, or tmux failed)
    Exited,
    /// OSC title change from inside tmux
    Title(String),
}

/// Timing of the last update, for the fps/CPU budget (microseconds).
#[derive(Clone, Copy, Debug, Default)]
pub struct TermStats {
    /// last grid walk + reshaping of changed rows (only runs after output / resize)
    pub prepare_us: u32,
    /// rows reshaped in that prepare
    pub reshaped_rows: u32,
    /// last full paint of the pane (only runs when the cached view is invalidated)
    pub paint_us: u32,
    /// number of prepares (≈ how often output arrived and was drawn)
    pub prepares: u64,
    pub cols: u16,
    pub rows: u16,
}

pub struct TermPane {
    session: String,
    theme: TermTheme,
    term: Arc<FairMutex<Term<Listener>>>,
    pty: Option<EventLoopSender>,       // None: the pty could not be opened (the pane shows it ended)
    focus: FocusHandle,
    dirty: bool,
    exited: bool,
    closed: bool,
    // metrics
    font: Font,
    font_bold: Font,
    font_italic: Font,
    font_bold_italic: Font,
    cell_w: Pixels,
    cell_h: Pixels,
    metrics_for: f32,
    cols: usize,
    rows: usize,
    // cache: one entry per screen row, rebuilt only for rows whose content changed
    frame: Rc<Frame>,
    scroll_acc: f32,
    stats: TermStats,
    paint_us: Rc<StdCell<u32>>,
    /// typist signal: (cursor line, cursor column, hash of the top row) after the last PTY batch
    act_sig: (i32, usize, u64),
    acts: u64,
}

/// Name check, same rule as n4wall-session: plain [a-z0-9-] names only.
pub fn valid_session_name(name: &str) -> bool { !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') }

impl TermPane {
    /// Attach to tmux session `session` on the n4wall socket (created if missing, exactly like
    /// n4wall-session). Use `TermPane::new(name, None, window, cx)` inside `cx.new(|cx| ...)`.
    pub fn new(session: &str, theme: Option<TermTheme>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = if valid_session_name(session) { session.to_string() } else { "n4wall".to_string() };
        let theme = theme.unwrap_or_default();
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<TermEv>();
        let listener = Listener(tx);
        let (cols, rows) = (80usize, 24usize);
        let config = Config { scrolling_history: 0, ..Default::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &Dims { cols, rows }, listener.clone())));

        let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
        let conf = format!("{home}/.config/n4-termwall/tmux.conf");
        // N4_TMUX_SOCKET: a test instance attaches to its own tmux server, never the owner's n4wall one
        let sock = std::env::var("N4_TMUX_SOCKET").ok().filter(|s| valid_session_name(s)).unwrap_or_else(|| "n4wall".into());
        // env -u: a wallpaper started from inside tmux must not look like a nested client
        let args: Vec<String> = ["-u", "TMUX", "-u", "TMUX_PANE", "/usr/bin/tmux", "-f", &conf, "-L", &sock, "new", "-A", "-s", &session,
            "/usr/bin/fish", "-l", "-C", "function fish_greeting; end"].iter().map(|s| s.to_string()).collect();
        let mut env = HashMap::new();
        env.insert("TERM".into(), "xterm-256color".into());
        env.insert("COLORTERM".into(), "truecolor".into());
        let opts = tty::Options {
            shell: Some(tty::Shell::new("/usr/bin/env".into(), args)),
            working_directory: Some(home.into()),
            drain_on_exit: false,
            env,
        };
        let ws = WindowSize { num_lines: rows as u16, num_cols: cols as u16, cell_width: 8, cell_height: 18 };
        // embedded in the desktop shell: a pty that will not open ends this pane, never the process
        let sender = match tty::new(&opts, ws, 0).and_then(|pty| EventLoop::new(term.clone(), listener, pty, false, false)) {
            Ok(ev) => { let s = ev.channel(); ev.spawn(); Some(s) }
            Err(e) => { eprintln!("n4-office term {session}: no pty: {e}"); None }
        };

        // PTY events -> UI: coalesce every queued event into one notify
        let reply = sender.clone();
        let failed = sender.is_none();
        let theme_for_replies = theme.clone();
        let term_for_replies = term.clone();
        cx.spawn(async move |this, cx| {
            while let Some(first) = rx.next().await {
                let mut evs = vec![first];
                while let Ok(Some(e)) = rx.try_next() { evs.push(e); } // try_recv in newer futures
                let mut redraw = false;
                let mut exited = false;
                let mut title = None;
                for e in evs {
                    match e {
                        TermEv::Wakeup | TermEv::MouseCursorDirty | TermEv::CursorBlinkingChange => redraw = true,
                        TermEv::PtyWrite(s) => { if let Some(r) = &reply { let _ = r.send(Msg::Input(Cow::Owned(s.into_bytes()))); } }
                        TermEv::ColorRequest(i, f) => {
                            let c = color_index(i, &theme_for_replies, term_for_replies.lock().colors());
                            let s = f(Rgb { r: (c >> 16) as u8, g: (c >> 8) as u8, b: c as u8 });
                            if let Some(r) = &reply { let _ = r.send(Msg::Input(Cow::Owned(s.into_bytes()))); }
                        }
                        TermEv::TextAreaSizeRequest(f) => {
                            let ws = { let t = term_for_replies.lock(); WindowSize { num_lines: t.screen_lines() as u16, num_cols: t.columns() as u16, cell_width: 8, cell_height: 18 } };
                            if let Some(r) = &reply { let _ = r.send(Msg::Input(Cow::Owned(f(ws).into_bytes()))); }
                        }
                        TermEv::Title(t) => title = Some(t),
                        TermEv::ChildExit(_) | TermEv::Exit => exited = true,
                        _ => {}
                    }
                }
                let alive = this.update(cx, |p, cx| {
                    if redraw { p.dirty = true; if !crate::quiet() { cx.notify(); } p.note_activity(); }
                    if let Some(t) = title { cx.emit(TermEvent::Title(t)); }
                    if exited && !p.exited { p.exited = true; p.dirty = true; cx.notify(); cx.emit(TermEvent::Exited); }
                }).is_ok();
                if !alive || exited { break; }
            }
        }).detach();

        let focus = cx.focus_handle();
        cx.on_focus(&focus, window, |p, _, cx| { p.dirty = true; p.focus_report(true); cx.notify(); }).detach();
        cx.on_blur(&focus, window, |p, _, cx| { p.dirty = true; p.focus_report(false); cx.notify(); }).detach();

        let mk = |w: FontWeight, s: FontStyle| { let mut f = font(theme.font_family.clone()); f.weight = w; f.style = s; f };
        Self {
            session, term, pty: sender, focus, dirty: true, exited: failed, closed: failed,
            font: mk(FontWeight::NORMAL, FontStyle::Normal), font_bold: mk(FontWeight::BOLD, FontStyle::Normal),
            font_italic: mk(FontWeight::NORMAL, FontStyle::Italic), font_bold_italic: mk(FontWeight::BOLD, FontStyle::Italic),
            theme, cell_w: px(8.), cell_h: px(18.), metrics_for: -1., cols, rows,
            frame: Rc::new(Frame::default()), scroll_acc: 0., stats: TermStats::default(), paint_us: Rc::new(StdCell::new(0)),
            act_sig: (-1, 0, 0), acts: 0,
        }
    }

    pub fn session(&self) -> &str { &self.session }
    pub fn is_exited(&self) -> bool { self.exited }
    /// draw the grid as it is now (the office was covered and output was not shown as it came)
    pub fn refresh(&mut self, cx: &mut Context<Self>) { self.dirty = true; cx.notify(); }
    /// real output events so far (the cursor moved / the screen scrolled; tmux status redraws do not count): the
    /// pane's screen glow on the counter follows it (lights.rs)
    pub fn activity_count(&self) -> u64 { self.acts }
    pub fn grid_size(&self) -> (u16, u16) { (self.cols as u16, self.rows as u16) }
    pub fn stats(&self) -> TermStats { TermStats { paint_us: self.paint_us.get(), ..self.stats } }
    pub fn font_size(&self) -> f32 { self.theme.font_size }

    /// Change the font size (logical px; GPUI applies the output scale itself). Cols/rows follow on the
    /// next paint (the pane fits its grid to whatever bounds the parent gives it).
    pub fn set_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        if (size - self.theme.font_size).abs() > 0.01 { self.theme.font_size = size; self.metrics_for = -1.; self.dirty = true; cx.notify(); }
    }

    /// Send raw bytes to the PTY (what the keyboard handler does).
    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) { if !self.closed && let Some(p) = &self.pty { let _ = p.send(Msg::Input(bytes.into())); } }

    /// Hang up the attach client. The tmux session keeps running.
    pub fn close(&mut self) {
        if !self.closed { self.closed = true; if let Some(p) = &self.pty { let _ = p.send(Msg::Shutdown); } }
    }

    fn focus_report(&self, on: bool) {
        if self.term.lock().mode().contains(TermMode::FOCUS_IN_OUT) { self.write(if on { &b"\x1b[I"[..] } else { &b"\x1b[O"[..] }); }
    }

    fn update_metrics(&mut self, window: &mut Window) {
        if self.metrics_for == self.theme.font_size { return; }
        let ts = window.text_system();
        let fid = ts.resolve_font(&self.font);
        let fs = px(self.theme.font_size);
        self.cell_w = ts.advance(fid, fs, 'm').map(|s| s.width).unwrap_or(px(self.theme.font_size * 0.6));
        self.cell_h = (ts.ascent(fid, fs) + ts.descent(fid, fs).abs()).ceil();   // gpui reports descent as negative
        self.metrics_for = self.theme.font_size;
        self.frame = Rc::new(Frame::default());
    }

    /// Fit the grid to `bounds`, then rebuild changed rows. Called from prepaint, i.e. only when GPUI
    /// actually lays the view out (never on frames where the cached view is replayed).
    fn prepare(&mut self, bounds: Bounds<Pixels>, window: &mut Window) -> Rc<Frame> {
        self.update_metrics(window);
        let pad = self.theme.padding;
        let cols = (((f32::from(bounds.size.width) - 2. * pad) / f32::from(self.cell_w)).floor() as usize).max(2);
        let rows = (((f32::from(bounds.size.height) - 2. * pad) / f32::from(self.cell_h)).floor() as usize).max(1);
        if (cols, rows) != (self.cols, self.rows) && !self.exited {
            self.cols = cols; self.rows = rows;
            self.term.lock().resize(Dims { cols, rows });
            if let Some(p) = &self.pty { let _ = p.send(Msg::Resize(WindowSize { num_lines: rows as u16, num_cols: cols as u16,
                cell_width: f32::from(self.cell_w) as u16, cell_height: f32::from(self.cell_h) as u16 })); }
            self.dirty = true;
        }
        if !self.dirty && self.frame.cell_w == self.cell_w { return self.frame.clone(); }
        let t0 = Instant::now();
        // never block a frame on the PTY thread: if it holds the lock, keep the old frame and retry next frame
        let Some(term) = self.term.try_lock_unfair() else { window.request_animation_frame(); return self.frame.clone(); };
        self.dirty = false;
        let frame = Rc::make_mut(&mut self.frame);
        frame.cell_w = self.cell_w; frame.cell_h = self.cell_h;
        let grid = term.grid();
        let (gcols, glines) = (grid.columns(), grid.screen_lines());
        frame.rows.resize_with(glines, RowCache::default);
        let colors = term.colors();
        let mut reshaped = 0;
        let mut text = String::with_capacity(gcols * 2);
        let mut runs: Vec<TextRun> = Vec::with_capacity(16);
        for (li, rc) in frame.rows.iter_mut().enumerate() {
            let row = &grid[Line(li as i32)];
            // content key: chars + resolved colours + style flags
            let mut h = std::collections::hash_map::DefaultHasher::new();
            gcols.hash(&mut h);
            for ci in 0..gcols {
                let c = &row[Column(ci)];
                c.c.hash(&mut h); c.flags.bits().hash(&mut h);
                color_key(c.fg).hash(&mut h); color_key(c.bg).hash(&mut h);
                if let Some(z) = c.zerowidth() { z.hash(&mut h); }
            }
            let key = h.finish();
            if key == rc.key && rc.valid { continue; }
            reshaped += 1;
            rc.key = key; rc.valid = true; rc.segs.clear(); rc.bgs.clear();
            let mut seg_col = 0usize;
            text.clear(); runs.clear();
            let flush = |text: &mut String, runs: &mut Vec<TextRun>, seg_col: usize, segs: &mut Vec<(usize, ShapedLine)>| {
                if !text.trim_end().is_empty() {
                    let line = window.text_system().shape_line(SharedString::from(text.clone()), px(self.theme.font_size), runs, Some(self.cell_w));
                    segs.push((seg_col, line));
                }
                text.clear(); runs.clear();
            };
            let mut ci = 0;
            while ci < gcols {
                let c = &row[Column(ci)];
                if c.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) { ci += 1; continue; }
                let (fg, bg) = cell_colors(c.fg, c.bg, c.flags, &self.theme, colors);
                if bg != self.theme.background {
                    let w = if c.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
                    match rc.bgs.last_mut() { Some(last) if last.0 + last.1 == ci && last.2 == bg => last.1 += w, _ => rc.bgs.push((ci, w, bg)) }
                }
                let ch = if c.c == '\0' || c.c == '\t' { ' ' } else { c.c };
                let start = text.len();
                text.push(ch);
                if let Some(z) = c.zerowidth() { for zc in z { text.push(*zc); } }
                let len = text.len() - start;
                let f = match (c.flags.contains(Flags::BOLD), c.flags.contains(Flags::ITALIC)) {
                    (false, false) => &self.font, (true, false) => &self.font_bold, (false, true) => &self.font_italic, (true, true) => &self.font_bold_italic };
                let ul = c.flags.intersects(Flags::ALL_UNDERLINES).then(|| UnderlineStyle { thickness: px(1.), color: Some(hsla(fg)), wavy: c.flags.contains(Flags::UNDERCURL) });
                let st = c.flags.contains(Flags::STRIKEOUT).then(|| StrikethroughStyle { thickness: px(1.), color: Some(hsla(fg)) });
                let color = hsla(fg);
                match runs.last_mut() {
                    Some(r) if r.color == color && r.font == *f && r.underline == ul && r.strikethrough == st => r.len += len,
                    _ => runs.push(TextRun { len, font: f.clone(), color, background_color: None, underline: ul, strikethrough: st }),
                }
                if c.flags.contains(Flags::WIDE_CHAR) {
                    // glyphs are forced to one cell width: restart a segment two cells on to keep the grid aligned
                    flush(&mut text, &mut runs, seg_col, &mut rc.segs);
                    seg_col = ci + 2; ci += 2;
                } else { ci += 1; }
            }
            flush(&mut text, &mut runs, seg_col, &mut rc.segs);
        }
        // cursor (block when focused, outline when not), with the char under it in the accent colour
        let cur = term.renderable_content().cursor;
        frame.cursor = None;
        if cur.shape != CursorShape::Hidden && !self.exited {
            let (cl, cc) = (cur.point.line.0, cur.point.column.0);
            if cl >= 0 && (cl as usize) < glines && cc < gcols {
                let cell = &grid[cur.point.line][cur.point.column];
                let wide = cell.flags.contains(Flags::WIDE_CHAR);
                let ch = if cell.c == '\0' { ' ' } else { cell.c };
                let f = if cell.flags.contains(Flags::BOLD) { &self.font_bold } else { &self.font };
                let glyph = (ch != ' ').then(|| window.text_system().shape_line(SharedString::from(ch.to_string()), px(self.theme.font_size),
                    &[TextRun { len: ch.len_utf8(), font: f.clone(), color: hsla(self.theme.cursor_accent), background_color: None, underline: None, strikethrough: None }],
                    Some(self.cell_w)));
                frame.cursor = Some(CursorPaint { col: cc, line: cl as usize, wide, shape: cur.shape, glyph });
            }
        }
        frame.focused = self.focus.is_focused(window);
        frame.exited = self.exited;
        drop(term);
        self.stats.prepare_us = t0.elapsed().as_micros() as u32;
        self.stats.reshaped_rows = reshaped;
        self.stats.prepares += 1;
        self.stats.cols = self.cols as u16; self.stats.rows = self.rows as u16;
        self.frame.clone()
    }

    /// PTY output arrived: tell the typist (crate::activity) if it really changed something. The tmux status line
    /// redraws and focus reports leave the cursor where it was, so they do not count; a cursor that moved along its
    /// line = that many characters, one that moved down (or a top row that changed = a scroll) = a newline.
    fn note_activity(&mut self) {
        let (line, col, top) = {
            let t = self.term.lock();
            let g = t.grid();
            let c = g.cursor.point;
            let mut h = std::collections::hash_map::DefaultHasher::new();
            let row = &g[Line(0)];
            for i in 0..g.columns().min(48) { row[Column(i)].c.hash(&mut h); }
            (c.line.0, c.column.0, h.finish())
        };
        let (l0, c0, t0) = self.act_sig;
        self.act_sig = (line, col, top);
        if l0 < 0 { return; }                                          // first frame of the pane: nothing typed yet
        let newline = line > l0 || (top != t0 && line == l0);
        let chars = if line == l0 && col > c0 { (col - c0) as u32 } else if (line, col) != (l0, c0) { 1 } else { 0 };
        if chars > 0 || newline { self.acts = self.acts.wrapping_add(1); crate::activity::pty(chars.max(1), newline); }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.exited { return; }
        let mode = *self.term.lock().mode();
        let bytes = key_bytes(&ev.keystroke, mode);
        if std::env::var_os("N4_TERM_KEYLOG").is_some() { eprintln!("n4 term key {:?} held={} -> {:?}", ev.keystroke, ev.is_held, bytes.as_deref().map(String::from_utf8_lossy)); }
        if let Some(bytes) = bytes { self.write(bytes); cx.stop_propagation(); }
    }

    fn cell_at(&self, pos: gpui::Point<Pixels>, bounds: Bounds<Pixels>) -> (usize, usize) {
        let x = f32::from(pos.x - bounds.origin.x) - self.theme.padding;
        let y = f32::from(pos.y - bounds.origin.y) - self.theme.padding;
        let col = ((x / f32::from(self.cell_w)).max(0.) as usize).min(self.cols.saturating_sub(1));
        let row = ((y / f32::from(self.cell_h)).max(0.) as usize).min(self.rows.saturating_sub(1));
        (col + 1, row + 1)
    }

    fn mouse_report(&self, button: u8, press: bool, cell: (usize, usize)) -> bool {
        let mode = *self.term.lock().mode();
        if !mode.intersects(TermMode::MOUSE_MODE) { return false; }
        if mode.contains(TermMode::SGR_MOUSE) {
            self.write(format!("\x1b[<{};{};{}{}", button, cell.0, cell.1, if press { 'M' } else { 'm' }).into_bytes());
        } else if cell.0 < 223 && cell.1 < 223 {
            let b = if press { button } else { 3 };
            self.write(vec![0x1b, b'[', b'M', 32 + b, 32 + cell.0 as u8, 32 + cell.1 as u8]);
        }
        true
    }

    fn on_scroll(&mut self, ev: &ScrollEvent, bounds: Bounds<Pixels>) {
        if self.exited { return; }
        let dy = f32::from(ev.delta.pixel_delta(self.cell_h).y);
        if std::env::var_os("N4_TERM_KEYLOG").is_some() { eprintln!("n4 term scroll {:?} mode {:?}", ev.delta, self.term.lock().mode()); }
        self.scroll_acc += dy;
        let lines = (self.scroll_acc / f32::from(self.cell_h)).trunc();
        if lines == 0. { return; }
        self.scroll_acc -= lines * f32::from(self.cell_h);
        let cell = self.cell_at(ev.position, bounds);
        self.scroll_lines(lines as i32, cell);
    }

    /// Scroll as the wheel would: `lines` > 0 = up, at 1-based cell (col, row). With tmux mouse mode
    /// on this is an SGR wheel report (tmux enters copy-mode / scrolls); on the alternate screen
    /// without mouse mode it is arrow keys; a bare shell gets nothing (no local scrollback).
    pub fn scroll_lines(&mut self, lines: i32, cell: (usize, usize)) {
        let up = lines > 0;
        for _ in 0..(lines.unsigned_abs() as usize).min(10) {
            if !self.mouse_report(if up { 64 } else { 65 }, true, cell) {
                if self.term.lock().mode().contains(TermMode::ALT_SCREEN) { self.write(if up { &b"\x1b[A"[..] } else { &b"\x1b[B"[..] }); }
            }
        }
    }
}

impl Drop for TermPane { fn drop(&mut self) { self.close(); } }
impl EventEmitter<TermEvent> for TermPane {}
impl Focusable for TermPane { fn focus_handle(&self, _: &App) -> FocusHandle { self.focus.clone() } }

impl Render for TermPane {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let bounds_cell: Rc<StdCell<Bounds<Pixels>>> = Rc::new(StdCell::new(Bounds::default()));
        let (b1, b2, b3) = (bounds_cell.clone(), bounds_cell.clone(), bounds_cell.clone());
        let theme = self.theme.clone();
        let paint_us = self.paint_us.clone();
        div().size_full().track_focus(&self.focus).bg(hsla(self.theme.background)).overflow_hidden()
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(MouseButton::Left, cx.listener(move |p, ev: &MouseDownEvent, window, cx| {
                window.focus(&p.focus, cx);
                p.mouse_report(0, true, p.cell_at(ev.position, b1.get()));
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(move |p, ev: &MouseUpEvent, _, _| { p.mouse_report(0, false, p.cell_at(ev.position, b2.get())); }))
            .on_scroll(cx.listener(move |p, ev: &ScrollEvent, _, _| p.on_scroll(ev, b3.get())))
            .child(canvas(
                move |bounds, window, cx| { bounds_cell.set(bounds); entity.update(cx, |p, _| p.prepare(bounds, window)) },
                move |bounds, frame: Rc<Frame>, window, cx| {
                    let t0 = Instant::now();
                    frame.paint(bounds, &theme, window, cx);
                    paint_us.set(t0.elapsed().as_micros() as u32);
                },
            ).size_full())
    }
}

// ---------------------------------------------------------------------------------------------
// cached frame

#[derive(Clone, Default)]
struct RowCache {
    key: u64,
    valid: bool,
    /// (start column, shaped run of text starting there)
    segs: Vec<(usize, ShapedLine)>,
    /// (start column, width in cells, colour) for non-default backgrounds
    bgs: Vec<(usize, usize, u32)>,
}

#[derive(Clone)]
struct CursorPaint { col: usize, line: usize, wide: bool, shape: CursorShape, glyph: Option<ShapedLine> }

#[derive(Clone, Default)]
struct Frame {
    rows: Vec<RowCache>,
    cell_w: Pixels,
    cell_h: Pixels,
    cursor: Option<CursorPaint>,
    focused: bool,
    exited: bool,
}

impl Frame {
    fn paint(&self, bounds: Bounds<Pixels>, theme: &TermTheme, window: &mut Window, cx: &mut App) {
        let pad = px(theme.padding);
        let o = point(bounds.origin.x + pad, bounds.origin.y + pad);
        let (cw, ch) = (self.cell_w, self.cell_h);
        window.paint_quad(fill(bounds, hsla(theme.background)));
        for (li, r) in self.rows.iter().enumerate() {
            let y = o.y + ch * li as f32;
            for &(c0, n, col) in &r.bgs {
                window.paint_quad(fill(Bounds { origin: point(o.x + cw * c0 as f32, y), size: size(cw * n as f32, ch) }, hsla(col)));
            }
        }
        if let Some(c) = &self.cursor {
            let b = Bounds { origin: point(o.x + cw * c.col as f32, o.y + ch * c.line as f32), size: size(cw * if c.wide { 2. } else { 1. }, ch) };
            let col = hsla(theme.cursor);
            match (self.focused, c.shape) {
                (true, CursorShape::Beam) => window.paint_quad(fill(Bounds { origin: b.origin, size: size(px(2.), ch) }, col)),
                (true, CursorShape::Underline) => window.paint_quad(fill(Bounds { origin: point(b.origin.x, b.origin.y + ch - px(2.)), size: size(b.size.width, px(2.)) }, col)),
                (true, _) => window.paint_quad(fill(b, col)),
                (false, _) => window.paint_quad(gpui::outline(b, col, gpui::BorderStyle::Solid)),
            }
        }
        for (li, r) in self.rows.iter().enumerate() {
            let y = o.y + ch * li as f32;
            for (c0, line) in &r.segs { let _ = line.paint(point(o.x + cw * *c0 as f32, y), ch, TextAlign::Left, None, window, cx); }
        }
        if let Some(c) = &self.cursor
            && self.focused && matches!(c.shape, CursorShape::Block)
            && let Some(g) = &c.glyph
        {
            let _ = g.paint(point(o.x + cw * c.col as f32, o.y + ch * c.line as f32), ch, TextAlign::Left, None, window, cx);
        }
        if self.exited {
            window.paint_quad(fill(bounds, gpui::rgba(0x0b151099)));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// glue

#[derive(Clone)]
struct Listener(futures::channel::mpsc::UnboundedSender<TermEv>);
impl EventListener for Listener { fn send_event(&self, e: TermEv) { let _ = self.0.unbounded_send(e); } }

struct Dims { cols: usize, rows: usize }
impl Dimensions for Dims {
    fn total_lines(&self) -> usize { self.rows }
    fn screen_lines(&self) -> usize { self.rows }
    fn columns(&self) -> usize { self.cols }
}

fn color_key(c: Color) -> u32 {
    match c { Color::Named(n) => 0x1000_0000 | n as u32, Color::Spec(r) => ((r.r as u32) << 16) | ((r.g as u32) << 8) | r.b as u32, Color::Indexed(i) => 0x2000_0000 | i as u32 }
}

fn rgb_u32(r: Rgb) -> u32 { ((r.r as u32) << 16) | ((r.g as u32) << 8) | r.b as u32 }

/// colour by alacritty index (0..15 ansi, 16..255 xterm, 256 fg, 257 bg, 258 cursor, ...), honouring OSC overrides
fn color_index(i: usize, theme: &TermTheme, colors: &Colors) -> u32 {
    if i < 269 && let Some(c) = colors[i] { return rgb_u32(c); }
    match i {
        0..=15 => theme.ansi[i],
        16..=255 => xterm256(i as u8),
        256 => theme.foreground,
        257 => theme.background,
        258 => theme.cursor,
        259..=266 => dim(theme.ansi[i - 259]),
        267 => theme.ansi[15],
        268 => dim(theme.foreground),
        _ => theme.foreground,
    }
}

fn resolve(c: Color, theme: &TermTheme, colors: &Colors) -> u32 {
    match c {
        Color::Spec(r) => rgb_u32(r),
        Color::Indexed(i) => color_index(i as usize, theme, colors),
        Color::Named(n) => color_index(n as usize, theme, colors),
    }
}

/// (fg, bg) as 0xRRGGBB after bold-is-bright (xterm.js default), dim, inverse and hidden
fn cell_colors(fg: Color, bg: Color, flags: Flags, theme: &TermTheme, colors: &Colors) -> (u32, u32) {
    let fg = match fg {
        Color::Named(n) if flags.contains(Flags::BOLD) && (n as usize) < 8 => Color::Indexed(n as u8 + 8),
        Color::Indexed(i) if flags.contains(Flags::BOLD) && i < 8 => Color::Indexed(i + 8),
        other => other,
    };
    let mut f = resolve(fg, theme, colors);
    let mut b = resolve(bg, theme, colors);
    if flags.contains(Flags::DIM) { f = dim(f); }
    if flags.contains(Flags::INVERSE) { std::mem::swap(&mut f, &mut b); }
    if flags.contains(Flags::HIDDEN) { f = b; }
    (f, b)
}

/// Keystroke -> bytes for the PTY (xterm sequences; mirrors zed's terminal mappings).
fn key_bytes(ks: &gpui::Keystroke, mode: TermMode) -> Option<Cow<'static, [u8]>> {
    let m = ks.modifiers;
    if m.platform { return None; }                       // super-* stays with the compositor
    let app = mode.contains(TermMode::APP_CURSOR);
    let modcode = 1 + (m.shift as u8) + 2 * (m.alt as u8) + 4 * (m.control as u8);
    let k = ks.key.as_str();
    let b = |s: &'static str| Some(Cow::Borrowed(s.as_bytes()));
    let csi = |fin: char| -> Option<Cow<'static, [u8]>> {
        if modcode > 1 { Some(Cow::Owned(format!("\x1b[1;{modcode}{fin}").into_bytes())) }
        else if app { Some(Cow::Owned(format!("\x1bO{fin}").into_bytes())) }
        else { Some(Cow::Owned(format!("\x1b[{fin}").into_bytes())) }
    };
    let tilde = |n: u8| -> Option<Cow<'static, [u8]>> {
        if modcode > 1 { Some(Cow::Owned(format!("\x1b[{n};{modcode}~").into_bytes())) } else { Some(Cow::Owned(format!("\x1b[{n}~").into_bytes())) }
    };
    match k {
        "enter" => return if m.alt { b("\x1b\r") } else { b("\r") },
        "tab" => return if m.shift { b("\x1b[Z") } else { b("\t") },
        "escape" => return b("\x1b"),
        "backspace" => return if m.control { b("\x08") } else if m.alt { b("\x1b\x7f") } else { b("\x7f") },
        "up" => return csi('A'), "down" => return csi('B'), "right" => return csi('C'), "left" => return csi('D'),
        "home" => return csi('H'), "end" => return csi('F'),
        "insert" => return tilde(2), "delete" => return tilde(3), "pageup" => return tilde(5), "pagedown" => return tilde(6),
        "f1" => return csi('P'), "f2" => return csi('Q'), "f3" => return csi('R'), "f4" => return csi('S'),
        "f5" => return tilde(15), "f6" => return tilde(17), "f7" => return tilde(18), "f8" => return tilde(19),
        "f9" => return tilde(20), "f10" => return tilde(21), "f11" => return tilde(23), "f12" => return tilde(24),
        "space" if m.control => return b("\x00"),
        _ => {}
    }
    if m.control {
        // caret notation: ctrl-a..z, ctrl-[ \ ] ^ _ @ ?
        let c = k.chars().next().filter(|_| k.chars().count() == 1)?;
        let byte = match c.to_ascii_lowercase() {
            c @ 'a'..='z' => c as u8 - b'a' + 1,
            '@' | '2' => 0, '[' | '3' => 0x1b, '\\' | '4' => 0x1c, ']' | '5' => 0x1d, '^' | '6' => 0x1e, '_' | '-' | '7' => 0x1f, '?' | '8' => 0x7f,
            _ => return None,
        };
        return Some(Cow::Owned(if m.alt { vec![0x1b, byte] } else { vec![byte] }));
    }
    let text: String = match (&ks.key_char, k) { (Some(s), _) => s.clone(), (None, "space") => " ".into(), (None, s) if s.chars().count() == 1 => s.into(), _ => return None };
    if m.alt { let mut v = vec![0x1b]; v.extend_from_slice(text.as_bytes()); return Some(Cow::Owned(v)); }
    Some(Cow::Owned(text.into_bytes()))
}
