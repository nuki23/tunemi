//! Estilo de docs/design/DESIGN.md: redondeado y simétrico, claro u oscuro
//! según GNOME (cambia en vivo con `AdwStyleManager`).
//!
//! Modo vidrio: la ventana es semitransparente y Blur my Shell (el compositor)
//! desenfoca lo que hay detrás; la app no aplica ningún desenfoque propio. El
//! tinte imita los menús de GNOME y se ajusta con el brillo y el sigma que el
//! usuario puso en Blur my Shell.

use gtk::gio;
use gtk::prelude::*;
use std::cell::RefCell;

const BLUR_MY_SHELL: &str = "blur-my-shell@aunetx";
const BMS_APPS_SCHEMA: &str = "org.gnome.shell.extensions.blur-my-shell.applications";
const APP_ID: &str = "io.github.nuki23.Tunemi";

/// Ajustes de desenfoque de aplicaciones de Blur my Shell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Blur {
    /// Brillo que aplica BMS al fondo desenfocado (1.0 = sin oscurecer).
    pub brightness: f64,
    /// Radio del desenfoque.
    pub sigma: i32,
}

impl Default for Blur {
    fn default() -> Self {
        Self { brightness: 1.0, sigma: 30 }
    }
}

fn extension_enabled() -> bool {
    let Some(source) = gio::SettingsSchemaSource::default() else { return false };
    if source.lookup("org.gnome.shell", true).is_none() {
        return false;
    }
    let s = gio::Settings::new("org.gnome.shell");
    !s.boolean("disable-user-extensions") && s.strv("enabled-extensions").iter().any(|e| e == BLUR_MY_SHELL)
}

/// El esquema de BMS vive en la carpeta de la extensión, no en el sistema.
fn bms_settings() -> Option<gio::Settings> {
    let mut dirs = vec![];
    if let Some(d) = gtk::glib::user_data_dir().to_str() {
        dirs.push(format!("{d}/gnome-shell/extensions/{BLUR_MY_SHELL}/schemas"));
    }
    dirs.push(format!("/usr/share/gnome-shell/extensions/{BLUR_MY_SHELL}/schemas"));
    let default = gio::SettingsSchemaSource::default();
    if let Some(schema) = default.as_ref().and_then(|s| s.lookup(BMS_APPS_SCHEMA, true)) {
        return Some(gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None));
    }
    for d in dirs {
        let Ok(src) = gio::SettingsSchemaSource::from_directory(&d, default.as_ref(), false) else { continue };
        if let Some(schema) = src.lookup(BMS_APPS_SCHEMA, false) {
            return Some(gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None));
        }
    }
    None
}

/// Modo vidrio solo si BMS desenfoca de verdad esta ventana (extensión
/// activa, desenfoque de apps encendido y la app en la lista blanca o "todas").
/// `TUNEMI_GLASS=0/1` lo fuerza.
pub fn glass_blur() -> Option<Blur> {
    let settings = bms_settings();
    let tuned = |s: &gio::Settings| Blur { brightness: s.double("brightness").clamp(0.0, 1.0), sigma: s.int("sigma") };
    match std::env::var("TUNEMI_GLASS").as_deref() {
        Ok("1") => return Some(settings.as_ref().map(tuned).unwrap_or_default()),
        Ok("0") => return None,
        _ => {}
    }
    if !extension_enabled() {
        return None;
    }
    let s = settings?;
    let listed = s.boolean("enable-all") && !s.strv("blacklist").iter().any(|w| w == APP_ID)
        || s.strv("whitelist").iter().any(|w| w == APP_ID);
    (s.boolean("blur") && listed).then(|| tuned(&s))
}

struct Palette {
    fg: String,
    dim: String,
    window: String,
    border: String,
    card: String,
    card_border: String,
    inset: String,
    inactive: String,
    hover: String,
    switch_off: String,
}

