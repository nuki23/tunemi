use std::process::ExitCode;
use tunemi_core::{detect, Status, Sysfs};

const USAGE: &str = "Uso: tunemi <comando>\n\nComandos:\n  status    Muestra modo, temperaturas, ventiladores, batería y teclado\n  help      Muestra esta ayuda";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("status") => {
            print_status(&detect(Sysfs::default()).status());
            ExitCode::SUCCESS
        }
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
