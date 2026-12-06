//! One Kasım across two offices (owner 2026-12-01: "monsterdaki office ile msi dondideki office arasında atlayarak
//! gidebildiği bir animasyon olsun ... msi dondi üzerindeyse monsterda olmasın"). msi-dondi's screen stands left of
//! monster's on the desk: from msi he leaves over the RIGHT edge and comes in on monster from the LEFT.
//!
//! The lease: (epoch, holder). Exactly one host holds him; a newer lease always wins: higher epoch, and on an equal
//! epoch (two hosts that both reclaimed him while they could not see each other) the alphabetically smaller host name.
//! Every change is persisted ($XDG_STATE_HOME/n4-office/kasim-link.json) so a restart keeps him where he was.
//! Transfer, two-phase, never two at once:
//!   1. source (holder, at its edge) -> OFFER(epoch+1); the peer answers READY (it can host him and knows no newer
//!      lease) or DECLINE. No answer = unreachable: he gives up and walks back. Nothing changes yet.
//!   2. READY: he leaps out; only once he is off the source's screen does the source write (epoch+1, peer) and send
//!      COMMIT; the peer takes the lease and plays his leap in. A lost COMMIT is healed by the next HELLO (the
//!      peer adopts the source's newer lease); a source that died before committing still holds him (old epoch).
//! HELLO every 2 s in both directions carries each side's lease and whether it can host him (N4_NO_KASIM=1 = no):
//! the newer lease wins on both sides, so after any split the stale side hides him. A host whose persisted lease puts
//! him on the peer reclaims him after `reclaim_s` (default 600 s) without any word from the peer (he walks in from the
//! edge), so he is never lost; a holder that cannot host him is claimed by the other side at once.
//! Transport: UDP datagrams on the tailnet address only (config `listen`), each one HMAC-SHA256-signed with a shared
//! 32-byte secret (a 0600 file in ~/.config/n4-office), with sender/receiver names, the peer's source IP, a +-120 s
//! timestamp window and a nonce replay filter. No public / LAN listener, no cloud.
//! The UI thread never blocks here: it reads and writes atomics only (Shared); the sockets, the file and the lock live
//! on two background threads.
//! Manual: `n4-office kasim-call` (or touch $XDG_STATE_HOME/n4-office/kasim-call) = call him to THIS office: the peer
//! sends him over (he walks to its edge and leaps), or, with the peer unreachable, this host reclaims him at once.
//! `n4-office kasim-send` (file kasim-send) = he leaves this office for the peer now (if he is here).
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
    collections::VecDeque,
    net::{SocketAddr, UdpSocket},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::{Relaxed, SeqCst}}},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge { Left, Right }

/// how he arrives here (Appear: this office starts and holds him - he is just there, as before the link)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arrive { Leap, WalkIn, Appear }