/// Opacidad del tinte: como los menús de GNOME (0.6–0.7). Si BMS ya oscurece
/// o aclara poco el fondo (brillo bajo), el tinte puede ser más ligero; con
/// poco desenfoque (sigma bajo) hace falta más tinte para que se lea.
fn tint_alpha(b: Blur) -> f64 {
    let mut a = 0.68 - (1.0 - b.brightness) * 0.15;
    if b.sigma < 15 {
        a += 0.05;
    }
    a.clamp(0.58, 0.75)
}

fn palette(dark: bool, glass: Option<Blur>) -> Palette {
    let p = |fg: &str, dim: &str, window: String, border: &str, card: &str, card_border: &str, inset: &str, inactive: &str, hover: &str, switch_off: &str| Palette {
        fg: fg.into(),
        dim: dim.into(),
        window,
        border: border.into(),
        card: card.into(),
        card_border: card_border.into(),
        inset: inset.into(),
        inactive: inactive.into(),
        hover: hover.into(),
        switch_off: switch_off.into(),
    };
    match (dark, glass) {
        (true, None) => p("#ffffff", "#c0c0c0", "#2e2e2e".into(), "rgba(255,255,255,0.06)", "#3a3a3a", "transparent",
            "#2e2e2e", "#454545", "rgba(255,255,255,0.06)", "#5e5e5e"),
        (false, None) => p("rgba(0,0,0,0.85)", "rgba(0,0,0,0.6)", "#fafafb".into(), "rgba(0,0,0,0.08)", "#ffffff",
            "rgba(0,0,0,0.07)", "#ececee", "#e2e2e5", "rgba(0,0,0,0.05)", "#c8c8cc"),
        (true, Some(b)) => p("#ffffff", "rgba(255,255,255,0.72)", format!("rgba(30,30,30,{:.2})", tint_alpha(b)),
            "rgba(255,255,255,0.10)", "rgba(255,255,255,0.07)", "rgba(255,255,255,0.08)", "rgba(0,0,0,0.22)",
            "rgba(255,255,255,0.10)", "rgba(255,255,255,0.06)", "rgba(255,255,255,0.22)"),
        (false, Some(b)) => p("rgba(0,0,0,0.85)", "rgba(0,0,0,0.6)", format!("rgba(250,250,250,{:.2})", tint_alpha(b)),
            "rgba(0,0,0,0.08)", "rgba(255,255,255,0.55)", "rgba(0,0,0,0.06)", "rgba(0,0,0,0.06)",
            "rgba(0,0,0,0.07)", "rgba(0,0,0,0.05)", "rgba(0,0,0,0.18)"),
    }
}

/// Colores del teclado (nombre, hex).
pub const KEYBOARD_COLORS: [(&str, &str); 6] = [
    ("Blanco", "ffffff"),
    ("Azul", "3584e4"),
    ("Morado", "9141ac"),
    ("Rojo", "e01b24"),
    ("Naranja", "ff7800"),
    ("Verde", "33d17a"),
];

