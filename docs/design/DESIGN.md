# Diseño de tunemi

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

- Oscuro, redondeado y simétrico, como GNOME/libadwaita.
- Fuente: la del sistema (Adwaita Sans / Inter). Tamaños: título 16 px bold, etiquetas 12–13 px, notas 11 px, números grandes 18 px bold.
- Ancho de la ventana: 460 px fijo. Padding 18 px. Separación entre bloques 14 px.

## Colores (modo sólido)

| Uso | Color |
|---|---|
| Fondo de la ventana | `#2e2e2e` |
| Tarjetas | `#3a3a3a` |
| Fondo de selectores segmentados / gráfica | `#2e2e2e` |
| Botón de modo inactivo | `#454545` |
| Activo / acento | `#1c71d8` (usar el acento del sistema si existe) |
| Texto | `#ffffff` |
| Texto secundario | `#c0c0c0` |
| Interruptor apagado | `#5e5e5e` |
| Curva del usuario | `#78aeed` |
| Curva de fábrica (punteada) | `#9a9a9a` |

## Colores (modo vidrio, con Blur my Shell)

| Uso | Color |
|---|---|
| Fondo de la ventana | `rgba(30,30,30,0.55)` + borde `1px rgba(255,255,255,0.12)` |
| Tarjetas | `rgba(255,255,255,0.08)` |
| Selectores / gráfica | `rgba(0,0,0,0.25)` |
| Botón de modo inactivo | `rgba(255,255,255,0.12)` |

## Radios

- Ventana: 22 px. Tarjetas grandes: 14 px. Tarjetas pequeñas y filas: 12 px. Selectores: 10 px (botones internos 8 px). Interruptores: píldora.

## Estructura de la pestaña Control (de arriba a abajo)

1. Encabezado: "ASUS Control" (o "tunemi") a la izquierda; selector "Control | Sistema" a la derecha.
2. Tres botones de modo (68 px de alto) con ícono: Silencioso (hoja), Equilibrado (balanza), Turbo (rayo).
3. Dos tarjetas: CPU y NVIDIA (temperatura grande + "Ventilador N RPM").
4. Ventiladores: título + selector "Del modo | Mi curva". En "Mi curva": gráfica 120 px de alto (fábrica punteada, usuario sólida), eje 40°–95°, 4 controles por punto (50°, 65°, 75°, 85°) con mínimo = curva de fábrica, nota "Mínimo de ASUS… Sobre 90° siempre va al 100 %" y botón "Restablecer".
5. Teclado: control de brillo (Off, Bajo, Medio, Alto), selector de efecto (Estático, Respirar, Ciclo, Estrobo) y 6 colores (blanco, azul, morado, rojo, naranja, verde).
6. Fila "Cuidar batería (80 %)" con interruptor.
7. Fila "Gráfica" con selector "Ahorro | Híbrido".
8. Tarjeta "Automático" con "Según el cargador" y "Modo juego" (interruptores).
9. Nota al pie: "Tecla Armoury Crate para abrir o cerrar · F4 Aura cambia el efecto".

## Estructura de la pestaña Sistema

1. Encabezado igual, con "Sistema" activo.
2. Tarjeta con barras de uso (8 px de alto): Procesador, Memoria, Gráfica integrada, NVIDIA RTX 3050 (naranja `#ff7800`; "Dormida" cuando no está activa + nota "no se consulta para no gastar batería").
3. Dos tarjetas: "Consumo ahora" (W) y "Salud de batería" (%).
4. Tarjeta "Apps que más consumen": 3 filas con nombre, nota (ventana abierta / segundo plano) y "CPU x% · RAM".
5. Tarjeta "Usando la NVIDIA": app actual o "Ninguna app · ahorrando batería".
6. Nota al pie: "Estos datos solo se leen mientras esta ventana está abierta".
