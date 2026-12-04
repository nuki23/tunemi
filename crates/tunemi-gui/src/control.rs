//! Pestaña Control: modos, temperaturas, ventiladores, teclado, batería,
//! gráfica y automatizaciones. Se refresca cada 2 s solo con la ventana
//! abierta y esta pestaña visible. Todo cambio va al daemon.

use crate::daemon::{self, FanCurves};
use crate::fancurve::{self, Editor};
use crate::nvidia;
use crate::style::KEYBOARD_COLORS;
use crate::ui::{self, card, hbox, label, segmented, vbox};
use adw::prelude::*;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;
use std::time::Duration;
use tunemi_core::control::{format_color, parse_color, BoostMode, GpuMode, Rgb, RgbMode};
use tunemi_core::{detect, Capabilities, Profile, Status, Sysfs};

const MODES: [Profile; 3] = [Profile::Quiet, Profile::Balanced, Profile::Performance];
const EFFECTS: [(RgbMode, &str); 4] = [
    (RgbMode::Static, "Estático"),
    (RgbMode::Breathing, "Respirar"),
    (RgbMode::Cycle, "Ciclo"),
    (RgbMode::Strobe, "Estrobo"),
];
const BATTERY_CARE: u8 = 80;
const BOOST_MODES: [BoostMode; 3] = [BoostMode::Auto, BoostMode::Always, BoostMode::Off];
const APPLY_DELAY: Duration = Duration::from_millis(700);

pub struct Control {
    pub widget: gtk::ScrolledWindow,
    toasts: adw::ToastOverlay,
    sysfs: Sysfs,
    caps: Capabilities,
    /// Evita que los cambios hechos por el refresco disparen llamadas al daemon.
    updating: Cell<bool>,
    profile: Cell<Option<Profile>>,
    nvml_busy: Cell<bool>,

    modes: Vec<(Profile, gtk::ToggleButton)>,
    cpu_temp: gtk::Label,
    cpu_fan: gtk::Label,
    gpu_card: gtk::Box,
    gpu_temp: gtk::Label,
    gpu_fan: gtk::Label,

    fan_card: gtk::Box,
    fan_auto: gtk::ToggleButton,
    fan_custom: gtk::ToggleButton,
    fan_desc: gtk::Label,
    fan_lockout: gtk::Box,
    fan_lockout_label: gtk::Label,
    fan_capture: gtk::Box,
    fan_capture_btn: gtk::Button,
    fan_editor_box: gtk::Box,
    fan_area: gtk::DrawingArea,
    fan_rows: Vec<(gtk::Label, gtk::Scale, gtk::Label)>,
    fan_note: gtk::Label,
    editor: Rc<RefCell<Option<Editor>>>,
    curves: RefCell<FanCurves>,
    apply_source: RefCell<Option<glib::SourceId>>,

    kb_scale: gtk::Scale,
    kb_value: gtk::Label,
    kb_busy: Cell<bool>,
    effects: Vec<(RgbMode, gtk::ToggleButton)>,
    colors: Vec<([u8; 3], gtk::Button)>,
    rgb: Cell<Option<Rgb>>,

    battery_switch: gtk::Switch,

    gpu_row: gtk::Box,
    boost_box: gtk::Box,
    boost_state: gtk::Label,
    boost_reason: gtk::Label,
    boost_btns: Vec<(BoostMode, gtk::ToggleButton)>,
    boost_busy: Cell<bool>,
    gpu_eco: gtk::ToggleButton,
    gpu_hybrid: gtk::ToggleButton,
    gpu_note: gtk::Box,
    gpu_note_label: gtk::Label,
    gpu_pending: Cell<Option<GpuMode>>,
    gpu_current: Cell<Option<GpuMode>>,
}

/// Íconos del diseño (hoja, balanza, rayo) en una cuadrícula de 24 px,
/// trazados con el color del texto del botón.
fn mode_icon(profile: Profile) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::new();
    a.set_content_width(18);
    a.set_content_height(18);
    a.set_halign(gtk::Align::Center);
    a.set_draw_func(move |area, cr, w, h| {
        let c = area.color();
        cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), c.alpha().into());
        cr.scale(f64::from(w) / 24.0, f64::from(h) / 24.0);
        cr.set_line_width(2.0);
        cr.set_line_join(gtk::cairo::LineJoin::Round);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        match profile {
            Profile::Quiet => {
                cr.move_to(5.0, 19.0);
                cr.rel_curve_to(0.0, -8.0, 6.0, -14.0, 15.0, -14.0);
                cr.rel_curve_to(0.0, 9.0, -6.0, 15.0, -14.0, 15.0);
                cr.close_path();
                cr.move_to(5.0, 19.0);
                cr.rel_line_to(7.0, -7.0);
            }
            Profile::Balanced => {
                cr.move_to(12.0, 3.0);
                cr.line_to(12.0, 21.0);
                cr.move_to(5.0, 7.0);
                cr.line_to(19.0, 7.0);
                for x in [5.0, 19.0] {
                    cr.move_to(x, 7.0);
                    cr.line_to(x - 3.0, 14.0);
                    cr.line_to(x + 3.0, 14.0);
                    cr.close_path();
                }
            }
            Profile::Performance => {
                cr.move_to(13.0, 2.0);
                for (x, y) in [(4.0, 14.0), (11.0, 14.0), (10.0, 22.0), (19.0, 10.0), (12.0, 10.0)] {
                    cr.line_to(x, y);
                }
                cr.close_path();
            }
        }
        let _ = cr.stroke();
    });
    a
}