fn css(p: &Palette) -> String {
    let Palette { fg, dim, window, border, card, card_border, inset, inactive, hover, switch_off } = p;
    let mut s = format!(
        r#"
window.tunemi {{
  background-color: {window};
  border: 1px solid {border};
  border-radius: 22px;
  color: {fg};
}}
.tm-page {{ padding: 18px; }}
.tm-title {{ font-size: 16px; font-weight: 700; }}
.tm-label {{ font-size: 13px; font-weight: 600; }}
.tm-dim {{ font-size: 12px; color: {dim}; }}
.tm-note {{ font-size: 11px; color: {dim}; }}
.tm-big {{ font-size: 18px; font-weight: 700; }}
.tm-section {{ font-size: 12px; font-weight: 700; color: {dim}; }}
.tm-warn {{ font-size: 12px; color: #f8e45c; }}

.tm-card, .tm-small, .tm-row {{ background-color: {card}; border: 1px solid {card_border}; }}
.tm-card {{ border-radius: 14px; padding: 12px; }}
.tm-small {{ border-radius: 14px; padding: 10px 12px; }}
.tm-row {{ border-radius: 14px; padding: 8px 8px 8px 12px; min-height: 30px; }}
.tm-sep {{ background-color: {card_border}; min-height: 1px; margin: 2px 0; }}
.tm-inset {{ background-color: {inset}; border-radius: 10px; padding: 10px 10px 6px 10px; }}

.tm-seg {{ background-color: {inset}; border-radius: 10px; padding: 3px; }}
.tm-seg.on-window {{ background-color: {card}; }}
.tm-seg > button {{
  min-height: 30px; padding: 0 12px; border-radius: 8px;
  background: transparent; box-shadow: none; border: none;
  font-size: 12px; font-weight: 600; color: {fg};
}}
.tm-seg > button:hover {{ background-color: {hover}; }}
.tm-seg > button:checked {{ background-color: @accent_bg_color; color: @accent_fg_color; }}

.tm-mode {{
  min-height: 68px; border-radius: 14px; border: none; box-shadow: none;
  background-color: {inactive}; color: {fg};
}}
.tm-mode:hover {{ background-image: linear-gradient({hover}, {hover}); }}
.tm-mode:checked {{ background-color: @accent_bg_color; color: @accent_fg_color; }}
.tm-mode label {{ font-size: 12px; font-weight: 600; }}

.tm-button {{
  min-height: 30px; padding: 0 10px; border-radius: 8px; border: none; box-shadow: none;
  background-color: {inactive}; color: {fg}; font-size: 12px; font-weight: 600;
}}

.tm-badge {{
  font-size: 10px; font-weight: 700; color: {dim};
  background-color: {inactive}; border-radius: 6px; padding: 2px 6px;
}}

levelbar.tm-bar trough {{ min-height: 8px; border-radius: 4px; background-color: {inset}; border: none; box-shadow: none; padding: 0; }}
levelbar.tm-bar block {{ min-height: 8px; border-radius: 4px; border: none; }}
levelbar.tm-bar block.filled {{ background-color: @accent_bg_color; }}
levelbar.tm-bar.nvidia block.filled {{ background-color: #ff7800; }}
levelbar.tm-bar block.empty {{ background-color: transparent; }}

.tm-badge.on {{ background-color: @accent_bg_color; color: @accent_fg_color; }}

switch {{ background-color: {switch_off}; }}
switch:checked {{ background-color: @accent_bg_color; }}

scale.tm-scale trough {{ background-color: {inset}; }}
scale.tm-scale highlight {{ background-color: @accent_bg_color; }}

.tm-color {{
  min-width: 44px; min-height: 30px; padding: 0; border-radius: 10px;
  border: 3px solid {card}; box-shadow: inset 0 0 0 1px rgba(0,0,0,0.15);
}}
.tm-color.selected {{ border-color: #99c1f1; }}
"#
    );
    for (name, hex) in KEYBOARD_COLORS {
        s.push_str(&format!(
            ".tm-color.c-{} {{ background-color: #{hex}; }}\n.tm-color.c-{}:hover {{ background-color: shade(#{hex}, 0.92); }}\n",
            name.to_lowercase(),
            name.to_lowercase()
        ));
    }
    s
}

thread_local! {
    static PROVIDER: RefCell<Option<(gtk::CssProvider, Option<Blur>)>> = const { RefCell::new(None) };
}

fn reload() {
    let dark = adw::StyleManager::default().is_dark();
    PROVIDER.with_borrow(|p| {
        if let Some((provider, glass)) = p {
            provider.load_from_string(&css(&palette(dark, *glass)));
        }
    });
}

/// ¿Tema oscuro ahora? (para los dibujos con cairo).
pub fn is_dark() -> bool {
    adw::StyleManager::default().is_dark()
}

/// Carga el CSS y lo recarga al cambiar entre claro y oscuro. Devuelve si se
/// usa el modo vidrio.
pub fn load() -> bool {
    let manager = adw::StyleManager::default();
    // Seguir la preferencia de GNOME (antes se forzaba oscuro).
    manager.set_color_scheme(adw::ColorScheme::Default);
    let glass = glass_blur();
    let provider = gtk::CssProvider::new();
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
    PROVIDER.with_borrow_mut(|p| *p = Some((provider, glass)));
    reload();
    manager.connect_dark_notify(|_| reload());
    glass.is_some()
}
