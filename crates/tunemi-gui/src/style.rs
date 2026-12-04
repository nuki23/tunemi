//! Estilo de docs/design/DESIGN.md: oscuro, redondeado y simétrico.
//! Con Blur my Shell habilitado, fondo semitransparente ("modo vidrio").

use gtk::gio;
use gtk::prelude::*;

const BLUR_MY_SHELL: &str = "blur-my-shell@aunetx";

/// ¿Está habilitada la extensión Blur my Shell? `TUNEMI_GLASS=0/1` lo fuerza.
pub fn blur_my_shell_enabled() -> bool {
    match std::env::var("TUNEMI_GLASS").as_deref() {
        Ok("1") => return true,
        Ok("0") => return false,
        _ => {}
    }
    let Some(source) = gio::SettingsSchemaSource::default() else { return false };
    if source.lookup("org.gnome.shell", true).is_none() {
        return false;
    }
    let s = gio::Settings::new("org.gnome.shell");
    !s.boolean("disable-user-extensions")
        && s.strv("enabled-extensions").iter().any(|e| e == BLUR_MY_SHELL)
}

struct Palette {
    window: &'static str,
    border: &'static str,
    card: &'static str,
    inset: &'static str,
    inactive: &'static str,
}

const SOLID: Palette = Palette {
    window: "#2e2e2e",
    border: "transparent",
    card: "#3a3a3a",
    inset: "#2e2e2e",
    inactive: "#454545",
};

const GLASS: Palette = Palette {
    window: "rgba(30, 30, 30, 0.55)",
    border: "rgba(255, 255, 255, 0.12)",
    card: "rgba(255, 255, 255, 0.08)",
    inset: "rgba(0, 0, 0, 0.25)",
    inactive: "rgba(255, 255, 255, 0.12)",
};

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
    let Palette { window, border, card, inset, inactive } = p;
    let mut s = format!(
        r#"
window.tunemi {{
  background-color: {window};
  border: 1px solid {border};
  border-radius: 22px;
  color: #ffffff;
}}
.tm-page {{ padding: 18px; }}
.tm-title {{ font-size: 16px; font-weight: 700; }}
.tm-label {{ font-size: 13px; font-weight: 600; }}
.tm-dim {{ font-size: 12px; color: #c0c0c0; }}
.tm-note {{ font-size: 11px; color: #c0c0c0; }}
.tm-big {{ font-size: 18px; font-weight: 700; }}
.tm-section {{ font-size: 12px; font-weight: 700; color: #c0c0c0; }}
.tm-warn {{ font-size: 12px; color: #f8e45c; }}

.tm-card {{ background-color: {card}; border-radius: 14px; padding: 12px; }}
.tm-small {{ background-color: {card}; border-radius: 12px; padding: 10px 12px; }}
.tm-row {{ background-color: {card}; border-radius: 12px; padding: 8px 8px 8px 12px; min-height: 30px; }}
.tm-inset {{ background-color: {inset}; border-radius: 10px; padding: 10px 10px 6px 10px; }}

.tm-seg {{ background-color: {inset}; border-radius: 10px; padding: 3px; }}
.tm-seg.on-window {{ background-color: {card}; }}
.tm-seg > button {{
  min-height: 30px; padding: 0 12px; border-radius: 8px;
  background: transparent; box-shadow: none; border: none;
  font-size: 12px; font-weight: 600; color: #ffffff;
}}
.tm-seg > button:hover {{ background-color: alpha(#ffffff, 0.06); }}
.tm-seg > button:checked {{ background-color: @accent_bg_color; color: @accent_fg_color; }}

.tm-mode {{
  min-height: 68px; border-radius: 14px; border: none; box-shadow: none;
  background-color: {inactive}; color: #ffffff;
}}
.tm-mode:hover {{ background-color: alpha(#ffffff, 0.18); }}
.tm-mode:checked {{ background-color: @accent_bg_color; color: @accent_fg_color; }}
.tm-mode label {{ font-size: 12px; font-weight: 600; }}

.tm-button {{
  min-height: 30px; padding: 0 10px; border-radius: 8px; border: none; box-shadow: none;
  background-color: {inactive}; color: #ffffff; font-size: 12px; font-weight: 600;
}}

.tm-badge {{
  font-size: 10px; font-weight: 700; color: #c0c0c0;
  background-color: {inactive}; border-radius: 6px; padding: 2px 6px;
}}

levelbar.tm-bar trough {{ min-height: 8px; border-radius: 4px; background-color: {inset}; border: none; box-shadow: none; padding: 0; }}
levelbar.tm-bar block {{ min-height: 8px; border-radius: 4px; border: none; }}
levelbar.tm-bar block.filled {{ background-color: @accent_bg_color; }}
levelbar.tm-bar.nvidia block.filled {{ background-color: #ff7800; }}
levelbar.tm-bar block.empty {{ background-color: transparent; }}

switch {{ background-color: #5e5e5e; }}
switch:checked {{ background-color: @accent_bg_color; }}

scale.tm-scale trough {{ background-color: {inset}; }}
scale.tm-scale highlight {{ background-color: @accent_bg_color; }}

.tm-color {{
  min-width: 44px; min-height: 30px; padding: 0; border-radius: 10px;
  border: 3px solid {card}; box-shadow: none;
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

/// Carga el CSS. Devuelve si se usa el modo vidrio.
pub fn load() -> bool {
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
    let glass = blur_my_shell_enabled();
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&css(if glass { &GLASS } else { &SOLID }));
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
    glass
}
