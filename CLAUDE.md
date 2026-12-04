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

## Ventiladores (hallazgos)

Fuente: `drivers/platform/x86/asus-wmi.c` (kernel master) y lectura del hardware real. Código en `crates/tunemi-core/src/fan.rs` y `crates/tunemi-daemon/src/fans.rs`.

- hwmon `asus_custom_fan_curve`: `pwm1` = CPU, `pwm2` = GPU (no hay `pwm3`/central en este equipo). 8 puntos por ventilador: `pwmN_auto_pointM_temp` (°C) y `pwmN_auto_pointM_pwm` (0–255).
- **Los archivos son una copia en memoria del kernel, no lo que corre en el firmware.** Escribir un punto no envía nada: solo marca la copia como desactivada (y `pwmN_enable` pasa a leer `2` aunque el firmware siga con la curva anterior). Hay que escribir los 16 valores y después `pwmN_enable=1`.
- `pwmN_enable`:
  - Lectura: `1` = curva propia activa, `2` = no (nunca da `3`). Puede estar desactualizado (ver abajo).
  - `1`: el kernel valida (temperatura y PWM no decrecientes) y envía la curva al firmware.
  - `2`: desactiva la curva propia; reescribe `throttle_thermal_policy`, y el firmware vuelve a su curva de fábrica del modo actual. No borra la copia.
  - `3`: recarga en la copia la curva de fábrica **del modo actual** desde el firmware y pasa a `2`. Es la única forma de leer la curva de fábrica.
- **Las curvas no se guardan por modo.** Cambiar de modo (`platform_profile`, F5) solo cambia la política térmica: el firmware pasa a la curva de fábrica del nuevo modo y la propia se pierde, pero la copia de sysfs no se actualiza y `pwmN_enable` puede seguir diciendo `1`. Por eso el daemon reaplica la curva guardada en cada cambio de modo.
- La curva de fábrica de otro modo solo se lee cambiando a ese modo y escribiendo `enable=3`: `tunemi fan capture` lo hace una vez para los tres y restaura el modo original.
- **Redondeo:** el kernel guarda `255*%/100` y envía `100*pwm/255` (ambos truncan). Un 12 % de fábrica se lee como 30 y, reescrito tal cual, el firmware recibe 11 %. Por eso:
  - porcentaje de fábrica = `ceil(100*pwm/255)` (exacto para valores que guardó el kernel);
  - al escribir, `pwm = ceil(%*255/100)`, así el firmware recibe exactamente el porcentaje pedido.
- Curva de fábrica de **balanced** leída en este equipo (°C:PWM → %):
  - CPU: 52:2, 55:30, 58:71, 61:94, 64:119, 66:137, 68:173, 97:255 → 1, 12, 28, 37, 47, 54, 68, 100 %
  - GPU: 52:2, 55:30, 58:63, 61:91, 64:122, 66:150, 68:178, 97:255 → 1, 12, 25, 36, 48, 59, 70, 100 %
  - Sube fuerte a partir de 58 °C (68 % a 68 °C): una curva "más rápida" tiene que superarla también ahí.
- Cambios de modo: el kernel llama a `sysfs_notify(platform_profile)` en todos los caminos (escritura en sysfs, `platform_profile_cycle` de F5, notificaciones del driver). El daemon lo vigila con `poll(POLLPRI)`, sin sondeo, así que no depende de que power-profiles-daemon emita `ActiveProfile`. PPD también vigila ese archivo (GFileMonitor), pero no está verificado que F5 genere la señal en Ubuntu 26.04.
- Reglas del daemon:
  - La curva del usuario debe estar en todo punto por encima de la de fábrica de cada ventilador (se compara en la unión de las temperaturas de ambas, interpolando), empezar no más tarde que la de fábrica, ser estrictamente creciente en temperatura y no decreciente en %, tener 100 % en todo punto ≥ 90 °C y terminar en 100 % a 90 °C o antes. Se rellena hasta 8 puntos con puntos al 100 % justo después del último.
  - Vigilancia cada 5 s solo con curva propia activa: CPU > 95 °C (o sin lectura) → curva de fábrica, evento en el journal y en `state.toml` (`fan.last_overheat`, `fan.locked_out`). No se reaplica hasta `tunemi fan apply` o `fan set`, y solo si la CPU bajó de 85 °C.
  - `ExecStopPost=tunemi-daemon --restore-factory` (escribe `enable=2`) cubre parada, fallo, SIGKILL y apagado.

## GUI y gráficas (hallazgos)

- **El renderizador Vulkan de GTK (por defecto desde 4.16) despierta la NVIDIA** al crear la instancia y enumerar GPU (comprobado: `suspended → active` al abrir la ventana). `tunemi-gui` fija `GSK_RENDERER=gl` y `GDK_DISABLE=vulkan` antes de iniciar GTK si el usuario no eligió otro; con GL la NVIDIA sigue dormida.
- Tener `/dev/nvidia*` abierto no impide que la NVIDIA se duerma (gnome-shell lo tiene abierto y queda `suspended`); lo que la despierta es inicializarla (NVML, Vulkan, CUDA). Aun así NVML se abre y se cierra en cada muestra.
- gnome-shell aparece en los procesos gráficos de NVML aunque no la use: se excluye de "Usando la NVIDIA".
- Intel sin privilegios: `perf_event_paranoid=4` impide el PMU de i915. Se usa la residencia en RC6 (`card*/gt/gt0/rc6_residency_ms`, uso = tiempo fuera de RC6) y `gt_act_freq_mhz` (0 = en reposo).
- Apps por proceso: scope de systemd en formato XDG `app[-<lanzador>]-<id>[-<sufijo>].scope`; los `-` del id van escapados (`\x2d`), se separa antes de quitar el escape.
- Gráfica Ahorro/Híbrido (`dgpu_disable`): escribirla con la NVIDIA en uso la desconecta en caliente y puede colgar el equipo. El daemon la guarda como pendiente y la escribe en `ExecStopPost=--on-stop` solo si el sistema se apaga (`systemctl is-system-running` = `stopping`); el servicio va `Before=systemd-user-sessions.service display-manager.service` para detenerse después de GDM y las sesiones. Se rechaza Ahorro con `gpu_mux_mode=0`.
- Ayudas de desarrollo: `TUNEMI_BUS=session` (GUI y CLI contra `tunemi-daemon --dev <raíz> <estado>`; la GUI usa entonces el id `…Tunemi.Devel`), `TUNEMI_GLASS=0/1`, `TUNEMI_SNAPSHOT=archivo.png` (+ `TUNEMI_TAB=system`) guarda la ventana como imagen.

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