/// the answer to his request to leave (Shared::leave)
pub const LEAVE_NONE: u8 = 0;
pub const LEAVE_PENDING: u8 = 1;
pub const LEAVE_READY: u8 = 2;
pub const LEAVE_DECLINED: u8 = 3;
pub const LEAVE_UNREACHABLE: u8 = 4;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Lease { pub epoch: u64, pub holder: String }
impl Lease {
    /// strictly newer: higher epoch; on a tie the alphabetically smaller holder (a total order, same on both sides)
    pub fn newer_than(&self, o: &Lease) -> bool { self.epoch > o.epoch || (self.epoch == o.epoch && self.holder < o.holder) }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ev { Arrive(Arrive), Lose }

/// the lease logic, no IO (unit-tested). Times are seconds on any monotonic clock.
#[derive(Debug)]
pub struct Core {
    pub me: String, pub peer: String,
    pub can_host: bool, pub peer_can_host: bool,
    pub lease: Lease,
    pub last_contact: f64,
    pub incoming: Option<(u64, f64)>,  // (epoch the source offered, give up waiting for its COMMIT at)
    pub leaving: Option<u64>,          // READY received for this epoch; committed when he is off-screen
    pub reclaim_s: f64,
    pub events: Vec<Ev>,
}

pub enum OfferReply { Ready, Decline }

impl Core {
    pub fn new(me: &str, peer: &str, can_host: bool, lease: Lease, now: f64, reclaim_s: f64) -> Self {
        Core { me: me.into(), peer: peer.into(), can_host, peer_can_host: true, lease, last_contact: now, incoming: None, leaving: None,
               reclaim_s, events: Vec::new() }
    }
    pub fn holds(&self) -> bool { self.lease.holder == self.me }
    fn set(&mut self, l: Lease, how: Arrive) {
        let (was, now_me) = (self.holds(), l.holder == self.me);
        self.lease = l;
        if !was && now_me { self.events.push(Ev::Arrive(how)); }
        if was && !now_me { self.events.push(Ev::Lose); self.leaving = None; }
        if self.incoming.is_some_and(|(e, _)| self.lease.epoch >= e) { self.incoming = None; }
    }
    /// the peer's lease and capability (HELLO either way, and in every OFFER)
    pub fn on_state(&mut self, now: f64, remote: Lease, remote_can_host: bool) {
        self.last_contact = now;
        self.peer_can_host = remote_can_host;
        // while he is mid-leap out (READY seen, not committed) our own epoch+1 may come back from the peer only
        // through a COMMIT, never earlier; anything newer than ours wins as usual
        if remote.newer_than(&self.lease) && (remote.holder == self.me || remote.holder == self.peer) {
            self.set(remote, Arrive::Leap);
        }
        // the holder cannot show him (N4_NO_KASIM=1 there): take him over at once
        if self.lease.holder == self.peer && !self.peer_can_host && self.can_host {
            let l = Lease { epoch: self.lease.epoch + 1, holder: self.me.clone() };
            self.set(l, Arrive::WalkIn);
        }
    }
    /// phase 1 on the receiving side
    pub fn on_offer(&mut self, now: f64, src: Lease, src_can_host: bool, epoch: u64) -> OfferReply {
        self.on_state(now, src.clone(), src_can_host);
        if !self.can_host || src.holder != self.peer || epoch != src.epoch + 1 || self.lease != src { return OfferReply::Decline; }
        self.incoming = Some((epoch, now + 30.));
        OfferReply::Ready
    }
    /// phase 2 on the receiving side: he is ours from `epoch` on
    pub fn on_commit(&mut self, now: f64, epoch: u64) {
        self.last_contact = now;
        let ok = self.incoming.is_some_and(|(e, _)| e == epoch) || (self.lease.holder == self.peer && epoch > self.lease.epoch);
        if ok && self.can_host { self.set(Lease { epoch, holder: self.me.clone() }, Arrive::Leap); }
    }
    /// phase 1 on the source: the epoch to offer (None: not ours, or the peer cannot host him)
    pub fn start_leave(&self) -> Option<u64> { (self.holds() && self.peer_can_host).then_some(self.lease.epoch + 1) }
    /// READY came back for `epoch`: still valid?
    pub fn ready(&mut self, epoch: u64) -> bool {
        if self.holds() && self.lease.epoch + 1 == epoch { self.leaving = Some(epoch); true } else { false }
    }
    /// he is off-screen: the lease goes to the peer (the caller persists, then sends COMMIT). No Lose event: we sent him.
    pub fn hidden(&mut self) -> Option<u64> {
        let e = self.leaving.take()?;
        if !self.holds() || self.lease.epoch + 1 != e { return None; }
        self.lease = Lease { epoch: e, holder: self.peer.clone() };
        Some(e)
    }
    pub fn abort_leave(&mut self) { self.leaving = None; }
    /// call him here now (manual, or the peer is gone)
    pub fn claim(&mut self, how: Arrive) -> bool {
        if self.holds() || !self.can_host { return false; }
        let l = Lease { epoch: self.lease.epoch + 1, holder: self.me.clone() };
        self.set(l, how);
        true
    }
    /// timers: an unanswered READY expires; a lease on a peer we have not heard from for reclaim_s comes home
    pub fn tick(&mut self, now: f64) {
        if self.incoming.is_some_and(|(_, d)| now >= d) { self.incoming = None; }
        if self.lease.holder != self.me && self.can_host && now - self.last_contact >= self.reclaim_s {
            self.claim(Arrive::WalkIn);
            self.last_contact = now;       // one reclaim per silence
        }
    }
    pub fn peer_ok(&self, now: f64) -> bool { now - self.last_contact < 8. && self.peer_can_host }
}

// ---- config ---------------------------------------------------------------------------------------------------------

pub struct Conf {
    pub me: String, pub peer: String,
    pub listen: SocketAddr, pub peer_addr: SocketAddr,
    pub edge: Edge, pub default_holder: String,
    pub secret: Vec<u8>, pub reclaim_s: f64,
    pub state_dir: PathBuf,
}

fn home() -> PathBuf { PathBuf::from(std::env::var("HOME").unwrap_or_default()) }
pub fn state_dir() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/state")).join("n4-office")
}
pub fn conf_path() -> PathBuf {
    std::env::var_os("N4_KASIM_LINK").map(PathBuf::from).unwrap_or_else(|| home().join(".config/n4-office/kasim-link.conf"))
}