fn mode_button(profile: Profile) -> gtk::ToggleButton {
    let b = vbox(6);
    b.set_valign(gtk::Align::Center);
    b.append(&mode_icon(profile));
    let l = gtk::Label::new(Some(profile.label()));
    b.append(&l);
    let t = gtk::ToggleButton::builder().child(&b).hexpand(true).build();
    t.add_css_class("tm-mode");
    t
}

fn temp_card(title: &str) -> (gtk::Box, gtk::Label, gtk::Label) {
    let c = card("tm-small", 2);
    c.set_hexpand(true);
    let top = hbox(6);
    let t = label(title, "tm-dim");
    t.set_hexpand(true);
    top.append(&t);
    let big = label("—", "tm-big");
    big.set_xalign(1.0);
    top.append(&big);
    c.append(&top);
    let fan = label("Ventilador — RPM", "tm-note");
    c.append(&fan);
    (c, big, fan)
}

fn kb_level(v: u32, max: u32) -> String {
    if max == 3 {
        ["Off", "Bajo", "Medio", "Alto"][v.min(3) as usize].to_string()
    } else if v == 0 {
        "Off".to_string()
    } else {
        format!("{v}/{max}")
    }
}

impl Control {
    pub fn new(toasts: adw::ToastOverlay, sysfs: Sysfs) -> Rc<Self> {
        let laptop = detect(sysfs.clone());
        let caps = laptop.capabilities();
        let status = laptop.status();

        let page = vbox(14);
        page.add_css_class("tm-page");
        let (cols, left, right) = ui::columns();
        page.append(&cols);

        // Modos.
        let modes_box = hbox(8);
        modes_box.set_homogeneous(true);
        let mut modes = Vec::new();
        for p in MODES {
            if !caps.profiles.contains(&p) {
                continue;
            }
            let b = mode_button(p);
            if let Some((_, first)) = modes.first() {
                b.set_group(Some(first));
            }
            modes_box.append(&b);
            modes.push((p, b));
        }
        modes_box.set_visible(!modes.is_empty());
        left.append(&modes_box);

        // Temperaturas.
        let temps = hbox(8);
        temps.set_homogeneous(true);
        let (cpu_card, cpu_temp, cpu_fan) = temp_card("CPU");
        let (gpu_card, gpu_temp, gpu_fan) = temp_card("NVIDIA");
        temps.append(&cpu_card);
        temps.append(&gpu_card);
        left.append(&temps);

        // Ventiladores.
        let fan_card = card("tm-card", 12);
        let head = hbox(8);
        let title = label("Ventiladores", "tm-label");
        title.set_hexpand(true);
        head.append(&title);
        let (seg, fan_btns) = segmented(&["Del modo", "Mi curva"], false);
        head.append(&seg);
        fan_card.append(&head);

        let fan_lockout = hbox(10);
        let fan_lockout_label = label("", "tm-warn");
        fan_lockout_label.set_wrap(true);
        fan_lockout_label.set_hexpand(true);
        fan_lockout.append(&fan_lockout_label);
        let reactivate = gtk::Button::with_label("Reactivar");
        reactivate.add_css_class("tm-button");
        reactivate.set_valign(gtk::Align::Center);
        fan_lockout.append(&reactivate);
        fan_lockout.set_visible(false);
        fan_card.append(&fan_lockout);

        let fan_desc = label(
            "Los ventiladores usan la curva de ASUS del modo elegido y suben o bajan con la temperatura.",
            "tm-dim",
        );
        fan_desc.set_wrap(true);
        fan_card.append(&fan_desc);

        let fan_capture = vbox(8);
        let cap_text = label(
            "Para editar la curva hace falta conocer la curva de fábrica de cada modo (es el mínimo permitido). \
             Se lee una sola vez.",
            "tm-dim",
        );
        cap_text.set_wrap(true);
        fan_capture.append(&cap_text);
        let fan_capture_btn = gtk::Button::with_label("Leer curvas de fábrica");
        fan_capture_btn.add_css_class("tm-button");
        fan_capture_btn.set_halign(gtk::Align::Start);
        fan_capture.append(&fan_capture_btn);
        fan_capture.set_visible(false);
        fan_card.append(&fan_capture);

        let fan_editor_box = vbox(10);
        let inset = card("tm-inset", 4);
        let fan_area = gtk::DrawingArea::new();
        fan_area.set_content_height(120);
        fan_area.set_hexpand(true);
        inset.append(&fan_area);
        let axis = hbox(0);
        axis.set_homogeneous(true);
        for (i, t) in ["40°", "60°", "80°", "95°"].iter().enumerate() {
            let l = label(t, "tm-note");
            l.set_xalign(match i {
                0 => 0.0,
                3 => 1.0,
                1 => 0.33,
                _ => 0.66,
            });
            axis.append(&l);
        }
        inset.append(&axis);
        fan_editor_box.append(&inset);
        let mut fan_rows = Vec::new();
        for _ in 0..fancurve::N {
            let r = hbox(10);
            let t = label("", "tm-dim");
            t.set_width_chars(4);
            r.append(&t);
            let s = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
            s.set_draw_value(false);
            s.set_hexpand(true);
            s.add_css_class("tm-scale");
            r.append(&s);
            let v = label("", "tm-label");
            v.set_width_chars(5);
            v.set_xalign(1.0);
            r.append(&v);
            fan_editor_box.append(&r);
            fan_rows.push((t, s, v));
        }
        let foot = hbox(10);
        let fan_note = label("", "tm-note");
        fan_note.set_wrap(true);
        fan_note.set_hexpand(true);
        foot.append(&fan_note);
        let reset = gtk::Button::with_label("Restablecer");
        reset.add_css_class("tm-button");
        reset.set_valign(gtk::Align::Center);
        foot.append(&reset);
        fan_editor_box.append(&foot);
        fan_editor_box.set_visible(false);
        fan_card.append(&fan_editor_box);
        fan_card.set_visible(caps.fan_curves);
        left.append(&fan_card);

        // Teclado.
        let kb_card = card("tm-card", 12);
        let kb_top = hbox(12);
        let kb_icon = gtk::Image::from_icon_name("input-keyboard-symbolic");
        kb_icon.set_pixel_size(20);
        kb_icon.add_css_class("tm-dim");
        kb_top.append(&kb_icon);
        let kb_max = status.keyboard.as_ref().map_or(3, |k| k.max_brightness.max(1));
        let kb_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, f64::from(kb_max), 1.0);
        kb_scale.set_draw_value(false);
        kb_scale.set_hexpand(true);
        kb_scale.set_round_digits(0);
        kb_scale.add_css_class("tm-scale");
        kb_top.append(&kb_scale);
        let kb_value = label("", "tm-label");
        kb_value.set_width_chars(6);
        kb_value.set_xalign(1.0);
        kb_top.append(&kb_value);
        kb_card.append(&kb_top);
        let (eff_box, eff_btns) = segmented(&EFFECTS.map(|(_, l)| l), true);
        let effects: Vec<(RgbMode, gtk::ToggleButton)> =
            EFFECTS.iter().map(|(m, _)| *m).zip(eff_btns).collect();
        let colors_box = hbox(0);
        colors_box.set_homogeneous(true);
        let mut colors = Vec::new();
        for (name, hex) in KEYBOARD_COLORS {
            let b = gtk::Button::new();
            b.add_css_class("tm-color");
            b.add_css_class(&format!("c-{}", name.to_lowercase()));
            b.set_tooltip_text(Some(name));
            b.set_halign(gtk::Align::Center);
            colors_box.append(&b);
            colors.push((parse_color(hex).unwrap_or([255; 3]), b));
        }
        eff_box.set_visible(caps.keyboard_rgb);
        colors_box.set_visible(caps.keyboard_rgb);
        kb_card.append(&eff_box);
        kb_card.append(&colors_box);
        kb_card.set_visible(caps.keyboard_backlight);
        right.append(&kb_card);

