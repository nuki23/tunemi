# tunemi

Parte de la familia Mimi (como termmi y hubmi). Control del portátil para Ubuntu, en el estilo de G-Helper: modos de rendimiento, curvas de ventilador, luces del teclado, batería, gráfica y uso del sistema. Escrita en Rust para que sea eficiente.

Diseño de referencia (pantallas, avisos y mapa de teclas): https://claude.ai/artifact/3ySGYUNWa1vgysSdEG62jW

## Equipo de desarrollo (hardware real)

- ASUS TUF Gaming F16, Intel Core + NVIDIA RTX 3050 Laptop 6 GB (gráficos híbridos)
- Ubuntu 26.04 LTS, GNOME 50 (Wayland), driver NVIDIA 620, Secure Boot activado
- Interfaces del kernel confirmadas en este equipo:
  - `/sys/firmware/acpi/platform_profile` → `quiet balanced performance`
  - hwmon `asus_custom_fan_curve` → curvas de ventilador personalizadas
  - hwmon `asus`, `coretemp`, `acpitz`, `BAT0`
  - `/sys/class/leds/asus::kbd_backlight/` → `brightness`, `max_brightness`, `kbd_rgb_mode`, `kbd_rgb_state` (+ `_index`)
  - `/sys/devices/platform/asus-nb-wmi/` → `charge_mode`, `dgpu_disable`, `gpu_mux_mode`, `nv_dynamic_boost`, `nv_temp_target`, `ppt_pl1_spl`, `ppt_pl2_sppt`, `panel_od`, `throttle_thermal_policy`
  - Teclas por "Asus WMI hotkeys": `KEY_PROG3` (202) y `KEY_PROG4` (203). Probablemente PROG3 = Armoury Crate y PROG4 = Aura (F4); confirmar.
- Seguridad del kernel (requisitos del anti-cheat de Fortnite, confirmado en `/sys/kernel/security/`): `lockdown=integrity`, kexec desactivado (`kexec_load_disabled=1`) y BPF LSM activo. Por eso tunemi **nunca** usa:
  - MSR (`/dev/cpu/*/msr`, `msr-tools`, undervolt por MSR), `/dev/mem`, `/dev/port` ni `ioperm`/`iopl`.
  - Módulos del kernel propios o sin firmar (DKMS incluido), ni acceso directo al EC (`ec_sys`, `acpi_call`).
  - Nada más que el lockdown bloquee. Solo interfaces estándar de sysfs/D-Bus (`asus-nb-wmi`, hwmon, `platform_profile`, power-profiles-daemon, NVML), que funcionan con lockdown.
- Lo que Ubuntu ya hace solo (NO reimplementar): brillo del teclado con F2/F3 (con su aviso), volumen, micrófono, brillo de pantalla, F5 cambia `platform_profile` en el kernel.

## Arquitectura

Workspace de Cargo:

- `crates/tunemi-core`: lógica y hardware. Un trait `Laptop` (o similar) con lo que el equipo sabe hacer: modos, temperaturas y ventiladores, curvas, teclado, batería, gráfica. Detección de funciones al iniciar (`capabilities()`), para que la interfaz oculte lo que no existe.
  - `backend/asus.rs`: interfaces de `asus-nb-wmi`, `asus_custom_fan_curve`, RGB.
  - `backend/generic.rs`: solo lo estándar (`platform_profile`, `charge_control_end_threshold`, hwmon, leds). Así funciona en otras marcas en el futuro.
- `crates/tunemi-daemon`: servicio de systemd con permisos de root. Expone una API por D-Bus de sistema (`io.github.nuki23.Tunemi`), con polkit. Aplica modos, curvas, límite de batería, RGB y los cambios automáticos. Nada más.
- `crates/tunemi-gui`: ventana GTK4 + libadwaita (crates `gtk4`, `libadwaita`). Habla con el daemon por D-Bus (`zbus`).
- `crates/tunemi-cli`: comando `tunemi` (ej. `tunemi mode turbo`, `tunemi status`). Útil para probar el daemon antes de tener la interfaz.
- `extension/`: extensión de GNOME Shell (JavaScript, obligatorio para extensiones) con el menú de la barra superior, los atajos de las teclas PROG3/PROG4 y los avisos (OSD) usando el sistema nativo de GNOME (`Main.osdWindowManager`).

IDs: app `io.github.nuki23.Tunemi`, extensión `tunemi@nuki23.github.io`.

## Reglas de eficiencia (obligatorias)

1. El daemon es mínimo: solo aplica modos, curvas, límite de batería, RGB y automatizaciones. Reacciona a eventos (udev, D-Bus, cargador conectado), no hace sondeo constante.
2. La ventana lee CPU, RAM, gráficas y procesos solo mientras está abierta (cada 1–2 s). Cerrada: nada.
3. NVIDIA: antes de leer cualquier dato, revisar `/sys/bus/pci/devices/<dGPU>/power/runtime_status`. Si no está `active`, NO consultarla: consultar la despierta y gasta batería.
4. Datos de NVIDIA con NVML (crate `nvml-wrapper`), nunca ejecutando `nvidia-smi`.
5. Modo juego: vigilar cuándo la NVIDIA pasa a `active` (sysfs, sin costo) y solo entonces ver qué proceso la usa. Si es un juego (Steam, Epic, Lutris o lista del usuario), pasar a Turbo; al cerrarlo, volver al modo anterior.
6. Barra superior: temperatura cada 5 s como mucho.
7. Sin efectos RGB animados por software: usar los modos de hardware de `kbd_rgb_mode`.
8. Mínimos de ventilador = curva de fábrica de ASUS de cada modo. La curva del usuario nunca puede bajar de ahí. Sobre 90 °C, 100% siempre.

## Decisiones importantes

- Ubuntu usa `power-profiles-daemon` para el modo de energía del menú de GNOME. Para no pelear con él, cambiar el modo a través de su API de D-Bus (`power-saver`/`balanced`/`performance` ↔ `quiet`/`balanced`/`performance`) en vez de escribir `platform_profile` directamente. Verificar cómo se comporta en Ubuntu 26.04.
- Estilo visual: GNOME/libadwaita oscuro, redondeado y simétrico, como en el diseño. Si el usuario tiene Blur my Shell, fondo semitransparente; si no, fondo sólido.
- Cambios de `gpu_mux_mode` requieren reiniciar: la interfaz debe avisarlo.
- Cualquier escritura en sysfs pasa por el daemon; la interfaz y la extensión nunca escriben directamente.

## Orden de trabajo

1. `tunemi-core` + `tunemi-cli` leyendo estado (modo, temperaturas, ventiladores, batería, teclado). Solo lectura.
2. `tunemi-daemon` con D-Bus y polkit: cambiar modo, límite de batería, brillo y RGB.
3. Curvas de ventilador con mínimos por modo.
4. `tunemi-gui` con las pestañas Control y Sistema.
5. Extensión de GNOME: menú, teclas y avisos.
6. Automatizaciones: según el cargador y modo juego.

## Idioma

El usuario habla español: explicaciones, mensajes de la interfaz y commits en español. Nombres de código en inglés.