/// `key = value` lines, `#` comments. Keys: host, peer, listen (tailnet ip:port), peer_addr, edge (left|right),
/// default_holder, secret_file (default kasim-link.key beside the conf; must be mode 0600), reclaim_s (600)
pub fn read_conf(path: &Path) -> Result<Conf, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut kv = std::collections::HashMap::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if let Some((k, v)) = line.split_once('=') { kv.insert(k.trim().to_string(), v.trim().to_string()); }
    }
    let get = |k: &str| kv.get(k).cloned().ok_or_else(|| format!("{}: missing {k}", path.display()));
    let me = get("host")?;
    let peer = get("peer")?;
    if me == peer || me.is_empty() || peer.is_empty() { return Err("host and peer must differ".into()); }
    let listen: SocketAddr = get("listen")?.parse().map_err(|e| format!("listen: {e}"))?;
    let peer_addr: SocketAddr = get("peer_addr")?.parse().map_err(|e| format!("peer_addr: {e}"))?;
    if listen.ip().is_unspecified() { return Err("listen must be the tailnet address, not 0.0.0.0".into()); }
    let edge = match kv.get("edge").map(|s| s.as_str()) {
        Some("left") => Edge::Left, Some("right") => Edge::Right,
        None => if me.contains("msi") { Edge::Right } else { Edge::Left },
        Some(o) => return Err(format!("edge: {o}? (left|right)")),
    };
    let default_holder = kv.get("default_holder").cloned().unwrap_or_else(|| if me.contains("msi") { me.clone() } else { peer.clone() });
    let kpath = kv.get("secret_file").map(|s| {
        if let Some(r) = s.strip_prefix("~/") { home().join(r) } else { PathBuf::from(s) }
    }).unwrap_or_else(|| path.with_file_name("kasim-link.key"));
    use std::os::unix::fs::PermissionsExt;
    let md = std::fs::metadata(&kpath).map_err(|e| format!("{}: {e}", kpath.display()))?;
    if md.permissions().mode() & 0o077 != 0 { return Err(format!("{} must be readable by the user only (chmod 600)", kpath.display())); }
    let hex = std::fs::read_to_string(&kpath).map_err(|e| format!("{}: {e}", kpath.display()))?;
    let secret = unhex(hex.trim()).ok_or("secret: hex expected")?;
    if secret.len() < 16 { return Err("secret: at least 16 bytes".into()); }
    let reclaim_s = kv.get("reclaim_s").and_then(|s| s.parse().ok()).unwrap_or(600.);
    Ok(Conf { me, peer, listen, peer_addr, edge, default_holder, secret, reclaim_s, state_dir: state_dir() })
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 { return None; }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}
fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

// ---- persisted lease ------------------------------------------------------------------------------------------------