        // Batería.
        let battery_switch = gtk::Switch::new();
        let battery_row = ui::row(&format!("Cuidar batería ({BATTERY_CARE} %)"), &battery_switch);
        battery_row.set_visible(caps.battery_limit);
        right.append(&battery_row);

        // Gráfica: Ahorro/Híbrido y Dynamic Boost.
        let gpu_card = card("tm-card", 10);
        let (gpu_seg, gpu_btns) = segmented(&["Ahorro", "Híbrido"], false);
        let gpu_row = hbox(12);
        let gt = label("Gráfica", "tm-label");
        gt.set_hexpand(true);
        gpu_row.append(&gt);
        gpu_row.append(&gpu_seg);
        gpu_row.set_visible(status.gpu_switch.is_some());
        gpu_card.append(&gpu_row);
        let gpu_note = hbox(10);
        let gpu_note_label = label("", "tm-note");
        gpu_note_label.set_wrap(true);
        gpu_note_label.set_hexpand(true);
        gpu_note.append(&gpu_note_label);
        let reboot_btn = gtk::Button::with_label("Reiniciar ahora");
        reboot_btn.add_css_class("tm-button");
        reboot_btn.set_valign(gtk::Align::Center);
        gpu_note.append(&reboot_btn);
        gpu_note.set_visible(false);
        gpu_card.append(&gpu_note);

        let boost_box = vbox(8);
        let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
        sep.add_css_class("tm-sep");
        sep.set_visible(status.gpu_switch.is_some());
        boost_box.append(&sep);
        let bh = hbox(8);
        let bt = label("Dynamic Boost", "tm-label");
        bt.set_hexpand(true);
        bh.append(&bt);
        let boost_state = label("—", "tm-badge");
        boost_state.set_valign(gtk::Align::Center);
        bh.append(&boost_state);
        boost_box.append(&bh);
        let bx = label(
            "Más FPS pasando energía del procesador a la gráfica. \
             Mantiene la NVIDIA despierta y gasta batería.",
            "tm-note",
        );
        bx.set_wrap(true);
        boost_box.append(&bx);
        let boost_reason = label("", "tm-dim");
        boost_reason.set_wrap(true);
        boost_box.append(&boost_reason);
        let adv = hbox(12);
        let at = label("Avanzado", "tm-dim");
        at.set_hexpand(true);
        adv.append(&at);
        let (boost_seg, boost_btns) = segmented(&BOOST_MODES.map(|m| m.label()), false);
        adv.append(&boost_seg);
        boost_box.append(&adv);
        boost_box.set_visible(false);
        gpu_card.append(&boost_box);
        gpu_card.set_visible(status.gpu_switch.is_some() || status.dgpu.is_some());
        right.append(&gpu_card);

