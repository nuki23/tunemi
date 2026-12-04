mod fan;

use std::process::ExitCode;
use tunemi_core::{detect, Status, Sysfs};

const USAGE: &str = "Uso: tunemi <comando>

Comandos:
  status                         Muestra modo, temperaturas, ventiladores, batería y teclado
  mode <silencioso|equilibrado|turbo>
                                 Cambia el modo de rendimiento (necesita el daemon)
  battery-limit <20-100>         Límite de carga de la batería
  kbd <0-3>                      Brillo de la luz del teclado
  rgb <modo> <color> [velocidad] Modo de hardware (fijo|respiracion|ciclo|estroboscopico),
                                 color RRGGBB y velocidad 0-2 (por defecto 1)
  fan show                       Curvas de fábrica, propias y estado de la vigilancia
  fan capture [-y]               Lee las curvas de fábrica de los tres modos (una vez)
  fan set <modo> <temp:%,...>    Curva propia, ej. 45:20,60:45,75:80,88:100
  fan reset <modo>               Vuelve a la curva de fábrica en ese modo
  fan apply                      Reactiva la curva propia tras un sobrecalentamiento
  help                           Muestra esta ayuda";

const BUS_NAME: &str = "io.github.nuki23.Tunemi";
const OBJECT_PATH: &str = "/io/github/nuki23/Tunemi";
const INTERFACE: &str = "io.github.nuki23.Tunemi1";

/// Llama a un método del daemon sin esperar datos de vuelta.
pub(crate) fn call<B>(method: &str, body: &B) -> Result<(), String>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    call_reply(method, body).map(|_| ())
}

/// Llama a un método del daemon. `TUNEMI_BUS=session` usa el bus de sesión (pruebas).
pub(crate) fn call_reply<B>(method: &str, body: &B) -> Result<zbus::Message, String>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let conn = if std::env::var("TUNEMI_BUS").as_deref() == Ok("session") {
        zbus::blocking::Connection::session()
    } else {
        zbus::blocking::Connection::system()
    }
    .map_err(|e| format!("no se pudo conectar a D-Bus: {e}"))?;
    conn.call_method(Some(BUS_NAME), OBJECT_PATH, Some(INTERFACE), method, body)
        .map_err(|e| match e {
            zbus::Error::MethodError(name, desc, _) => match name.as_str() {
                "org.freedesktop.DBus.Error.ServiceUnknown" => {
                    "el daemon no está en marcha (systemctl status tunemi-daemon)".to_string()
                }
                _ => desc.unwrap_or_else(|| name.to_string()),
            },
            other => other.to_string(),
        })
}

pub(crate) fn finish(r: Result<(), String>, ok_msg: &str) -> ExitCode {
    match r {
        Ok(()) => {
            println!("{ok_msg}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn usage_error(msg: &str) -> ExitCode {
    eprintln!("{msg}\n\n{USAGE}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("status") => {
            print_status(&detect(Sysfs::default()).status());
            ExitCode::SUCCESS
        }
        Some("mode") => {
            let (kernel, label) = match args.next().as_deref() {
                Some("silencioso" | "quiet") => ("quiet", "Silencioso"),
                Some("equilibrado" | "balanced") => ("balanced", "Equilibrado"),
                Some("turbo" | "performance") => ("performance", "Turbo"),
                _ => return usage_error("Modo no válido: usa silencioso, equilibrado o turbo"),
            };
            finish(call("SetMode", &(kernel,)), &format!("Modo: {label}"))
        }
        Some("battery-limit") => match args.next().and_then(|a| a.parse::<u8>().ok()) {
            Some(n) => finish(call("SetBatteryLimit", &(n,)), &format!("Límite de carga: {n} %")),
            None => usage_error("Indica un número entre 20 y 100"),
        },
        Some("kbd") => match args.next().and_then(|a| a.parse::<u32>().ok()) {
            Some(n) => finish(call("SetKeyboardBrightness", &(n,)), &format!("Brillo del teclado: {n}")),
            None => usage_error("Indica el brillo (0-3)"),
        },
        Some("rgb") => {
            let (Some(mode), Some(color)) = (args.next(), args.next()) else {
                return usage_error("Faltan argumentos: tunemi rgb <modo> <color>");
            };
            let speed = match args.next() {
                None => 1u8,
                Some(a) => match a.parse() {
                    Ok(v) => v,
                    Err(_) => return usage_error("La velocidad es un número de 0 a 2"),
                },
            };
            finish(call("SetRgb", &(mode.as_str(), color.as_str(), speed)), "RGB aplicado")
        }
        Some("fan") => fan::run(args.collect()),
        None | Some("help" | "-h" | "--help") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("Comando desconocido: {other}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn fan_name(label: &str) -> String {
    match label {
        "cpu_fan" => "CPU".into(),
        "gpu_fan" => "GPU".into(),
        other => other.into(),
    }
}

fn print_status(s: &Status) {
    println!("Equipo      {}", s.backend);

    match s.profile {
        Some(p) => println!("Modo        {} ({})", p.label(), p.kernel_name()),
        None => println!("Modo        no disponible"),
    }

    println!("\nTemperaturas");
    if s.temperatures.is_empty() {
        println!("  sin sensores");
    }
    for t in &s.temperatures {
        println!("  {:<14}{:.0} °C", t.label, t.celsius);
    }

    println!("\nVentiladores");
    if s.fans.is_empty() {
        println!("  sin ventiladores");
    }
    for f in &s.fans {
        println!("  {:<14}{} rpm", fan_name(&f.label), f.rpm);
    }

    println!("\nBatería");
    match &s.battery {
        None => println!("  no detectada"),
        Some(b) => {
            println!("  Carga         {} % · {}", b.percent, b.state.label());
            if let Some(ac) = b.ac_online {
                println!("  Cargador      {}", if ac { "conectado" } else { "desconectado" });
            }
            if let Some(l) = b.charge_limit {
                println!("  Límite        {l} %");
            }
            if let Some(h) = b.health_percent {
                println!("  Salud         {h:.0} %");
            }
            if let Some(w) = b.power_watts.filter(|w| *w > 0.0) {
                println!("  Potencia      {w:.1} W");
            }
            if let Some(c) = b.cycles {
                println!("  Ciclos        {c}");
            }
        }
    }

    println!("\nTeclado");
    match &s.keyboard {
        None => println!("  sin luz de teclado"),
        Some(k) => {
            println!("  Brillo        {} / {}", k.brightness, k.max_brightness);
            if k.rgb {
                println!("  RGB           disponible (el color actual no se puede leer)");
            }
        }
    }

    println!("\nGráfica NVIDIA");
    match &s.dgpu {
        None => println!("  no detectada"),
        Some(g) if g.is_active() => println!("  Activa"),
        Some(_) => println!("  Dormida (no se consulta)"),
    }

    let c = &s.capabilities;
    let yes = |b: bool| if b { "sí" } else { "no" };
    println!("\nFunciones");
    let modes: Vec<_> = c.profiles.iter().map(|p| p.label()).collect();
    println!("  Modos         {}", if modes.is_empty() { "ninguno".into() } else { modes.join(", ") });
    println!("  Curvas        {}", yes(c.fan_curves));
    println!("  Límite carga  {}", yes(c.battery_limit));
    println!("  RGB           {}", yes(c.keyboard_rgb));
    println!("  MUX gráfica   {}", yes(c.gpu_mux));
}
