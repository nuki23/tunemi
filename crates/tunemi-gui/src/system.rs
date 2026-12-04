//! Pestaña Sistema: uso de CPU, RAM y gráficas, consumo, batería y apps.
//! Solo se lee mientras esta pestaña está visible (cada 2 s).

use crate::nvidia::{self, GpuSample};
use crate::sysinfo::{self, AppKey, AppTracker, AppUsage, CpuTimes, IntelGpu};
use crate::ui::{bar, card, hbox, label, vbox};
use gtk::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;
use tunemi_core::{detect, ChargeState, Sysfs};

/// Procesos que abren la NVIDIA sin ser "apps que la usan".
const COMPOSITOR: [&str; 3] = ["gnome-shell", "Xwayland", "mutter-x11-fram"];

struct Bar {
    title: gtk::Label,
    value: gtk::Label,
    bar: gtk::LevelBar,
    root: gtk::Box,
}

fn usage_bar(title: &str) -> Bar {
    let root = vbox(6);
    let top = hbox(6);
    let t = label(title, "tm-dim");
    t.set_hexpand(true);
    top.append(&t);
    let value = label("—", "tm-label");
    value.add_css_class("tm-dim");
    value.set_xalign(1.0);
    top.append(&value);
    root.append(&top);
    let b = bar();
    root.append(&b);
    Bar { title: t, value, bar: b, root }
}

struct AppRow {
    root: gtk::Box,
    name: gtk::Label,
    note: gtk::Label,
    usage: gtk::Label,
}

pub struct System {
    pub widget: gtk::ScrolledWindow,
    sysfs: Sysfs,
    proc_root: PathBuf,
    cpu: Bar,
    mem: Bar,
    igpu: Bar,
    dgpu: Bar,
    dgpu_note: gtk::Label,
    watts: gtk::Label,
    watts_note: gtk::Label,
    health: gtk::Label,
    health_note: gtk::Label,
    apps: Vec<AppRow>,
    nvidia_user: gtk::Label,
    holders: gtk::Box,
    holders_busy: Cell<bool>,

    prev_cpu: Cell<Option<CpuTimes>>,
    tracker: RefCell<AppTracker>,
    last: Cell<Option<Instant>>,
    intel: Option<IntelGpu>,
    prev_rc6: Cell<Option<(u64, Instant)>>,
    names: RefCell<HashMap<AppKey, String>>,
    top: RefCell<Vec<AppUsage>>,
    nvml_busy: Cell<bool>,
    page: u64,
    ncpu: u64,
    clk: u64,
}