        // Automático (paso 6).
        let auto = card("tm-card", 0);
        auto.set_css_classes(&["tm-card"]);
        let auto_title = label("Automático", "tm-section");
        auto_title.set_margin_bottom(4);
        auto.append(&auto_title);
        for (title, sub) in [
            ("Según el cargador", "Silencioso con batería, Equilibrado al enchufar"),
            ("Modo juego", "Turbo al abrir un juego, y vuelta al cerrarlo"),
        ] {
            let r = hbox(12);
            r.set_margin_top(8);
            r.set_margin_bottom(4);
            let texts = vbox(2);
            texts.set_hexpand(true);
            let tl = hbox(8);
            tl.append(&label(title, "tm-label"));
            let badge = label("Próximamente", "tm-badge");
            badge.set_valign(gtk::Align::Center);
            tl.append(&badge);
            texts.append(&tl);
            let s = label(sub, "tm-note");
            s.set_wrap(true);
            texts.append(&s);
            r.append(&texts);
            let sw = gtk::Switch::new();
            sw.set_sensitive(false);
            sw.set_valign(gtk::Align::Center);
            r.append(&sw);
            auto.append(&r);
        }
        right.append(&auto);

        let foot = label("Esc para cerrar · F5 cambia el modo", "tm-note");
        foot.set_margin_start(4);
        left.append(&foot);

        let widget = ui::scroller(&page);

