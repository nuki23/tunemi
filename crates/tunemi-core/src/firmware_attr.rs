//! Atributos de firmware de ASUS.
//!
//! Desde el kernel 6.19 el driver `asus-armoury` los expone en
//! `/sys/class/firmware-attributes/asus-armoury/attributes/<nombre>/current_value`
//! y el kernel avisa de que la ruta antigua
//! (`/sys/devices/platform/asus-nb-wmi/<nombre>`) desaparecerá. Se usa la nueva
//! y la antigua solo como respaldo: si no existe la nueva o si falla (en el TUF
//! F16, `nv_dynamic_boost` da ENODEV por la nueva y funciona por la antigua).
//!
//! Comprobar si un archivo existe no genera el aviso; leerlo o escribirlo sí.

use crate::Sysfs;

/// El kernel llama a la clase `firmware-attributes`; se acepta también con guion bajo.
const CLASS_DIRS: [&str; 2] = [
    "/sys/class/firmware-attributes/asus-armoury/attributes",
    "/sys/class/firmware_attributes/asus-armoury/attributes",
];
const LEGACY: &str = "/sys/devices/platform/asus-nb-wmi";

fn class_dir(sysfs: &Sysfs, name: &str) -> Option<String> {
    CLASS_DIRS
        .iter()
        .map(|d| format!("{d}/{name}"))
        .find(|d| sysfs.exists(&format!("{d}/current_value")))
}

fn legacy(name: &str) -> String {
    format!("{LEGACY}/{name}")
}

pub fn exists(sysfs: &Sysfs, name: &str) -> bool {
    class_dir(sysfs, name).is_some() || sysfs.exists(&legacy(name))
}

/// Valor actual, sin espacios.
pub fn read(sysfs: &Sysfs, name: &str) -> Option<String> {
    class_dir(sysfs, name)
        .and_then(|d| sysfs.read(&format!("{d}/current_value")))
        .or_else(|| sysfs.read(&legacy(name)))
}

pub fn read_parse<T: std::str::FromStr>(sysfs: &Sysfs, name: &str) -> Option<T> {
    read(sysfs, name)?.parse().ok()
}

/// Rango de un atributo entero (solo lo da la ruta nueva).
pub fn range(sysfs: &Sysfs, name: &str) -> Option<(i64, i64)> {
    let d = class_dir(sysfs, name)?;
    let min = sysfs.read_parse(&format!("{d}/min_value"))?;
    let max = sysfs.read_parse(&format!("{d}/max_value"))?;
    Some((min, max))
}

pub fn write(sysfs: &Sysfs, name: &str, value: &str) -> std::io::Result<()> {
    if let Some(d) = class_dir(sysfs, name) {
        match sysfs.write(&format!("{d}/current_value"), value) {
            Ok(()) => return Ok(()),
            Err(e) if !sysfs.exists(&legacy(name)) => return Err(e),
            Err(_) => {}
        }
    }
    sysfs.write(&legacy(name), value)
}
