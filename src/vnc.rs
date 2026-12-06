//! vnc.rs: a small RFB (VNC) client and the GPUI pane that shows it.
//!
//! One background thread per pane speaks RFB 3.3/3.7/3.8 (security type None only) to a local server
//! (x11vnc -clip per browser cell, Xvnc for the X display), keeps a BGRA framebuffer, and after each
//! FramebufferUpdate publishes it as a fresh `Arc<RenderImage>`. The GPUI side only swaps that Arc in
//! and paints it (scaled to fit, aspect kept); the copy and the RenderImage are built on the thread, so
//! the paint path does no work when nothing changed. Encodings: ZRLE (optional), CopyRect, Raw, plus the
//! DesktopSize pseudo-encoding. Incremental update requests are paced to `max_fps`; when the screen is
//! still, x11vnc/Xvnc hold the request and nothing moves on the wire or on the CPU.
//! A dropped connection (x11vnc restarts on the same port when the window is re-clipped) reconnects
//! with backoff; the last picture stays up meanwhile.
//! Input: pointer (move / buttons / wheel as buttons 4-7) and keys as X keysyms, never in view-only mode;
//! keys only reach the pane while it holds GPUI focus (a click on the pane focuses it).
#![allow(dead_code)]

use gpui::{
    App, Bounds, Context, Corners, FocusHandle, Focusable, IntoElement, KeyDownEvent, Modifiers, ModifiersChangedEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, RenderImage, ScrollDelta, ScrollEvent,
    SharedString, Task, Window, canvas, div, point, prelude::*, px, rgba, size,
};
use std::{
    cell::Cell,
    io::{self, BufReader, Read, Write},
    net::{Shutdown, TcpStream, ToSocketAddrs},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

// ---------------------------------------------------------------------------------------------------
// public types

/// Connection options for a pane.
#[derive(Clone, Debug)]
pub struct VncOptions {
    /// Never send pointer or key events (the owner's X display, any pane that is only for looking).
    pub view_only: bool,
    /// Upper bound on framebuffer update requests per second (default 30).
    pub max_fps: f32,
    /// Offer ZRLE first. Off by default: over loopback Raw costs both ends less CPU than zlib.
    pub zrle: bool,
    /// Send pointer motion and wheel while merely hovered (true), or only while the pane is focused (false,
    /// default). Clicks are always sent (the first click focuses the pane and also goes through).
    pub hover_input: bool,
}

impl Default for VncOptions {
    fn default() -> Self { Self { view_only: false, max_fps: 30., zrle: false, hover_input: false } }
}

/// What the client thread is doing right now.
#[derive(Clone, Debug, PartialEq)]
pub enum VncState {
    Connecting,
    Connected { name: String, width: u16, height: u16 },
    /// Last error; the thread retries with backoff.
    Disconnected(String),
}

// ---------------------------------------------------------------------------------------------------
// the shared state between the client thread and the pane

struct Shared {
    addr: String,
    opts: VncOptions,
    /// newest picture not yet taken by the pane
    frame: Mutex<Option<Arc<RenderImage>>>,
    state: Mutex<VncState>,
    /// write half of the live connection (pointer/key events from the UI thread, update requests from the client)
    writer: Mutex<Option<TcpStream>>,
    /// the socket itself, from connect on, so Drop can unblock a read even mid-handshake
    sock: Mutex<Option<TcpStream>>,
    stop: AtomicBool,
    /// statistics: updates received, bytes read
    updates: std::sync::atomic::AtomicU64,
}

impl Shared {
    fn send(&self, msg: &[u8]) -> bool {
        let mut w = self.writer.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match w.as_mut() { Some(s) => s.write_all(msg).is_ok(), None => false }
    }
    fn set_state(&self, s: VncState) { *self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = s; }
}

/// Thin handle on the client thread. Dropping it stops the thread.
pub struct VncClient {
    shared: Arc<Shared>,
}

impl VncClient {
    /// Start the client thread. `wake` is called (from that thread) whenever a new frame or state is ready.
    pub fn spawn(addr: &str, opts: VncOptions, wake: impl Fn() + Send + 'static) -> Self {
        let shared = Arc::new(Shared {
            addr: addr.to_string(), opts, frame: Mutex::new(None), state: Mutex::new(VncState::Connecting),
            writer: Mutex::new(None), sock: Mutex::new(None), stop: AtomicBool::new(false), updates: Default::default(),
        });
        let sh = shared.clone();
        if let Err(e) = thread::Builder::new().name(format!("vnc {addr}")).spawn(move || run(sh, wake)) {
            // embedded in the desktop shell: no thread = this pane shows the error, the process goes on
            shared.set_state(VncState::Disconnected(format!("no client thread: {e}")));
        }
        Self { shared }
    }
    pub fn addr(&self) -> &str { &self.shared.addr }
    pub fn state(&self) -> VncState { self.shared.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() }
    /// Take the newest frame, if one arrived since the last call.
    pub fn take_frame(&self) -> Option<Arc<RenderImage>> { self.shared.frame.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() }
    /// FramebufferUpdates received so far.
    pub fn updates(&self) -> u64 { self.shared.updates.load(Ordering::Relaxed) }
    pub fn view_only(&self) -> bool { self.shared.opts.view_only }
    /// PointerEvent: `mask` bit 0 = left, 1 = middle, 2 = right, 3/4 = wheel up/down, 5/6 = wheel left/right.
    pub fn pointer(&self, x: u16, y: u16, mask: u8) {
        if self.shared.opts.view_only { return; }
        let [xh, xl] = x.to_be_bytes(); let [yh, yl] = y.to_be_bytes();
        self.shared.send(&[5, mask, xh, xl, yh, yl]);
    }
    /// KeyEvent with an X keysym.
    pub fn key(&self, keysym: u32, down: bool) {
        if self.shared.opts.view_only { return; }
        let k = keysym.to_be_bytes();
        self.shared.send(&[4, down as u8, 0, 0, k[0], k[1], k[2], k[3]]);
    }
}

impl Drop for VncClient {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.writer.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        if let Some(s) = self.shared.sock.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() { let _ = s.shutdown(Shutdown::Both); }
    }
}

