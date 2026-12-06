//! The machine plaque's readings (owner 2026-12-03): CPU, RAM, SWAP, GPU load in 0..1, sampled every 2 s on a
//! background thread (never on the paint path). -1 = no reading (no swap / no known GPU).
//! GPU: the GPU that draws the desktop. On a hybrid laptop that is the Intel iGPU (the panel hangs off it and the
//! office renders there): its actual/RP0 frequency is the load proxy, labelled "iGPU", and the NVIDIA card is not
//! polled at all. NVIDIA alone: nvidia-smi every 10 s, only while the card is awake (never wakes it).
use std::{
    fs,
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

pub const N: usize = 4;

pub struct Stats {
    shared: Arc<Mutex<[f32; N]>>,
    shown: [f32; N],
    labels: [&'static str; N],
}

impl Stats {
    pub fn start() -> Self {
        let shared = Arc::new(Mutex::new([-1.; N]));
        let s2 = shared.clone();
        let gpu = Gpu::find();
        let labels = ["CPU", "RAM", "SWAP", if gpu.hybrid() { "iGPU" } else { "GPU" }];
        let _ = std::thread::Builder::new().name("n4-stats".into()).spawn(move || sampler(s2, gpu));
        Self { shared, shown: [-1.; N], labels }
    }
    /// ease the needles toward the last sample
    pub fn tick(&mut self, dt: f32) {
        let want = *self.shared.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let k = 1. - (-dt * 5.).exp();
        for i in 0..N {
            if want[i] < 0. { self.shown[i] = -1.; }
            else if self.shown[i] < 0. { self.shown[i] = want[i]; }
            else { self.shown[i] += (want[i] - self.shown[i]) * k; }
        }
    }
    pub fn values(&self) -> [f32; N] { self.shown }
    pub fn labels(&self) -> [&'static str; N] { self.labels }
}

fn sampler(out: Arc<Mutex<[f32; N]>>, gpu: Gpu) {
    let mut prev: Option<(u64, u64)> = None;
    let mut tick = 0u32;
    let mut gpu_v = -1f32;
    loop {
        let cpu = cpu_times().map(|(busy, total)| {
            let v = prev.map(|(b0, t0)| if total > t0 { busy.saturating_sub(b0) as f32 / (total - t0) as f32 } else { 0. }).unwrap_or(-1.);
            prev = Some((busy, total));
            v
        }).unwrap_or(-1.);
        let (ram, swap) = mem();
        let every = if matches!(gpu, Gpu::Nvidia(_)) { 5 } else { 1 };   // nvidia-smi is a fork + driver call: 10 s
        if tick % every == 0 { gpu_v = gpu.read(); }
        tick = tick.wrapping_add(1);
        *out.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = [cpu.clamp(-1., 1.), ram, swap, gpu_v];
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn cpu_times() -> Option<(u64, u64)> {
    let s = fs::read_to_string("/proc/stat").ok()?;
    let l = s.lines().next()?;
    let v: Vec<u64> = l.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    if v.len() < 5 { return None; }
    let idle = v[3] + v[4];
    let total: u64 = v.iter().take(8).sum();
    Some((total.saturating_sub(idle), total))
}

fn mem() -> (f32, f32) {
    let Ok(s) = fs::read_to_string("/proc/meminfo") else { return (-1., -1.) };
    let get = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|x| x.parse::<f64>().ok());
    let ram = match (get("MemTotal:"), get("MemAvailable:")) { (Some(t), Some(a)) if t > 0. => (1. - a / t) as f32, _ => -1. };
    let swap = match (get("SwapTotal:"), get("SwapFree:")) { (Some(t), Some(f)) if t > 0. => (1. - f / t) as f32, _ => -1. };
    (ram, swap)
}

enum Gpu { Nvidia(String), Intel(String, bool), None }

impl Gpu {
    /// an Intel iGPU next to an NVIDIA card
    fn hybrid(&self) -> bool { matches!(self, Gpu::Intel(_, true)) }
    fn find() -> Self {
        let nvidia = Self::find_nvidia();
        if let Some(i) = Self::find_intel() { return Gpu::Intel(i, nvidia.is_some()); }
        nvidia.map(Gpu::Nvidia).unwrap_or(Gpu::None)
    }
    fn find_nvidia() -> Option<String> {
        if let Ok(rd) = fs::read_dir("/sys/bus/pci/drivers/nvidia") {
            for e in rd.flatten() {
                let p = e.path();
                if p.join("power/runtime_status").exists() && e.file_name().to_string_lossy().contains(':') {
                    return Some(p.to_string_lossy().into_owned());
                }
            }
        }
        None
    }
    fn find_intel() -> Option<String> {
        if let Ok(rd) = fs::read_dir("/sys/class/drm") {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.starts_with("card") && !n.contains('-') && e.path().join("gt_RP0_freq_mhz").exists() {
                    return Some(e.path().to_string_lossy().into_owned());
                }
            }
        }
        None
    }
    fn read(&self) -> f32 {
        match self {
            Gpu::Nvidia(dev) => {
                let st = fs::read_to_string(format!("{dev}/power/runtime_status")).unwrap_or_default();
                if st.trim() == "suspended" { return 0.; }
                Command::new("nvidia-smi").args(["--query-gpu=utilization.gpu", "--format=csv,noheader,nounits"]).output().ok()
                    .and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().and_then(|l| l.trim().parse::<f32>().ok()))
                    .map(|v| v / 100.).unwrap_or(-1.)
            }
            Gpu::Intel(card, _) => {
                let r = |f: &str| fs::read_to_string(format!("{card}/{f}")).ok().and_then(|s| s.trim().parse::<f32>().ok());
                match (r("gt_act_freq_mhz"), r("gt_RP0_freq_mhz")) { (Some(a), Some(m)) if m > 0. => (a / m).clamp(0., 1.), _ => -1. }
            }
            Gpu::None => -1.,
        }
    }
}