impl System {
    pub fn new(sysfs: Sysfs) -> Rc<Self> {
        let page = vbox(14);
        page.add_css_class("tm-page");
        let (cols, left, right) = crate::ui::columns();
        page.append(&cols);

        let bars = card("tm-card", 12);
        let cpu = usage_bar("Procesador");
        let mem = usage_bar("Memoria");
        let igpu = usage_bar("Gráfica integrada");
        let dgpu = usage_bar("NVIDIA");
        dgpu.bar.add_css_class("nvidia");
        for b in [&cpu, &mem, &igpu, &dgpu] {
            bars.append(&b.root);
        }
        let dgpu_note = label("La NVIDIA está dormida: no se consulta para no gastar batería.", "tm-note");
        dgpu_note.set_wrap(true);
        bars.append(&dgpu_note);
        left.append(&bars);

        let pair = hbox(8);
        pair.set_homogeneous(true);
        let c1 = card("tm-small", 2);
        c1.append(&label("Consumo ahora", "tm-dim"));
        let watts = label("—", "tm-big");
        c1.append(&watts);
        let watts_note = label("", "tm-note");
        c1.append(&watts_note);
        let c2 = card("tm-small", 2);
        c2.append(&label("Salud de batería", "tm-dim"));
        let health = label("—", "tm-big");
        c2.append(&health);
        let health_note = label("", "tm-note");
        c2.append(&health_note);
        pair.append(&c1);
        pair.append(&c2);
        left.append(&pair);

        let apps_card = card("tm-card", 10);
        apps_card.append(&label("Apps que más consumen", "tm-section"));
        let mut apps = Vec::new();
        for _ in 0..3 {
            let r = hbox(10);
            let texts = vbox(2);
            texts.set_hexpand(true);
            let name = label("", "tm-label");
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let note = label("", "tm-note");
            texts.append(&name);
            texts.append(&note);
            r.append(&texts);
            let usage = label("", "tm-dim");
            usage.set_xalign(1.0);
            usage.set_valign(gtk::Align::Center);
            r.append(&usage);
            apps_card.append(&r);
            apps.push(AppRow { root: r, name, note, usage });
        }
        right.append(&apps_card);

        let nv = card("tm-card", 2);
        nv.append(&label("Usando la NVIDIA", "tm-label"));
        let nvidia_user = label("—", "tm-dim");
        nvidia_user.set_wrap(true);
        nv.append(&nvidia_user);
        right.append(&nv);

        let wake = card("tm-card", 8);
        wake.append(&label("Qué mantiene despierta la NVIDIA", "tm-label"));
        let holders = vbox(6);
        wake.append(&holders);
        let wake_note = label(
            "Procesos con /dev/nvidia* abierto. Tenerlo abierto no basta para despertarla, \
             pero si está activa suele ser por uno de estos.",
            "tm-note",
        );
        wake_note.set_wrap(true);
        wake.append(&wake_note);
        right.append(&wake);

        let foot = label("Estos datos solo se leen mientras esta pestaña está visible", "tm-note");
        foot.set_wrap(true);
        foot.set_margin_start(4);
        left.append(&foot);

        let widget = crate::ui::scroller(&page);

        let intel = IntelGpu::find(&sysfs.path("/"));
        igpu.root.set_visible(intel.is_some());
        let has_dgpu = detect(sysfs.clone()).dgpu().is_some();
        dgpu.root.set_visible(has_dgpu);
        nv.set_visible(has_dgpu);
        wake.set_visible(has_dgpu);
        dgpu_note.set_visible(false);

        Rc::new(Self {
            widget,
            proc_root: sysfs.path("/proc"),
            sysfs,
            cpu,
            mem,
            igpu,
            dgpu,
            dgpu_note,
            watts,
            watts_note,
            health,
            health_note,
            apps,
            nvidia_user,
            holders,
            holders_busy: Cell::new(false),
            prev_cpu: Cell::new(None),
            tracker: RefCell::new(AppTracker::default()),
            last: Cell::new(None),
            intel,
            prev_rc6: Cell::new(None),
            names: RefCell::new(HashMap::new()),
            top: RefCell::new(Vec::new()),
            nvml_busy: Cell::new(false),
            page: sysinfo::page_size(),
            ncpu: std::thread::available_parallelism().map_or(1, |n| n.get() as u64),
            clk: sysinfo::clock_ticks(),
        })
    }

    /// Nombre legible de una app (desde su `.desktop` si existe).
    fn app_name(&self, key: &AppKey) -> String {
        if let Some(n) = self.names.borrow().get(key) {
            return n.clone();
        }
        let name = match key {
            AppKey::Desktop(id) => gio_unix::DesktopAppInfo::new(&format!("{id}.desktop"))
                .map(|a| a.name().to_string())
                .unwrap_or_else(|| id.rsplit('.').next().unwrap_or(id).to_string()),
            AppKey::Snap(s) => gio_unix::DesktopAppInfo::new(&format!("{s}_{s}.desktop"))
                .map(|a| a.name().to_string())
                .unwrap_or_else(|| s.clone()),
            AppKey::Process(p) => p.clone(),
        };
        self.names.borrow_mut().insert(key.clone(), name.clone());
        name
    }

