# Fase 0.1 · Prueba de concepto de la conversación en Slint

Código: `spikes/poc-conversacion`. Fecha: 15/12/2026. Mac con Apple Silicon (macOS 26.4), compilación `--release`, Slint 1.19.1.

## Cómo se ejecuta

Los recursos de prueba (fuente Noto Color Emoji, diccionario es_ES, sticker y nota de voz) están en `datos-dev/descargas/`, que no va al repositorio. Ver "Recursos" al final.

```sh
cargo run --release -p poc-conversacion                    # 1 ventana, 1.000 mensajes
cargo run --release -p poc-conversacion -- --ventanas 5
cargo run --release -p poc-conversacion -- --temblor-contenido   # temblor como en Wayland
cargo run --release -p poc-conversacion -- --revisar "una prueva"  # corrector desde la terminal
cargo run --release -p poc-conversacion -- --render gpu    # aceleración gráfica (OpenGL)
SLINT_BACKEND=winit-skia ...   # SLINT_BACKEND tiene prioridad sobre --render
```

Más opciones en la cabecera de `src/main.rs`.

## Resultados medidos

### Memoria y CPU (huella física, como el Monitor de Actividad)

| Renderizador | Emojis | 1 ventana | 5 ventanas | CPU en reposo |
|---|---|---|---|---|
| **Software** | Noto (CBDT) | **60 MB** | **111 MB** ✅ | 0,5 % ✅ |
| Software | Sistema (Apple) | 50 MB | 106 MB | 0,7 % |
| femtovg (OpenGL) | Noto (CBDT) | 99 MB | 299 MB ❌ | 0,6 % |
| femtovg (OpenGL) | Sistema (Apple) | 90 MB | 289 MB ❌ | 0,5 % |

- Umbral: ≤ 120 MB con 5 conversaciones. **Solo lo cumple el renderizador por software.**
- Con femtovg, cada ventana cuesta unos 50 MB (contexto OpenGL, búferes y caché de glifos por ventana). Con software, unos 13 MB.
- La fuente Noto en mapa de bits añade unos 10 MB frente al emoji del sistema.

### Scroll (1.000 mensajes, desplazamiento continuo)

| Renderizador | Fotogramas/s | CPU mientras se desplaza |
|---|---|---|
| Software | 60 ✅ | 41 % de un núcleo |
| femtovg | 60 ✅ | 7 % de un núcleo |

### Sticker WebP animado visible (20 fps)

| Renderizador | CPU |
|---|---|
| Software | ~27 % ⚠️ |
| femtovg | ~10 % |

En macOS el renderizador por software presenta la ventana entera en cada fotograma. Fuera de pantalla no gasta nada (la lista es virtual y solo existen las filas visibles).

### Tiempos de carga

| Qué | Tiempo |
|---|---|
| 1.000 mensajes: entidades → markdown → `StyledText` | 1,5 ms |
| Registrar la fuente Noto Color Emoji (10 MB) | 7 ms (300 ms en frío) |
| Cargar el diccionario es_ES | 10–20 ms |
| Revisar una frase con 4 palabras dudosas (con sugerencias) | **60 ms** ⚠️ |
| Decodificar 3,4 s de nota de voz OGG Opus (Rust puro) | 146 ms |

## Qué funciona (comprobado con capturas)

- **Texto enriquecido con `StyledText`**: negrita, cursiva, tachado, subrayado, código, enlaces, menciones en color y saltos de línea. Se genera en tiempo de ejecución desde el modelo de entidades (`src/markdown.rs`, con tests), escapando la puntuación para que el texto del usuario nunca se interprete como formato.
- **Emojis en color dentro del texto** con la fuente del paquete registrada como familia genérica `Emoji` (API `unstable-fontique-012`): banderas, tonos de piel, secuencias compuestas (👨‍👩‍👧‍👦, 🏳️‍🌈, 👩🏻‍💻) y emojis recientes (🫠 🪿 🫎). Mensajes de solo emojis en grande.
- Sticker WebP animado con transparencia.
- Nota de voz OGG Opus decodificada con `ogg` + `opus-decoder` (Rust puro, sin libopus) y reproducida con `rodio`.
- Ventana sin marco del sistema, con esquinas redondeadas, barra de título propia e iconos vectoriales.
- Corrector con `spellbook` + diccionario es_ES de LibreOffice: detecta y sugiere bien.

## Renderizador Skia (probado después)

Compilado con `--features skia` (el binario pasa de 11 a 19 MB). En macOS Skia usa Metal. Medido con el mismo binario:

| Renderizador | 1 ventana | 5 ventanas | Sticker animándose | Scroll continuo | Reposo |
|---|---|---|---|---|---|
| Software (modo CPU) | 60 MB | 110 MB | 32 % | 41 % | ~0,5 % |
| femtovg (modo GPU) | 99 MB | 298 MB | 9 % | 7 % | ~0,5 % |
| **Skia (Metal)** | **63 MB** | **138 MB** | **10 %** | 25 % | ~0,5 % |

Skia mantiene los 60 fps y es el mejor equilibrio, **pero no dibuja los emojis de los paquetes**: con Skia (Metal, OpenGL o software) solo salen los emojis del sistema (Apple Color Emoji). Las fuentes registradas por la app, tanto CBDT como sbix, salen en blanco. Probablemente porque en macOS Skia dibuja el texto con CoreText. Queda descartado como modo GPU mientras no se resuelva; hay que volver a probarlo en Windows y Linux.

