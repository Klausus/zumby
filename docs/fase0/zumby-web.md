# Fase 0.2 · `zumby-web`: vídeo y YouTube

Código: `apps/zumby-web` y, para abrirlo desde la conversación, `spikes/poc-conversacion/src/video.rs`. Fecha: 15/12/2026. Solo macOS (WKWebView), `--release`, wry 0.58 + tao 0.38.

## Cómo se ejecuta

```sh
cargo build --release -p zumby-web -p poc-conversacion
./target/release/zumby-web video datos-dev/descargas/video.mp4 --diagnostico 10
./target/release/zumby-web youtube M7lc1UVf-VE directa --diagnostico 10
./target/release/zumby-web youtube M7lc1UVf-VE iframe --diagnostico 10     # da el error 153
cargo run --release -p poc-conversacion -- --mensajes 13                   # mensajes de vídeo y YouTube al final
cargo run --release -p poc-conversacion -- --abrir-videos acoplado         # modo por defecto
cargo run --release -p poc-conversacion -- --pulsar-video acoplado         # lo abre solo al arrancar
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
| Visor "junto al chat" (sin marco, pegado a la derecha) | ✅ Visible, sigue a la ventana; se cierra al cerrar el chat o la app |

Lanzado desde una terminal en segundo plano, el visor queda detrás de las demás ventanas (`visibilityState: hidden`) y WebKit no reproduce. Desde la app, al pulsar, no pasa.

## Formas de abrir los vídeos (ajuste, CLAUDE.md §5)

1. **Junto al chat** (por defecto): con el mismo estilo que la ventana de chat. `zumby-web --acoplado X Y ANCHO ALTO` (píxeles físicos) crea una ventana transparente sin marco con dos vistas: una página propia que dibuja el borde, la barra de título y la ✕ (mismas medidas y colores que el `.slint`), y encima el contenido como vista hija. El chat cuadra sus esquinas derechas mientras tanto. Recibe por stdin `mover`, `mostrar`, `ocultar` y `cerrar`. La conversación escucha los eventos de winit (`Moved`, `Resized`, `Occluded`) y se los manda. Al cerrar stdin (la app se cierra) el visor se cierra. En Wayland se usa la ventana aparte.
2. **Ventana aparte**.
3. **VLC**: `open -a VLC` en macOS; `vlc.exe` de `Program Files` en Windows; `vlc` del `PATH` en Linux. Si no está, la opción del menú sale desactivada.
4. **Navegador**: YouTube por URL; el vídeo local con el navegador por defecto (en macOS, `NSWorkspace.URLForApplicationToOpenURL`; en la prueba con JXA).

Con clic derecho sobre el vídeo o la tarjeta de YouTube se elige cualquiera de las cuatro.

## Pendiente

- Probar a mano: arrastrar y redimensionar el chat con el visor acoplado, minimizar, VLC y navegador.
- Windows (WebView2) y Linux (WebKitGTK: códecs de GStreamer, Wayland).
- En el modo acoplado, al pulsar el chat el visor no sube con él si otra ventana lo tapa (son dos procesos). Valorarlo al usarlo.
- Las órdenes por stdin son texto simple; en la app serán JSON-RPC (§3).
- Navegador por defecto en Windows y Linux (en la prueba, Edge y `xdg-settings`, sin probar).