    /// Lectura periódica: solo con la pestaña visible.
    pub fn refresh(self: &Rc<Self>) {
        let now = Instant::now();
        let elapsed = self.last.replace(Some(now)).map(|t| now.duration_since(t));
        // Tras una pausa larga (pestaña oculta), empezar de cero.
        let fresh = elapsed.is_none_or(|e| e.as_secs() > 6);

        // CPU.
        let cpu = sysinfo::read_cpu(&self.proc_root);
        match (self.prev_cpu.get(), cpu) {
            (Some(a), Some(b)) if !fresh => {
                let p = sysinfo::cpu_percent(a, b);
                self.cpu.value.set_label(&format!("{p:.0} %"));
                self.cpu.bar.set_value(f64::from(p) / 100.0);
            }
            _ => self.cpu.value.set_label("…"),
        }
        self.prev_cpu.set(cpu);

        // Memoria.
        if let Some(m) = sysinfo::read_mem(&self.proc_root) {
            let gb = |b: u64| b as f64 / 1e9;
            self.mem.value.set_label(&format!("{:.1} de {:.0} GB", gb(m.used_bytes), gb(m.total_bytes)));
            self.mem.bar.set_value(m.used_bytes as f64 / m.total_bytes.max(1) as f64);
        }

        // Intel: RC6 + frecuencia.
        if let Some(g) = &self.intel {
            let freq = g.freq_mhz();
            let rc6 = g.rc6_ms().map(|v| (v, now));
            let busy = match (self.prev_rc6.get(), rc6) {
                (Some((a, ta)), Some((b, tb))) if !fresh => {
                    sysinfo::intel_busy_percent(a, b, tb.duration_since(ta).as_millis() as u64)
                }
                _ => None,
            };
            self.prev_rc6.set(rc6);
            // 0 MHz = en reposo (RC6): no aporta nada mostrarlo.
            let f = freq.filter(|f| *f > 0).map_or(String::new(), |f| format!("{f} MHz"));
            match busy {
                Some(b) => {
                    self.igpu.value.set_label(&if f.is_empty() { format!("{b:.0} %") } else { format!("{b:.0} % · {f}") });
                    self.igpu.bar.set_value(f64::from(b) / 100.0);
                }
                None => {
                    self.igpu.value.set_label(if f.is_empty() { "…" } else { f.as_str() });
                    self.igpu.bar.set_value(0.0);
                }
            }
        }

        // Batería.
        match detect(self.sysfs.clone()).battery() {
            Some(b) => {
                let w = b.power_watts.filter(|w| *w > 0.05);
                match (b.state, w) {
                    (ChargeState::Discharging, Some(w)) => {
                        self.watts.set_label(&format!("{w:.1} W"));
                        self.watts_note.set_label("Con batería");
                    }
                    (ChargeState::Charging, Some(w)) => {
                        self.watts.set_label(&format!("{w:.1} W"));
                        self.watts_note.set_label("Cargando la batería");
                    }
                    _ => {
                        self.watts.set_label("—");
                        self.watts_note.set_label("Con cargador: no se puede medir");
                    }
                }
                self.health.set_label(&b.health_percent.map_or("—".into(), |h| format!("{h:.0} %")));
                let cycles = b.cycles.map_or(String::new(), |c| format!("{c} ciclos · "));
                self.health_note.set_label(&format!("{cycles}{} % cargada", b.percent));
            }
            None => {
                self.watts.set_label("—");
                self.health.set_label("—");
            }
        }

        // Apps.
        let samples = sysinfo::scan_processes(&self.proc_root, self.page);
        let ticks = elapsed.filter(|_| !fresh).map_or(0, |e| (e.as_secs_f64() * self.clk as f64 * self.ncpu as f64) as u64);
        let usage = self.tracker.borrow_mut().update(&self.proc_root, &samples, ticks);
        // Sin contar esta misma ventana.
        let me = std::process::id();
        *self.top.borrow_mut() = usage.into_iter().filter(|a| !a.pids.contains(&me)).take(8).collect();
        self.update_apps(&[]);

        // NVIDIA: solo si ya está despierta.
        let dgpu = detect(self.sysfs.clone()).dgpu();
        match dgpu {
            None => {}
            Some(g) if !g.is_active() => {
                self.dgpu.title.set_label("NVIDIA");
                self.dgpu.value.set_label("Dormida");
                self.dgpu.bar.set_value(0.0);
                self.dgpu_note.set_visible(true);
                self.nvidia_user.set_label("Ninguna app · ahorrando batería");
                self.set_holders_text("Nada: está dormida.");
            }
            Some(_) => {
                self.dgpu_note.set_visible(false);
                self.sample_nvidia();
                self.load_holders();
            }
        }
    }

    fn set_holders_text(&self, text: &str) {
        while let Some(c) = self.holders.first_child() {
            self.holders.remove(&c);
        }
        self.holders.append(&label(text, "tm-dim"));
    }