// ---------------------------------------------------------------------------------------------------
// the client thread

fn run(sh: Arc<Shared>, wake: impl Fn()) {
    let mut backoff = Duration::from_millis(250);
    while !sh.stop.load(Ordering::SeqCst) {
        sh.set_state(VncState::Connecting);
        wake();
        let started = Instant::now();
        let err = match session(&sh, &wake) { Ok(()) => "closed".to_string(), Err(e) => e.to_string() };
        *sh.writer.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        *sh.sock.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        if sh.stop.load(Ordering::SeqCst) { break; }
        sh.set_state(VncState::Disconnected(err));
        wake();
        if started.elapsed() > Duration::from_secs(5) { backoff = Duration::from_millis(250); }
        let until = Instant::now() + backoff;
        while Instant::now() < until && !sh.stop.load(Ordering::SeqCst) { thread::sleep(Duration::from_millis(50)); }
        backoff = (backoff * 2).min(Duration::from_secs(4));
    }
}

fn bad(msg: impl Into<String>) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, msg.into()) }

struct Rd<R: Read>(R);
impl<R: Read> Rd<R> {
    fn u8(&mut self) -> io::Result<u8> { let mut b = [0; 1]; self.0.read_exact(&mut b)?; Ok(b[0]) }
    fn u16(&mut self) -> io::Result<u16> { let mut b = [0; 2]; self.0.read_exact(&mut b)?; Ok(u16::from_be_bytes(b)) }
    fn u32(&mut self) -> io::Result<u32> { let mut b = [0; 4]; self.0.read_exact(&mut b)?; Ok(u32::from_be_bytes(b)) }
    fn bytes(&mut self, n: usize) -> io::Result<Vec<u8>> { let mut v = vec![0; n]; self.0.read_exact(&mut v)?; Ok(v) }
    fn skip(&mut self, mut n: usize) -> io::Result<()> {
        let mut b = [0u8; 4096];
        while n > 0 { let k = n.min(b.len()); self.0.read_exact(&mut b[..k])?; n -= k; }
        Ok(())
    }
    fn reason(&mut self) -> io::Error {
        match self.u32().and_then(|n| self.bytes(n.min(4096) as usize)) {
            Ok(b) => bad(format!("server refused: {}", String::from_utf8_lossy(&b))),
            Err(e) => e,
        }
    }
}

