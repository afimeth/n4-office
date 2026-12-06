//! Phase 2: the wall screen's live panes. Client for the tabs API (live/tabs.py, 127.0.0.1:7695; N4_TABS_URL
//! overrides, e.g. http://127.0.0.1:7795/tabs for a test source) and the layout maths of office.html layoutWall().
//! Plain blocking HTTP/1.0 over a TcpStream: call these only from the background executor, never the UI thread.
use serde_json::Value;
use std::{io::{Read, Write}, net::{TcpStream, ToSocketAddrs}, time::Duration};

pub const SCREEN: (f32, f32, f32, f32) = (1068., 497., 592., 188.);   // wall screen, plate coords (office.html SCREEN)
/// where the panes go inside the wall screen (2026-12-01): clear of everything that stands on the counter in front of
/// it. Bottom 651 = the banker's lamp shade top (655) less the panes' parallax (±2.4 plate px) and a hair, so the
/// lamp, the bell and the typewriter's carriage never cover the tmux status line; left 1088 = the paper in the
/// typewriter at the start of a line (x 1083) plus parallax. The strip left between the panes and the counter is the
/// screen's frame (SCREEN, drawn behind them).
pub const PANES: (f32, f32, f32, f32) = (1088., 497., 572., 154.);
pub const XRECT: (f32, f32, f32, f32) = (1709., 478., 157., 206.);    // the portrait X display (2026-12-02: 25 px wider to the left, post moved 24 px; was 1734/132)
pub const GAP: f32 = 10.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Terminal, Browser }

#[derive(Clone, Debug)]
pub struct Tab { pub id: String, pub kind: Kind, pub name: String, pub cell: u32 }

fn base() -> (String, String) {
    let u = std::env::var("N4_TABS_URL").unwrap_or_else(|_| "http://127.0.0.1:7695/tabs".into());
    let u = u.strip_prefix("http://").unwrap_or(&u).to_string();
    match u.find('/') { Some(i) => (u[..i].to_string(), u[i..].to_string()), None => (u, "/tabs".into()) }
}

/// One request to the tabs API; Some(body) on a 2xx answer.
pub fn request(method: &str, query: &str, timeout: Duration) -> Option<String> {
    let (host, path) = base();
    let addr = host.to_socket_addrs().ok()?.next()?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(800)).ok()?;
    s.set_read_timeout(Some(timeout)).ok()?;
    s.set_write_timeout(Some(timeout)).ok()?;
    let q = if query.is_empty() { String::new() } else { format!("?{query}") };
    write!(s, "{method} {path}{q} HTTP/1.0\r\nHost: {host}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").ok()?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).ok()?;
    let txt = String::from_utf8_lossy(&buf);
    let (head, body) = txt.split_once("\r\n\r\n")?;
    let code: u16 = head.split_whitespace().nth(1)?.parse().ok()?;
    (200..300).contains(&code).then(|| body.to_string())
}

/// GET /tabs → the wall's panes in order; None when the API is unreachable (the wall then keeps what it has).
pub fn get_tabs() -> Option<Vec<Tab>> {
    let v: Value = serde_json::from_str(&request("GET", "", Duration::from_secs(3))?).ok()?;
    let mut out = Vec::new();
    for t in v.get("tabs")?.as_array()? {
        let Some(id) = t.get("id").and_then(|v| v.as_str()) else { continue };
        match t.get("kind").and_then(|v| v.as_str()) {
            Some("terminal") => out.push(Tab { id: id.into(), kind: Kind::Terminal, cell: 0,
                name: t.get("name").and_then(|v| v.as_str()).unwrap_or("n4wall").into() }),
            Some("browser") => if let Some(c) = t.get("cell").and_then(|v| v.as_u64()) {
                out.push(Tab { id: id.into(), kind: Kind::Browser, name: String::new(), cell: c as u32 });
            },
            _ => {}
        }
    }
    Some(out)
}

/// percent-encode a query value (tab ids are plain, but never trust them into a request line)
pub fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// layoutWall(): up to 3 across, more rows as it fills, inside PANES; rects in plate coords
pub fn grid(n: usize) -> Vec<(f32, f32, f32, f32)> {
    if n == 0 { return Vec::new(); }
    let rows = n.div_ceil(3);
    let cols = n.div_ceil(rows);
    let pw = (PANES.2 - GAP * (cols - 1) as f32) / cols as f32;
    let ph = (PANES.3 - GAP * (rows - 1) as f32) / rows as f32;
    (0..n).map(|i| (PANES.0 + (i % cols) as f32 * (pw + GAP), PANES.1 + (i / cols) as f32 * (ph + GAP), pw, ph)).collect()
}

/// the real browser window takes the pane's shape, ~2x the pane in logical px (office.html askSize rule)
pub fn browser_size(pw_px: f32, ph_px: f32) -> (u32, u32) {
    let mut ww = (pw_px / 0.5).clamp(420., 1040.).round();
    let mut wh = (ww * ph_px / pw_px).round();
    if wh > 1028. { wh = 1028.; ww = (wh * pw_px / ph_px).round(); }
    if wh < 200. { wh = 200.; ww = (wh * pw_px / ph_px).round(); }
    (ww as u32, wh as u32)
}