        let this = Rc::new(Self {
            widget,
            toasts,
            sysfs,
            caps,
            updating: Cell::new(false),
            profile: Cell::new(None),
            nvml_busy: Cell::new(false),
            modes,
            cpu_temp,
            cpu_fan,
            gpu_card,
            gpu_temp,
            gpu_fan,
            fan_card,
            fan_auto: fan_btns[0].clone(),
            fan_custom: fan_btns[1].clone(),
            fan_desc,
            fan_lockout,
            fan_lockout_label,
            fan_capture,
            fan_capture_btn,
            fan_editor_box,
            fan_area,
            fan_rows,
            fan_note,
            editor: Rc::new(RefCell::new(None)),
            curves: RefCell::new(FanCurves::default()),
            apply_source: RefCell::new(None),
            kb_scale,
            kb_value,
            kb_busy: Cell::new(false),
            effects,
            colors,
            rgb: Cell::new(None),
            battery_switch,
            gpu_row,
            boost_box,
            boost_state,
            boost_reason,
            boost_btns: BOOST_MODES.into_iter().zip(boost_btns).collect(),
            boost_busy: Cell::new(false),
            gpu_eco: gpu_btns[0].clone(),
            gpu_hybrid: gpu_btns[1].clone(),
            gpu_note,
            gpu_note_label,
            gpu_pending: Cell::new(None),
            gpu_current: Cell::new(None),
        });
        this.connect(&reactivate, &reset, &reboot_btn);
        this.setup_drawing();
        this.apply_status(&status);
        this.load_daemon();
        this
    }

    fn toast(&self, msg: &str) {
        self.toasts.add_toast(adw::Toast::new(msg));
    }

    /// Ejecuta una llamada al daemon; si falla, muestra el error y refresca.
    fn run(self: &Rc<Self>, fut: impl Future<Output = Result<(), String>> + 'static) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if let Err(e) = fut.await {
                if let Some(this) = weak.upgrade() {
                    this.toast(&e);
                    this.refresh();
                }
            }
        });
    }

    fn connect(self: &Rc<Self>, reactivate: &gtk::Button, reset: &gtk::Button, reboot_btn: &gtk::Button) {
        for (p, b) in &self.modes {
            let (weak, p) = (Rc::downgrade(self), *p);
            b.connect_toggled(move |b| {
                let Some(this) = weak.upgrade() else { return };
                if this.updating.get() || !b.is_active() {
                    return;
                }
                this.run(async move { daemon::call("SetMode", &(p.kernel_name(),)).await });
            });
        }

        // Ventiladores.
        let weak = Rc::downgrade(self);
        self.fan_auto.connect_toggled(move |b| {
            let Some(this) = weak.upgrade() else { return };
            if this.updating.get() || !b.is_active() {
                return;
            }
            this.cancel_pending_apply();
            let Some(p) = this.profile.get() else { return };
            this.curves.borrow_mut().user.remove(&p);
            this.update_fan_ui();
            let w = Rc::downgrade(&this);
            this.run(async move {
                daemon::call("ResetFanCurve", &(p.kernel_name(),)).await?;
                if let Some(t) = w.upgrade() {
                    t.toast("Ventiladores: curva de ASUS del modo");
                }
                Ok(())
            });
        });
        let weak = Rc::downgrade(self);
        self.fan_custom.connect_toggled(move |b| {
            let Some(this) = weak.upgrade() else { return };
            if this.updating.get() || !b.is_active() {
                return;
            }
            this.update_fan_ui();
            // Sin curva guardada: guardar la inicial (pegada a la de fábrica).
            let has_user = this.profile.get().is_some_and(|p| this.curves.borrow().user.contains_key(&p));
            if !has_user && this.editor.borrow().is_some() {
                this.apply_curve_now();
            }
        });
        for (i, (_, scale, _)) in self.fan_rows.iter().enumerate() {
            let weak = Rc::downgrade(self);
            scale.connect_value_changed(move |s| {
                let Some(this) = weak.upgrade() else { return };
                if this.updating.get() {
                    return;
                }
                let v = s.value().round().clamp(0.0, 100.0) as u8;
                if let Some(ed) = this.editor.borrow_mut().as_mut() {
                    ed.set(i, v);
                }
                this.sync_sliders();
                this.schedule_apply();
            });
        }
        let weak = Rc::downgrade(self);
        reset.connect_clicked(move |_| {
            let Some(this) = weak.upgrade() else { return };
            if let Some(ed) = this.editor.borrow_mut().as_mut() {
                ed.lower_to_minimum();
            }
            this.sync_sliders();
            this.apply_curve_now();
        });
        let weak = Rc::downgrade(self);
        reactivate.connect_clicked(move |_| {
            let Some(this) = weak.upgrade() else { return };
            let w = Rc::downgrade(&this);
            this.run(async move {
                daemon::call("ApplyFanCurves", &()).await?;
                if let Some(t) = w.upgrade() {
                    t.toast("Curva propia reactivada");
                    t.load_daemon();
                }
                Ok(())
            });
        });
        let weak = Rc::downgrade(self);
        self.fan_capture_btn.connect_clicked(move |btn| {
            let Some(this) = weak.upgrade() else { return };
            this.confirm_capture(btn);
        });

        // Teclado.
        let weak = Rc::downgrade(self);
        self.kb_scale.connect_value_changed(move |s| {
            let Some(this) = weak.upgrade() else { return };
            let v = s.value().round() as u32;
            let max = s.adjustment().upper() as u32;
            this.kb_value.set_label(&kb_level(v, max));
            if this.updating.get() {
                return;
            }
            this.kb_busy.set(true);
            let w = Rc::downgrade(&this);
            this.run(async move {
                let r = daemon::call("SetKeyboardBrightness", &(v,)).await;
                if let Some(t) = w.upgrade() {
                    t.kb_busy.set(false);
                }
                r
            });
        });
        for (mode, b) in &self.effects {
            let (weak, mode) = (Rc::downgrade(self), *mode);
            b.connect_toggled(move |b| {
                let Some(this) = weak.upgrade() else { return };
                if this.updating.get() || !b.is_active() {
                    return;
                }
                let color = this.rgb.get().map_or([255; 3], |r| r.color);
                this.set_rgb(Rgb { mode, color, speed: 1 });
            });
        }
        for (color, b) in &self.colors {
            let (weak, color) = (Rc::downgrade(self), *color);
            b.connect_clicked(move |_| {
                let Some(this) = weak.upgrade() else { return };
                let mode = this.rgb.get().map_or(RgbMode::Static, |r| r.mode);
                this.set_rgb(Rgb { mode, color, speed: 1 });
            });
        }

        // Batería.
        let weak = Rc::downgrade(self);
        self.battery_switch.connect_state_set(move |_, on| {
            let Some(this) = weak.upgrade() else { return glib::Propagation::Proceed };
            if !this.updating.get() {
                let limit: u8 = if on { BATTERY_CARE } else { 100 };
                this.run(async move { daemon::call("SetBatteryLimit", &(limit,)).await });
            }
            glib::Propagation::Proceed
        });

        // Gráfica.
        for (mode, b) in [(GpuMode::Eco, self.gpu_eco.clone()), (GpuMode::Hybrid, self.gpu_hybrid.clone())] {
            let weak = Rc::downgrade(self);
            b.connect_toggled(move |b| {
                let Some(this) = weak.upgrade() else { return };
                if this.updating.get() || !b.is_active() {
                    return;
                }
                this.request_gpu_mode(mode);
            });
        }
        for (mode, b) in &self.boost_btns {
            let (weak, mode) = (Rc::downgrade(self), *mode);
            b.connect_toggled(move |b| {
                let Some(this) = weak.upgrade() else { return };
                if this.updating.get() || !b.is_active() {
                    return;
                }
                let w = Rc::downgrade(&this);
                this.run(async move {
                    daemon::call("SetDynamicBoostMode", &(mode.name(),)).await?;
                    if let Some(t) = w.upgrade() {
                        t.load_boost();
                    }
                    Ok(())
                });
            });
        }
        let weak = Rc::downgrade(self);
        reboot_btn.connect_clicked(move |_| {
            let Some(this) = weak.upgrade() else { return };
            this.run(daemon::reboot());
        });
    }

    fn with_updating(&self, f: impl FnOnce()) {
        let prev = self.updating.replace(true);
        f();
        self.updating.set(prev);
    }

    /// Refresco periódico (cada 2 s con la pestaña visible).
    pub fn refresh(self: &Rc<Self>) {
        let status = detect(self.sysfs.clone()).status();
        self.apply_status(&status);
        self.load_boost();
    }

    /// Estado de Dynamic Boost (lo lleva el daemon: servicio nvidia-powerd).
    fn load_boost(self: &Rc<Self>) {
        if self.boost_busy.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let r = daemon::dynamic_boost().await;
            let Some(this) = weak.upgrade() else { return };
            this.boost_busy.set(false);
            let Ok(b) = r else {
                this.boost_box.set_visible(false);
                return;
            };
            this.boost_box.set_visible(b.available);
            if !b.available {
                return;
            }
            this.boost_state.set_label(if b.active { "Activo" } else { "Inactivo" });
            if b.active {
                this.boost_state.add_css_class("on");
            } else {
                this.boost_state.remove_css_class("on");
            }
            let reason = match b.mode {
                BoostMode::Always => "Forzado: siempre encendido.".to_string(),
                BoostMode::Off => "Forzado: siempre apagado.".to_string(),
                BoostMode::Auto if !b.on_ac => "Automático: apagado con batería.".to_string(),
                BoostMode::Auto => match b.profile {
                    Some(Profile::Performance) => "Automático: encendido en Turbo.".to_string(),
                    Some(Profile::Balanced) => "Automático: en Equilibrado, solo con un juego.".to_string(),
                    _ => "Automático: apagado en Silencioso.".to_string(),
                },
            };
            this.boost_reason.set_label(&reason);
            this.with_updating(|| {
                for (m, btn) in &this.boost_btns {
                    btn.set_active(*m == b.mode);
                }
            });
        });
    }

    fn apply_status(self: &Rc<Self>, s: &Status) {
        let profile_changed = self.profile.get() != s.profile;
        self.profile.set(s.profile);
        self.with_updating(|| {
            for (p, b) in &self.modes {
                b.set_active(Some(*p) == s.profile);
            }
            let cpu = s.temperatures.iter().find(|t| t.label == "CPU");
            self.cpu_temp.set_label(&cpu.map_or("—".into(), |t| format!("{:.0}°", t.celsius)));
            let rpm = |l: &str| s.fans.iter().find(|f| f.label == l).map(|f| f.rpm);
            let fan_text = |r: Option<u32>| r.map_or("Ventilador — RPM".into(), |r| format!("Ventilador {r} RPM"));
            self.cpu_fan.set_label(&fan_text(rpm("cpu_fan").or_else(|| s.fans.first().map(|f| f.rpm))));
            self.gpu_fan.set_label(&fan_text(rpm("gpu_fan")));

            if let Some(k) = &s.keyboard {
                if !self.kb_busy.get() {
                    self.kb_scale.set_value(f64::from(k.brightness));
                }
                self.kb_value.set_label(&kb_level(k.brightness, k.max_brightness));
            }
            if let Some(b) = &s.battery {
                let care = b.charge_limit.is_some_and(|l| l <= BATTERY_CARE);
                self.battery_switch.set_active(care);
                self.battery_switch.set_state(care);
            }
            self.gpu_current.set(s.gpu_switch.map(|g| GpuMode::of(&g)));
            if let Some(g) = &s.gpu_switch {
                let mux_discrete = g.mux_discrete == Some(true);
                self.gpu_row.set_sensitive(!mux_discrete);
                if mux_discrete {
                    self.gpu_row.set_tooltip_text(Some("El MUX está en modo dedicado: la NVIDIA no se puede apagar"));
                }
            }
        });
        self.update_gpu_ui();

        // NVIDIA: nunca se consulta dormida.
        let switched_off = s.gpu_switch.is_some_and(|g| g.dgpu_disabled);
        match &s.dgpu {
            None => {
                self.gpu_card.set_visible(switched_off);
                self.gpu_temp.set_label("Apagada");
            }
            Some(_) if switched_off => self.gpu_temp.set_label("Apagada"),
            Some(g) if !g.is_active() => {
                self.gpu_card.set_visible(true);
                self.gpu_temp.set_label("Dormida");
            }
            Some(_) => {
                self.gpu_card.set_visible(true);
                self.sample_nvidia();
            }
        }

        if profile_changed {
            self.cancel_pending_apply();
            self.rebuild_editor();
            self.update_fan_ui();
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
            match sample.and_then(|s| s.temp_c) {
                Some(t) => this.gpu_temp.set_label(&format!("{t}°")),
                None => this.gpu_temp.set_label("Activa"),
            }
        });
    }

    /// Lee del daemon lo que el hardware no deja leer: RGB, gráfica pendiente
    /// y curvas de ventilador.
    pub fn load_daemon(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let saved = daemon::saved().await;
            let curves = daemon::fan_curves().await;
            let Some(this) = weak.upgrade() else { return };
            match saved {
                Ok(s) => {
                    this.rgb.set(s.rgb);
                    this.gpu_pending.set(s.gpu_pending);
                    this.update_rgb_ui();
                    this.update_gpu_ui();
                }
                Err(e) => this.toast(&e),
            }
            if let Ok(c) = curves {
                let has_user = this.profile.get().is_some_and(|p| c.user.contains_key(&p));
                *this.curves.borrow_mut() = c;
                this.with_updating(|| {
                    this.fan_custom.set_active(has_user);
                    this.fan_auto.set_active(!has_user);
                });
                this.rebuild_editor();
                this.update_fan_ui();
            }
        });
    }

    // ---- Ventiladores ----

    fn rebuild_editor(&self) {
        let curves = self.curves.borrow();
        let ed = self.profile.get().and_then(|p| {
            Editor::new(curves.factory_for(p), curves.user.get(&p).map(Vec::as_slice))
        });
        *self.editor.borrow_mut() = ed;
        drop(curves);
        self.sync_sliders();
    }

    fn update_fan_ui(&self) {
        let curves = self.curves.borrow();
        self.fan_card.set_visible(self.caps.fan_curves && curves.available);
        let custom = self.fan_custom.is_active();
        let has_editor = self.editor.borrow().is_some();
        self.fan_desc.set_visible(!custom);
        self.fan_editor_box.set_visible(custom && has_editor);
        self.fan_capture.set_visible(custom && !has_editor);
        self.fan_lockout.set_visible(curves.locked_out);
        if curves.locked_out {
            let t = curves.last_overheat.as_ref().map_or(String::new(), |o| format!(" ({:.0} °C)", o.celsius));
            self.fan_lockout_label.set_label(&format!(
                "La CPU se calentó demasiado{t}: se volvió a la curva de ASUS. Tu curva queda en pausa."
            ));
        }
        let name = self.profile.get().map_or("este modo", |p| p.label());
        self.fan_note.set_label(&format!(
            "Mínimo de ASUS para {name} (línea punteada): no se puede bajar de ahí. Sobre 90° siempre va al 100 %."
        ));
    }

    fn sync_sliders(&self) {
        let ed = self.editor.borrow();
        let Some(ed) = ed.as_ref() else { return };
        self.with_updating(|| {
            for (i, (t, s, v)) in self.fan_rows.iter().enumerate() {
                t.set_label(&format!("{}°", ed.temps()[i]));
                s.set_value(f64::from(ed.values()[i]));
                v.set_label(&format!("{} %", ed.values()[i]));
            }
        });
        self.fan_area.queue_draw();
    }

    fn cancel_pending_apply(&self) {
        if let Some(id) = self.apply_source.borrow_mut().take() {
            id.remove();
        }
    }

    fn schedule_apply(self: &Rc<Self>) {
        self.cancel_pending_apply();
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(APPLY_DELAY, move || {
            if let Some(this) = weak.upgrade() {
                this.apply_source.borrow_mut().take();
                this.apply_curve_now();
            }
        });
        *self.apply_source.borrow_mut() = Some(id);
    }

    fn apply_curve_now(self: &Rc<Self>) {
        self.cancel_pending_apply();
        let Some(p) = self.profile.get() else { return };
        let Some(points) = self.editor.borrow().as_ref().map(Editor::points) else { return };
        self.curves.borrow_mut().user.insert(p, points.clone());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let r = daemon::call("SetFanCurve", &(p.kernel_name(), daemon::points_arg(&points))).await;
            let Some(this) = weak.upgrade() else { return };
            if let Err(e) = r {
                this.toast(&e);
                this.load_daemon();
            }
        });
    }

    fn setup_drawing(self: &Rc<Self>) {
        let editor = self.editor.clone();
        self.fan_area.set_draw_func(move |area, cr, w, h| {
            let (w, h) = (f64::from(w), f64::from(h));
            let fg = area.color();
            let fg_alpha = |a: f64| (f64::from(fg.red()), f64::from(fg.green()), f64::from(fg.blue()), a);
            let x = |t: f64| (t - fancurve::AXIS_MIN) / (fancurve::AXIS_MAX - fancurve::AXIS_MIN) * w;
            let y = |v: f64| h - 4.0 - v / 100.0 * (h - 8.0);
            let (r, g, b, a) = fg_alpha(0.14);
            cr.set_source_rgba(r, g, b, a);
            cr.set_line_width(1.0);
            for v in [25.0, 50.0, 75.0] {
                cr.move_to(0.0, y(v).round() + 0.5);
                cr.line_to(w, y(v).round() + 0.5);
            }
            let _ = cr.stroke();
            let ed = editor.borrow();
            let Some(ed) = ed.as_ref() else { return };
            let temps = (fancurve::AXIS_MIN as u8)..=(fancurve::AXIS_MAX as u8);

            // Fábrica (la mayor entre ventiladores), punteada.
            let (r, g, b, a) = fg_alpha(0.55);
            cr.set_source_rgba(r, g, b, a);
            cr.set_line_width(2.0);
            cr.set_dash(&[6.0, 5.0], 0.0);
            for (i, t) in temps.clone().enumerate() {
                let v = f64::from(fancurve::factory_envelope(ed.factory(), t));
                if i == 0 { cr.move_to(x(f64::from(t)), y(v)) } else { cr.line_to(x(f64::from(t)), y(v)) }
            }
            let _ = cr.stroke();

            // Curva del usuario.
            cr.set_dash(&[], 0.0);
            // Azul de GNOME: claro sobre oscuro, intenso sobre claro.
            if crate::style::is_dark() {
                cr.set_source_rgb(0x78 as f64 / 255.0, 0xae as f64 / 255.0, 0xed as f64 / 255.0);
            } else {
                cr.set_source_rgb(0x1c as f64 / 255.0, 0x71 as f64 / 255.0, 0xd8 as f64 / 255.0);
            }
            cr.set_line_width(3.0);
            cr.set_line_join(gtk::cairo::LineJoin::Round);
            let pts = ed.points();
            for (i, t) in temps.enumerate() {
                let v = f64::from(tunemi_core::fan::curve_at(&pts, t));
                if i == 0 { cr.move_to(x(f64::from(t)), y(v)) } else { cr.line_to(x(f64::from(t)), y(v)) }
            }
            let _ = cr.stroke();
            for p in &pts[..fancurve::N] {
                cr.arc(x(f64::from(p.temp)), y(f64::from(p.percent)), 3.5, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
            }
        });
    }

    fn confirm_capture(self: &Rc<Self>, btn: &gtk::Button) {
        let dialog = adw::AlertDialog::new(
            Some("Leer las curvas de fábrica"),
            Some(
                "Conviene tener el cargador conectado y el equipo en reposo.\n\n\
                 El modo cambiará unos segundos entre Silencioso, Equilibrado y Turbo, y al final \
                 se restaurará el modo actual. Mientras tanto los ventiladores usan la curva de ASUS.",
            ),
        );
        dialog.add_responses(&[("cancel", "Cancelar"), ("go", "Leer curvas")]);
        dialog.set_response_appearance("go", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("go"));
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(self);
        let btn = btn.clone();
        glib::spawn_future_local(async move {
            if dialog.choose_future(Some(&btn)).await != "go" {
                return;
            }
            btn.set_sensitive(false);
            btn.set_label("Leyendo…");
            let r = daemon::call("CaptureFactoryCurves", &()).await;
            btn.set_sensitive(true);
            btn.set_label("Leer curvas de fábrica");
            let Some(this) = weak.upgrade() else { return };
            match r {
                Ok(()) => this.toast("Curvas de fábrica guardadas"),
                Err(e) => this.toast(&e),
            }
            this.load_daemon();
        });
    }

    // ---- Teclado ----

    fn set_rgb(self: &Rc<Self>, rgb: Rgb) {
        self.rgb.set(Some(rgb));
        self.update_rgb_ui();
        self.run(async move {
            daemon::call("SetRgb", &(rgb.mode.name(), format_color(rgb.color).as_str(), rgb.speed)).await
        });
    }

    fn update_rgb_ui(&self) {
        let rgb = self.rgb.get();
        self.with_updating(|| {
            for (m, b) in &self.effects {
                b.set_active(rgb.is_some_and(|r| r.mode == *m));
            }
        });
        for (c, b) in &self.colors {
            if rgb.is_some_and(|r| r.color == *c) {
                b.add_css_class("selected");
            } else {
                b.remove_css_class("selected");
            }
        }
    }

    // ---- Gráfica ----

    fn update_gpu_ui(&self) {
        let shown = self.gpu_pending.get().or(self.gpu_current.get());
        self.with_updating(|| {
            self.gpu_eco.set_active(shown == Some(GpuMode::Eco));
            self.gpu_hybrid.set_active(shown == Some(GpuMode::Hybrid));
        });
        match self.gpu_pending.get() {
            Some(m) => {
                self.gpu_note_label.set_label(&format!("{} se aplicará al reiniciar el equipo.", m.label()));
                self.gpu_note.set_visible(true);
            }
            None => self.gpu_note.set_visible(false),
        }
    }

    fn request_gpu_mode(self: &Rc<Self>, mode: GpuMode) {
        // Volver al modo actual solo cancela lo pendiente.
        if Some(mode) == self.gpu_current.get() {
            if self.gpu_pending.get().is_some() {
                self.gpu_pending.set(None);
                self.update_gpu_ui();
                let w = Rc::downgrade(self);
                self.run(async move {
                    daemon::call("SetGpuMode", &(gpu_arg(mode),)).await?;
                    if let Some(t) = w.upgrade() {
                        t.toast("Cambio de gráfica cancelado");
                    }
                    Ok(())
                });
            }
            return;
        }
        let (heading, body) = match mode {
            GpuMode::Eco => (
                "¿Cambiar a Ahorro?",
                "La NVIDIA se apagará por completo para ahorrar batería: los juegos y apps que la usan \
                 no podrán hacerlo.\n\nEl cambio se aplica al reiniciar el equipo. Guarda tu trabajo antes.",
            ),
            GpuMode::Hybrid => (
                "¿Cambiar a Híbrido?",
                "La NVIDIA volverá a estar disponible y se encenderá solo cuando una app la necesite.\n\n\
                 El cambio se aplica al reiniciar el equipo. Guarda tu trabajo antes.",
            ),
        };
        let dialog = adw::AlertDialog::new(Some(heading), Some(body));
        dialog.add_responses(&[("cancel", "Cancelar"), ("later", "Al reiniciar"), ("now", "Reiniciar ahora")]);
        dialog.set_response_appearance("now", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("later"));
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(self);
        let parent = self.widget.clone();
        glib::spawn_future_local(async move {
            let answer = dialog.choose_future(Some(&parent)).await;
            let Some(this) = weak.upgrade() else { return };
            if answer == "cancel" {
                this.update_gpu_ui();
                return;
            }
            match daemon::call("SetGpuMode", &(gpu_arg(mode),)).await {
                Ok(()) => {
                    this.gpu_pending.set(Some(mode));
                    this.update_gpu_ui();
                    if answer == "now" {
                        if let Err(e) = daemon::reboot().await {
                            this.toast(&e);
                        }
                    }
                }
                Err(e) => {
                    this.toast(&e);
                    this.update_gpu_ui();
                }
            }
        });
    }
}

fn gpu_arg(m: GpuMode) -> &'static str {
    match m {
        GpuMode::Eco => "eco",
        GpuMode::Hybrid => "hybrid",
    }
}
