//! Pequeños constructores de widgets con las clases de `style.rs`.

use gtk::prelude::*;

pub fn label(text: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(0.0).build();
    if !class.is_empty() {
        l.add_css_class(class);
    }
    l
}

pub fn vbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

pub fn hbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

pub fn card(class: &str, spacing: i32) -> gtk::Box {
    let b = vbox(spacing);
    b.add_css_class(class);
    b
}

/// Selector segmentado: botones excluyentes dentro de una píldora.
pub fn segmented(labels: &[&str], homogeneous: bool) -> (gtk::Box, Vec<gtk::ToggleButton>) {
    let b = hbox(3);
    b.add_css_class("tm-seg");
    b.set_homogeneous(homogeneous);
    b.set_valign(gtk::Align::Center);
    let mut buttons: Vec<gtk::ToggleButton> = Vec::new();
    for l in labels {
        let t = gtk::ToggleButton::with_label(l);
        if let Some(first) = buttons.first() {
            t.set_group(Some(first));
        }
        b.append(&t);
        buttons.push(t);
    }
    (b, buttons)
}

/// Fila con texto a la izquierda y un widget a la derecha.
pub fn row(title: &str, end: &impl IsA<gtk::Widget>) -> gtk::Box {
    let r = hbox(12);
    r.add_css_class("tm-row");
    let t = label(title, "tm-label");
    t.set_hexpand(true);
    r.append(&t);
    end.set_valign(gtk::Align::Center);
    r.append(end);
    r
}

/// Barra de uso de 8 px.
pub fn bar() -> gtk::LevelBar {
    let lb = gtk::LevelBar::for_interval(0.0, 1.0);
    for o in [gtk::LEVEL_BAR_OFFSET_LOW, gtk::LEVEL_BAR_OFFSET_HIGH, gtk::LEVEL_BAR_OFFSET_FULL] {
        lb.remove_offset_value(Some(o));
    }
    lb.add_css_class("tm-bar");
    lb
}
