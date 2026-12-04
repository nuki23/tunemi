# TuneMi

Control del portátil para Ubuntu, al estilo de G-Helper: modos de rendimiento, curvas de ventilador, luz y RGB del teclado, límite de carga, modo de la gráfica y uso del sistema. Escrito en Rust. Parte de la familia Mimi.

Probado en un ASUS TUF Gaming F16 (Intel + NVIDIA RTX 3050) con Ubuntu 26.04 y GNOME 50. En otras marcas solo funciona lo estándar (`platform_profile`, límite de carga, hwmon, luz del teclado).

## Partes

| Parte | Qué hace |
|---|---|
| `tunemi-daemon` | Servicio de systemd (root). Única pieza que escribe en el hardware, con D-Bus y polkit. |
| `tunemi` | Línea de comandos: `tunemi status`, `tunemi mode turbo`, `tunemi fan show`… |
| `tunemi-gui` | Ventana GTK4 + libadwaita con las pestañas **Control** y **Sistema**. |

## Instalar

```bash
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev
cargo build --release
sudo scripts/install.sh            # desinstalar: sudo scripts/install.sh --uninstall
```

Después, abre **TuneMi** desde el menú de aplicaciones o ejecuta `tunemi-gui`. Si la ventana ya está abierta, volver a ejecutarla la cierra (pensado para la tecla Armoury Crate). `Esc` también la cierra.

## Ventana

- **Control**: modo (Silencioso, Equilibrado, Turbo), temperaturas, curva de ventilador, teclado, cuidado de batería (80 %), gráfica (Ahorro o Híbrido) y Dynamic Boost.
- **Sistema**: uso de CPU, memoria, gráfica integrada y NVIDIA; consumo, salud de la batería, las apps que más consumen, qué app usa la NVIDIA y qué procesos la mantienen despierta.

**Dynamic Boost** (nvidia-powerd) pasa energía del procesador a la NVIDIA para más FPS, pero la mantiene despierta y gasta batería. En automático, el servicio lo enciende solo en Turbo con cargador (en Equilibrado, solo con un juego abierto, cuando llegue el modo juego) y lo apaga con batería. Se puede forzar en *Siempre* o *Apagado*.

La ventana solo lee datos mientras está abierta, y solo de la pestaña visible, cada 2 s. La NVIDIA no se consulta si está dormida, para no despertarla.

**Curva de ventilador**: la primera vez hay que leer las curvas de fábrica (botón *Leer curvas de fábrica* o `tunemi fan capture`), con el cargador conectado y el equipo en reposo. Tu curva nunca puede quedar por debajo de la de ASUS, y desde 90 °C los ventiladores siempre van al 100 %. Si la CPU pasa de 95 °C, se vuelve a la curva de fábrica.

**Gráfica**: el cambio entre Ahorro e Híbrido se aplica al reiniciar. El servicio lo escribe al apagar el equipo, cuando ya no hay sesión gráfica usando la NVIDIA.

## Desenfoque con Blur my Shell

TuneMi sigue el tema claro u oscuro de GNOME. El desenfoque lo hace [Blur my Shell](https://github.com/aunetx/blur-my-shell) (el compositor), no la app: TuneMi usa un fondo semitransparente solo si Blur my Shell está desenfocando su ventana. Si no, usa un fondo sólido. Para activarlo:

1. Abre la configuración de Blur my Shell (desde *Extensiones* o `gnome-extensions prefs blur-my-shell@aunetx`).
2. Ve a la pestaña **Aplicaciones** y activa el desenfoque de aplicaciones.
3. En la **lista blanca**, añade `io.github.nuki23.Tunemi` (el id de la app, que en Wayland es también su clase de ventana).
4. Cierra y vuelve a abrir TuneMi.

El tinte se ajusta al brillo y al sigma de esa pestaña. Para forzar un modo: `TUNEMI_GLASS=1 tunemi-gui` (vidrio) o `TUNEMI_GLASS=0 tunemi-gui` (sólido).

## Línea de comandos

```bash
tunemi status
tunemi mode silencioso|equilibrado|turbo
tunemi battery-limit 80
tunemi kbd 0-3
tunemi rgb fijo|respiracion|ciclo|estroboscopico ff8000 [velocidad 0-2]
tunemi fan show | capture | set <modo> 45:20,58:40,68:75,80:95,88:100 | reset <modo> | apply
```

## Seguridad del kernel

tunemi solo usa interfaces estándar de sysfs y D-Bus: funciona con Secure Boot y `lockdown=integrity`, y no usa MSR, `/dev/mem` ni módulos propios.

## Licencia

GPL-3.0-or-later.