    /// Lo pide al daemon (leer los fd de otros procesos requiere root). Solo
    /// con la NVIDIA activa y esta pestaña visible.
    fn load_holders(self: &Rc<Self>) {
        if self.holders_busy.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let r = crate::daemon::nvidia_holders().await;
            let Some(this) = weak.upgrade() else { return };
            this.holders_busy.set(false);
            let list = match r {
                Ok(l) => l,
                Err(e) => return this.set_holders_text(&e),
            };
            if list.is_empty() {
                return this.set_holders_text("Ningún proceso la tiene abierta.");
            }
            while let Some(c) = this.holders.first_child() {
                this.holders.remove(&c);
            }
            const MAX: usize = 5;
            for h in list.iter().take(MAX) {
                let r = hbox(10);
                let n = label(&h.comm, "tm-label");
                n.set_hexpand(true);
                n.set_ellipsize(gtk::pango::EllipsizeMode::End);
                r.append(&n);
                let devs: Vec<&str> = h.devices.iter().map(|d| d.trim_start_matches("/dev/")).collect();
                let d = label(&format!("PID {} · {}", h.pid, devs.join(", ")), "tm-note");
                d.set_xalign(1.0);
                d.set_ellipsize(gtk::pango::EllipsizeMode::Start);
                d.set_max_width_chars(28);
                r.append(&d);
                this.holders.append(&r);
            }
            if list.len() > MAX {
                this.holders.append(&label(&format!("y {} más", list.len() - MAX), "tm-note"));
            }
        });
    }

    fn update_apps(&self, gpu_pids: &[u32]) {
        let top = self.top.borrow();
        for (i, row) in self.apps.iter().enumerate() {
            let Some(a) = top.get(i) else {
                row.root.set_visible(false);
                continue;
            };
            row.root.set_visible(true);
            row.name.set_label(&self.app_name(&a.key));
            let note = if a.pids.iter().any(|p| gpu_pids.contains(p)) {
                "Usando la NVIDIA"
            } else {
                match a.key {
                    AppKey::Process(_) => "Proceso",
                    _ => "Aplicación",
                }
            };
            row.note.set_label(note);
            row.usage.set_label(&format!("CPU {:.0} % · {}", a.cpu_percent, sysinfo::format_bytes(a.rss_bytes)));
        }
    }

    fn sample_nvidia(self: &Rc<Self>) {
        if self.nvml_busy.replace(true) {
            return;
        }
        let sysfs = self.sysfs.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let sample = gio::spawn_blocking(move || nvidia::sample(&sysfs)).await.ok().flatten();
            let Some(this) = weak.upgrade() else { return };
            this.nvml_busy.set(false);
            this.show_nvidia(sample);
        });
    }

    fn show_nvidia(&self, s: Option<GpuSample>) {
        let Some(s) = s else {
            self.dgpu.value.set_label("Activa");
            return;
        };
        if let Some(n) = &s.name {
            self.dgpu.title.set_label(n.trim_start_matches("NVIDIA ").trim_end_matches(" Laptop GPU"));
            self.dgpu.title.set_label(&format!("NVIDIA {}", self.dgpu.title.label()));
        }
        let util = s.util_percent.unwrap_or(0);
        let mem = match (s.mem_used, s.mem_total) {
            (Some(u), Some(t)) => format!(" · {:.1} de {:.0} GB", u as f64 / 1e9, t as f64 / 1e9),
            _ => String::new(),
        };
        self.dgpu.value.set_label(&format!("{util} %{mem}"));
        self.dgpu.bar.set_value(f64::from(util) / 100.0);

        // Qué apps la usan.
        let mut names: Vec<String> = Vec::new();
        for pid in &s.pids {
            let dir = self.proc_root.join(pid.to_string());
            let key = std::fs::read_to_string(dir.join("cgroup"))
                .ok()
                .and_then(|c| sysinfo::app_from_cgroup(&c))
                .or_else(|| std::fs::read_to_string(dir.join("comm")).ok().map(|c| AppKey::Process(c.trim().to_string())));
            // El compositor siempre la tiene abierta: no cuenta como "usarla".
            if matches!(&key, Some(AppKey::Process(p)) if COMPOSITOR.contains(&p.as_str())) {
                continue;
            }
            if let Some(k) = key {
                let n = self.app_name(&k);
                if !names.contains(&n) {
                    names.push(n);
                }
            }
        }
        self.nvidia_user.set_label(&if names.is_empty() {
            "Ninguna app (despierta por otro motivo)".to_string()
        } else {
            names.join(", ")
        });
        let pids: Vec<u32> = s
            .pids
            .iter()
            .copied()
            .filter(|pid| {
                let comm = std::fs::read_to_string(self.proc_root.join(pid.to_string()).join("comm")).unwrap_or_default();
                !COMPOSITOR.contains(&comm.trim())
            })
            .collect();
        self.update_apps(&pids);
    }
}
