//! Lecturas de uso del sistema sin privilegios: /proc y sysfs de la Intel.
//! Solo se llaman mientras la pestaña Sistema está visible.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

fn read(p: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(p).ok()
}

/// Contadores acumulados de /proc/stat (línea "cpu").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuTimes {
    pub total: u64,
    pub idle: u64,
}

pub fn read_cpu(proc_root: &Path) -> Option<CpuTimes> {
    let stat = read(proc_root.join("stat"))?;
    let line = stat.lines().find(|l| l.starts_with("cpu "))?;
    let v: Vec<u64> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    if v.len() < 4 {
        return None;
    }
    // user nice system idle iowait irq softirq steal (guest ya va incluido en user).
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    let total = v.iter().take(8).sum();
    Some(CpuTimes { total, idle })
}

pub fn cpu_percent(prev: CpuTimes, now: CpuTimes) -> f32 {
    let dt = now.total.saturating_sub(prev.total);
    if dt == 0 {
        return 0.0;
    }
    let busy = dt.saturating_sub(now.idle.saturating_sub(prev.idle));
    (busy as f32 / dt as f32 * 100.0).clamp(0.0, 100.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mem {
    pub total_bytes: u64,
    pub used_bytes: u64,
}

pub fn read_mem(proc_root: &Path) -> Option<Mem> {
    let info = read(proc_root.join("meminfo"))?;
    let field = |name: &str| -> Option<u64> {
        info.lines()
            .find(|l| l.starts_with(name))?
            .split_whitespace()
            .nth(1)?
            .parse::<u64>()
            .ok()
            .map(|kb| kb * 1024)
    };
    let total = field("MemTotal:")?;
    let avail = field("MemAvailable:")?;
    Some(Mem { total_bytes: total, used_bytes: total.saturating_sub(avail) })
}

/// A qué app pertenece un proceso, según su cgroup (GNOME lanza cada app en
/// un scope `app-gnome-<id>-<pid>.scope`; Flatpak y Snap tienen el suyo).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AppKey {
    /// Id de escritorio (`org.mozilla.firefox`), para buscar su `.desktop`.
    Desktop(String),
    /// Snap: nombre del paquete.
    Snap(String),
    /// Sin app: se agrupa por nombre de proceso.
    Process(String),
}

/// Deshace el escape de systemd (`\x2d` → `-`).
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("\\x") {
        out.push_str(&rest[..i]);
        let hex = rest.get(i + 2..i + 4).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(b) => {
                out.push(b as char);
                rest = &rest[i + 4..];
            }
            None => {
                out.push_str("\\x");
                rest = &rest[i + 2..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Extrae la app del contenido de /proc/<pid>/cgroup.
///
/// Formato XDG: `app[-<lanzador>]-<id>[-<sufijo>].scope`. Los `-` del id van
/// escapados (`\x2d`), así que se separa antes de quitar el escape.
pub fn app_from_cgroup(cgroup: &str) -> Option<AppKey> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    let unit = path.rsplit('/').find(|seg| seg.ends_with(".scope") || seg.ends_with(".service"))?;
    let name = unit.strip_suffix(".scope").or_else(|| unit.strip_suffix(".service"))?;
    if let Some(rest) = name.strip_prefix("snap.") {
        return rest.split('.').next().map(|s| AppKey::Snap(unescape(s)));
    }
    let rest = name.strip_prefix("app-")?;
    let rest = rest.split_once('@').map_or(rest, |(id, _)| id);
    let mut parts: Vec<&str> = rest.split('-').collect();
    // Sufijo: pid o id aleatorio en hexadecimal.
    if parts.len() > 1 && parts.last().is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_hexdigit())) {
        parts.pop();
    }
    let id = match parts.as_slice() {
        [] => return None,
        [id] => *id,
        [_launcher, id @ ..] => return Some(AppKey::Desktop(unescape(&id.join("-")))),
    };
    (!id.is_empty()).then(|| AppKey::Desktop(unescape(id)))
}

#[derive(Debug, Clone)]
pub struct ProcSample {
    pub pid: u32,
    /// Tiempo de CPU acumulado (utime + stime), en ticks.
    pub ticks: u64,
    pub start_time: u64,
    pub rss_bytes: u64,
    pub comm: String,
}

/// Campos de /proc/<pid>/stat que nos interesan.
pub fn parse_stat(stat: &str) -> Option<(String, u64, u64)> {
    // comm va entre paréntesis y puede contener espacios o paréntesis.
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let comm = stat.get(open + 1..close)?.to_string();
    let rest: Vec<&str> = stat.get(close + 2..)?.split_whitespace().collect();
    // Tras comm: state(0) ... utime(11) stime(12) ... starttime(19).
    let utime: u64 = rest.get(11)?.parse().ok()?;
    let stime: u64 = rest.get(12)?.parse().ok()?;
    let start: u64 = rest.get(19)?.parse().ok()?;
    Some((comm, utime + stime, start))
}

pub fn page_size() -> u64 {
    // SAFETY: sysconf no tiene precondiciones.
    let v = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if v > 0 { v as u64 } else { 4096 }
}

pub fn clock_ticks() -> u64 {
    // SAFETY: sysconf no tiene precondiciones.
    let v = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if v > 0 { v as u64 } else { 100 }
}

pub fn scan_processes(proc_root: &Path, page: u64) -> Vec<ProcSample> {
    let Ok(dir) = fs::read_dir(proc_root) else { return Vec::new() };
    dir.flatten()
        .filter_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            let base = e.path();
            let (comm, ticks, start_time) = parse_stat(&read(base.join("stat"))?)?;
            let rss_pages: u64 = read(base.join("statm"))?.split_whitespace().nth(1)?.parse().ok()?;
            Some(ProcSample { pid, ticks, start_time, rss_bytes: rss_pages * page, comm })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppUsage {
    pub key: AppKey,
    /// Porcentaje del total de la CPU (todas las CPU = 100 %).
    pub cpu_percent: f32,
    pub rss_bytes: u64,
    pub pids: Vec<u32>,
}

/// Recuerda el muestreo anterior para calcular el uso de CPU por app.
#[derive(Default)]
pub struct AppTracker {
    prev: HashMap<(u32, u64), u64>,
    /// Caché de la app de cada proceso (por pid + hora de inicio).
    keys: HashMap<(u32, u64), AppKey>,
}

impl AppTracker {
    /// Uso por app desde el muestreo anterior. `elapsed_ticks` = ticks de reloj
    /// transcurridos por CPU × número de CPU.
    pub fn update(&mut self, proc_root: &Path, samples: &[ProcSample], elapsed_ticks: u64) -> Vec<AppUsage> {
        let mut by_app: HashMap<AppKey, AppUsage> = HashMap::new();
        let mut next_prev = HashMap::with_capacity(samples.len());
        let mut next_keys = HashMap::with_capacity(samples.len());
        for s in samples {
            let id = (s.pid, s.start_time);
            let key = self.keys.remove(&id).unwrap_or_else(|| {
                read(proc_root.join(s.pid.to_string()).join("cgroup"))
                    .and_then(|c| app_from_cgroup(&c))
                    .unwrap_or_else(|| AppKey::Process(s.comm.clone()))
            });
            let delta = self.prev.get(&id).map_or(0, |p| s.ticks.saturating_sub(*p));
            let e = by_app.entry(key.clone()).or_insert_with(|| AppUsage {
                key: key.clone(),
                cpu_percent: 0.0,
                rss_bytes: 0,
                pids: Vec::new(),
            });
            if elapsed_ticks > 0 {
                e.cpu_percent += delta as f32 / elapsed_ticks as f32 * 100.0;
            }
            e.rss_bytes += s.rss_bytes;
            e.pids.push(s.pid);
            next_prev.insert(id, s.ticks);
            next_keys.insert(id, key);
        }
        self.prev = next_prev;
        self.keys = next_keys;
        let mut v: Vec<AppUsage> = by_app.into_values().collect();
        v.sort_by(|a, b| {
            b.cpu_percent
                .partial_cmp(&a.cpu_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(b.rss_bytes.cmp(&a.rss_bytes))
        });
        v
    }
}

/// Gráfica integrada Intel: uso a partir de la residencia en RC6 (tiempo en
/// reposo) y frecuencia actual. Archivos legibles por cualquiera.
pub struct IntelGpu {
    card: PathBuf,
    rc6: Option<PathBuf>,
}

impl IntelGpu {
    pub fn find(sys_root: &Path) -> Option<Self> {
        let drm = sys_root.join("sys/class/drm");
        let mut cards: Vec<PathBuf> = fs::read_dir(drm)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                n.starts_with("card") && !n.contains('-')
            })
            .collect();
        cards.sort();
        let card = cards
            .into_iter()
            .find(|c| read(c.join("device/vendor")).is_some_and(|v| v.trim() == "0x8086"))?;
        let rc6_enabled = read(card.join("power/rc6_enable")).is_none_or(|v| v.trim() != "0");
        let rc6 = [card.join("gt/gt0/rc6_residency_ms"), card.join("power/rc6_residency_ms")]
            .into_iter()
            .find(|p| p.exists())
            .filter(|_| rc6_enabled);
        Some(Self { card, rc6 })
    }

    pub fn freq_mhz(&self) -> Option<u32> {
        [self.card.join("gt_act_freq_mhz"), self.card.join("gt/gt0/rps_act_freq_mhz")]
            .iter()
            .find_map(|p| read(p)?.trim().parse().ok())
    }

    pub fn rc6_ms(&self) -> Option<u64> {
        read(self.rc6.as_ref()?)?.trim().parse().ok()
    }
}

/// Uso de la Intel entre dos lecturas de RC6, con su tiempo real transcurrido.
pub fn intel_busy_percent(prev_rc6_ms: u64, now_rc6_ms: u64, elapsed_ms: u64) -> Option<f32> {
    if elapsed_ms == 0 || now_rc6_ms < prev_rc6_ms {
        return None;
    }
    let idle = (now_rc6_ms - prev_rc6_ms) as f32 / elapsed_ms as f32;
    Some(((1.0 - idle) * 100.0).clamp(0.0, 100.0))
}

/// "1.4 GB", "620 MB".
pub fn format_bytes(b: u64) -> String {
    let gb = b as f64 / 1e9;
    if gb >= 1.0 {
        format!("{gb:.1} GB")
    } else {
        format!("{:.0} MB", b as f64 / 1e6)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_and_mem() {
        let d = std::env::temp_dir().join(format!("tunemi-sysinfo-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("stat"), "cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 1 2 3 4\n").unwrap();
        let a = read_cpu(&d).unwrap();
        assert_eq!(a, CpuTimes { total: 1000, idle: 850 });
        fs::write(d.join("stat"), "cpu  200 0 100 1000 50 0 0 0 0 0\n").unwrap();
        let b = read_cpu(&d).unwrap();
        // 350 ticks, 200 de reposo → 150 ocupados = 42,9 %.
        assert!((cpu_percent(a, b) - 42.857).abs() < 0.01);

        fs::write(d.join("meminfo"), "MemTotal:       32000000 kB\nMemFree: 1 kB\nMemAvailable:   22000000 kB\n").unwrap();
        let m = read_mem(&d).unwrap();
        assert_eq!(m.total_bytes, 32_000_000 * 1024);
        assert_eq!(m.used_bytes, 10_000_000 * 1024);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn parses_stat_with_odd_comm() {
        let s = "1234 (Web Content (x)) S 1 2 3 4 5 6 7 8 9 10 300 200 0 0 20 0 30 0 98765 1000 50";
        assert_eq!(parse_stat(s), Some(("Web Content (x)".into(), 500, 98765)));
    }

    #[test]
    fn apps_from_cgroups() {
        let c = |p: &str| app_from_cgroup(&format!("0::{p}\n"));
        let base = "/user.slice/user-1000.slice/user@1000.service/app.slice";
        assert_eq!(
            c(&format!("{base}/app-gnome-org.mozilla.firefox-4321.scope")),
            Some(AppKey::Desktop("org.mozilla.firefox".into()))
        );
        assert_eq!(
            c(&format!("{base}/app-gnome-android\\x2dstudio-777.scope")),
            Some(AppKey::Desktop("android-studio".into()))
        );
        assert_eq!(
            c(&format!("{base}/app-flatpak-com.spotify.Client-12345.scope")),
            Some(AppKey::Desktop("com.spotify.Client".into()))
        );
        assert_eq!(
            c(&format!("{base}/app-gnome-steam-9a8b7c.scope")),
            Some(AppKey::Desktop("steam".into()))
        );
        assert_eq!(
            c(&format!("{base}/snap.firefox.firefox-0b8f2c1e-1111-2222-3333-444455556666.scope")),
            Some(AppKey::Snap("firefox".into()))
        );
        assert_eq!(
            c(&format!("{base}/app-com.google.Chrome-5683.scope")),
            Some(AppKey::Desktop("com.google.Chrome".into()))
        );
        assert_eq!(
            c(&format!("{base}/app-gnome-google\\x2dchrome-5683.scope")),
            Some(AppKey::Desktop("google-chrome".into()))
        );
        assert_eq!(
            c(&format!("{base}/app-gnome-org.gnome.Evolution\\x2dalarm\\x2dnotify-4318.scope")),
            Some(AppKey::Desktop("org.gnome.Evolution-alarm-notify".into()))
        );
        assert_eq!(c(&format!("{base}/ptyxis-spawn-c446528a-dcf0.scope")), None);
        assert_eq!(c("/system.slice/cron.service"), None);
        assert_eq!(c("/user.slice/user-1000.slice/session-2.scope"), None);
    }

    #[test]
    fn tracker_groups_and_ranks() {
        let d = std::env::temp_dir().join(format!("tunemi-tracker-{}", std::process::id()));
        for (pid, cg) in [(10, "app-gnome-firefox-10.scope"), (11, "app-gnome-firefox-10.scope"), (20, "x.service")] {
            fs::create_dir_all(d.join(pid.to_string())).unwrap();
            fs::write(d.join(format!("{pid}/cgroup")), format!("0::/user.slice/a/app.slice/{cg}\n")).unwrap();
        }
        let s = |pid, ticks, comm: &str| ProcSample { pid, ticks, start_time: 1, rss_bytes: 1_000_000, comm: comm.into() };
        let mut t = AppTracker::default();
        let first = t.update(&d, &[s(10, 100, "firefox"), s(11, 50, "Web Content"), s(20, 10, "cron")], 0);
        assert!(first.iter().all(|a| a.cpu_percent == 0.0));
        let v = t.update(&d, &[s(10, 140, "firefox"), s(11, 70, "Web Content"), s(20, 15, "cron")], 1000);
        assert_eq!(v[0].key, AppKey::Desktop("firefox".into()));
        assert!((v[0].cpu_percent - 6.0).abs() < 0.01);
        assert_eq!(v[0].rss_bytes, 2_000_000);
        assert_eq!(v[1].key, AppKey::Process("cron".into()));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn intel_from_rc6() {
        assert!((intel_busy_percent(1000, 2800, 2000).unwrap() - 10.0).abs() < 0.001);
        assert_eq!(intel_busy_percent(1000, 3000, 2000), Some(0.0));
        assert_eq!(intel_busy_percent(1000, 900, 2000), None);

        let d = std::env::temp_dir().join(format!("tunemi-intel-{}", std::process::id()));
        let w = |rel: &str, v: &str| {
            let p = d.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, v).unwrap();
        };
        w("sys/class/drm/card0/device/vendor", "0x10de\n");
        w("sys/class/drm/card1/device/vendor", "0x8086\n");
        w("sys/class/drm/card1/gt_act_freq_mhz", "350\n");
        w("sys/class/drm/card1/gt/gt0/rc6_residency_ms", "417090\n");
        let g = IntelGpu::find(&d).unwrap();
        assert_eq!(g.freq_mhz(), Some(350));
        assert_eq!(g.rc6_ms(), Some(417090));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn bytes() {
        assert_eq!(format_bytes(1_400_000_000), "1.4 GB");
        assert_eq!(format_bytes(620_000_000), "620 MB");
    }
}
