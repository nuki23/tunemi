//! `tunemi fan ...`: curvas de ventilador a través del daemon.

use crate::{call, call_reply, finish, usage_error};
use serde_json::Value;
use std::io::{BufRead, Write};
use std::process::ExitCode;

/// Nombre que entiende el daemon a partir del que escribe el usuario.
fn mode_arg(s: Option<&String>) -> Option<(&'static str, &'static str)> {
    match s.map(String::as_str) {
        Some("silencioso" | "quiet") => Some(("quiet", "Silencioso")),
        Some("equilibrado" | "balanced") => Some(("balanced", "Equilibrado")),
        Some("turbo" | "performance") => Some(("performance", "Turbo")),
        _ => None,
    }
}

fn mode_label(kernel: &str) -> &str {
    match kernel {
        "quiet" => "Silencioso",
        "balanced" => "Equilibrado",
        "performance" => "Turbo",
        other => other,
    }
}

/// "45:20,60:45,88:100" → [(45, 20), (60, 45), (88, 100)].
pub fn parse_points(s: &str) -> Result<Vec<(u8, u8)>, String> {
    s.split(',')
        .filter(|p| !p.trim().is_empty())
        .map(|p| {
            let (t, pct) = p.trim().split_once(':').ok_or_else(|| format!("punto «{p}»: usa temp:%"))?;
            let t = t.trim().trim_end_matches("°C").trim_end_matches('C');
            let pct = pct.trim().trim_end_matches('%');
            Ok((
                t.parse().map_err(|_| format!("temperatura no válida en «{p}»"))?,
                pct.parse().map_err(|_| format!("porcentaje no válido en «{p}»"))?,
            ))
        })
        .collect()
}

fn fmt_curve(points: &Value) -> String {
    points
        .as_array()
        .map(|a| {
            a.iter()
                .map(|p| format!("{}:{}", p["temp"], p["percent"]))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

fn show() -> ExitCode {
    let reply = match call_reply("GetFanCurves", &()) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("Error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let Ok(json) = reply.body().deserialize::<String>() else {
        eprintln!("Error: respuesta inesperada del daemon");
        return ExitCode::FAILURE;
    };
    let v: Value = serde_json::from_str(&json).unwrap_or(Value::Null);
    if v["available"] != Value::Bool(true) {
        println!("Este equipo no tiene curvas de ventilador personalizables.");
        return ExitCode::SUCCESS;
    }
    let current = v["current_mode"].as_str().unwrap_or("");
    println!("Modo actual   {}", mode_label(current));
    println!(
        "Curva activa  {}",
        if v["active"] == Value::Bool(true) { "propia (vigilancia de temperatura activa)" } else { "fábrica" }
    );
    if v["locked_out"] == Value::Bool(true) {
        println!("AVISO         sobrecalentamiento: curvas propias en pausa hasta `tunemi fan apply`");
    }
    if let Some(o) = v["last_overheat"].as_object() {
        println!(
            "Último aviso  CPU a {:.1} °C (hora Unix {})",
            o.get("celsius").and_then(Value::as_f64).unwrap_or(f64::NAN),
            o.get("unix_time").and_then(Value::as_u64).unwrap_or(0)
        );
    }
    println!("\nPuntos en °C:% (de fábrica = mínimo permitido)");
    for mode in ["quiet", "balanced", "performance"] {
        let marker = if mode == current { " ◀" } else { "" };
        println!("\n{}{marker}", mode_label(mode));
        match v["factory"][mode].as_object() {
            None => println!("  fábrica       sin capturar (ejecuta `tunemi fan capture`)"),
            Some(by_fan) => {
                for (fan, pts) in by_fan {
                    println!("  fábrica {:<6}{}", fan.to_uppercase(), fmt_curve(pts));
                }
            }
        }
        match v["user"].get(mode) {
            Some(pts) => println!("  propia        {}", fmt_curve(pts)),
            None => println!("  propia        (ninguna: se usa la de fábrica)"),
        }
    }
    ExitCode::SUCCESS
}

fn ac_connected() -> Option<bool> {
    let dir = std::fs::read_dir("/sys/class/power_supply").ok()?;
    dir.flatten()
        .filter(|e| std::fs::read_to_string(e.path().join("type")).is_ok_and(|t| t.trim() == "Mains"))
        .find_map(|e| std::fs::read_to_string(e.path().join("online")).ok())
        .map(|s| s.trim() == "1")
}

fn capture(yes: bool) -> ExitCode {
    println!(
        "Se van a leer las curvas de fábrica de los modos Silencioso, Equilibrado y Turbo.\n\
         - Conviene tener el cargador conectado y el equipo en reposo (sin juegos ni compilaciones).\n\
         - El modo cambiará unos segundos entre los tres y al final se restaurará el original.\n\
         - Durante la captura los ventiladores usan la curva de fábrica."
    );
    if ac_connected() == Some(false) {
        println!("AVISO: el cargador está desconectado.");
    }
    if !yes {
        print!("¿Continuar? [s/N] ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        if !matches!(line.trim().to_lowercase().as_str(), "s" | "si" | "sí" | "y" | "yes") {
            println!("Cancelado.");
            return ExitCode::SUCCESS;
        }
    }
    println!("Capturando…");
    finish(call("CaptureFactoryCurves", &()), "Curvas de fábrica guardadas. Modo original restaurado.")
}

pub fn run(args: Vec<String>) -> ExitCode {
    match args.first().map(String::as_str) {
        None | Some("show") => show(),
        Some("capture") => capture(args.iter().any(|a| a == "-y" || a == "--yes")),
        Some("apply") => finish(call("ApplyFanCurves", &()), "Curva propia reactivada"),
        Some("reset") => match mode_arg(args.get(1)) {
            Some((kernel, label)) => finish(
                call("ResetFanCurve", &(kernel,)),
                &format!("{label}: curva de fábrica"),
            ),
            None => usage_error("Modo no válido: usa silencioso, equilibrado o turbo"),
        },
        Some("set") => {
            let Some((kernel, label)) = mode_arg(args.get(1)) else {
                return usage_error("Modo no válido: usa silencioso, equilibrado o turbo");
            };
            let Some(spec) = args.get(2) else {
                return usage_error("Faltan los puntos, ej. 45:20,60:45,75:80,88:100");
            };
            match parse_points(spec) {
                Ok(points) => finish(
                    call("SetFanCurve", &(kernel, points)),
                    &format!("{label}: curva propia guardada"),
                ),
                Err(e) => usage_error(&e),
            }
        }
        Some(other) => usage_error(&format!("Subcomando de fan desconocido: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_points;

    #[test]
    fn parses_points() {
        assert_eq!(parse_points("45:20, 60:45,88:100").unwrap(), vec![(45, 20), (60, 45), (88, 100)]);
        assert_eq!(parse_points("45°C:20%").unwrap(), vec![(45, 20)]);
        assert!(parse_points("45-20").is_err());
        assert!(parse_points("300:20").is_err());
        assert!(parse_points("45:x").is_err());
    }
}