### sbix

Se ha convertido Noto Color Emoji de CBDT a **sbix** (el formato de Apple) con `herramientas/cbdt_a_sbix.py` (fontTools; 4.004 glifos, 10 MB). Se prueba con `--emojis noto-sbix`. Se ve igual que la CBDT con software y femtovg, así que sbix es un buen formato de destino para los paquetes importados.

## Limitaciones encontradas

1. **Las fuentes COLRv1 no se dibujan** (ni con software ni con femtovg). Solo funcionan las fuentes de emojis en **mapa de bits** (CBDT como Noto, sbix como Apple). Consecuencia: los paquetes de emojis tienen que ser fuentes en mapa de bits; los paquetes de imágenes PNG se convertirán a una fuente CBDT o sbix al importarlos.
2. **Emojis que por defecto son de texto** (✈️, ☺️…): aunque lleven el selector U+FE0F, el motor de texto (parley) usa la fuente normal y salen en blanco y negro. ❤️ sí sale en color. Hay que investigarlo o comunicarlo a parley.
3. **`StyledText` no admite imágenes en línea**: por eso los emojis van como fuente (se seleccionan y se copian como texto Unicode, que es lo correcto). Los emoticonos animados estilo MSN (GIF) no pueden ir dentro del texto con este enfoque.
4. **El cuadro de texto (`TextEdit`) no puede subrayar palabras**: el corrector muestra las palabras dudosas y sus sugerencias debajo del cuadro, como fichas que se pulsan.
5. **El corrector tarda ~60 ms en sugerir**: hay que lanzarlo cuando el usuario deja de escribir (~400 ms) y fuera del hilo de la interfaz.
6. **El sticker animado cuesta ~27 % de CPU** con el renderizador por software.
7. **Decodificar una nota de voz entera de golpe** tarda ~4 % de su duración: una nota de 2 minutos serían ~5 s. Hay que decodificar en streaming mientras suena.
8. Los widgets estándar siguen el modo oscuro del sistema: se fuerza el esquema claro.

## Decisiones (aprobadas el 15/12/2026 y aplicadas en la prueba)

- **Renderizado a elección del usuario** (`--render cpu|gpu`): CPU (software, por defecto) o GPU (OpenGL). Se aplica al reiniciar.
- **Stickers animados: 3 vueltas y se paran**; vuelven a animarse al pasar el ratón por encima.
- **Corrector con retardo** (400 ms tras la última tecla) y en un hilo aparte; descarta resultados si el texto ha cambiado.
- **Notas de voz en streaming**: `NotaOpus` es un `Source` de rodio que decodifica paquete a paquete.
- **Paquetes de emojis como fuentes en mapa de bits**: Noto Color Emoji (CBDT) por defecto; los paquetes de PNG se convierten a fuente al importar.

### Medidas tras aplicar las decisiones

| Caso | `--render cpu` | `--render gpu` |
|---|---|---|
| Sticker en pantalla, mientras da sus 3 vueltas | 30 % CPU | 9 % CPU |
| Sticker en pantalla, ya parado | **0,6 % CPU** | 0,5 % CPU |
| Memoria con 1 ventana | 59 MB | 92 MB |
| Corrector (4 dudosas con sugerencias), en su hilo | 75 ms sin bloquear la interfaz | igual |

## Pendiente de probar a mano (no se puede comprobar con capturas)

| Prueba | Cómo |
|---|---|
| Acentos con tecla muerta, ñ, ¿¡ | Escribir en el cuadro de texto |
| IME (chino/japonés) | Activar un método de entrada del sistema y escribir |
| Corrector | Escribir "una prueva " y pulsar la sugerencia |
| Selección y copiar | Seleccionar parte de un mensaje y Cmd+C; clic derecho › "Copiar mensaje" |
| Enlaces | Pulsar el enlace (sale en la consola) |
| Arrastrar, minimizar, cerrar | Desde la barra de título propia |
| Zumbido | Botón Zumbido: tiembla y suena; a los 3 s tiembla otra vez (zumbido de Ana); cuenta atrás de 10 s |
| Nota de voz | Botón ▶: reproduce; otra vez: pausa; otra vez: continúa. Al terminar vuelve a empezar. Una sola a la vez |
| Redimensionar | El texto se reparte de nuevo |
| Windows y Linux (X11 y Wayland) | Repetir todo, con medidas |

## Recursos de prueba (`datos-dev/descargas/`)

| Fichero | Origen | Licencia |
|---|---|---|
| `NotoColorEmoji.ttf`, `Noto-COLRv1.ttf` | `github.com/googlefonts/noto-emoji` (`2D/fonts/`) | OFL-1.1 |
| `NotoColorEmoji-sbix.ttf` | Generada con `herramientas/cbdt_a_sbix.py` (requiere `pip install fonttools`) | OFL-1.1 |
| `es_ES.aff`, `es_ES.dic` | `github.com/LibreOffice/dictionaries` (`es/`) | GPL-3 / LGPL-3 / MPL-1.1 (a elegir) |
| `sticker.webp` | Generado con ffmpeg + `img2webp` | Propio |
| `nota.ogg` | Generada con `say` + ffmpeg (Opus) | Propio |