const ENC_RAW: i32 = 0;
const ENC_COPYRECT: i32 = 1;
const ENC_ZRLE: i32 = 16;
const ENC_DESKTOPSIZE: i32 = -223;

fn session(sh: &Shared, wake: &dyn Fn()) -> io::Result<()> {
    let sa = sh.addr.to_socket_addrs()?.next().ok_or_else(|| bad("no address"))?;
    let stream = TcpStream::connect_timeout(&sa, Duration::from_secs(2))?;
    stream.set_nodelay(true)?;
    *sh.sock.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(stream.try_clone()?);
    if sh.stop.load(Ordering::SeqCst) { return Ok(()); }
    let mut w = stream.try_clone()?;
    let mut r = Rd(BufReader::with_capacity(1 << 18, stream));

    // ProtocolVersion
    let v = r.bytes(12)?;
    if &v[..4] != b"RFB " { return Err(bad("not an RFB server")); }
    let minor: u32 = String::from_utf8_lossy(&v[8..11]).parse().unwrap_or(3);
    let minor = if minor >= 8 { 8 } else if minor == 7 { 7 } else { 3 };
    w.write_all(format!("RFB 003.00{minor}\n").as_bytes())?;
    // Security: None only
    if minor == 3 {
        match r.u32()? { 1 => {}, 0 => return Err(r.reason()), t => return Err(bad(format!("security type {t} (only None supported)"))) }
    } else {
        let n = r.u8()?;
        if n == 0 { return Err(r.reason()); }
        let types = r.bytes(n as usize)?;
        if !types.contains(&1) { return Err(bad(format!("server wants auth {types:?}; only None supported"))); }
        w.write_all(&[1])?;
        if minor == 8 && r.u32()? != 0 { return Err(r.reason()); }
    }
    // ClientInit: shared = 1 (never kick other viewers)
    w.write_all(&[1])?;
    // ServerInit
    let (mut fw, mut fh) = (r.u16()? as usize, r.u16()? as usize);
    r.skip(16)?;
    let nlen = r.u32()?.min(1 << 16) as usize;
    let name = String::from_utf8_lossy(&r.bytes(nlen)?).into_owned();

    // SetPixelFormat: 32 bpp, depth 24, little endian, true colour, r<<16 g<<8 b → bytes B,G,R,X in memory
    w.write_all(&[0, 0, 0, 0, 32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 16, 8, 0, 0, 0, 0])?;
    // SetEncodings
    let mut encs = vec![];
    if sh.opts.zrle { encs.push(ENC_ZRLE); }
    encs.extend([ENC_COPYRECT, ENC_RAW, ENC_DESKTOPSIZE]);
    let mut msg = vec![2, 0];
    msg.extend((encs.len() as u16).to_be_bytes());
    for e in encs { msg.extend(e.to_be_bytes()); }
    w.write_all(&msg)?;

    let request = |w: &mut TcpStream, incremental: bool, fw: usize, fh: usize| -> io::Result<()> {
        let mut m = vec![3, incremental as u8, 0, 0, 0, 0];
        m.extend((fw as u16).to_be_bytes()); m.extend((fh as u16).to_be_bytes());
        w.write_all(&m)
    };
    request(&mut w, false, fw, fh)?;
    *sh.writer.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(w.try_clone()?);
    sh.set_state(VncState::Connected { name: name.clone(), width: fw as u16, height: fh as u16 });
    wake();

    let mut fb = vec![0u8; fw * fh * 4];
    for px in fb.chunks_exact_mut(4) { px[3] = 255; }
    let mut zrle = Zrle::new();
    let interval = Duration::from_secs_f32(1. / sh.opts.max_fps.clamp(1., 240.));
    let mut last_req = Instant::now();

    loop {
        if sh.stop.load(Ordering::SeqCst) { return Ok(()); }
        match r.u8()? {
            0 => {
                r.u8()?;
                let n = r.u16()?;
                let mut resized = false;
                for _ in 0..n {
                    let (x, y, rw, rh) = (r.u16()? as usize, r.u16()? as usize, r.u16()? as usize, r.u16()? as usize);
                    let enc = r.u32()? as i32;
                    if enc == ENC_DESKTOPSIZE {
                        fw = rw; fh = rh;
                        fb = vec![0u8; fw * fh * 4];
                        for px in fb.chunks_exact_mut(4) { px[3] = 255; }
                        resized = true;
                        sh.set_state(VncState::Connected { name: name.clone(), width: fw as u16, height: fh as u16 });
                        continue;
                    }
                    if x + rw > fw || y + rh > fh { return Err(bad(format!("rect {x},{y} {rw}x{rh} outside {fw}x{fh}"))); }
                    match enc {
                        ENC_RAW => {
                            for row in y..y + rh {
                                let o = (row * fw + x) * 4;
                                let line = &mut fb[o..o + rw * 4];
                                r.0.read_exact(line)?;
                                for px in line.chunks_exact_mut(4) { px[3] = 255; }
                            }
                        }
                        ENC_COPYRECT => {
                            let (sx, sy) = (r.u16()? as usize, r.u16()? as usize);
                            if sx + rw > fw || sy + rh > fh { return Err(bad("copyrect source outside framebuffer")); }
                            let mut tmp = Vec::with_capacity(rw * rh * 4);
                            for row in sy..sy + rh { let o = (row * fw + sx) * 4; tmp.extend_from_slice(&fb[o..o + rw * 4]); }
                            for (i, row) in (y..y + rh).enumerate() {
                                let o = (row * fw + x) * 4;
                                fb[o..o + rw * 4].copy_from_slice(&tmp[i * rw * 4..(i + 1) * rw * 4]);
                            }
                        }
                        ENC_ZRLE => {
                            let len = r.u32()? as usize;
                            if len > 64 << 20 { return Err(bad("zrle rect too large")); }
                            let data = r.bytes(len)?;
                            zrle.rect(&data, &mut fb, fw, x, y, rw, rh)?;
                        }
                        e => return Err(bad(format!("unsupported encoding {e}"))),
                    }
                }
                sh.updates.fetch_add(1, Ordering::Relaxed);
                publish(sh, &fb, fw, fh);
                wake();
                // pace the next request
                let due = last_req + interval;
                let now = Instant::now();
                if due > now { thread::sleep(due - now); }
                if sh.stop.load(Ordering::SeqCst) { return Ok(()); }
                last_req = Instant::now();
                request(&mut w, !resized, fw, fh)?;
            }
            1 => { r.u8()?; r.u16()?; let n = r.u16()? as usize; r.skip(n * 6)?; }
            2 => {}
            3 => { r.skip(3)?; let n = r.u32()? as usize; r.skip(n)?; }
            t => return Err(bad(format!("unknown server message {t}"))),
        }
    }
}

