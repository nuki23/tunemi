//! tunemi-gui: ventana de control (GTK4 + libadwaita).
//!
//! - Instancia única: ejecutarla con la ventana abierta la cierra (para que
//!   la tecla Armoury Crate abra y cierre).
//! - No corre en segundo plano: al cerrar la ventana termina el proceso.
//! - Solo se lee la pestaña visible, cada 2 s, y nada si la ventana está oculta.

mod control;
mod daemon;
mod fancurve;
mod nvidia;
mod style;
mod sysinfo;
mod system;
mod ui;

use adw::prelude::*;
use gtk::{gdk, glib};
use tunemi_core::Sysfs;

const APP_ID: &str = "io.github.nuki23.Tunemi";
const REFRESH_SECS: u32 = 2;

/// GTK usa Vulkan por defecto, y crear la instancia de Vulkan enumera todas
/// las GPU: eso despierta la NVIDIA (comprobado en el TUF F16). Con OpenGL se
/// queda en la Intel. Solo si el usuario no eligió otro renderizador.
fn avoid_waking_dgpu() {
    // "ngl" es el nombre antiguo de "gl" (GTK avisa si se usa).
    match std::env::var("GSK_RENDERER").as_deref() {
        Err(_) | Ok("ngl") => std::env::set_var("GSK_RENDERER", "gl"),
        Ok(_) => {}
    }
    if std::env::var_os("GDK_DISABLE").is_none() {
        std::env::set_var("GDK_DISABLE", "vulkan");
    }
}

fn main() -> glib::ExitCode {
    // Antes de crear cualquier hilo o de iniciar GTK.
    avoid_waking_dgpu();
    // Con el daemon de desarrollo en el bus de sesión, su nombre coincide con
    // el id de la app: usar otro para la instancia única.
    let id = if std::env::var("TUNEMI_BUS").as_deref() == Ok("session") {
        "io.github.nuki23.Tunemi.Devel"
    } else {
        APP_ID
    };
    let app = adw::Application::builder().application_id(id).build();
    app.connect_activate(|app| {
        // Segunda ejecución con la ventana abierta: cerrarla.
        if let Some(w) = app.windows().first() {
            w.close();
            return;
        }
        build_window(app);
    });
    app.run()
}

fn is_hidden(win: &adw::ApplicationWindow) -> bool {
    if !win.is_visible() {
        return true;
    }
    win.surface()
        .and_downcast::<gdk::Toplevel>()
        .is_some_and(|t| t.state().intersects(gdk::ToplevelState::MINIMIZED | gdk::ToplevelState::SUSPENDED))
}

fn build_window(app: &adw::Application) {
    let glass = style::load();
    let sysfs = Sysfs::default();
    let title = "TuneMi";

    let win = adw::ApplicationWindow::builder()
        .application(app)
        .title(title)
        .default_width(780)
        .resizable(false)
        .build();
    win.add_css_class("tunemi");
    win.add_css_class(if glass { "glass" } else { "solid" });
    win.set_icon_name(Some(APP_ID));

    let toasts = adw::ToastOverlay::new();
    let root = ui::vbox(0);
    root.set_size_request(780, -1);

    // Encabezado: título y selector de pestaña. Se puede arrastrar la ventana desde aquí.
    let header = ui::hbox(8);
    header.set_margin_top(18);
    header.set_margin_start(18);
    header.set_margin_end(18);
    let t = ui::label(title, "tm-title");
    t.set_hexpand(true);
    header.append(&t);
    let (tabs, tab_btns) = ui::segmented(&["Control", "Sistema"], false);
    tabs.add_css_class("on-window");
    header.append(&tabs);
    let handle = gtk::WindowHandle::builder().child(&header).build();
    root.append(&handle);

    let control = control::Control::new(toasts.clone(), sysfs.clone());
    let system = system::System::new(sysfs);
    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .vhomogeneous(false)
        .build();
    stack.add_named(&control.widget, Some("control"));
    stack.add_named(&system.widget, Some("system"));
    root.append(&stack);
    toasts.set_child(Some(&root));
    win.set_content(Some(&toasts));

    tab_btns[0].set_active(true);
    {
        let (stack, control) = (stack.clone(), control.clone());
        tab_btns[0].connect_toggled(move |b| {
            if b.is_active() {
                stack.set_visible_child_name("control");
                control.refresh();
            }
        });
    }
    {
        let (stack, system) = (stack.clone(), system.clone());
        tab_btns[1].connect_toggled(move |b| {
            if b.is_active() {
                stack.set_visible_child_name("system");
                system.refresh();
            }
        });
    }

    // Esc cierra.
    let keys = gtk::EventControllerKey::new();
    {
        let win = win.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(w) = win.upgrade() {
                    w.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    win.add_controller(keys);

    // Refresco: solo la pestaña visible y solo con la ventana a la vista. El
    // temporizador muere con la ventana (y la app termina con ella).
    let weak = win.downgrade();
    glib::timeout_add_seconds_local(REFRESH_SECS, move || {
        let Some(win) = weak.upgrade() else { return glib::ControlFlow::Break };
        if !is_hidden(&win) {
            match stack.visible_child_name().as_deref() {
                Some("system") => system.refresh(),
                _ => control.refresh(),
            }
        }
        glib::ControlFlow::Continue
    });

    win.present();

    // Desarrollo: `TUNEMI_SNAPSHOT=archivo.png` guarda la ventana como imagen y
    // sale (`TUNEMI_TAB=system` para la pestaña Sistema).
    if let Ok(path) = std::env::var("TUNEMI_SNAPSHOT") {
        if std::env::var("TUNEMI_TAB").as_deref() == Ok("system") {
            tab_btns[1].set_active(true);
        }
        let win = win.clone();
        glib::timeout_add_seconds_local_once(3, move || {
            snapshot(&win, &path);
            win.close();
        });
    }
}

fn snapshot(win: &adw::ApplicationWindow, path: &str) {
    let paintable = gtk::WidgetPaintable::new(Some(win));
    let (w, h) = (win.width() as f64, win.height() as f64);
    let snap = gtk::Snapshot::new();
    paintable.snapshot(&snap, w, h);
    let (Some(node), Some(renderer)) = (snap.to_node(), win.native().and_then(|n| n.renderer())) else {
        eprintln!("no se pudo capturar la ventana");
        return;
    };
    let texture = renderer.render_texture(&node, None);
    match texture.save_to_png(path) {
        Ok(()) => eprintln!("captura guardada en {path}"),
        Err(e) => eprintln!("no se pudo guardar la captura: {e}"),
    }
}