fn load_lease(dir: &Path, default_holder: &str) -> (Lease, Option<u64>) {
    let v: Option<Value> = std::fs::read(dir.join("kasim-link.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
    match v {
        Some(v) if v["holder"].is_string() => (Lease { epoch: v["epoch"].as_u64().unwrap_or(0), holder: v["holder"].as_str().unwrap_or("").into() },
                                               v["peer_seen"].as_u64()),
        _ => (Lease { epoch: 0, holder: default_holder.into() }, None),
    }
}
fn save_lease(dir: &Path, l: &Lease, peer_seen: u64) {
    let _ = std::fs::create_dir_all(dir);
    let p = dir.join("kasim-link.json");
    let tmp = dir.join("kasim-link.json.tmp");
    let body = json!({ "epoch": l.epoch, "holder": l.holder, "peer_seen": peer_seen }).to_string();
    if std::fs::write(&tmp, body).is_ok() { let _ = std::fs::rename(&tmp, &p); }
}

// ---- what the UI thread sees ----------------------------------------------------------------------------------------

/// atomics only: Kasim::tick reads and writes these every frame
pub struct Shared {
    pub edge: Edge,
    holds: AtomicBool,
    peer_ok: AtomicBool,
    arrive_seq: AtomicU32,
    arrive_kind: AtomicU8,          // 0 leap, 1 walk in
    lose_seq: AtomicU32,
    want_leave: AtomicBool,         // the peer called him / kasim-send
    req_leave: AtomicBool,          // UI -> link: OFFER now
    leave: AtomicU8,                // link -> UI: LEAVE_*
    req_commit: AtomicBool,         // UI -> link: he is off-screen
    req_abort: AtomicBool,          // UI -> link: he gave up
}
impl Shared {
    pub fn new(edge: Edge, holds: bool) -> Self {
        Shared { edge, holds: AtomicBool::new(holds), peer_ok: AtomicBool::new(false), arrive_seq: AtomicU32::new(0), arrive_kind: AtomicU8::new(0),
                 lose_seq: AtomicU32::new(0), want_leave: AtomicBool::new(false), req_leave: AtomicBool::new(false), leave: AtomicU8::new(0),
                 req_commit: AtomicBool::new(false), req_abort: AtomicBool::new(false) }
    }
    pub fn holds(&self) -> bool { self.holds.load(SeqCst) }
    pub fn peer_ok(&self) -> bool { self.peer_ok.load(Relaxed) }
    pub fn arrive_kind(&self) -> Arrive { match self.arrive_kind.load(SeqCst) { 1 => Arrive::WalkIn, 2 => Arrive::Appear, _ => Arrive::Leap } }
    pub fn take_want_leave(&self) -> bool { self.want_leave.swap(false, SeqCst) }
    pub fn want_leave_pending(&self) -> bool { self.want_leave.load(Relaxed) }
    /// ask the peer (answer in leave_state())
    pub fn ask_leave(&self) { self.leave.store(LEAVE_PENDING, SeqCst); self.req_leave.store(true, SeqCst); }
    pub fn leave_state(&self) -> u8 { self.leave.load(SeqCst) }
    pub fn commit(&self) { self.req_commit.store(true, SeqCst); }
    pub fn abort(&self) { self.leave.store(LEAVE_NONE, SeqCst); self.req_abort.store(true, SeqCst); }
    /// test hook: the link's side of a transfer, without threads
    #[cfg(test)]
    pub fn test_set(&self, holds: bool, peer_ok: bool, leave: u8) { self.holds.store(holds, SeqCst); self.peer_ok.store(peer_ok, SeqCst); self.leave.store(leave, SeqCst); }
    #[cfg(test)]
    pub fn test_arrive(&self, k: Arrive) { self.holds.store(true, SeqCst); self.arrive_kind.store(k as u8, SeqCst); self.arrive_seq.fetch_add(1, SeqCst); }
    #[cfg(test)]
    pub fn test_lose(&self) { self.holds.store(false, SeqCst); self.lose_seq.fetch_add(1, SeqCst); }
    #[cfg(test)]
    pub fn test_take_commit(&self) -> bool { self.req_commit.swap(false, SeqCst) }
}

// ---- the link threads -----------------------------------------------------------------------------------------------

struct Link {
    conf: Conf,
    core: Mutex<Core>,
    sh: Arc<Shared>,
    t0: std::time::Instant,
    nonce: Mutex<(u64, VecDeque<u64>)>,   // next nonce, seen nonces from the peer
    log: bool,
    started: AtomicBool,                 // the first HELLO is done (answered or not): the lease may show him now
}

fn unix() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

impl Link {
    fn now(&self) -> f64 { self.t0.elapsed().as_secs_f64() }
    /// run f on the core, then publish its events to the UI atomics and persist a changed lease
    fn with<R>(&self, f: impl FnOnce(&mut Core, f64) -> R) -> R {
        let now = self.now();
        let mut c = self.core.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = c.lease.clone();
        let r = f(&mut c, now);
        let evs: Vec<Ev> = c.events.drain(..).collect();
        for ev in evs {
            match ev {
                Ev::Arrive(k) => { self.sh.arrive_kind.store(k as u8, SeqCst); self.sh.arrive_seq.fetch_add(1, SeqCst); }
                Ev::Lose => { self.sh.lose_seq.fetch_add(1, SeqCst); }
            }
            if self.log { eprintln!("n4-office kasim-link {:?} lease {:?}", ev, c.lease); }
        }
        // (not before the first word with the peer, or 2 s of trying: a restart must not show him beside the peer's)
        if self.started.load(SeqCst) { self.sh.holds.store(c.holds() && c.can_host, SeqCst); }
        self.sh.peer_ok.store(c.peer_ok(now), Relaxed);
        if c.lease != before {
            let seen = unix().saturating_sub((now - c.last_contact).max(0.) as u64);
            save_lease(&self.conf.state_dir, &c.lease, seen);
            if self.log { eprintln!("n4-office kasim-link lease {:?} -> {:?}", before, c.lease); }
        }
        r
    }
    fn mac(&self) -> Hmac<Sha256> { Hmac::<Sha256>::new_from_slice(&self.conf.secret).expect("hmac key") }
    fn seal(&self, mut v: Value) -> Vec<u8> {
        let n = { let mut g = self.nonce.lock().unwrap_or_else(std::sync::PoisonError::into_inner); g.0 = g.0.wrapping_add(1); g.0 };
        let (lease, can) = { let c = self.core.lock().unwrap_or_else(std::sync::PoisonError::into_inner); (c.lease.clone(), c.can_host) };
        v["v"] = json!(1); v["from"] = json!(self.conf.me); v["to"] = json!(self.conf.peer); v["ts"] = json!(unix()); v["n"] = json!(n);
        v["lease"] = json!([lease.epoch, lease.holder]); v["can"] = json!(can);
        let body = v.to_string();
        let mut m = self.mac(); m.update(body.as_bytes());
        let mut out = hex(&m.finalize().into_bytes()).into_bytes();
        out.extend_from_slice(body.as_bytes());
        out
    }
    /// a datagram from `src`: authentic, for us, fresh, not replayed -> its JSON
    fn open(&self, buf: &[u8], src: SocketAddr) -> Option<Value> {
        if src.ip() != self.conf.peer_addr.ip() || buf.len() < 66 { return None; }
        let (mac_hex, body) = buf.split_at(64);
        let tag = unhex(std::str::from_utf8(mac_hex).ok()?)?;
        let mut m = self.mac(); m.update(body);
        m.verify_slice(&tag).ok()?;
        let v: Value = serde_json::from_slice(body).ok()?;
        if v["from"].as_str()? != self.conf.peer || v["to"].as_str()? != self.conf.me { return None; }
        if (v["ts"].as_u64()? as i64 - unix() as i64).abs() > 120 { return None; }
        let n = v["n"].as_u64()?;
        let mut g = self.nonce.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if g.1.contains(&n) { return None; }
        if g.1.len() >= 512 { g.1.pop_front(); }
        g.1.push_back(n);
        Some(v)
    }
    fn lease_of(v: &Value) -> Option<(Lease, bool)> {
        Some((Lease { epoch: v["lease"][0].as_u64()?, holder: v["lease"][1].as_str()?.to_string() }, v["can"].as_bool().unwrap_or(false)))
    }

    /// the listener: answer HELLO / OFFER / COMMIT / CALL
    fn serve(self: Arc<Self>) {
        loop {
            let sock = match UdpSocket::bind(self.conf.listen) {
                Ok(s) => s,
                Err(e) => { eprintln!("n4-office kasim-link: bind {}: {e} (retry in 10 s)", self.conf.listen); std::thread::sleep(Duration::from_secs(10)); continue; }
            };
            let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
            let mut buf = [0u8; 2048];
            loop {
                let Ok((n, src)) = sock.recv_from(&mut buf) else { continue };
                let Some(v) = self.open(&buf[..n], src) else { if self.log { eprintln!("n4-office kasim-link: dropped a datagram from {src}"); } continue };
                let Some((lease, can)) = Self::lease_of(&v) else { continue };
                let re = v["n"].clone();
                let t = v["t"].as_str().unwrap_or("");
                let reply = match t {
                    "hello" => { self.with(|c, now| c.on_state(now, lease, can)); json!({ "t": "state", "re": re }) }
                    "offer" => {
                        let e = v["e"].as_u64().unwrap_or(0);
                        match self.with(|c, now| c.on_offer(now, lease, can, e)) {
                            OfferReply::Ready => json!({ "t": "ready", "re": re, "e": e }),
                            OfferReply::Decline => json!({ "t": "decline", "re": re }),
                        }
                    }
                    "commit" => { let e = v["e"].as_u64().unwrap_or(0); self.with(|c, now| c.on_commit(now, e)); json!({ "t": "state", "re": re }) }
                    "call" => {
                        self.with(|c, now| c.on_state(now, lease, can));
                        if self.sh.holds() { self.sh.want_leave.store(true, SeqCst); }
                        json!({ "t": "state", "re": re })
                    }
                    _ => continue,
                };
                if self.log && t != "hello" { eprintln!("n4-office kasim-link <- {t} -> {}", reply["t"]); }
                let _ = sock.send_to(&self.seal(reply), src);
            }
        }
    }

    /// one request, up to 3 tries of 700 ms: the peer's signed answer
    fn ask(&self, sock: &UdpSocket, v: Value) -> Option<Value> {
        let mut buf = [0u8; 2048];
        for _ in 0..3 {
            let msg = self.seal(v.clone());
            let my_n = serde_json::from_slice::<Value>(&msg[64..]).ok()?["n"].as_u64()?;
            if sock.send_to(&msg, self.conf.peer_addr).is_err() { std::thread::sleep(Duration::from_millis(700)); continue; }
            let until = std::time::Instant::now() + Duration::from_millis(700);
            while std::time::Instant::now() < until {
                let Ok((n, src)) = sock.recv_from(&mut buf) else { break };
                let Some(r) = self.open(&buf[..n], src) else { continue };
                if r["re"].as_u64() != Some(my_n) { continue; }
                if let Some((lease, can)) = Self::lease_of(&r) { self.with(|c, now| c.on_state(now, lease, can)); }
                return Some(r);
            }
        }
        None
    }

    /// the active side: HELLO every 2 s, the UI's leave / commit requests, the manual triggers, the timers
    fn drive(self: Arc<Self>) {
        let sock = loop {
            match UdpSocket::bind(SocketAddr::new(self.conf.listen.ip(), 0)) {
                Ok(s) => break s,
                Err(e) => { eprintln!("n4-office kasim-link: client bind {}: {e} (retry in 10 s)", self.conf.listen.ip()); std::thread::sleep(Duration::from_secs(10)); }
            }
        };
        let _ = sock.set_read_timeout(Some(Duration::from_millis(150)));
        let (call, send) = (self.conf.state_dir.join("kasim-call"), self.conf.state_dir.join("kasim-send"));
        let mut last_files = 0.;
        let mut pending_commit: Option<(u64, u32)> = None;   // epoch, tries left
        // first: one HELLO (up to ~2 s), then he may show up here, just there (no crossing) if this office holds him
        let answered = self.ask(&sock, json!({ "t": "hello" })).is_some();
        {
            let c = self.core.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let h = c.holds() && c.can_host;
            if h { self.sh.arrive_kind.store(Arrive::Appear as u8, SeqCst); }
            self.started.store(true, SeqCst);
            self.sh.holds.store(h, SeqCst);
            eprintln!("n4-office kasim-link: peer {}; lease {:?} - Kasım {}", if answered { "answered" } else { "silent" }, c.lease,
                      if h { "is here" } else { "is not here" });
        }
        let mut last_hello = self.now();
        loop {
            let now = self.now();
            if self.sh.req_abort.swap(false, SeqCst) { self.with(|c, _| c.abort_leave()); }
            if self.sh.req_leave.swap(false, SeqCst) {
                let res = match self.with(|c, _| c.start_leave()) {
                    None => LEAVE_DECLINED,
                    Some(e) => match self.ask(&sock, json!({ "t": "offer", "e": e })) {
                        Some(r) if r["t"] == "ready" && r["e"].as_u64() == Some(e) => if self.with(|c, _| c.ready(e)) { LEAVE_READY } else { LEAVE_DECLINED },
                        Some(_) => LEAVE_DECLINED,
                        None => LEAVE_UNREACHABLE,
                    },
                };
                if self.log { eprintln!("n4-office kasim-link offer -> {res}"); }
                self.sh.leave.store(res, SeqCst);
            }
            if self.sh.req_commit.swap(false, SeqCst) {
                if let Some(e) = self.with(|c, _| c.hidden()) { pending_commit = Some((e, 5)); }
                self.sh.leave.store(LEAVE_NONE, SeqCst);
            }
            if let Some((e, left)) = pending_commit {
                let ok = self.ask(&sock, json!({ "t": "commit", "e": e })).is_some();
                if self.log { eprintln!("n4-office kasim-link commit {e} -> {}", if ok { "ok" } else { "no answer" }); }
                // unanswered: the peer adopts the lease from the next HELLO either way
                pending_commit = if ok || left <= 1 { None } else { Some((e, left - 1)) };
                last_hello = now;
            }
            if now - last_files >= 1. {
                last_files = now;
                if call.exists() {
                    let _ = std::fs::remove_file(&call);
                    if !self.sh.holds() {
                        let answered = self.ask(&sock, json!({ "t": "call" })).is_some();
                        if !answered { self.with(|c, _| c.claim(Arrive::WalkIn)); }
                        eprintln!("n4-office kasim-link: called here ({})", if answered { "the peer sends him" } else { "peer unreachable: reclaimed" });
                    }
                }
                if send.exists() {
                    let _ = std::fs::remove_file(&send);
                    if self.sh.holds() { self.sh.want_leave.store(true, SeqCst); }
                }
            }
            if now - last_hello >= 2. {
                last_hello = now;
                self.ask(&sock, json!({ "t": "hello" }));
            }
            self.with(|c, now| c.tick(now));
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// read the config and start the link (None = no config: he lives here only, as before). `can_host` = this office
/// can show him (sprites loaded, no N4_NO_KASIM).
pub fn start(can_host: bool) -> Option<Arc<Shared>> {
    let path = conf_path();
    if !path.exists() { return None; }
    let conf = match read_conf(&path) {
        Ok(c) => c,
        Err(e) => { eprintln!("n4-office kasim-link: {e} - link off, Kasım stays here"); return None; }
    };
    let (lease, peer_seen) = load_lease(&conf.state_dir, &conf.default_holder);
    let t0 = std::time::Instant::now();
    // the silence counted before this start: the persisted peer_seen, but at least 45 s of trying after a start
    let silent = peer_seen.map(|s| unix().saturating_sub(s) as f64).unwrap_or(0.);
    let last_contact = -(silent.min((conf.reclaim_s - 45.).max(0.)));
    let core = Core::new(&conf.me, &conf.peer, can_host, lease.clone(), last_contact, conf.reclaim_s);
    let sh = Arc::new(Shared::new(conf.edge, false));
    let mut nb = [0u8; 8];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") { use std::io::Read; let _ = f.read_exact(&mut nb); }
    let link = Arc::new(Link {
        log: std::env::var_os("N4_KASIM_LOG").is_some(),
        started: AtomicBool::new(false),
        conf, core: Mutex::new(core), sh: sh.clone(), t0, nonce: Mutex::new((u64::from_le_bytes(nb) >> 1, VecDeque::new())),
    });
    eprintln!("n4-office kasim-link: {} <-> {} ({}), edge {:?}, lease {:?}{}", link.conf.me, link.conf.peer, link.conf.peer_addr,
              link.conf.edge, lease, if can_host { "" } else { ", cannot host" });
    save_lease(&link.conf.state_dir, &lease, peer_seen.unwrap_or_else(unix));
    let (a, b) = (link.clone(), link);
    std::thread::Builder::new().name("kasim-link-serve".into()).spawn(move || a.serve()).ok()?;
    std::thread::Builder::new().name("kasim-link-drive".into()).spawn(move || b.drive()).ok()?;
    Some(sh)
}

#[cfg(test)]
pub fn tests_want_leave(sh: &Shared) { sh.want_leave.store(true, SeqCst); }

/// `n4-office kasim-call` / `kasim-send`: drop the trigger file for the running office and exit
pub fn trigger(which: &str) -> std::io::Result<()> {
    let d = state_dir();
    std::fs::create_dir_all(&d)?;
    std::fs::write(d.join(which), b"")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn l(e: u64, h: &str) -> Lease { Lease { epoch: e, holder: h.into() } }
    fn pair() -> (Core, Core) {
        (Core::new("msi", "monster", true, l(0, "msi"), 0., 600.), Core::new("monster", "msi", true, l(0, "msi"), 0., 600.))
    }
    fn shows(c: &Core) -> bool { c.holds() && c.can_host }

    #[test]
    fn order_is_total_and_symmetric() {
        assert!(l(2, "msi").newer_than(&l(1, "monster")));
        assert!(l(3, "monster").newer_than(&l(3, "msi")));
        assert!(!l(3, "msi").newer_than(&l(3, "monster")));
        assert!(!l(3, "msi").newer_than(&l(3, "msi")));
    }

    #[test]
    fn crossing_two_phase() {
        let (mut a, mut b) = pair();
        let e = a.start_leave().unwrap();
        assert!(matches!(b.on_offer(1., a.lease.clone(), true, e), OfferReply::Ready));
        // READY: nothing moved yet, he is still only on msi
        assert!(shows(&a) && !shows(&b));
        assert!(a.ready(e));
        // a HELLO in between must not hand him over early
        b.on_state(1.5, a.lease.clone(), true);
        assert!(shows(&a) && !shows(&b));
        let ce = a.hidden().unwrap();
        assert!(!shows(&a));
        b.on_commit(2., ce);
        assert!(shows(&b) && b.lease == l(1, "monster"));
        assert_eq!(b.events, vec![Ev::Arrive(Arrive::Leap)]);
        assert!(a.events.is_empty(), "the source sent him: no Lose");
        // and back
        let e2 = b.start_leave().unwrap();
        assert!(matches!(a.on_offer(3., b.lease.clone(), true, e2), OfferReply::Ready));
        assert!(b.ready(e2));
        let ce2 = b.hidden().unwrap();
        a.on_commit(4., ce2);
        assert!(shows(&a) && !shows(&b) && a.lease == l(2, "msi"));
    }

    #[test]
    fn lost_commit_heals_by_hello() {
        let (mut a, mut b) = pair();
        let e = a.start_leave().unwrap();
        let _ = b.on_offer(1., a.lease.clone(), true, e);
        a.ready(e); a.hidden();
        // COMMIT lost; READY expires; then a HELLO from msi
        b.tick(40.);
        assert!(b.incoming.is_none() && !shows(&b));
        b.on_state(41., a.lease.clone(), true);
        assert!(shows(&b) && !shows(&a));
    }

    #[test]
    fn source_dies_before_commit_keeps_him() {
        let (mut a, mut b) = pair();
        let e = a.start_leave().unwrap();
        let _ = b.on_offer(1., a.lease.clone(), true, e);
        assert!(a.ready(e));
        // msi restarts from its persisted lease (READY is not persisted): epoch 0, msi
        let mut a2 = Core::new("msi", "monster", true, l(0, "msi"), 50., 600.);
        b.tick(40.);
        b.on_state(51., a2.lease.clone(), true);
        a2.on_state(51., b.lease.clone(), true);
        assert!(shows(&a2) && !shows(&b));
    }

    #[test]
    fn decline_when_peer_cannot_host_or_knows_newer() {
        let (mut a, _) = pair();
        let mut b = Core::new("monster", "msi", false, l(0, "msi"), 0., 600.);
        let e = a.start_leave().unwrap();
        assert!(matches!(b.on_offer(1., a.lease.clone(), true, e), OfferReply::Decline));
        a.on_state(1., b.lease.clone(), false);
        assert!(a.start_leave().is_none(), "never offer to a host that cannot show him");
        let mut c = Core::new("monster", "msi", true, l(5, "monster"), 0., 600.);
        assert!(matches!(c.on_offer(1., l(3, "msi"), true, 4), OfferReply::Decline));
    }

    #[test]
    fn reclaim_after_silence_and_newest_wins_on_reunion() {
        let (mut a, mut b) = pair();
        // he went to monster, then monster went dark
        let e = a.start_leave().unwrap();
        let _ = b.on_offer(1., a.lease.clone(), true, e);
        a.ready(e); let ce = a.hidden().unwrap(); b.on_commit(2., ce);
        a.on_state(2., b.lease.clone(), true);
        a.tick(300.);
        assert!(!shows(&a), "not before the timeout");
        a.tick(602.5);
        assert!(shows(&a) && a.lease == l(2, "msi"));
        assert_eq!(a.events.last(), Some(&Ev::Arrive(Arrive::WalkIn)));
        // monster comes back still showing him at epoch 1: the HELLO makes it hide him
        b.on_state(700., a.lease.clone(), true);
        a.on_state(700., b.lease.clone(), true);
        assert!(shows(&a) && !shows(&b));
        assert_eq!(b.events.last(), Some(&Ev::Lose));
    }

    #[test]
    fn split_brain_tie_resolves_to_one() {
        // both reclaimed during a partition at the same epoch
        let mut a = Core::new("msi", "monster", true, l(4, "msi"), 0., 600.);
        let mut b = Core::new("monster", "msi", true, l(4, "monster"), 0., 600.);
        let (la, lb) = (a.lease.clone(), b.lease.clone());
        a.on_state(1., lb, true);
        b.on_state(1., la, true);
        assert_eq!(a.lease, b.lease);
        assert!(shows(&a) ^ shows(&b), "exactly one");
    }

    #[test]
    fn holder_that_cannot_host_is_claimed() {
        let mut a = Core::new("msi", "monster", true, l(7, "monster"), 0., 600.);
        a.on_state(1., l(7, "monster"), false);
        assert!(shows(&a) && a.lease == l(8, "msi"));
        // and a host that cannot show him never reclaims
        let mut c = Core::new("monster", "msi", false, l(0, "msi"), 0., 600.);
        c.tick(10_000.);
        assert!(!c.holds());
    }

    #[test]
    fn claim_while_peer_up_moves_him_cleanly() {
        let (mut a, mut b) = pair();
        assert!(b.claim(Arrive::WalkIn));
        a.on_state(1., b.lease.clone(), true);
        assert!(shows(&b) && !shows(&a));
        assert_eq!(a.events, vec![Ev::Lose]);
    }

    #[test]
    fn many_random_rounds_never_two() {
        // a crude model check: random interleavings of the protocol steps on two cores, after every step at most one
        // shows him once their HELLOs have crossed (and never two between a READY and its COMMIT)
        let mut seed = 0x9e3779b9u32;
        let mut rnd = || { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; seed };
        for _ in 0..300 {
            let (mut a, mut b) = pair();
            let mut t = 0.;
            for _ in 0..200 {
                t += 1.;
                let (src, dst) = if rnd() % 2 == 0 { (&mut a, &mut b) } else { (&mut b, &mut a) };
                match rnd() % 6 {
                    0 => if let Some(e) = src.start_leave() {
                        if matches!(dst.on_offer(t, src.lease.clone(), true, e), OfferReply::Ready) && src.ready(e)
                           && rnd() % 4 != 0 && let Some(ce) = src.hidden() && rnd() % 3 != 0 { dst.on_commit(t, ce); }
                    },
                    1 => { let l = src.lease.clone(); dst.on_state(t, l, true); }
                    2 => { src.tick(t); }
                    3 => if rnd() % 10 == 0 { src.claim(Arrive::WalkIn); },
                    _ => { let (la, lb) = (src.lease.clone(), dst.lease.clone()); dst.on_state(t, la, true); src.on_state(t, lb, true); }
                }
                // after a full exchange of HELLOs: exactly one
                let mut a2 = Core { events: Vec::new(), ..Core::new(&a.me, &a.peer, true, a.lease.clone(), t, 600.) };
                let mut b2 = Core { events: Vec::new(), ..Core::new(&b.me, &b.peer, true, b.lease.clone(), t, 600.) };
                let (la, lb) = (a2.lease.clone(), b2.lease.clone());
                a2.on_state(t, lb, true); b2.on_state(t, la, true);
                assert!(shows(&a2) ^ shows(&b2), "{:?} {:?}", a.lease, b.lease);
            }
        }
    }
}
