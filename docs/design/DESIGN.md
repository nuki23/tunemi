# Diseño de TuneMi

Referencia visual para la interfaz GTK4 + libadwaita. Los archivos `.dc.html` de esta carpeta son maquetas de diseño (HTML), no código para usar: léelos para sacar medidas, textos, colores y estructura. La app real se hace en Rust con GTK4 + libadwaita.

## Archivos

| Archivo | Qué muestra |
|---|---|
| `Main.dc.html` | Ventana principal, pestaña **Control** (incluye la variante con vidrio vía la prop `glass`) |
| `Sistema.dc.html` | Ventana principal, pestaña **Sistema** |
| `TopBar.dc.html` | Menú rápido de la barra superior (extensión de GNOME) |
| `Avisos.dc.html` | Avisos en pantalla (OSD) para F5, F2/F3 y Aura |
| `Teclas.dc.html` | Mapa de teclas especiales del TUF F16 |
| `Escritorio.dc.html` | Todo junto sobre el escritorio con Blur my Shell |

## Estilo

- Redondeado y simétrico, como GNOME/libadwaita. Sigue el tema claro u oscuro de GNOME en vivo (`AdwStyleManager`).
- Fuente: la del sistema (Adwaita Sans / Inter). Tamaños: título 16 px bold, etiquetas 12–13 px, notas 11 px, números grandes 18 px bold.
- Ventana: 780 px de ancho fijo, alto máximo 720 px (con scroll solo si la pantalla no alcanza). Padding 18 px. Separación entre bloques y entre columnas: 14 px.
- **Dos columnas de igual ancho** en ambas pestañas, alineadas arriba. Mismo padding y mismos radios en las dos.

## Colores (modo sólido)

| Uso | Oscuro | Claro |
|---|---|---|
| Fondo de la ventana | `#2e2e2e` | `#fafafb` |
| Tarjetas | `#3a3a3a` | `#ffffff` + borde `1px rgba(0,0,0,0.07)` |
| Selectores segmentados / gráfica | `#2e2e2e` | `#ececee` |
| Botón de modo inactivo | `#454545` | `#e2e2e5` |
| Texto / secundario | `#ffffff` / `#c0c0c0` | `rgba(0,0,0,0.85)` / `rgba(0,0,0,0.6)` |
| Interruptor apagado | `#5e5e5e` | `#c8c8cc` |
| Curva del usuario | `#78aeed` | `#1c71d8` |
| Curva de fábrica (punteada) | texto al 55 % | texto al 55 % |
| Activo / acento | acento del sistema | acento del sistema |

## Modo vidrio (con Blur my Shell)

La ventana es semitransparente y **Blur my Shell desenfoca lo que hay detrás** (la app no aplica desenfoque propio). Solo se usa si la extensión está activa, el desenfoque de aplicaciones encendido y `io.github.nuki23.Tunemi` en la lista blanca (o "todas"); si no, fondo sólido. Tinte como los menús de GNOME:

| Uso | Oscuro | Claro |
|---|---|---|
| Fondo de la ventana | `rgba(30,30,30,α)` + borde `1px rgba(255,255,255,0.10)` | `rgba(250,250,250,α)` + borde `1px rgba(0,0,0,0.08)` |
| Tarjetas (como "Hoy" del calendario) | `rgba(255,255,255,0.07)` + borde `1px rgba(255,255,255,0.08)` | `rgba(255,255,255,0.55)` + borde `1px rgba(0,0,0,0.06)` |
| Selectores / gráfica | `rgba(0,0,0,0.22)` | `rgba(0,0,0,0.06)` |
| Botón de modo inactivo | `rgba(255,255,255,0.10)` | `rgba(0,0,0,0.07)` |

α = 0.68, menos si el brillo de Blur my Shell oscurece el fondo y más si el sigma es bajo (entre 0.58 y 0.75).

## Radios

- Ventana: 22 px. Tarjetas y filas: 14 px. Selectores: 10 px (botones internos 8 px). Interruptores: píldora.

## Pestaña Control

Encabezado: "TuneMi" a la izquierda; selector "Control | Sistema" a la derecha.

**Columna izquierda**
1. Tres botones de modo (68 px de alto) con ícono: Silencioso (hoja), Equilibrado (balanza), Turbo (rayo).
2. Dos tarjetas: CPU y NVIDIA (temperatura grande + "Ventilador N RPM").
3. Ventiladores: título + selector "Del modo | Mi curva". En "Mi curva": gráfica 120 px de alto (fábrica punteada, usuario sólida), eje 40°–95°, controles por punto con mínimo = curva de fábrica y botón "Restablecer".
4. Nota: "Esc para cerrar · F5 cambia el modo".

**Columna derecha**
1. Teclado: brillo, efecto (Estático, Respirar, Ciclo, Estrobo) y 6 colores.
2. Fila "Cuidar batería (80 %)" con interruptor.
3. Tarjeta "Gráfica": selector "Ahorro | Híbrido" (aviso de reinicio) y, separado por una línea, "Dynamic Boost" con estado Activo/Inactivo, explicación (más FPS pasando energía del procesador a la gráfica; mantiene la NVIDIA despierta y gasta batería), motivo del estado y selector avanzado "Automático | Siempre | Apagado".
4. Tarjeta "Automático": "Según el cargador" y "Modo juego".

## Pestaña Sistema

**Columna izquierda**
1. Barras de uso (8 px): Procesador, Memoria, Gráfica integrada, NVIDIA (naranja `#ff7800`; "Dormida" + nota cuando no está activa).
2. Dos tarjetas: "Consumo ahora" (W) y "Salud de batería" (%).
3. Nota: "Estos datos solo se leen mientras esta pestaña está visible".

**Columna derecha**
1. "Apps que más consumen": 3 filas con nombre, nota y "CPU x % · RAM".
2. "Usando la NVIDIA": app actual o "Ninguna app · ahorrando batería".
3. "Qué mantiene despierta la NVIDIA": con la NVIDIA activa, procesos con `/dev/nvidia*` abierto (nombre, PID, dispositivos; máx. 5). Dormida: "Nada: está dormida".