fn publish(sh: &Shared, fb: &[u8], fw: usize, fh: usize) {
    if fw == 0 || fh == 0 { return; }
    let Some(buf) = image::RgbaImage::from_raw(fw as u32, fh as u32, fb.to_vec()) else { return };
    let img = Arc::new(RenderImage::new(vec![image::Frame::new(buf)]));
    *sh.frame.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(img);
}

// ---------------------------------------------------------------------------------------------------
// ZRLE (RFC 6143 §7.7.6): one zlib stream per connection, 64x64 tiles, CPIXEL = 3 bytes (B,G,R here)

struct Zrle { z: flate2::Decompress, out: Vec<u8> }

impl Zrle {
    fn new() -> Self { Self { z: flate2::Decompress::new(true), out: Vec::new() } }

    fn inflate(&mut self, data: &[u8]) -> io::Result<()> {
        self.out.clear();
        let mut pos = 0;
        loop {
            if self.out.capacity() - self.out.len() < 1 << 16 { self.out.reserve(1 << 18); }
            let (i0, o0) = (self.z.total_in(), self.z.total_out());
            self.z.decompress_vec(&data[pos..], &mut self.out, flate2::FlushDecompress::Sync).map_err(|e| bad(format!("zlib: {e}")))?;
            let (di, dout) = ((self.z.total_in() - i0) as usize, (self.z.total_out() - o0) as usize);
            pos += di;
            let full = self.out.len() == self.out.capacity();
            if pos >= data.len() && !full { return Ok(()); }
            if di == 0 && dout == 0 { return if pos >= data.len() { Ok(()) } else { Err(bad("zlib stalled")) }; }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rect(&mut self, data: &[u8], fb: &mut [u8], fw: usize, rx: usize, ry: usize, rw: usize, rh: usize) -> io::Result<()> {
        self.inflate(data)?;
        let d = &self.out;
        let mut p = 0usize;
        let eof = || bad("zrle: truncated tile data");
        let mut ty = ry;
        while ty < ry + rh {
            let th = (ry + rh - ty).min(64);
            let mut tx = rx;
            while tx < rx + rw {
                let tw = (rx + rw - tx).min(64);
                let sub = *d.get(p).ok_or_else(eof)?; p += 1;
                let put = |fb: &mut [u8], i: usize, c: [u8; 3]| {
                    let (xx, yy) = (tx + i % tw, ty + i / tw);
                    let o = (yy * fw + xx) * 4;
                    fb[o] = c[0]; fb[o + 1] = c[1]; fb[o + 2] = c[2]; fb[o + 3] = 255;
                };
                let cpix = |p: &mut usize| -> io::Result<[u8; 3]> {
                    let s = d.get(*p..*p + 3).ok_or_else(eof)?; *p += 3; Ok([s[0], s[1], s[2]])
                };
                let n = tw * th;
                match sub {
                    0 => { for i in 0..n { let c = cpix(&mut p)?; put(fb, i, c); } }
                    1 => { let c = cpix(&mut p)?; for i in 0..n { put(fb, i, c); } }
                    2..=16 => {
                        let ps = sub as usize;
                        let mut pal = [[0u8; 3]; 16];
                        for e in pal.iter_mut().take(ps) { *e = cpix(&mut p)?; }
                        let bits = if ps == 2 { 1 } else if ps <= 4 { 2 } else { 4 };
                        let row_bytes = (tw * bits + 7) / 8;
                        for yy in 0..th {
                            let row = d.get(p..p + row_bytes).ok_or_else(eof)?;
                            for xx in 0..tw {
                                let bit = xx * bits;
                                let idx = (row[bit / 8] >> (8 - bits - bit % 8)) & ((1 << bits) - 1) as u8;
                                put(fb, yy * tw + xx, pal[idx as usize % ps]);
                            }
                            p += row_bytes;
                        }
                    }
                    128 => {
                        let mut i = 0;
                        while i < n {
                            let c = cpix(&mut p)?;
                            let mut run = 1usize;
                            loop { let b = *d.get(p).ok_or_else(eof)?; p += 1; run += b as usize; if b != 255 { break; } }
                            if i + run > n { return Err(bad("zrle: run past tile")); }
                            for k in i..i + run { put(fb, k, c); }
                            i += run;
                        }
                    }
                    130..=255 => {
                        let ps = sub as usize - 128;
                        let mut pal = [[0u8; 3]; 128];
                        for e in pal.iter_mut().take(ps) { *e = cpix(&mut p)?; }
                        let mut i = 0;
                        while i < n {
                            let b = *d.get(p).ok_or_else(eof)?; p += 1;
                            let c = pal[(b & 0x7f) as usize % ps];
                            let mut run = 1usize;
                            if b & 0x80 != 0 {
                                loop { let b = *d.get(p).ok_or_else(eof)?; p += 1; run += b as usize; if b != 255 { break; } }
                            }
                            if i + run > n { return Err(bad("zrle: run past tile")); }
                            for k in i..i + run { put(fb, k, c); }
                            i += run;
                        }
                    }
                    s => return Err(bad(format!("zrle: bad subencoding {s}"))),
                }
                tx += tw;
            }
            ty += th;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------------
// keysyms

/// X keysym for a GPUI key name / character. `None` for keys we do not forward.
pub fn keysym_for(key: &str) -> Option<u32> {
    Some(match key {
        "enter" => 0xff0d, "backspace" => 0xff08, "tab" => 0xff09, "escape" => 0xff1b, "delete" => 0xffff,
        "home" => 0xff50, "left" => 0xff51, "up" => 0xff52, "right" => 0xff53, "down" => 0xff54,
        "pageup" => 0xff55, "pagedown" => 0xff56, "end" => 0xff57, "insert" => 0xff63, "space" => 0x20,
        "menu" => 0xff67,
        k if k.len() > 1 && k.starts_with('f') && k[1..].parse::<u32>().is_ok_and(|n| (1..=24).contains(&n)) => {
            0xffbe + k[1..].parse::<u32>().unwrap() - 1
        }
        k => {
            let mut it = k.chars();
            let ch = it.next()?;
            if it.next().is_some() { return None; }
            char_keysym(ch)
        }
    })
}

/// Latin-1 characters map to themselves; everything else to the Unicode keysym range.
pub fn char_keysym(ch: char) -> u32 {
    let cp = ch as u32;
    if (0x20..=0x7e).contains(&cp) || (0xa0..=0xff).contains(&cp) { cp } else { 0x0100_0000 + cp }
}

const MOD_KEYSYMS: [u32; 4] = [0xffe1 /* Shift_L */, 0xffe3 /* Control_L */, 0xffe9 /* Alt_L */, 0xffeb /* Super_L */];
fn mod_bits(m: &Modifiers) -> [bool; 4] { [m.shift, m.control, m.alt, m.platform] }

// ---------------------------------------------------------------------------------------------------
// the GPUI pane

/// Where the picture was last painted (window coords) and the framebuffer size it shows.
#[derive(Clone, Copy, Default)]
struct Geom { rect: Bounds<Pixels>, fb: (u32, u32) }

pub struct VncPane {
    client: VncClient,
    image: Option<Arc<RenderImage>>,
    stale: Vec<Arc<RenderImage>>,
    painted: bool,                      // `image` has been drawn (it is in the sprite atlas and must be dropped from it)
    focus: FocusHandle,
    geom: Rc<Cell<Geom>>,
    buttons: u8,
    mods: [bool; 4],
    scroll: Point<f32>,
    state: VncState,
    _pump: Task<()>,
}

impl VncPane {
    /// Interactive pane on `addr` ("127.0.0.1:5901"), default options.
    pub fn new(addr: &str, cx: &mut Context<Self>) -> Self { Self::with_options(addr, VncOptions::default(), cx) }

    /// View-only pane (no input ever sent).
    pub fn view_only(addr: &str, cx: &mut Context<Self>) -> Self {
        Self::with_options(addr, VncOptions { view_only: true, ..Default::default() }, cx)
    }

    pub fn with_options(addr: &str, opts: VncOptions, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = async_channel::bounded::<()>(1);
        let client = VncClient::spawn(addr, opts, move || { let _ = tx.try_send(()); });
        let pump = cx.spawn(async move |this, cx| {
            while rx.recv().await.is_ok() {
                // covered office: the newest frame waits in the client (no upload, no redraw) until refresh()
                if this.update(cx, |p, cx| { if !crate::quiet() { p.refresh(cx); } }).is_err() { break; }
            }
        });
        Self { client, image: None, stale: Vec::new(), painted: false, focus: cx.focus_handle(), geom: Rc::new(Cell::new(Geom::default())),
               buttons: 0, mods: [false; 4], scroll: point(0., 0.), state: VncState::Connecting, _pump: pump }
    }

    /// show the newest frame and connection state the client has
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(img) = self.client.take_frame() {
            // a frame that was never drawn is not in the atlas: just let it go. Only drawn ones wait for render() to
            // drop them, at most one per render - with the screen off (no frame callbacks, render never runs) the
            // newest frame is all that is kept (monster 2026-12-03: ~290 MB/min while its panel was asleep)
            if let Some(old) = self.image.replace(img) && std::mem::take(&mut self.painted) { self.stale.push(old); }
        }
        self.state = self.client.state();
        cx.notify();
    }

    pub fn addr(&self) -> &str { self.client.addr() }
    pub fn state(&self) -> &VncState { &self.state }
    /// Framebuffer size of the picture on screen, if any.
    pub fn fb_size(&self) -> Option<(u32, u32)> {
        self.image.as_ref().map(|i| { let s = i.size(0); (s.width.0 as u32, s.height.0 as u32) })
    }
    pub fn updates(&self) -> u64 { self.client.updates() }
    /// the last framebuffer image (the X flip draws it in perspective strips)
    pub fn frame(&self) -> Option<Arc<RenderImage>> { self.image.clone() }
    pub fn client(&self) -> &VncClient { &self.client }

    fn to_fb(&self, pos: Point<Pixels>) -> Option<(u16, u16)> {
        let g = self.geom.get();
        if g.fb.0 == 0 || f32::from(g.rect.size.width) <= 0. { return None; }
        let fx = (f32::from(pos.x - g.rect.origin.x) / f32::from(g.rect.size.width) * g.fb.0 as f32).clamp(0., g.fb.0 as f32 - 1.);
        let fy = (f32::from(pos.y - g.rect.origin.y) / f32::from(g.rect.size.height) * g.fb.1 as f32).clamp(0., g.fb.1 as f32 - 1.);
        Some((fx as u16, fy as u16))
    }
    fn button_bit(b: MouseButton) -> u8 {
        match b { MouseButton::Left => 1, MouseButton::Middle => 2, MouseButton::Right => 4, _ => 0 }
    }
    fn pointer_ok(&self, window: &Window) -> bool {
        !self.client.view_only() && (self.client.shared.opts.hover_input || self.focus.is_focused(window))
    }
    fn sync_mods(&mut self, want: [bool; 4]) {
        for i in 0..4 {
            if want[i] != self.mods[i] { self.client.key(MOD_KEYSYMS[i], want[i]); self.mods[i] = want[i]; }
        }
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The click that focuses a pane also grows it (main.rs), which moves the geometry under the
        // pointer: forwarding this press would land its release elsewhere = a drag in the remote app.
        // So the focusing click only focuses/grows; clicks on the focused (grown) pane go through.
        let was_focused = self.focus.is_focused(window);
        window.focus(&self.focus, cx);
        if self.client.view_only() || !was_focused { return; }
        let Some((x, y)) = self.to_fb(ev.position) else { return };
        self.buttons |= Self::button_bit(ev.button);
        self.client.pointer(x, y, self.buttons);
    }
    fn mouse_up(&mut self, ev: &MouseUpEvent, _w: &mut Window, _cx: &mut Context<Self>) {
        let bit = Self::button_bit(ev.button);
        if self.buttons & bit == 0 { return; }
        self.buttons &= !bit;
        if let Some((x, y)) = self.to_fb(ev.position) { self.client.pointer(x, y, self.buttons); }
    }
    fn mouse_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, _cx: &mut Context<Self>) {
        if !self.pointer_ok(window) && self.buttons == 0 { return; }
        if let Some((x, y)) = self.to_fb(ev.position) { self.client.pointer(x, y, self.buttons); }
    }
    fn scroll(&mut self, ev: &ScrollEvent, window: &mut Window, _cx: &mut Context<Self>) {
        if !self.pointer_ok(window) { return; }
        let Some((x, y)) = self.to_fb(ev.position) else { return };
        let d = match ev.delta { ScrollDelta::Lines(l) => l, ScrollDelta::Pixels(p) => point(f32::from(p.x) / 40., f32::from(p.y) / 40.) };
        self.scroll.x += d.x; self.scroll.y += d.y;
        // gpui: positive y = content moves down = wheel up (button 4)
        while self.scroll.y >= 1. { self.scroll.y -= 1.; self.click_wheel(x, y, 8); }
        while self.scroll.y <= -1. { self.scroll.y += 1.; self.click_wheel(x, y, 16); }
        while self.scroll.x >= 1. { self.scroll.x -= 1.; self.click_wheel(x, y, 32); }
        while self.scroll.x <= -1. { self.scroll.x += 1.; self.click_wheel(x, y, 64); }
    }
    fn click_wheel(&self, x: u16, y: u16, bit: u8) {
        self.client.pointer(x, y, self.buttons | bit);
        self.client.pointer(x, y, self.buttons);
    }
    fn key_down(&mut self, ev: &KeyDownEvent, _w: &mut Window, cx: &mut Context<Self>) {
        if self.client.view_only() { return; }
        let ks = &ev.keystroke;
        self.sync_mods(mod_bits(&ks.modifiers));
        let chorded = ks.modifiers.control || ks.modifiers.alt || ks.modifiers.platform;
        let syms: Vec<u32> = match (keysym_for(&ks.key), &ks.key_char) {
            (Some(s), _) if ks.key.len() > 1 || chorded => vec![s],         // named key, or ctrl/alt chord: the key itself
            (_, Some(text)) if !text.is_empty() => text.chars().map(char_keysym).collect(),
            (Some(s), _) => vec![s],
            _ => vec![],
        };
        if std::env::var_os("N4_VNC_DEBUG").is_some() { eprintln!("vnc key {:?} char {:?} mods {:?} -> {syms:x?}", ks.key, ks.key_char, ks.modifiers); }
        for s in syms { self.client.key(s, true); self.client.key(s, false); }
        cx.stop_propagation();
    }
    fn modifiers_changed(&mut self, ev: &ModifiersChangedEvent, _w: &mut Window, _cx: &mut Context<Self>) {
        if self.client.view_only() { return; }
        self.sync_mods(mod_bits(&ev.modifiers));
    }
}

impl Focusable for VncPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle { self.focus.clone() }
}

impl Drop for VncPane {
    fn drop(&mut self) {
        // release anything we are holding down on the server
        if self.mods.iter().any(|m| *m) { for i in 0..4 { if self.mods[i] { self.client.key(MOD_KEYSYMS[i], false); } } }
    }
}

impl Render for VncPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // pictures we replaced leave the sprite atlas
        for old in self.stale.drain(..) { let _ = window.drop_image(old); }
        if self.image.is_some() { self.painted = true; }
        // modifiers we pressed for the server are let go once focus leaves the pane
        if self.mods.iter().any(|m| *m) && !self.focus.is_focused(window) { self.sync_mods([false; 4]); }

        let image = self.image.clone();
        let geom = self.geom.clone();
        let focused = self.focus.is_focused(window);
        let label: Option<SharedString> = match (&self.state, image.is_some()) {
            (VncState::Connected { .. }, true) => None,
            (VncState::Connected { .. }, false) | (VncState::Connecting, _) => Some(format!("connecting {}", self.client.addr()).into()),
            (VncState::Disconnected(e), _) => Some(format!("{}: {e}", self.client.addr()).into()),
        };
        let mut root = div()
            .id(SharedString::from(format!("vnc-{}", self.client.addr())))
            .size_full()
            .relative()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Right, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_scroll(cx.listener(Self::scroll))
            .on_key_down(cx.listener(Self::key_down))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .child(
                canvas(|b, _, _| b, move |b, _, window, _| {
                    let Some(img) = image else { return };
                    let s = img.size(0);
                    let (iw, ih) = (s.width.0 as f32, s.height.0 as f32);
                    if iw <= 0. || ih <= 0. { return; }
                    // contain: keep the aspect, centre in the pane
                    let (bw, bh) = (f32::from(b.size.width), f32::from(b.size.height));
                    let k = (bw / iw).min(bh / ih);
                    let (dw, dh) = (iw * k, ih * k);
                    let rect = Bounds { origin: point(b.origin.x + px((bw - dw) / 2.), b.origin.y + px((bh - dh) / 2.)), size: size(px(dw), px(dh)) };
                    geom.set(Geom { rect, fb: (iw as u32, ih as u32) });
                    let _ = window.paint_image(rect, rect, Corners::default(), img, 0, false);
                })
                .absolute()
                .size_full(),
            );
        if let Some(l) = label {
            root = root.child(div().absolute().left(px(6.)).bottom(px(4.)).text_size(px(11.)).text_color(rgba(0xb3d39a99)).child(l));
        }
        if focused && !self.client.view_only() {
            root = root.child(div().absolute().inset_0().border_1().border_color(rgba(0xb3d39a55)));
        }
        root
    }
}
