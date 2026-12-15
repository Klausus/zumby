# Fase 0.2 · `zumby-web`: vídeo y YouTube

Código: `apps/zumby-web` (librería y ejecutable) y, para abrirlo desde la conversación, `spikes/poc-conversacion/src/video.rs`. Fecha: 15/12/2026. Solo macOS (WKWebView), `--release`, wry 0.58 + tao 0.38.

## Cómo se ejecuta

```sh
cargo build --release -p zumby-web -p poc-conversacion
./target/release/zumby-web video datos-dev/descargas/video.mp4 --diagnostico 10
./target/release/zumby-web youtube M7lc1UVf-VE directa --diagnostico 10
./target/release/zumby-web youtube M7lc1UVf-VE iframe --diagnostico 10     # da el error 153
cargo run --release -p poc-conversacion -- --mensajes 13                   # mensajes de vídeo y YouTube al final
cargo run --release -p poc-conversacion -- --abrir-videos ventana          # cambiar el modo por defecto
cargo run --release -p poc-conversacion -- --pulsar-video integrado --cerrar-video 6   # abre y cierra solo
```

`--diagnostico S` imprime cada segundo el estado de la página (visibilidad, vídeo, tiempo, errores) leyéndolo con `evaluate_script_with_callback`, que solo puede iniciar la app: la página no tiene ningún puente hacia Zumby.

## Resultados

| Prueba | Resultado |
|---|---|
| Vídeo local MP4 (H.264/AAC, 1280×720) por el protocolo interno `zumbyweb://` con Range (206) | ✅ Carga y se reproduce con sonido |
| YouTube en un iframe de una página propia (IFrame API, origen `zumbyweb://`) | ❌ **Error 153** (falta el Referer) |
| YouTube abriendo `youtube-nocookie.com/embed/<id>` directamente con `Referer: https://zumby.klausus.dev/` | ✅ Se reproduce (probado con dos vídeos) |
| Autoplay con el atributo `autoplay` o con `play()` desde la página | ❌ `NotAllowedError`, incluso sin sonido |
| `play()` lanzado por la app con `evaluate_script` | ✅ Arranca en 1 s (local) y 1,5 s (YouTube), con sonido |
| Ventana aparte al pulsar desde la app | ✅ Se abre delante |
| Visor "pegado al chat" en otro proceso (descartado) | ⚠️ Se veía, pero al arrastrar el chat iba con retraso y no cuadraba |
| Visor dentro de la ventana de chat (`wry` como vista hija de Slint) | ✅ Se crea en 0,2 s, el vídeo arranca en 1,5 s |

Lanzado desde una terminal en segundo plano, el visor queda detrás de las demás ventanas (`visibilityState: hidden`) y WebKit no reproduce. Desde la app, al pulsar, no pasa.

## Formas de abrir los vídeos (ajuste, CLAUDE.md §5)

1. **Dentro del chat** (por defecto): la ventana de chat se ensancha 560 px y a la derecha sale un panel (título y ✕) con un hueco negro. Rust crea encima del hueco el webview como **vista nativa hija** de la ventana de Slint: `zumby_web::preparar(...).with_bounds(hueco).build_as_child(&window.window_handle())`. El hueco se lee del `.slint` (`absolute-position`) y se recoloca al cambiar el tamaño de la ventana. Al cerrar, se destruye el webview y la ventana vuelve a su ancho. En Linux se usa la ventana aparte.
   - Botones del panel: abrir en ventana aparte, abrir con VLC (si está) y cerrar. Al sacar el vídeo se lee su segundo con `evaluate_script` (`SCRIPT_TIEMPO`) y se sigue desde ahí: `zumby-web --desde S` (vídeo local con `#t=S`, YouTube con `&start=S`) o `VLC --start-time=S` (en macOS se lanza el ejecutable de dentro del `.app`, porque `open -a` pierde los argumentos si VLC ya está abierto). Probado: dentro del chat iba por el 1,7 s y en la ventana aparte siguió en el 1,8 s.
2. **Ventana aparte**: el ejecutable `zumby-web`.
3. **VLC**: `open -a VLC` en macOS; `vlc.exe` de `Program Files` en Windows; `vlc` del `PATH` en Linux. Si no está, la opción del menú sale desactivada.
4. **Navegador**: YouTube por URL; el vídeo local con el navegador por defecto (en macOS, `NSWorkspace.URLForApplicationToOpenURL`; en la prueba con JXA).

Con clic derecho sobre el vídeo o la tarjeta de YouTube se elige cualquiera de las cuatro.

### Memoria del vídeo dentro del chat (macOS, renderizado por CPU)

| Momento | App | Procesos de WebKit |
|---|---|---|
| Sin vídeo | 47 MB | n/a |
| Con el vídeo dentro | 65 MB | 74 + 33 + 7 MB (contenido, GPU, red) |
| 8 s después de cerrarlo | 77 MB | 17 + 6 MB |

El visor se crea en 0,2 s y el vídeo arranca en 1,5 s.

**Abrir y cerrar muchas veces** (`--ciclos-video 30`: 3 s abierto y 2 s cerrado, medido 1,6 s después de cada cierre; script en `herramientas/medir_ciclos.py`):

| Tras cerrar el vídeo… | App | WebKit (2 procesos) |
|---|---|---|
| (antes de ninguno) | 59 MB | n/a |
| 1 | 100 MB | 26 MB |
| 5 | 101 MB | 26 MB |
| 10 | 101 MB | 29 MB |
| 20 | 101 MB | 29 MB |
| 30 | 101 MB | 28 MB |

**No hay fuga.** El primer vídeo deja unos 40 MB fijos en la app (WebKit cargado dentro del proceso) y los siguientes no suman. Los 30 vídeos arrancaron solos.

### Descartado: visor pegado al chat en otro proceso

Se probó una ventana sin marco de `zumby-web` pegada al borde derecho del chat, con su mismo estilo, que el chat movía al moverse. Al arrastrar se notaba el retraso y las dos ventanas no cuadraban. Meter el webview dentro de la ventana lo resuelve.

## Pendiente

- Probar a mano: arrastrar y redimensionar el chat con el vídeo dentro, VLC y navegador.
- Windows (WebView2) y Linux (WebKitGTK: códecs de GStreamer, Wayland).
- Linux X11: meter el visor dentro de la ventana (hay que atender el bucle de GTK desde el de Slint).
- Navegador por defecto en Windows y Linux (en la prueba, Edge y `xdg-settings`, sin probar).
