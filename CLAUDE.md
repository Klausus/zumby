# Zumby: Chat con Zumbidos

> Cliente de mensajería multiprotocolo estilo MSN Messenger.
> Memoria del proyecto: decisiones tomadas en la fase de diseño (diciembre de 2026), revisadas el 14/12/2026 y completadas con la fase 0 (15/12/2026).
> Idioma del proyecto: español (textos de la UI traducibles, ver §9).

## 0. Nombre y marca

- **Nombre de la app y de la marca:** **Zumby**. Eslogan: **"Chat con Zumbidos"**.
- **Origen:** viene de "zumbido", la función estrella (§8). Así se explica: *Zumby, la app que hace zumbidos*.
- **Nombre de la función en cada idioma** (en el idioma de la UI, no es la marca):

  | Idioma | Nombre |
  |---|---|
  | Español | **Zumbido** |
  | Inglés | **Nudge** (o *Buzz*) |
  | Francés | **Wizz**, como en el MSN francés (aquí no choca con la marca Wizz Air porque es solo el nombre de una función) |

- **Identificadores técnicos:**
  - Crates `zumby-*`.
  - Bundle id: **`dev.klausus.zumby`** (el dominio de la web al revés).
  - Esquema propio de URL `zumby://`.
- **Es un proyecto personal (hobby).** Decidido el 15/12/2026:
  - **Web:** `zumby.klausus.dev`, un subdominio del dominio propio. No se compra dominio.
  - **GitHub:** sin organización; el repositorio vive en la cuenta personal (`Klausus/zumby`). El usuario `zumby` de GitHub está ocupado desde 2017, pero no afecta: el nombre del repositorio es libre dentro de cada cuenta.
  - **crates.io:** se publica cuando haya código útil (p. ej. `zumby-protocol`). Nunca crates vacíos para reservar el nombre (las normas de crates.io lo prohíben). `zumby` está libre a 15/12/2026.
  - **Sin registro de marca.** La EUIPO es la oficina de marcas de la Unión Europea; registrar "Zumby" solo tendría sentido si el proyecto creciera mucho. No hay apps llamadas "Zumby"; lo más parecido son las apps de fitness de Zumba/Zumbini (otro sector).
- **Marcas de terceros en la UI:** la app no muestra "MSN" ni "Windows Live" en ningún texto. Las opciones usan nombres neutros (p. ej. "Imágenes a la derecha / a la izquierda"). La referencia a MSN queda para la documentación interna.

## 1. Qué es

Zumby es una app de escritorio para usar **WhatsApp, Telegram y Signal** (y más adelante otros servicios) desde una sola interfaz, con la estética y la experiencia de **MSN Messenger / Windows Live Messenger**: lista de contactos con estados, una ventana por conversación, zumbidos, emoticonos…

- **Prioridad de servicios:** 1) WhatsApp, 2) Telegram, 3) Signal. Discord, Instagram DMs y X/Twitter DMs quedan para el futuro, sin compromiso.
- **Orden de desarrollo (decidido el 15/12/2026): Telegram primero.** Su API es abierta y no hay riesgo de baneo. WhatsApp va después.
- **Vinculación:** como dispositivo vinculado mediante QR desde el móvil (igual que WhatsApp Web). Telegram también admite QR.
- **Módulos:** cada servicio se puede **activar o desactivar**. Un módulo desactivado no se ejecuta ni consume memoria.
- **Varias cuentas por servicio:** por ejemplo, 2 de WhatsApp (Personal y Trabajo) y 1 de Telegram.
- **Objetivo transversal:** que sea **ligera en CPU y RAM**. Es lo que manda en las decisiones de stack (§2).

## 2. Stack

### Plan decidido: interfaz nativa en Rust con Slint

**Decidido el 15/12/2026, tras la fase 0 (§13): Slint es el stack definitivo.** Cumple todos los criterios en macOS; falta repetir las pruebas en Windows y Linux. iced y el plan B (Tauri) quedan solo como referencia.

- **Todo en Rust.** La interfaz se hace con **Slint**, sin webview.
  - Motivo: con Tauri cada ventana es un proceso de webview (30–60 MB cada una; en macOS, WKWebView crea un proceso WebContent por vista). Con varias conversaciones abiertas en modo clásico, eso pesa. Con Slint la app entera con 5 conversaciones debería quedar en unos **40–80 MB sin contar los módulos**, con la CPU prácticamente a cero en reposo.
  - Por qué Slint: es la que menos memoria y CPU gasta, su lenguaje declarativo (`.slint`) va bien para copiar el estilo del mockup (degradados, bordes, radios), admite varias ventanas, tiene accesibilidad con AccessKit y su licencia gratuita permite apps de escritorio (ver §12).
  - **Alternativa: iced** (con cosmic-text su texto es mejor; gasta más GPU y memoria con wgpu y su API cambia en cada versión). Se prueba si el texto de Slint se queda corto.
- **En nativo:** lista de contactos, ajustes, vincular cuenta, aviso emergente, estados y **conversaciones** (la parte con más riesgo, ver §5).
- **Webview solo bajo demanda: `zumby-web`** (con `wry`, el crate que hay dentro de Tauri). Es una librería y un ejecutable (§3). Se usa para:
  - Visor de vídeo.
  - YouTube, TikTok y webs incrustadas.
  - Juegos web o contenido web en general.
  - PDF (o se abre con la aplicación del sistema).
- **Por qué no Tauri "solo para algunas pantallas":** Tauri controla el bucle de eventos (`tao`) y Slint usa otro (`winit`). En macOS solo puede haber un bucle de eventos en el hilo principal, así que no pueden convivir en el mismo proceso.
- **`wry` sí se puede meter dentro de una ventana de Slint (comprobado en la fase 0, macOS, 15/12/2026):** `wry` no necesita su propio bucle de eventos; se crea como vista nativa hija con `build_as_child(window.window_handle())` (feature `raw-window-handle-06` de Slint). Así va el vídeo **dentro del chat** (§5). Límites:
  - **Linux:** las vistas hijas de WebKitGTK solo funcionan en X11 (no en Wayland) y necesitan atender el bucle de GTK. En Linux se usa el ejecutable `zumby-web` en ventana aparte.
  - **Memoria:** el webview vive en el proceso de la app. El **primer** vídeo deja unos 30–40 MB fijos en la app (WebKit se carga en el proceso y no se descarga); los siguientes no suman: **30 aperturas y cierres seguidos, sin crecimiento** (100 → 101 MB). Mientras está abierto, WebKit suma ~115 MB en sus procesos auxiliares (contenido, GPU y red), igual que con el proceso aparte; al cerrarlo bajan a ~25 MB.
  - Las páginas web ya corren en procesos aparte de WebKit/WebView2, así que un fallo de la página no tumba la app.
- **Rust puro sin webview para todo:** descartado, porque el vídeo y el contenido web no tienen una solución nativa razonable.
- **Renderizado: lo elige el usuario (decidido el 15/12/2026).** En Ajustes › Rendimiento:

  | Opción | Qué es | Medido en la fase 0 (macOS) |
  |---|---|---|
  | **CPU** (por defecto) | Renderizador por software de Slint | 59 MB con 1 ventana, 111 MB con 5. Más CPU al animar (~30 % con un sticker) o al desplazar (~41 %) |
  | **GPU / aceleración gráfica** | OpenGL (femtovg) | 92 MB con 1 ventana, ~300 MB con 5 (~50 MB por ventana). Menos CPU al animar (~9 %) o al desplazar (~7 %) |

  - Texto del ajuste: "CPU: usa menos memoria y algo más de procesador" / "GPU: usa menos procesador y más memoria; recomendable si tienes RAM de sobra".
  - **Se aplica al reiniciar Zumby**: el renderizador se elige antes de crear la primera ventana y Slint no permite cambiarlo en marcha.
  - En reposo las dos opciones gastan lo mismo (~0,5 % de CPU).
  - **Skia (probado en macOS con Metal):** sería el mejor modo GPU (63 MB con 1 ventana, 138 MB con 5; sticker ~10 %, scroll ~25 %, 60 fps), **pero no dibuja los paquetes de emojis**: con Skia en macOS solo salen los emojis del sistema (Apple); las fuentes registradas por la app (CBDT o sbix) salen en blanco. Además el binario pasa de 11 a 19 MB.
  - **Decidido (15/12/2026): Skia queda como prueba, no como opción oficial.** En macOS se perderían los paquetes de emojis y falta probarlo en Windows y Linux. El modo GPU oficial es femtovg. Skia solo se compila en la prueba de concepto (`--features skia`); se volverá a valorar en Windows y Linux (allí no usa CoreText) y con versiones nuevas de Slint.
  - OpenGL está obsoleto en macOS, aunque funciona.
  - **Al medir la memoria, mirar qué modo está elegido.** Los 99 MB con la cuenta real frente a 45 con la de pruebas no eran una fuga: esa instalación usa GPU. Medido el 24/12/2026, solo la lista: cuenta real 43–51 MB en CPU y 76–83 en GPU; pruebas, 47 y 61–67.

### Plan B: Tauri 2 + Svelte 5

Si la prueba de la fase 0 (§13) sale mal con Slint y con iced, se vuelve a este plan, que fue el inicial:

- **Tauri 2 + Rust**, frontend **Svelte 5** (nada de React con muchas dependencias). Electron descartado: lleva un Chromium completo dentro y su consumo base es mucho mayor.
- Windows usa WebView2 (Chromium); macOS y Linux usan WebKit (WebKitGTK en Linux).
- Lo específico de este plan está en el **Anexo A**.
- **Para que el cambio sea barato**, el core es una librería independiente de la interfaz (§3): si se cambia de plan, solo se rehace la interfaz.

## 3. Arquitectura

```
┌──────────── zumby-app (Rust nativo, Slint) ────────────┐
│ Lista de contactos · Conversaciones · Ajustes ·        │
│ Aviso emergente · Estados · Vincular cuenta            │
│ ───────────────────────────────────────────────────── │
│ zumby-core (librería): registro de módulos, modelo     │
│ unificado, SQLite, notificaciones, supervisor, i18n,   │
│ zumbidos, emojis                                       │
└──┬──────────┬──────────┬───────────────────┬───────────┘
   │ JSON-RPC por stdio (mismo protocolo)    │ bajo demanda
┌──▼────┐  ┌──▼────┐  ┌──▼────┐       ┌──────▼──────────┐
│ wa #1 │  │ wa #2 │  │ tg #1 │       │ zumby-web (wry) │
└───────┘  └───────┘  └───────┘       │ vídeo, YouTube, │
 ← 1 proceso por CUENTA               │ juegos web, PDF │
                                      └─────────────────┘
```

- **Un proceso hijo (sidecar) por cuenta.** Esto da:
  - Desactivar un módulo = matar sus procesos.
  - Varias cuentas sin compartir estado.
  - Aislamiento ante fallos: si un proceso cae, el supervisor lo reinicia y el resto sigue.
  - Posibilidad de escribir módulos en otros lenguajes (Go para los puentes futuros).
- **`zumby-web`** es una **librería** (prepara el webview: protocolo interno, navegación limitada, YouTube) y un **ejecutable**. La app usa la librería para meter el visor dentro de la ventana de chat; el ejecutable es otro proceso hijo (no es una cuenta) para la ventana aparte y para Linux: se lanza al abrir contenido web o un vídeo y se cierra al cerrar su última ventana. Hablará con la app por el mismo tipo de JSON-RPC por stdio (abrir URL o fichero, cerrar, eventos de ventana cerrada).
- **Supervisor de procesos:**
  - Reinicia con **espera exponencial** y un **máximo de intentos**. Al superarlo, la cuenta pasa a "pausada" y se avisa al usuario.
  - Motivo: un módulo de WhatsApp o Signal que se cae y reconecta en bucle parece actividad sospechosa y puede acabar en baneo.
- **Workspace de Cargo:**
  - `zumby-core`: **librería** con el estado, el modelo, SQLite, el supervisor, i18n, zumbidos y emojis. **No depende de ninguna librería de interfaz.**
  - `zumby-app`: binario con la interfaz en Slint. Usa `zumby-core`.
  - `zumby-protocol`: crate compartido con los tipos de los mensajes RPC.
  - `zumby-i18n` y `zumby-i18n-macro`: traducciones (§9).
  - `zumby-actualizar`: actualizaciones (§16).
  - `zumby-previas`: vistas previas de enlaces leyendo la web, para los módulos que las necesitan (§13, fase 5).
  - `zumby-web`: binario con el webview (`wry` + `tao`).
  - Un binario por módulo: `zumby-mod-whatsapp`, `zumby-mod-telegram`, `zumby-mod-signal`.
  - **`zumby-mod-fake`**: módulo de pruebas que genera chats, contactos, presencia, mensajes y zumbidos falsos. Sirve para desarrollar la UI y el supervisor sin arriesgar cuentas reales, y para los tests.
- **Estado en el core, no en las ventanas.**
  - Historial, no leídos, presencia y borradores viven en `zumby-core` (SQLite y memoria).
  - Las ventanas son vistas "tontas" que piden el historial por páginas: `get_history(chat, before, limit)`.
- **Fuente de verdad del historial (decidido):** el **core** guarda todos los mensajes en su SQLite, con el modelo unificado. Los módulos solo guardan el estado del protocolo (claves, sesión, caché propia de la librería).
  - **WhatsApp:** el historial se sincroniza **una sola vez, al vincular** (history sync). Si no se guarda en ese momento, se pierde. `get_history` se responde siempre desde el SQLite local.
  - **Telegram:** TDLib tiene su propia base de mensajes. Para no duplicar, el core guarda lo que se ha visto y pide a TDLib las páginas antiguas bajo demanda (o se desactiva `use_message_database`). Se decide al implementar el módulo, midiendo memoria y disco.
- **Almacenamiento:**
  - Una base SQLite por cuenta en el core, más los almacenes propios de cada librería (TDLib, whatsapp-rust y presage guardan su sesión en disco).
  - **El llavero del sistema (crate `keyring`) guarda solo la clave de cifrado**, no la sesión: el llavero de Windows admite unos 2,5 KB por entrada. Con esa clave se cifran la base del core (SQLCipher) y los almacenes de las librerías (TDLib tiene `database_encryption_key`).
  - **El fichero de sesión da acceso completo a la cuenta.**
  - **Búsqueda:** FTS5 en cada base de cuenta; la búsqueda global une los resultados de todas las cuentas (§13, fase 5).

### Contrato común de los módulos (borrador)

- **Transporte:**
  - JSON-RPC 2.0, **un mensaje JSON por línea** (separados por `\n`) en stdin y stdout.
  - **stdout es solo para el protocolo.** Los registros van siempre por stderr; el core los recoge y los guarda.
  - **Nunca se pasan datos binarios por stdio.** La multimedia se intercambia como rutas de fichero dentro de la carpeta de datos de la cuenta.
- **Saludo inicial:** `hello` con la versión del protocolo (core → módulo). El módulo responde con su versión y sus capacidades. Si las versiones no son compatibles, el core no arranca el módulo.
- **Comandos (core → módulo):** `hello`, `login` (con QR o con el número de teléfono), `check_code`, `check_password`, `logout`, `list_chats`, `get_history`, `send_text`, `send_media`, `mark_read`, `set_typing`, `react`, `edit`, `delete`, `get_capabilities`.
- **Eventos (módulo → core):** `qr_code`, `code_needed`, `password_needed`, `logged_out`, `logged_in`, `message`, `message_edited`, `message_deleted`, `receipt`, `typing`, `presence`, `chat_updated`, `disconnected`.
- **Capacidades:** cada módulo declara qué soporta (reacciones, edición, presencia, estados, canales…) y la UI oculta lo que no aplica.
- **Formato de texto:** cada módulo convierte su formato al **modelo común de texto con entidades** (como el de Telegram) y viceversa.
  - **Los desplazamientos (offset y longitud) de las entidades se cuentan en unidades UTF-16**, igual que Telegram. En Rust hay que convertir, porque `str` trabaja en bytes UTF-8. (Se mantiene UTF-16 aunque la interfaz sea nativa: es lo que usa Telegram y lo que usaría el plan B.)

## 4. Librerías por servicio

| Servicio | Elegida | Alternativa | Notas |
|---|---|---|---|
| WhatsApp | `whatsapp-rust` (Rust, versión 0.x; **0.8.0** del 30/11/2026) | `whatsmeow` (Go, MPL-2.0) como sidecar | No oficial: riesgo de baneo. Fijar versiones. Repositorio oficial: **`github.com/oxidezap/whatsapp-rust`** (el antiguo `jlucaso1/whatsapp-rust` redirige ahí; `jlucaso1` sigue siendo el autor principal y es miembro de `oxidezap`). **Licencia MIT** (comprobado). Activo: 3 versiones en 2026 (0.6, 0.7, 0.8). |
| Telegram | **TDLib** + `tdlib-rs` | `grammers` (MTProto en Rust puro) | API abierta a clientes de terceros; hace falta `api_id` y `api_hash` de my.telegram.org. TDLib ya gestiona caché, sincronización y archivos. Admite login con QR. TDLib es BSL-1.0. |
| Signal | `presage` (Rust, desde git en una versión fijada y con dos parches, AGPL-3.0; §13, fase 8) | `signalmeow` (Go, de mautrix-signal, AGPL-3.0) | Se vincula como dispositivo secundario con QR. El protocolo cambia a menudo. **Depende de `libsignal-service-rs` y `libsignal`, que son AGPL-3.0** (ver §12). |
| Futuro | Puentes **mautrix** (Go): mautrix-discord, mautrix-meta (Instagram/Messenger), mautrix-twitter | n/a | **Licencia AGPL**. **Discord prohíbe los "self-bots": riesgo real de baneo.** Ver la nota de abajo. |

- La WhatsApp Business Cloud API **no sirve** (no permite usar la cuenta personal).
- **Puentes mautrix:** son puentes **de Matrix**. Necesitan un servidor Matrix y no hablan JSON-RPC, así que no se pueden usar tal cual como módulo. Hay dos caminos, los dos con bastante trabajo:
  - Escribir un conector propio sobre la interfaz de red de `bridgev2` que hable el protocolo de Zumby en lugar de Matrix.
  - Usar directamente las librerías Go que hay debajo de cada puente.

### Librerías de la app (plan nativo)

| Necesidad | Crate |
|---|---|
| Interfaz | `slint` (alternativa: `iced`) |
| Webview bajo demanda | `wry` + `tao` (en `zumby-web`) |
| Imágenes y WebP animado | `image` |
| Stickers TGS (Lottie) | **ThorVG** con `thorvg-sys` (MIT; se compila desde su código, sin nada del sistema) + `flate2` |
| Stickers WebM | convertir una vez a PNG animado (APNG) con el **ffmpeg mínimo de Zumby** (decodificador `libvpx-vp9`, que guarda la transparencia) y guardarlo en caché (§13, fase 2) |
| Reproducir audio (notas de voz, MP3) | `rodio` (0.23) + `symphonia` para MP3, WAV, etc. **Opus: `symphonia` 0.6 no lo decodifica**; se usa `ogg` + **`opus-decoder`** (Rust puro, sin libopus; probado en la fase 0) |
| Grabar notas de voz | `cpal` + **`opus`** 0.4 (libopus, BSD-3, compilada estática desde su código con `opusic-sys`; sin dependencia del sistema) + `ogg` |
| Corrector ortográfico | `spellbook` (compatible con Hunspell) + diccionarios de LibreOffice (revisar licencias) |
| Grafemas y emojis | `unicode-segmentation` + datos de emojis de Unicode |
| Traducciones | `zumby-i18n` (propio, catálogo `.po`; §9) |
| Bandeja del sistema | la de Slint (feature `system-tray`; §13, fase 3) |
| Renderizado | Slint: **software** (modo CPU, por defecto) o **femtovg/OpenGL** (modo GPU), a elección del usuario (§2) |
| Notificaciones del sistema | macOS, `UNUserNotificationCenter` (`src/sistema.rs`); en los demás, `notify-rust` |
| Empaquetado y actualizaciones | macOS, `herramientas/empaquetar-macos.sh` (§16); en los demás, `cargo-packager` por probar |

## 5. Interfaz

### Dos modos de ventana (se puede cambiar en caliente)

- **Clásico:** una ventana por conversación, como MSN.
  - La ventana se **crea al abrir** el chat y se **destruye al cerrarlo** (no se oculta).
  - Con interfaz nativa, una ventana más cuesta poco (no es un proceso nuevo), así que la ventana oculta precargada probablemente no haga falta. Se decide midiendo.
- **Lite:** una sola ventana con la lista de chats a la izquierda y pestañas arriba.
  - Solo se monta la pestaña activa; las demás guardan únicamente el borrador y la posición del scroll.
  - La pestaña con mensajes nuevos parpadea en naranja.
- Las dos usan **el mismo componente** de conversación (`Conversation`, con el id del chat), que no sabe en qué modo está.
- Cambiar de modo = cerrar las ventanas y abrir las mismas conversaciones como pestañas, o al revés.

### Imágenes de los participantes en la conversación (opción)

- **Derecha** (como el MSN clásico) o **izquierda** (como Windows Live). Por defecto, a la izquierda (31/12/2026). En la UI se llaman "a la derecha" y "a la izquierda", sin nombres de Microsoft (ver §0).
- La columna mide 132 px: arriba la imagen del contacto (o del grupo y sus participantes), abajo la tuya.

### La ventana de conversación en nativo (la parte con más riesgo)

Lo que el webview daba hecho y aquí hay que resolver:

- **Texto con emojis del paquete dentro de la línea:** repartir en líneas texto mezclado con imágenes. Con un motor de maquetación de texto que admita elementos en línea o, si no, a mano. **Es lo primero que se valida en la fase 0.**
- **Entidades:** negrita, cursiva, subrayado, tachado, spoiler, código y enlaces que se pueden pulsar.
- **Selección de texto (decidido):** se puede seleccionar dentro de un mensaje. Para varios mensajes, **"Copiar mensaje"** en el menú contextual (y quizá "Copiar selección de mensajes" más adelante). No se intenta seleccionar varios mensajes arrastrando.
- **Corrector ortográfico** en el cuadro de escribir, con `spellbook` (decidido, probado en la fase 0):
  - Se lanza **400 ms después de la última tecla** y **en un hilo aparte**, porque sugerir tarda ~60–75 ms. Si el texto ha cambiado mientras tanto, el resultado se descarta.
  - La última palabra no se revisa mientras se está escribiendo.
  - El cuadro de texto de Slint no puede subrayar, así que las palabras dudosas y sus sugerencias salen como fichas debajo del cuadro. Con muchas dudas la fila no cabe: limitar sugerencias o hacerla desplazable.
- **Acentos con tecla muerta e IME** (chino, japonés…): `winit` los soporta, pero hay que probarlos en cada sistema.
- **Lista virtual con alturas variables**, anclada abajo (los mensajes nuevos entran por abajo y cargar historial no debe mover el scroll), con imágenes que cargan tarde sin hacer saltar la lista.
- **Vídeo (decidido):** en el mensaje se ve la **miniatura** (WhatsApp y Telegram la mandan) con la duración. Al pulsar se abre según el ajuste **"Abrir los vídeos"** (decidido el 15/12/2026, probado en la fase 0):

  | Opción | Qué hace |
  |---|---|
  | **Dentro del chat** | La ventana de chat se ensancha 560 px y a la derecha, bajo la cabecera, sale un panel con el título y tres botones: **abrir en ventana aparte**, **abrir con VLC** (solo si está instalado; icono propio, sin el logo de VLC) y **cerrar**. Al pasar por un botón, el título dice qué hace. Al sacar el vídeo a la ventana aparte o a VLC, **sigue en el segundo por el que iba**. El vídeo va en el panel como vista nativa hija de la ventana (§2). Al cerrarlo, la ventana vuelve a su ancho. En Linux se usa la ventana aparte |
  | **En una ventana aparte** (por defecto desde el 31/12/2026) | Ejecutable `zumby-web` en su propia ventana |
  | **Con VLC** | Solo si está instalado (se busca en `/Applications`, `Program Files\VideoLAN` o el `PATH`); si no, la opción sale desactivada. Con YouTube depende del extractor de VLC, que a veces falla |
  | **En el navegador** | YouTube por su URL; un vídeo local se abre con el navegador por defecto (no con la app asociada a `.mp4`) |

  - Con **clic derecho** sobre el vídeo o la tarjeta de YouTube se puede abrir de cualquiera de las otras formas.
  - Si una opción falla (p. ej. VLC desinstalado), se abre en ventana aparte.

### Ventanas sin marco del sistema

- Los mockups usan barra de título propia y radio de 8 px: ventana sin marco (`no-frame` en Slint), zonas de arrastre propias y transparencia para las esquinas redondeadas.
- Con `winit` la transparencia funciona en macOS sin APIs privadas, así que **ya no hay conflicto con la App Store** (eso era un problema de Tauri, ver Anexo A).
- **Botones de ventana: dibujados por la app en los tres sistemas.** Por defecto, tres círculos a la izquierda en macOS y los estándar a la derecha en Windows y Linux (31/12/2026); en Ajustes › Apariencia se elige en los tres (`botones`; cambia al momento con `vestir_ventanas`). Con **estilos unificados**: todas las ventanas usan las mismas piezas de `apps/zumby-app/ui/comunes.slint`:
  - `MarcoVentana`: borde `#7f9fc8` y esquinas de 8 px.
  - `BarraTitulo`: 34 px, logo, título y subtítulo, y botones minimizar, maximizar y cerrar (rojo `#c9473f`, 40 px), como en los mockups. Arrastrarla mueve la ventana; doble clic maximiza.
  - `Estilo`: los colores de este apartado.

### Optimizaciones obligatorias

- Cada evento del core se entrega **solo a la ventana que tiene ese chat abierto**. Las demás no se redibujan.
- Las imágenes se **decodifican al aparecer en pantalla** y se guardan en una caché con límite de memoria. Las miniaturas se generan una vez y se guardan en disco.
- **Lista virtualizada** de mensajes.
- Los stickers y GIF animados **solo se animan si están en pantalla y la ventana está visible**. Con la ventana minimizada no se dibuja nada.
- **Stickers animados: 3 vueltas y se paran, como WhatsApp** (decidido). Vuelven a animarse al pasar el ratón por encima o al pulsarlos. Medido en la fase 0: ~30 % de CPU mientras anima (renderizado por CPU) y 0,5 % al pararse. Opción en ajustes para animarlos siempre.
  - **Los GIF y las animaciones de Telegram (MP4 sin sonido) se comportan igual que los stickers** (decidido el 17/12/2026): se animan en su hueco dentro de la conversación, sin abrir el visor de vídeo, con una etiqueta «GIF». Con clic derecho se pueden abrir como un vídeo.
- **La multimedia nunca se pasa por stdio** (§3): siempre rutas de fichero.

### Seguridad de `zumby-web`

- **El contenido web no tiene ningún puente hacia el core**: `zumby-web` no expone comandos al JavaScript de la página. Solo la app le dice qué abrir. Las mini apps de los bots hablan con su ventana, y de ahí a la app solo pasan tres cosas (§13, fase 7).
- Cada página se abre en una ventana aislada, sin acceso a ficheros locales salvo el que se le pasa (vídeo o PDF).
- Los enlaces que se pulsen dentro de una web externa se abren en el navegador del sistema.
- **YouTube (probado en la fase 0):** el reproductor (`youtube-nocookie.com/embed/<id>`) se abre directamente en la ventana con la cabecera **Referer `https://zumby.klausus.dev/`**. Metido en un iframe de una página propia (`zumbyweb://`) da el error 153 (§7).
- La navegación solo se permite a las páginas propias y a YouTube; las ventanas nuevas (enlaces con `target=_blank`) se abren en el navegador del sistema.
- **Descartado: visor "pegado" al chat** (otra ventana sin marco, de otro proceso, colocada junto al chat). Al arrastrar el chat se notaba el retraso y no cuadraban (probado el 15/12/2026). Se cambió por el visor dentro de la ventana.
- **El vídeo lo arranca la app** (`evaluate_script`): WebKit rechaza el `play()` de la propia página aunque esté sin sonido (`NotAllowedError`), pero acepta el que lanza la app, que cuenta como acción del usuario (y lo es: acaba de pulsar el vídeo).
- En la app nativa, el texto de los mensajes se pinta desde el modelo de entidades: no hay HTML que inyectar.

### Estilo visual (sacado del mockup)

- **Fuente:** `'Segoe UI', Tahoma, 'Noto Sans', sans-serif`, 13 px de base. En Slint, lista de familias equivalente; incluir Noto Sans con la app para Linux.
- **Ventana:**
  - Borde `#7f9fc8`, radio 8 px.
  - Barra de título con degradado `#f5f9fe → #d6e4f5` y borde inferior `#b5cbe6`.
  - Cabecera de la conversación con degradado `#e3eefb → #f7fafe`.
- **Colores de texto:**
  - Acento y botón principal: `#1f6fd1` (degradado `#3d8be6 → #1f6fd1`).
  - Títulos: `#16406f`.
  - Cabeceras de grupo: `#1d4f91`.
  - Texto secundario: `#4f5f73` y `#5b6b7f`.
- **Estados de presencia:**
  - Disponible: `#2f9e44`.
  - Ausente: `#e0a100`.
  - Ocupado: `#d13438`.
  - Sin presencia: relleno blanco con anillo `#9aa6b3`.
- **Avatares:** cuadrado redondeado con un marco en degradado del color del estado.
- **Etiquetas de cuenta:** WA·P `#0f7a6e`, WA·T `#5a46b0`, TG `#1a6fb5`. Contador de no leídos: `#d13438`.
- **Mensajes:** formato "Ana García dice: (12:41)", con los mensajes sangrados 12 px. El texto propio va en `#23527c`. En los grupos, cada participante tiene un color de nombre.
- **Indicador de escritura:** "Ana está escribiendo un mensaje...".
- **Iconos:** SVG de trazo propios. **No usar** logos, mascota, sonidos ni emoticonos originales de Microsoft/MSN.

### Presencia: limitaciones

- Telegram muestra el estado en línea.
- WhatsApp solo lo da si te suscribes a cada contacto, y muchos lo ocultan.
  - **Suscribirse solo a los contactos con la conversación abierta**, no a toda la agenda: suscribirse a todos es tráfico poco habitual (riesgo de baneo).
  - **Cuando el dispositivo vinculado se marca como "disponible", el móvil deja de mostrar notificaciones** (igual que con WhatsApp Web). Marcar "disponible" solo con actividad real del usuario y volver a "no disponible" tras un rato sin actividad.
  - El "info" de cada contacto se pide de forma perezosa (al mostrarlo), no en bloque.
- Signal no tiene presencia.
- La lista de contactos debe funcionar bien con el estado "desconocido".
- Como "mensaje personal" se puede usar el "info" de WhatsApp o la bio de Telegram.

## 6. Mockup

**URL:** https://claude.ai/artifact/DnoKeUDyvFyPaxD9b9PqZW (privado: hay que abrirlo con la sesión de Claude.ai del propietario).

El código de las pantallas está en `docs/mockup/*.dc.html`. Es HTML con estilos en línea que se puede leer como referencia de diseño; no funciona por sí solo, porque depende del runtime del canvas. **Con la interfaz nativa, sirven de referencia visual para escribir los `.slint`** (medidas, colores, degradados, textos).

**Diferencias con lo decidido:**
- `AjustesApariencia.dc.html` muestra las opciones "A la derecha (MSN clásico)" y "A la izquierda (Windows Live)". En la app real van sin esos nombres (§0).
- `Multimedia.dc.html` y `EnlacesStickers.dc.html` muestran el vídeo y YouTube dentro del mensaje. En la app nativa se ve la miniatura dentro del mensaje y se reproduce en el visor de `zumby-web` (§5).
- Los ajustes tienen una sección **Rendimiento** que no está en los mockups: renderizado CPU/GPU (§2), "Animar stickers siempre" (§5) y la memoria. El ajuste **"Abrir los vídeos"** (§5), que tampoco está, va en **General**.
- Falta en los mockups el menú contextual del vídeo.

| Archivo | Pantalla |
|---|---|
| `Main.dc.html` | Lista de contactos (clásico), con "Zumby · Chat con Zumbidos" en la barra de título: perfil con estado y mensaje personal; pestañas Contactos / Estados / Canales; buscador; filtros por cuenta; grupos Favoritos, Grupos, WhatsApp · Trabajo, Telegram, Sin conexión; barra inferior con el estado de los módulos |
| `Conversacion.dc.html` / `ConversacionIzq.dc.html` | Conversación individual con imágenes a la derecha o a la izquierda (opción `imagenes`) |
| `ConversacionGrupo.dc.html` / `ConversacionGrupoIzq.dc.html` | Grupo: colores por participante, línea de sistema, "Leído por 4 de 5", varios escribiendo, mencionar, lista de participantes |
| `Aviso.dc.html` | Aviso emergente de mensaje nuevo (esquina, estilo MSN) |
| `ModoLite.dc.html` | Modo lite: lista de chats de todas las cuentas, pestañas (una en naranja), chat de grupo |
| `Ajustes.dc.html` | Módulos y cuentas: interruptor por servicio, memoria por cuenta, pausar o desvincular, añadir cuenta, "Próximamente" |
| `VincularCuenta.dc.html` | Añadir cuenta: elegir servicio, nombre de la cuenta, QR, pasos a seguir, renovación del código, "Usar número" |
| `Multimedia.dc.html` | Foto, vídeo, nota de voz (onda, duración, 1x), MP3, PDF |
| `EnlacesStickers.dc.html` | Texto enriquecido, sticker animado, mensaje de solo emojis en grande, enlace con vista previa, tarjetas de YouTube (se carga al pulsar) y TikTok (abrir en el navegador), barra de formato |
| `Zumbido.dc.html` | Zumbido recibido: ventana temblando, líneas de sistema, botón con tiempo de espera, lo que se ve en la app oficial y notificación |
| `AjustesApariencia.dc.html` | Modo de ventanas, lado de las imágenes, paquetes de emojis (principal y alternativos, importar, emoticonos de texto), ajustes de zumbidos |
| `Canales.dc.html` | Canales de WhatsApp y Telegram: lista, publicaciones con reacciones y visualizaciones, solo lectura |
| `Bot.dc.html` | Bot de Telegram: botones bajo el mensaje, lista de comandos con `/`, botón Menú, mensaje editado con progreso |
| `Estados.dc.html` | Estados: anillos segmentados (recientes en verde, vistos en gris), visor con barras de progreso, responder y reaccionar |

## 7. Contenido soportado (WhatsApp y Telegram)

| Contenido | WhatsApp | Telegram | Cómo se muestra en Zumby |
|---|---|---|---|
| Texto enriquecido | Marcas en el texto: `*negrita*` `_cursiva_` `~tachado~`, monoespaciado, citas, listas | Entidades: negrita, cursiva, subrayado, tachado, spoiler, código, enlace con texto, cita | Nativo, desde el modelo de entidades |
| Emojis | Unicode | Unicode + emojis personalizados de Premium (TGS o WebM) | Nativo, con el paquete de emojis (§10) |
| Stickers | WebP estático o animado | WebP, **TGS (Lottie comprimido)**, **WebM VP9 con transparencia** | WebP: `image`. TGS: ThorVG. WebM: ffmpeg → APNG en caché (sin ffmpeg, su miniatura) |
| Stickers con sonido | No existen | No existen (los stickers de vídeo no llevan audio) | n/a |
| Imagen y documento | Sí | Sí | Imagen nativa; documento como tarjeta, se abre con la aplicación del sistema |
| Vídeo | MP4 H.264/AAC (convertir si hace falta) | Sí | Miniatura nativa; se reproduce en `zumby-web` |
| Audio y notas de voz | OGG Opus | OGG Opus | Nativo con `rodio` + `symphonia` |
| Videomensajes circulares | Sí | Sí | Miniatura redonda; se reproduce en `zumby-web` |
| Vista previa de enlaces | **La genera quien envía**: la app tiene que descargar la web y leer sus metadatos Open Graph. Opción de privacidad para desactivarla. | La genera el servidor (TDLib) | Tarjeta nativa |
| YouTube / TikTok | Tarjeta con miniatura (oEmbed). YouTube se reproduce **solo al pulsar**. TikTok se abre en el navegador. | Igual | Tarjeta nativa; YouTube en `zumby-web` (`youtube-nocookie.com`) |

- **Vistas previas de enlaces (WhatsApp):** descargar con tiempo de espera corto, tamaño máximo y solo `http`/`https`. Desactivable por privacidad (descargar la web revela tu IP).
- **YouTube incrustado:** YouTube exige la cabecera Referer al reproductor incrustado (error 153). **Comprobado en macOS (fase 0):** abriendo el reproductor directamente con `Referer: https://zumby.klausus.dev/` funciona; dentro de un iframe de una página propia da el error 153 (§5). Falta comprobarlo en Windows y Linux.
- **Reproducir notas de voz (decidido): se decodifican mientras suenan** (streaming), paquete a paquete, con `ogg` + `opus-decoder`. Decodificarlas enteras de golpe tarda ~4 % de su duración (una nota de 2 minutos serían ~5 s de espera). Probado en la fase 0.
- **Grabar notas de voz (decidido): se graba en Rust**: `cpal` para capturar el micrófono, se codifica a Opus y se empaqueta en OGG. En macOS hace falta `NSMicrophoneUsageDescription` en el `Info.plist`.
- **Visor de vídeo en `zumby-web`:** los vídeos de WhatsApp y Telegram son MP4 H.264/AAC, que reproducen los tres webviews. Comprobar en WebKitGTK (depende de los plugins de GStreamer instalados). Si fallan, convertir en el backend.
- **Respuestas, reacciones, ediciones, borrados, encuestas y ubicación:** se pueden hacer en los dos.

## 8. Zumbidos

- **Convención:** el zumbido es un **mensaje cuyo texto es solo el emoji 📳 (U+1F4F3)**.
  - En las apps oficiales se ve el emoji y nada más.
  - En Zumby se muestra una línea traducida ("{nombre} te ha enviado un zumbido."), la ventana tiembla y suena un sonido.
- **Detección en el core** (no en los módulos), para que valga para cualquier servicio:
  ```rust
  fn es_zumbido(texto: &str) -> bool {
      let limpio: String = texto.chars()
          .filter(|c| !c.is_whitespace() && *c != '\u{FE0F}')
          .collect();
      limpio == "\u{1F4F3}"
  }
  ```
  - **Telegram (comprobado):** TDLib entrega los emojis sueltos que tienen animación como **`messageAnimatedEmoji`**, con el emoji como texto en su campo `emoji`. El módulo de Telegram convierte tanto `messageText` como `messageAnimatedEmoji` en un mensaje de texto del modelo común, para que la detección del core funcione igual.
  - **WhatsApp:** el texto puede venir en `conversation` o en `extendedTextMessage.text`.
- **Reglas:**
  - Solo tiembla con mensajes **en directo** (por el canal de eventos y con menos de unos 30 s). Los que llegan al sincronizar el historial o al reconectar se muestran solo como línea de texto.
  - Si el 📳 lo enviaste tú desde el móvil, se muestra "Has enviado un zumbido." sin temblor.
  - Los mensajes reenviados o editados no cuentan.
  - En grupos también tiembla por defecto (31/12/2026); se puede quitar, y entonces sale solo la línea de texto.
  - Límite de uno cada pocos segundos por contacto, al enviar y al recibir. Si llegan varios seguidos se agrupan: "Ana te ha enviado 3 zumbidos".
- **Al recibir uno:**
  - La ventana tiembla unos 500 ms moviendo su posición.
    - **En Linux con Wayland no se puede mover una ventana** (Wayland no lo permite a ninguna app). Alternativa: hacer temblar el contenido desplazándolo dentro de la ventana. Usar esa alternativa también si mover la ventana falla en cualquier plataforma.
  - La ventana se pone **encima de todo mientras tiembla** (1,5 s, nivel «siempre encima» y luego normal) sin quitar el foco: si estaba detrás de otra app o recién abierta, se ve temblar.
  - Suena un **sonido propio** (no el de MSN): `assets/sonidos/zumbido.wav`, provisional. Es un zumbido sintetizado con ffmpeg (3 pulsos, 0,8 s), así que es nuestro y no tiene problemas de licencia. Se puede cambiar por otro propio o uno CC0.
  - Parpadea el botón en la barra de tareas (petición de atención de `winit`; en Wayland puede no hacer nada).
  - En modo clásico, si la conversación está cerrada, se abre (configurable).
  - En modo lite, tiembla la ventana entera y la pestaña cambia de color.
- **Al enviar:** el botón "Zumbido" manda 📳 con el mismo límite de tiempo, y tu propia ventana también tiembla.
- **Ajustes:**
  - Aceptar zumbidos de todos, solo de favoritos o de nadie.
  - Sonido: uno de los incluidos, uno propio o ninguno (Ajustes › Notificaciones › Sonidos).
  - Abrir la conversación si está cerrada.
  - Temblar también en grupos.

## 9. Traducciones

- **Nombre de la función:** se traduce según la tabla de §0; el nombre de la app (Zumby) no se traduce nunca.
- **Idiomas (31/12/2026): español e inglés.** Ajustes › General › Idioma: el del sistema (por defecto; en inglés si no es español, catalán, gallego ni euskera), español o inglés. Se cambia en marcha (`App::cambiar_idioma`, que vuelve a abrir las conversaciones donde estaban).
- **Herramienta: catálogo gettext (`.po`) propio, en lugar de Fluent.** El compilador de Slint traduce sus textos solo con ese formato; con Fluent harían falta dos sistemas. `crates/zumby-i18n`, sin dependencias salvo `sys-locale`.
  - **El texto en español es la clave y se queda en el código:** `t!("Hola, {nombre}")` en Rust y `@tr("Hola")` en los `.slint`; `marca!` para los que van en constantes. `t!` no admite formatos como `{:.1}`.
  - **Un fichero por idioma:** `crates/zumby-i18n/idiomas/en/LC_MESSAGES/zumby-app.po`, para los dos. Una línea por texto. Lo que no esté sale en español.
  - **Singular y plural, con dos textos** («1 mensaje», «{n} mensajes»).
  - **El núcleo y los módulos escriben siempre en español** y se traduce al mostrarlo (`traducir`): exacto o por plantillas («No se pudo enviar: {e}», donde `{e}` se traduce también). En el catálogo, `msgctxt "modulo"`, o `"previa"` si puede ser el último mensaje de un chat: ahí solo va lo que nadie escribiría (`traducir_previa`), porque el resto es lo que ha escrito la gente. Tienen que mandar la frase entera, no por piezas.
  - **No comparar nunca con un texto visible** en el código: cambia con el idioma.
  - **Al añadir o cambiar un texto:** `ZUMBY_FALTAN=fichero cargo test -p zumby-i18n --test catalogo` escribe las entradas que faltan. El test falla si falta, sobra o no cuadran los huecos.
  - También cambian los nombres de los emojis (`emojis-en.tsv`), el corrector (en_US) y `zumby-web` (`ZUMBY_IDIOMA`).
  - Sin traducir: los errores que llegan en inglés del sistema, de Telegram o de Signal.
- **Palabras elegidas en inglés:** Zumbido, *Nudge*; Estados, *Stories* (*status* es la presencia); Salas, *Rooms (large groups)*.
- **Los menús de clic derecho son los nativos de macOS:** las capturas no los ven ni les llegan teclas simuladas.
- Pruebas: `--idioma es|en` (no se guarda) y `--accion idioma:en` (el cambio en marcha).
- **Dónde se usan:** en el historial y en las notificaciones del sistema se muestra la línea traducida, no el emoji.

## 10. Paquetes de emojis y emoticonos

- **Objetivo:** el usuario importa los paquetes que quiera (estilo Android, WhatsApp, iOS, MSN…) y elige uno como **principal**.
- **Cómo se dibujan (fase 0):** cada paquete es una **fuente de emojis en mapa de bits** (CBDT o sbix) que se registra como familia genérica `Emoji` del motor de texto. Así los emojis se colocan, se seleccionan y se copian como texto Unicode. **COLRv1 no se dibuja** en Slint 1.19.
  - **Comprobado en la fase 0:** CBDT y sbix se dibujan con los renderizadores software y femtovg. Con Skia en macOS ninguno de los dos (ver §2).
  - **sbix es el formato preferido para los paquetes:** se ha convertido Noto de CBDT a sbix con un script de fontTools (`spikes/poc-conversacion/herramientas/cbdt_a_sbix.py`) y se ve igual. Los paquetes de imágenes se convierten a sbix al importarlos (§13, fase 6).
- **Paquete por defecto (decidido, se puede cambiar): Noto Color Emoji** (versión CBDT, `NotoColorEmoji.ttf`). Es el más completo y actualizado, y su licencia (Apache-2.0 para las imágenes) es la más permisiva. Los demás paquetes libres (Twemoji, OpenMoji, Fluent) también se podrán activar y probar.
- **Licencias:**
  - **Se pueden incluir con la app:** Noto Color Emoji (Android; imágenes Apache-2.0, fuente OFL-1.1), Twemoji (CC-BY 4.0, con atribución), OpenMoji (CC BY-SA 4.0), Fluent Emoji de Microsoft (MIT).
  - Fluent Emoji es **la única excepción** a la regla de no usar recursos de Microsoft (§12): se puede porque su licencia MIT lo permite.
  - **No se pueden incluir:** los de **iOS, WhatsApp y los emoticonos de MSN** tienen derechos de autor. Solo el usuario los importa, bajo su responsabilidad.
- **Dos conceptos distintos:**
  - **Emojis:** caracteres Unicode. El paquete solo cambia cómo se dibujan; siempre se envía el carácter Unicode.
  - **Emoticonos:** atajos de texto estilo MSN (`:)`, `(L)`, `(H)`) que se cambian por una imagen, a menudo un GIF animado. Se envía el texto; opcionalmente se puede enviar el emoji Unicode equivalente.
- **Formato del paquete:** carpeta o zip con `manifest.json`:
  ```json
  {
    "id": "msn-clasico", "nombre": "MSN Messenger", "version": "1.0", "autor": "…",
    "emoji": { "1f600": "img/1f600.png", "1f44d-1f3fd": "img/1f44d-1f3fd.png" },
    "emoticonos": [
      { "codigos": [":)", ":-)"], "imagen": "img/sonrisa.gif", "unicode": "🙂" }
    ]
  }
  ```
  - Las claves son los códigos Unicode en hexadecimal, en minúsculas, unidos con `-` y **sin `fe0f`**.
  - **Importar desde Noto o Twemoji necesita normalizar los nombres:** Noto llama a sus ficheros `emoji_u1f600.png` y separa con `_`; Twemoji quita el `fe0f`. El importador genera el `manifest.json` a partir de los nombres de fichero, y al buscar un emoji también se quita el `fe0f`.
  - Formatos admitidos: PNG, WebP, GIF animado y SVG (el SVG se rasteriza al importar, con `resvg`, a los tamaños que se usan).
  - Se permiten paquetes **incompletos**. Si falta un emoji se busca en este orden: principal → paquete incluido por defecto → fuente del sistema.
- **Cómo se muestran:**
  - Separación en grafemas con `unicode-segmentation`, y detección de emojis con los datos de Unicode (`emoji-test.txt` o un crate que los incluya), para que los emojis compuestos (familias, tonos de piel, banderas) se traten como una sola imagen.
  - Las imágenes se cargan solo al aparecer en pantalla y se guardan en una caché en memoria con límite.
  - Unos 20 px dentro del texto; unos 48 px si el mensaje es solo de 1 a 3 emojis.
- **Seguridad al importar:**
  - Comprobar que ninguna ruta del zip salga de la carpeta ("zip slip").
  - Límites de tamaño.
  - Los SVG se rasterizan con `resvg`, que no ejecuta scripts ni carga referencias externas.
  - Copiarlos a `packs/<id>/` dentro de los datos de la app.
- **Ajustes:** paquete principal; lista con activar, desactivar y ordenar; importar; convertir los atajos de texto en emoticonos sí o no.

## 11. Canales, bots y estados

- **Canales:** de WhatsApp y de Telegram (TDLib). Son de solo lectura y se puede reaccionar. Tienen su propia pestaña en la lista de contactos.
  - **whatsapp-rust soporta canales (newsletters) desde la 0.6.0** (comprobado): crear, unirse, enviar y reaccionar. whatsmeow también.
- **Bots de Telegram:** botones bajo el mensaje, botones con enlace, lista de comandos con `/`, botón Menú y mensajes editados (TDLib lo da todo). Las Mini Apps de Telegram (webs dentro del bot), si se soportan algún día, se abren en `zumby-web`.
- **Bots de WhatsApp:** son cuentas de empresa. Sus mensajes con botones o listas pueden no llegar bien a los dispositivos vinculados no oficiales, así que hay que mostrar una versión de texto cuando no se puedan dibujar.
- **Estados de WhatsApp:** llegan por `status@broadcast`. Al verlos se envía la confirmación de visto. **whatsapp-rust 0.6.0 soporta estados** de texto, imagen y vídeo, con privacidad (comprobado).
- **Historias de Telegram:** TDLib las soporta. Se muestran juntas en la pestaña Estados.
- **Visor de estados:** nativo para texto e imagen. Los estados e historias en vídeo se reproducen en `zumby-web`.

## 12. Riesgos y avisos legales

- Las librerías de WhatsApp y Signal **no son oficiales**: riesgo de baneo. No hacer nada que parezca spam, ni meter campos inventados en los mensajes del protocolo. Ni reconexiones en bucle (§3, supervisor) ni suscripciones masivas de presencia (§5).
- Cuando WhatsApp o Signal cambian el protocolo, las librerías se rompen hasta que sale un parche: fijar versiones y actualizar con cuidado.
- No usar ningún recurso de Microsoft (logos, mascota, sonidos, emoticonos) ni diseños propietarios. La estética es solo "inspirada en". Única excepción: Fluent Emoji (MIT, §10). Tampoco nombres de Microsoft en la UI (§0).
- **Licencias de las dependencias:**
  - **presage → libsignal-service-rs y libsignal: AGPL-3.0.** Afecta al módulo de Signal y, según cómo se distribuya, puede condicionar la licencia de Zumby entera. Que el módulo sea un proceso aparte comunicado por stdio ayuda a separarlo, pero no es una garantía legal.
  - **Slint:** triple licencia: GPL-3.0, licencia gratuita para apps de escritorio (exige atribución: mostrar que la app está hecha con Slint, por ejemplo en "Acerca de") o licencia comercial. Elegir según la licencia de Zumby.
  - mautrix: AGPL. whatsmeow: MPL-2.0. signal-cli: GPL-3.0. TDLib: BSL-1.0. whatsapp-rust: MIT según las crates `wacore` (confirmar el repositorio principal). `wry`/`tao`: MIT/Apache-2.0.
  - Diccionarios del corrector: revisar la licencia de cada uno (los de LibreOffice varían: GPL, LGPL, MPL).
  - Paquetes de emojis según §10.
- **Licencia de Zumby: AGPL-3.0 o posterior** (decidido el 31/12/2026), para todo: `LICENSE`, `license` en los `Cargo.toml` y Ajustes › Acerca de. `libsignal` es solo AGPL-3.0, así que el módulo de Signal no puede llevar otra; con GPL-2.0 chocaría Apache-2.0. Lo de `parches/softbuffer` y `parches/parley` conserva la suya. El repositorio es **público** desde el 31/12/2026.

## 13. Plan de fases

0. **Pruebas de concepto (deciden el stack, §2).** Antes de construir encima:
   1. **Conversación en Slint (3–5 días).** Pintar `Conversacion.dc.html` con:
      - 1.000 mensajes en una lista virtual con alturas variables.
      - Emojis del paquete dentro del texto, negrita, cursiva y enlaces.
      - Selección de texto dentro de un mensaje y "Copiar mensaje".
      - Escribir con acentos (tecla muerta) e IME, y el corrector ortográfico.
      - Un sticker WebP animado y una nota de voz.
      - Temblor de ventana (también en Wayland, con la alternativa).
      - Ventana sin marco con esquinas redondeadas.
      - **Medir** memoria y CPU con 1 y con 5 ventanas abiertas, en Windows, macOS y Linux, siempre con compilación `--release`.
      - **Criterios para darla por buena (decididos):**

        | Criterio | Umbral |
        |---|---|
        | Memoria con la lista de contactos y 5 conversaciones abiertas, sin módulos | ≤ 120 MB |
        | CPU en reposo | < 1 % |
        | Scroll en 1.000 mensajes | Fluido (~60 fps), sin saltos al cargar imágenes |
        | Emojis del paquete dentro del texto | Se ven bien, alineados con la línea |
        | Acentos con tecla muerta e IME | Funcionan en los 3 sistemas |
        | Corrector ortográfico | Subraya y sugiere palabras |
        | Selección dentro de un mensaje y "Copiar mensaje" | Funcionan |
        | Temblor | Funciona en Windows, macOS y X11; la alternativa funciona en Wayland |
      - **Resultado (15/12/2026, solo macOS): supera los criterios medibles con el renderizador por software.** Detalle completo en `docs/fase0/poc-conversacion.md`. Resumen:
        - Memoria: **60 MB con 1 ventana y 111 MB con 5** (software). femtovg (OpenGL) no cumple: 299 MB con 5, unos 50 MB por ventana.
        - CPU en reposo 0,5 %. Scroll a 60 fps con 1.000 mensajes (41 % de un núcleo mientras se desplaza).
        - `StyledText` (Slint 1.19) da negrita, cursiva, tachado, subrayado, código, enlaces, selección y copiar. Se genera desde el modelo de entidades.
        - Emojis del paquete dentro del texto registrando la fuente como familia `Emoji`. **Solo funcionan fuentes en mapa de bits (CBDT, sbix); COLRv1 no se dibuja.**
        - Pendiente de probar a mano: acentos con tecla muerta, IME, selección, menú contextual, arrastrar la ventana, temblor, audio. Y repetir todo en Windows y Linux.
        - **Decisiones que salen de la prueba (aprobadas el 15/12/2026 y ya aplicadas en la prueba):** renderizado CPU o GPU a elección del usuario, CPU por defecto (§2); stickers animados 3 vueltas y se paran (§5); corrector con retardo y en otro hilo (§5); notas de voz decodificadas en streaming (§7).
   2. **`zumby-web` (2–3 días).** Abrir un vídeo local y uno de YouTube desde la app nativa en macOS, Windows y Linux con Wayland. Comprobar el error 153 de YouTube y los códecs de WebKitGTK.
      - **Resultado (15/12/2026, solo macOS): funciona.** Detalle en `docs/fase0/zumby-web.md`. Vídeo local MP4 por el protocolo interno con Range (206); YouTube con Referer propio (sin error 153); los dos arrancan solos en 1–1,5 s; el visor se abre delante al pulsar desde la app. Las cuatro formas de abrir los vídeos (§5) están en la prueba, con el vídeo **dentro de la ventana de chat** por defecto (`wry` como vista hija de Slint, §2). Falta Windows y Linux (WebKitGTK, GStreamer, Wayland).
   3. **Decisión: Slint (15/12/2026).** Las pruebas 1 y 2 salen bien en macOS → plan nativo con Slint (§2). Queda repetirlas en Windows y Linux cuando haya un PC; si algo fallara allí, se resolvería en la interfaz, porque el core no depende de ella.
1. **Core:** workspace de Cargo, `zumby-core` como librería, `zumby-app` con la ventana principal, crate `zumby-protocol` (JSON-RPC, `hello` con versión), supervisor de procesos con espera exponencial, modelo de datos en SQLite y **`zumby-mod-fake`**.
   - **Hecho (15/12/2026), el esqueleto:** workspace con los 5 crates; protocolo con tipos y tests; `zumby-core` con `es_zumbido` y la conexión con un módulo (`modulo.rs`: arrancar, `hello`, peticiones y eventos); `zumby-mod-fake` con datos de los mockups y test de punta a punta; `zumby-app` con la lista de contactos en Slint rellenada desde el módulo de pruebas; `zumby-web` que abre una URL.
   - **Supervisor (15/12/2026):** `zumby-core/src/supervisor.rs`. Una tarea de tokio por cuenta: arranca el módulo, lo saluda y avisa de cada cambio de estado (arrancando, conectada, reiniciando, pausada, parada) por el mismo canal que los eventos del módulo. Si se cae, espera 1, 2, 4… hasta 60 s; tras **5 fallos seguidos** pausa la cuenta hasta que el usuario la reanude; si aguanta 2 minutos, el contador vuelve a cero. Con una versión de protocolo incompatible se pausa sin reintentar. Los registros del módulo (stderr) se recogen con el id de la cuenta delante. Tests con `zumby-mod-fake --caer-tras MS` y `--version-protocolo N`. `zumby-app` ya lo usa.
   - **Modelo común y SQLite (15/12/2026):**
     - Protocolo: `ChatMessage` (id, chat, autor, propio, fecha, edición, respuesta, reenviado) con `MessageContent` (texto, foto, vídeo, nota de voz, audio, documento, sticker o «no soportado»). La multimedia es `MediaFile` con rutas, nunca bytes. `GetHistoryParams` (chat, `before`, `limit`).
     - `zumby-core/src/almacen.rs`: una base por cuenta (`rusqlite` con SQLite incluido), migraciones con `PRAGMA user_version`, WAL. Tablas `chats` (con no leídos y borrador) y `mensajes` (contenido en JSON); orden por fecha y, a igual fecha, por llegada. `historial(chat, antes, límite)` en orden cronológico. Editar y borrar (lo borrado se queda como «Se eliminó este mensaje» y sale del buscador). Búsqueda FTS5 sin mayúsculas ni acentos y con prefijo.
     - **Medido** (`cargo run --release -p zumby-core --example medir_almacen`, 100.000 mensajes en 50 chats): guardar uno 0,09 ms; 10.000 en bloque 0,2 s; una página de 50, 0,05–0,1 ms; buscar ~20 ms; 24 MB en disco.
   - **Cifrado (15/12/2026):** las bases van cifradas con **SQLCipher** (`rusqlite` con `bundled-sqlcipher`; en macOS cifra con CommonCrypto, en Linux con la libcrypto del sistema y en Windows con OpenSSL compilado con la app, que necesita Perl para compilar). `zumby-core/src/clave.rs`: una clave aleatoria de 256 bits por instalación, guardada en el **llavero del sistema** con `keyring` 4 (servicio `dev.klausus.zumby`; una entrada por versión, §16); se pasa en bruto a SQLCipher, sin derivarla. Una base antigua sin cifrar se cifra sola al abrirla (`sqlcipher_export`); con otra clave da «clave incorrecta». FTS5 funciona igual.
     - **Al desarrollar** (`datos-dev/` o `--datos`) la clave va en el fichero `clave-dev` (permisos 600) de la carpeta de datos, porque con firma *ad hoc* macOS pediría permiso para el llavero tras cada compilación (§16). `--llavero` usa el llavero también al desarrollar. El test del llavero real va aparte: `cargo test -p zumby-core -- --ignored llavero`.
     - **Coste medido:** abrir la base 2,6 ms; guardar uno 0,16 ms (antes 0,09); 10.000 en bloque 0,17 s; una página de 50, 0,05 ms (igual); buscar ~50 ms (antes ~20).
     - Pendiente: cifrar los almacenes de los módulos con la misma clave (TDLib `database_encryption_key`), en la fase 2.
   - **Núcleo (15/12/2026):** `zumby-core/src/nucleo.rs`, con su propio runtime de tokio (la interfaz no sabe nada de tokio). Arranca las cuentas con el supervisor y una base por cuenta en `<datos>/cuentas/<id>/zumby.sqlite` (la sesión del módulo, en `<datos>/cuentas/<id>/modulo/`). Al conectar pide la lista de chats y, de los chats sin nada guardado, los últimos 100 mensajes. Lo que llega del módulo se guarda primero y después se avisa a la interfaz (`Aviso`: estado, chats, mensaje —con «en directo» si tiene menos de 30 s—, editado, borrado, escribiendo, error). La interfaz lee de la base directamente (historial y chats tardan ~0,1 ms). Enviar y marcar como leído van en segundo plano.
   - **`zumby-mod-fake` como servicio:** historial generado por páginas para los 7 chats de los mockups (400 mensajes con Ana), contesta tras «escribiendo» (a un zumbido, con otro zumbido) y `--mensajes-cada S` para mensajes espontáneos (uno de cada seis, un zumbido de Ana).
   - **Una sola copia de la app por carpeta de datos (30/12/2026):** `<datos>/abierta.lock`. La segunda avisa y sale, porque dos a la vez usarían la misma sesión. Una opción desconocida también hace que salga.
   - **Conversación en `zumby-app` (15/12/2026):** pasada de la prueba de concepto a `apps/zumby-app/ui/` (`comunes.slint`, `principal.slint`, `conversacion.slint`) y `src/conversacion.rs`. Doble clic en la lista abre la ventana (una por chat; al cerrarla se destruye y se guarda el borrador). Historial por páginas de 50 desde la base; los anteriores se piden cuando quedan unas dos pantallas por encima, para que la lista de Slint los inserte antes de sus filas creadas y **lo que se ve no se mueva** (comprobado con capturas). Cabecera «X dice: (hora)» cuando cambia el autor o pasan 5 minutos; «ayer» y fecha en los mensajes antiguos. Intro envía (Mayús+Intro, salto de línea). Zumbidos: línea traducida, temblor, sonido y petición de atención; un zumbido en directo de un chat individual abre la conversación si estaba cerrada; en grupos, solo la línea. «Está escribiendo…», corrector, enlaces al navegador y emojis de Noto como en la prueba. Cada aviso va solo a la ventana con ese chat abierto. La multimedia, ver «Multimedia» en la fase 2.
     - Opciones de prueba: `--abrir 1,2,3`, `--enviar TEXTO`, `--subir`, `--captura RUTA.png` (captura de la ventana con `take_snapshot`, sin permisos de pantalla), `--datos`, `--mensajes-cada`, `--render gpu`. Al desarrollar, los datos van a `datos-dev/app`.
     - **Medido** (macOS, `--release`, huella física): solo la lista 42 MB; con 1 conversación 67 MB; **con 5, 116–122 MB** (CPU: software); con `--render gpu` y 5, 369 MB. El módulo de pruebas, 1 MB. CPU en reposo 0 % sin ventana activa; ~3 % con una conversación activa por el parpadeo del cursor (cada parpadeo redibujaba la ventana entera). Las ventanas inactivas sueltan el foco del cuadro de texto para no parpadear.
     - **Arreglado el 21/12/2026 (macOS): ~2,4 % → ~0,3 %.** El backend de macOS de softbuffer daba en cada fotograma un búfer nuevo a ceros (`age() == 0`), así que Slint repintaba la ventana entera aunque solo cambiara el cursor. **Parche propio de softbuffer 0.4.8** (`parches/softbuffer`, con `[patch.crates-io]` en el `Cargo.toml` del workspace; explicado en su `LEEME-ZUMBY.md`): Slint dibuja sobre el fotograma anterior (`age() == 1`, solo repinta lo que cambia) y a Core Graphics va una copia en un búfer reciclado. `ZUMBY_SIN_PARCHE=1` lo desactiva, para comparar. Con animaciones no cambia (~37 %): ahí pesa la copia del fotograma entero que hace Core Animation en cada fotograma; quitarla pediría pasar a IOSurface. **Al actualizar Slint o softbuffer, revisar el parche.**
   - **Medida de referencia** (macOS, Apple Silicon, `--release`, solo la lista de contactos): `zumby-app` **48 MB de huella física** (lo que muestra el Monitor de Actividad; el RSS da 98 MB porque cuenta las librerías compartidas del sistema), CPU en reposo 0 %. `zumby-mod-fake`: 1,6 MB. Binarios: app 11 MB, `zumby-web` 1 MB. Para comparar con el umbral de la fase 0, usar siempre la huella física.
2. **Módulo Telegram** con TDLib: QR, lista de chats, enviar y recibir texto. Usa el `api_id` y el `api_hash` de my.telegram.org, que están en `~/.config/zumby/dev.env` (ver §17). **Nunca en el repositorio.**
   - **TDLib (15/12/2026):** `tdlib-rs` 1.4.0 exige **TDLib 1.8.61** exacta (Homebrew tiene la 1.8.71, que no encaja). No se usa la TDLib precompilada que descarga `tdlib-rs` (binario de un tercero dentro del módulo que maneja la sesión): se compila desde el código oficial con `herramientas/compilar-tdlib.sh` (commit `11e254af`, OpenSSL estático; ~15 min en el Mac con 2 trabajos) y se instala en `.tdlib/1.8.61` (ignorado por git; la ruta está en `.cargo/config.toml`, `LOCAL_TDLIB_PATH`). Con el clang de Xcode 26 hace falta un parche de una línea en `StarManager.cpp` (lo aplica el script). `libtdjson` solo depende de librerías del sistema. El módulo la encuentra por rpath; **para distribuir** habrá que copiarla junto al binario (o enlazarla estática) y compilarla en Windows y Linux.
   - **`zumby-mod-telegram` (15/12/2026):** `src/main.rs` (protocolo, estado y actualizaciones de TDLib) y `src/convertir.rs` (TDLib ↔ modelo común: entidades en UTF-16 tal cual, `messageAnimatedEmoji` como texto para los zumbidos, multimedia como `MediaFile` con el id de fichero de TDLib, mensajes de servicio como «no soportado» con un texto). Un hilo hace `td_receive`; las actualizaciones pasan a una tarea que mantiene usuarios y chats en memoria. Vinculación: `logged_out` → `login` → `qr_code` (se renueva solo) → `password_needed`/`check_password` si hay verificación en dos pasos → `logged_in`. `list_chats` carga hasta 200 chats de la lista principal (con una «barrera» para no contestar antes de procesar las actualizaciones de los chats). `get_history` repite `getChatHistory` hasta llenar la página. Al enviar se espera a `updateMessageSendSucceeded` para devolver el id definitivo. Base de TDLib cifrada con la clave del core (llega en el saludo, `data_key`, por stdin). De momento `use_message_database` va activado (la decisión de §3 sigue pendiente de medir).
   - **Protocolo:** `hello` lleva `data_key`; eventos nuevos `logged_out` y `password_needed`; método `check_password`.
   - **Núcleo:** sincroniza al recibir `logged_in` (no al conectar); solo baja historial de los 30 chats más recientes; `pedir_anteriores` pide al módulo lo anterior al mensaje más antiguo guardado (`Aviso::Anteriores`); `Aviso::Login` con el estado de la vinculación; cuentas que se añaden y se quitan en marcha.
   - **App:** cuentas en `<datos>/cuentas.json`; «+ Telegram» en la barra inferior y ventana provisional del QR y la contraseña (`ui/vincular.slint`; el diseño final es la fase 3). Si se cancela una cuenta recién creada, se quita con sus datos. Una cuenta sin sesión abre la ventana del QR al arrancar. En la conversación, cuando la base se queda corta se piden más mensajes al módulo. Opción de prueba `--anadir-telegram`.
   - **Probado con una cuenta real (15/12/2026):** vincular con QR, 208 chats, historial, enviar (llega al móvil) y recibir. La lista de chats se arregló (vista previa en una línea, filas recortadas, letras «matemáticas» y emojis sin U+FE0F).
   - **Multimedia (adelantada de la fase 5, 16/12/2026):** fotos, stickers, vídeos, notas de voz y documentos en la conversación.
     - **Protocolo:** método `download_file {file_id}` → `{path}` (responde cuando el fichero está entero). `MediaFile` gana `thumbnail_id` (miniatura por descargar) y `waveform` (onda de las notas de voz, valores de 0 a 31); `Video` gana `round` (videomensaje). Mime de los stickers según el formato: `image/webp`, `application/x-tgsticker`, `video/webm`.
     - **Ids de fichero (17/12/2026):** el `File.id` de TDLib **solo vale mientras dura esa TDLib**: al reiniciar, el mismo número puede ser otro fichero (salían miniaturas de otros mensajes, stickers que eran fotos de perfil y «File not found»). El módulo manda el id remoto, `r:<remote.id>`, que es permanente, y al descargar lo convierte con `getRemoteFile`; sin id remoto (algo que se está subiendo), el local. Capacidad `stable_file_ids`: la primera vez que un módulo la declara, el núcleo vacía los mensajes guardados de esa cuenta (los chats, no leídos y borradores se quedan; tabla `ajustes`, migración 4) y se vuelven a pedir: los últimos al sincronizar y los demás al abrir cada chat.
     - **Telegram:** `downloadFile` síncrono; para el chat, la foto de hasta 1280 px; miniaturas JPEG/PNG/WebP de vídeos, GIF, videomensajes y stickers animados; onda de 5 bits desempaquetada. Probado por stdio con la cuenta real: las descargas tardan de 0,2 a 1,7 s.
     - **Núcleo:** `Nucleo::descargar(cuenta, fichero)` → `Aviso::Descargado` (no pide dos veces el mismo fichero). Al sincronizar pone al día los 30 chats más recientes: entra lo que llegó con la app cerrada y se actualizan los mensajes guardados.
     - **Huecos del historial (21/12/2026):** si con la app cerrada llegan más mensajes de los que caben en una página, se piden páginas anteriores hasta **enlazar** con lo guardado, como mucho 5 (250 mensajes). Para saber si enlaza se pide **un mensaje de más** (51): si ese ya estaba, enlaza. Si no se llega, queda una **marca de hueco** (tabla `huecos`, migración 7: «faltan los anteriores a este mensaje»). `Almacen::historial` **no cruza un hueco**: la página acaba en el mensaje marcado y, pidiendo desde él, sale vacía. Así la conversación, al subir, ve una página corta y pide al módulo lo anterior a ese mensaje (`pedir_anteriores`), que rellena el hueco: se cierra si enlaza o pasa al más antiguo de lo recibido. Al vaciar los mensajes de una cuenta también se van sus huecos.
       - **Al abrir un chat** (`Nucleo::ponerse_al_dia` → `Aviso::AlDia {nuevos}`), lo mismo para los chats que no estaban entre los 30 sincronizados; una vez por chat hasta el siguiente `logged_in`. Con mensajes nuevos, la conversación vuelve a leer la última página y baja al final. Un chat sin nada guardado ya no pide dos veces (antes, `pedir_anteriores` y además el historial inicial).
       - Prueba: `zumby-mod-fake --historial-extra N` (o `ZUMBY_FAKE_HISTORIAL_EXTRA`) añade N mensajes al final del chat con Ana, como si hubieran llegado con la app cerrada (test `huecos_del_historial`).
     - **App:** el hueco de cada imagen se reserva con las medidas del mensaje (la lista no salta). Al crearse la fila (o sea, al verse) se descarga lo que falte y se decodifica en un hilo aparte (`src/medios.rs`), **reducida al tamaño en pantalla**. Hay un límite de **32 MB de imágenes por ventana**: al pasarlo se sueltan las más antiguas. Los stickers WebP animados dan 3 vueltas y vuelven a animarse al pasar el ratón (ver «Animaciones en el chat», más abajo). Los TGS y los WebM también se animan (ver más abajo); sin ffmpeg, los WebM muestran su imagen fija o, si no la hay, el emoji en grande. Las notas de voz suenan en streaming (`src/sonido.rs`, el código de la fase 0) con su onda y su progreso; solo suena una a la vez. El vídeo se abre **dentro del chat** (panel de 560 px con «ventana aparte», «VLC» y «cerrar», `src/video.rs`) o, con clic derecho, de las otras tres formas. Las fotos se abren en el visor propio (ver más abajo) y los documentos, con la aplicación del sistema. Probado con `zumby-mod-fake` y capturas; con el vídeo dentro del chat, 121 MB.
     - **Pruebas:** `zumby-mod-fake --medios CARPETA` (o `ZUMBY_FAKE_MEDIOS`) pone una foto, un sticker, una nota, un vídeo y un documento al final del chat con Ana, y sirve `download_file` desde esa carpeta (`datos-dev/medios-prueba/`, fuera del repositorio). Opciones nuevas de la app: `--alto PX` y `--pulsar ID`. `zumby-mod-fake --chats-extra N` (o `ZUMBY_FAKE_CHATS_EXTRA`) añade N chats más antiguos, para probar listas largas y chats sin historial guardado.
     - **Visor de fotos propio (19/12/2026):** `ui/visor.slint` y `src/visor.rs`. Pulsar una foto la abre en una ventana (mismo marco y barra que las demás) con fondo oscuro: ajustada a la ventana, **también agrandando las pequeñas hasta llenarla** (por defecto, decidido el 19/12/2026; también al cambiar el tamaño de la ventana). Desmarcando **«Ampliar a la ventana»** (tecla A) las pequeñas se quedan a su tamaño real; se recuerda en `preferencias.json` como `visor_tamano_real`; zoom con − / + , «Tamaño real»/«Ajustar», doble clic, Ctrl/⌘ + rueda y las teclas + - 0; con zoom se arrastra o se mueve con la rueda. Anterior y siguiente (flechas a los lados, botones o teclado) por las fotos **cargadas** de esa conversación, «3 de 12». Arriba, quién la envió y cuándo; abajo, el pie. «Guardar como…» (copia el fichero, «foto 2026-12-14 12.41.jpg») y «Abrir fuera» (la aplicación del sistema). Esc cierra. Un solo visor: abrir otra foto cambia la que se ve. Se decodifica en otro hilo con el giro del EXIF y como mucho a 4096 px; si no está descargada, se pide. Con `--pulsar ID --captura` sobre una foto, también se captura el visor (`RUTA-visor.png`).
   - **Enviar multimedia y notas de voz (17/12/2026):**
     - **Protocolo:** método `send_media {chat_id, kind: photo|video|voice|audio|document|animation, path, thumbnail, caption, duration, waveform, width, height, mime, file_name}` → el `ChatMessage` enviado. Solo viaja la ruta (§3).
     - **Núcleo:** `Nucleo::enviar_medio(cuenta, chat, Saliente)` copia el fichero a `<datos>/cuentas/<id>/enviados/` (copia, no enlace: si el usuario edita el original, lo enviado no cambia; TDLib sigue usando esa copia como fichero local) y al terminar avisa con `Aviso::Enviado {error}`, además del `Aviso::Mensaje`.
     - **Telegram:** `inputMessagePhoto`, `Document`, `VoiceNote` (onda empaquetada a 5 bits en base64), `Video` (con la miniatura), `Audio` y `Animation` con `inputFileLocal`. Espera la confirmación hasta 30 min (subidas grandes). **Sin probar con la cuenta real**: probarlo en «Mensajes guardados».
     - **App** (`src/enviar.rs`): «Adjuntar» (selector del sistema, varios a la vez) o **arrastrar ficheros a la ventana** (aviso «Suelta aquí para adjuntarlo»). Los adjuntos salen debajo de la barra con miniatura (las fotos) y ×; el texto va como pie del primero. JPEG, PNG y WebP de hasta 10 MB van como foto; MP3, M4A, AAC, OGG, Opus, FLAC, WAV y AIFF, como audio con su duración (si no se puede leer, como documento); **MP4, M4V y MOV, como vídeo** (19/12/2026): duración y medidas leídas con AVFoundation, con el giro aplicado (un vídeo vertical del móvil da 720×1280), y una miniatura JPEG de 320 px que se manda con él (`fotograma::datos_video` y `guardar_miniatura`); si el sistema no lo sabe leer (o en Windows y Linux, de momento), como documento. **Los GIF de hasta 20 MB, como animación** (`kind: animation`; Telegram los convierte a MP4 y se animan solos en su hueco). Lo demás, como documento. Máximo 2 GB y 10 adjuntos. Debajo de los mensajes, «Enviando «foto.jpg»…» y, si falla, el error en rojo 10 s.
     - **Notas de voz** (`src/grabar.rs`): «Nota de voz» graba del micrófono por defecto (`cpal`, a mono); «Grabando 0:07» con medidor, «Cancelar» y «Enviar nota»; máximo 15 min. Se remuestrea a 48 kHz, se codifica a Opus (32 kbit/s, tramas de 20 ms) en un hilo y se escribe en OGG con OpusHead/OpusTags; onda de 100 valores. Comprobado con ffprobe y con el reproductor de la app (test con un tono sintético). En macOS, la primera vez el sistema pide permiso de micrófono (desde el terminal, para el terminal); si se deniega llegan ceros y se avisa de revisar el permiso. **No se ha probado con el micrófono real**.
     - **Miniaturas de vídeo generadas (17/12/2026):** las animaciones de Telegram (GIF convertidos a MP4) traen la miniatura como **otro MP4** (o GIF), o ninguna, y salían en negro. El módulo pasa también las miniaturas MP4 y GIF (`thumbnail_id`); TGS y WebM, no. La app reconoce un vídeo por su cabecera (`ftyp`) y saca un fotograma (al 10 % del vídeo, como mucho en el segundo 1) con el decodificador del sistema, sin uno propio ni sus patentes: **macOS, AVFoundation** (`AVAssetImageGenerator`, crates `objc2-av-foundation` y `objc2-core-graphics`; `src/fotograma.rs`). Un vídeo sin miniatura de hasta 20 MB se descarga para sacarla. Los fotogramas se guardan en `<datos>/cache/fotogramas/` (JPEG) y se generan una vez (~25 ms cada uno). **Pendiente: Windows (Media Foundation) y Linux (GStreamer)**; allí el hueco sigue oscuro. Test: `ZUMBY_VIDEO_PRUEBA=video.mp4 cargo test -p zumby-app fotograma`. `zumby-mod-fake --medios` añade dos animaciones (con miniatura MP4 y sin miniatura).
     - **Audios (17/12/2026):** se reproducen en la conversación como las notas de voz (uno a la vez), en una tarjeta con el nombre, barra de progreso, duración y «Abrir» (con la aplicación del sistema). También los documentos que son audio (por su mime `audio/*` o su extensión), así que los enviados antes como documento también suenan. OGG Opus con el decodificador propio; MP3, OGG Vorbis, FLAC, WAV, AIFF y M4A (AAC y ALAC) con rodio + symphonia (features `mp4`, `symphonia-alac`, `symphonia-aiff`), decodificados mientras suenan. `MessageContent::Audio` gana `caption` (el pie). Probado con tonos de ffmpeg en los 7 formatos (`ZUMBY_AUDIOS_PRUEBA=carpeta cargo test -p zumby-app formatos_de_audio`).
     - **Animaciones en el chat (17/12/2026):** stickers WebP, GIF (los que llegan como documento, hasta 20 MB) y animaciones de Telegram (`Video.animation`, hasta 20 MB; más grandes, como vídeo) se animan en su hueco, igual los tres: 3 vueltas, otra vez al pasar el ratón o al pulsar, sin fin con «Animar los stickers siempre». Clic derecho en una animación, las formas de abrir un vídeo.
       - **Reproductor en streaming** (`src/animacion.rs`): un hilo por animación que decodifica cada fotograma al mostrarlo; **no se guardan los fotogramas** (antes, un sticker guardaba hasta 12 MB). WebP y GIF con `image`; MP4 con **AVAssetReader** en macOS (decodifica el sistema, con la GPU, y entrega el fotograma ya reducido al hueco: pedirlo a 720p y reducirlo en Rust gastaba ~75 % de CPU). Al terminar se queda el primer fotograma, que cuenta para el límite de 32 MB. Al cerrar la ventana, cambiar de pestaña o minimizarla, se para.
       - **Medido** (macOS, `--release`, ventana de 1300 px): dos animaciones MP4 de 720p a 30 fps, el GIF y los stickers WebP y TGS a la vez, **~34 % de CPU** (casi todo, el dibujo de la ventana en el hilo de la interfaz; los hilos que decodifican, ~2 % cada uno); parados, 0 %. 126–136 MB.
       - **Protocolo:** `Video.animation` (Telegram: `messageAnimation`); la lista de chats dice «GIF». Capacidad `message_format`: si sube, el núcleo vacía los mensajes guardados de esa cuenta y se vuelven a pedir (como con `stable_file_ids`; Telegram declara 1).
       - **Stickers TGS (17/12/2026):** se pintan con **ThorVG** (`src/lottie.rs`; crate `thorvg-sys` con `vendored` y `lottie`: MIT, compilada desde su código con `cc`, sin dependencias del sistema, igual en los tres sistemas). Se descomprime el gzip (como mucho 8 MB de JSON) y cada fotograma se pinta con el renderizador por software **directamente al tamaño del hueco**, ~0,1 ms por fotograma de 140 px. **Como mucho a 30 fps** (los TGS de 60 fps pintan uno de cada dos). Todas las llamadas a ThorVG van con un cerrojo global (su motor tiene estado compartido); la primera vez arranca el motor y no se para. Mientras se descarga el TGS se ve su miniatura. Mismo comportamiento que los demás: 3 vueltas, ratón, pulsar. Tests con un TGS propio generado en el test (una bola); `zumby-mod-fake --medios` añade `sticker.tgs` y `animacion.gif` (como documento). Opción de prueba nueva: `--espera MS` antes de `--captura`.
       - **Ventanas en sRGB (macOS, 17/12/2026):** con el renderizador por software, softbuffer entrega la ventana entera como una imagen «DeviceRGB» y, si la ventana no dice su espacio de color, Core Animation la convierte al de la pantalla (P3 en el Mac) **en cada fotograma y en nuestro proceso**, con vImage: era la mayor parte del gasto al animar (y, seguramente, al desplazar la lista). `en_srgb(componente)` (`main.rs`) marca cada ventana como sRGB tras `show()` (reintenta hasta que winit crea la ventana nativa); la conversión pasa al compositor del sistema y los colores no cambian. Medido con dos animaciones MP4 de 720p, el GIF y los stickers a la vez: **~50 % → ~34 %** de CPU. Lo que queda es el propio dibujo de Slint.
       - **Stickers WebM (19/12/2026):** VP9 con transparencia, que no decodifican ni Rust puro ni AVFoundation. `src/webm.rs` los convierte **una vez** con **ffmpeg** a **PNG animado (APNG)** ya al tamaño del hueco y como mucho a 30 fps, en `<datos>/cache/stickers/`; luego se reproducen como los demás, sin ningún ffmpeg abierto. Hay que pedir el decodificador **`libvpx-vp9`**: el VP9 propio de ffmpeg se salta la transparencia (fondo negro). APNG y no WebP porque el ffmpeg de Homebrew no trae codificador de WebP. Las conversiones van de una en una. Un sticker de 3 s: ~0,4 s y ~270 KB a 280 px. Sin ffmpeg, la miniatura. Test con un WebM con transparencia hecho con el ffmpeg del sistema; `zumby-mod-fake --medios` añade `sticker.webm`.
       - **ffmpeg mínimo incluido (31/12/2026):** `herramientas/compilar-ffmpeg.sh` lo deja en `.ffmpeg/zumby-ffmpeg` (ffmpeg 9.1 y libvpx 1.17.0 desde sus fuentes, con suma comprobada; 5,3 MB; LGPL-2.1, macOS 13). Se usa **siempre** ese (`webm::ffmpeg`), aunque haya otro instalado; el del sistema, solo si falta. Solo lleva lo que se usa: si se cambia una orden de ffmpeg, puede haber que añadir ahí el filtro o el códec. Los tests hacen sus muestras con el del sistema. **Pendiente: Windows y Linux.**
       - **Pendiente:** MP4 en Windows (Media Foundation) y Linux (GStreamer), donde de momento se ve la miniatura.
     - **Al cerrar un chat se calla lo que suene en él** (30/12/2026): notas, audios y el vídeo de dentro del chat. En el modo lite, el audio sigue al cambiar de pestaña y se para al cerrarla. Prueba: `--pulsar ID --accion ventana:cerrar`.
     - En el modo lite, cambiar de pestaña tira la grabación a medias y los adjuntos preparados.
     - Pruebas: `--adjuntar RUTAS` (con `--enviar`, los envía) y `--simular-grabacion` (la interfaz, sin abrir el micrófono).
     - **Lista pegada al final:** si está abajo del todo, sigue abajo cuando cambia su alto (`changed content-height`). Antes, un mensaje que llegaba con la ventana tapada (macOS no la redibuja) se quedaba por debajo al volver a verla.
       - **Arreglado el 19/12/2026:** al subir desde el final, la lista bajaba sola y costaba retroceder. «Pegada» se miraba en cada cambio de `content-y` con 30 px de margen: los primeros píxeles de subida la dejaban pegada y, como la lista recalcula su alto estimado al crear las filas de arriba, cada recálculo la devolvía al final. Ahora solo la despega lo que hace el usuario (el callback `scrolled` de la `ListView`: rueda, trackpad o barra) en cuanto sube 4 px, y la pegan `ir-al-final` y `poner-desplazamiento`. Prueba: `--rueda N` (N pasos de rueda hacia arriba; antes, tras 3 pasos volvía a 0 px del final; ahora se queda).
     - **Maximizar (macOS, 19/12/2026):** al maximizar, la ventana parecía moverse arriba a la izquierda y luego agrandarse. Causa: mientras macOS anima el marco (~0,35 s) el hilo principal está ocupado y Slint no redibuja, así que el contenido se queda a su tamaño anterior pegado arriba a la izquierda hasta el final. `alternar_maximizada` (`main.rs`) usa `NSWindow setFrame:display:animate:` **sin animación** (con animación pasaba lo mismo que con winit), hasta la zona visible de la pantalla (sin barra de menús ni Dock), y guarda el marco anterior para restaurarlo. Windows y Linux siguen con `set_maximized`. Prueba: `--maximizar` (pone la ventana a la derecha, maximiza y restaura, y apunta cada 20 ms dónde está: pasa de (950, 200) a (0, 30) y 1637×904 en un solo salto).
3. **UI estilo MSN:** lista de contactos, componente de conversación en los dos modos, notificaciones y avisos emergentes.
   - **Orden (16/12/2026):** lista de contactos → ventana de grupo → aviso emergente y notificaciones → ajustes → vincular cuenta → modo lite. Todo hecho (17/12/2026).
   - **Lista de contactos (16/12/2026):** como `Main.dc.html` (`ui/principal.slint`, `src/lista.rs`):
     - Perfil: nombre (de la cuenta real, si la hay), estado elegido en un menú (disponible, ausente, ocupado, sin conexión) y mensaje personal. En Telegram también los ven los demás (ver «Tu estado y tu mensaje personal»); en Signal, solo se ven en Zumby. Debajo, cuántas cuentas están conectadas y el primer problema.
     - Pestañas Contactos (sin los canales), Estados (fase 7) y Canales, con el número de canales sin leer.
     - Buscador sin mayúsculas ni acentos; el botón de la persona añade una cuenta (de momento, de Telegram).
     - Fichas para filtrar por cuenta (con más de una). Las cuentas del mismo servicio se numeran («Telegram 2») hasta que el usuario les ponga nombre.
     - Secciones plegables: Favoritos, Grupos, **«Salas (grupos grandes)»**, una por cuenta (conversaciones individuales), **Bots** (21/12/2026: aparte de todo lo demás, también de «Sin conexión»; llevan un icono de robot, `IconoBot`, en lugar del punto de presencia, también en la conversación, su imagen, el modo lite y el aviso) y «Sin conexión» (ver «Presencia», más abajo). Clic derecho en un chat: abrir y añadir o quitar de favoritos.
     - **Salas (decidido el 21/12/2026):** así se llaman en Zumby los grupos de **más de 50 participantes** (`lista::es_sala`, con `ChatSummary.members`; un grupo de tamaño desconocido es un grupo normal). No se llaman «Comunidades» porque en WhatsApp las Comunidades son otra cosa (un conjunto de grupos). En la conversación, debajo del título, «Sala · 1340 participantes». **Avisos, sonidos y zumbidos: igual que los grupos.** En el contador del Dock, ver «Contador en el Dock». `zumby-mod-fake` tiene una sala, «Rust en español» (1340).
     - **Silenciar (31/12/2026):** clic derecho en un chat, también en el modo lite, y el botón de los canales: 1 hora, 8 horas, 1 semana o para siempre; se cambia en el servicio (`SetMutedParams.seconds`). Cuando se acaba vuelve a avisar solo (Telegram lo dice TDLib; Signal, `caducar`). Los silenciados llevan una campana tachada. Prueba: `--accion lista:silenciar=CUENTA/CHAT` (o `CHAT:SEGUNDOS`; y `imagenes`), **nunca con la cuenta real**.
     - Abajo, un punto por cuenta (verde conectada, ámbar conectando o sin vincular, anillo pausada); al pasar el ratón dice qué le pasa y, si está sin vincular, al pulsar se abre el QR.
     - Estado, mensaje personal, favoritos y secciones plegadas se guardan en `<datos>/preferencias.json`.
     - Junto al botón de la persona, los del modo lite y Ajustes.
   - **Presencia (20/12/2026):** `src/presencia.rs`.
     - **Protocolo:** evento `presence {chat_id, status}` con `PresenceStatus`: `online {expires}`, `offline {last_seen}`, `recently`, `last_week`, `last_month` o `unknown`. El núcleo la pasa a la interfaz (`Aviso::Presencia`) **sin guardarla**: al arrancar es desconocida hasta que el módulo la manda, y vuelve a serlo si la cuenta se desconecta o se pausa.
     - **Telegram:** el estado de cada usuario llega con `updateUser` y cambia con `updateUserStatus`. Tras `list_chats` se manda la de los chats individuales de la lista (sin «Mensajes guardados») y después solo los cambios. Capacidad `presence`.
     - **Lista:** punto verde (en línea), gris (desconectado) o blanco con anillo (desconocida). Los que se sabe que no están pasan a **«Sin conexión»**, al final, salvo los favoritos; los de presencia desconocida se quedan en su cuenta. Los avisos de presencia se juntan en un repintado cada 150 ms (al conectar llegan cientos).
     - **Conversación:** el punto y el texto tras el nombre («En línea» en verde, «Visto hace 7 min», «Visto hoy a las 12:40», «Visto ayer a las…», «Visto el 14 de diciembre», «Visto recientemente», «esta semana», «este mes»), y el marco de su imagen en verde si está en línea. **Modo lite:** punto en la esquina del avatar.
     - Un «en línea» de Telegram vale hasta su `expires`; pasado ese momento sin otro aviso cuenta como «visto» a esa hora. Un reloj de 30 s repinta los «Visto hace…» de las conversaciones abiertas y la lista si alguno ha caducado.
     - `zumby-mod-fake`: Ana en línea, Marc visto hace 7 min, Mamá «recientemente» y, con `--chats-extra`, uno de cada tipo; con `--mensajes-cada`, quien escribe pasa a en línea y Marc se conecta y desconecta.
   - **Ventana de conversación y de grupo (16/12/2026):** como `Conversacion.dc.html` y `ConversacionGrupo.dc.html`:
     - Cabecera con el nombre, la etiqueta de la cuenta y, debajo, la bio del contacto o «6 participantes · Laura, Pedro, Sergio, Marta y 2 más». En los grupos, botón «Participantes» con la lista completa.
     - **Grupos grandes (decidido el 16/12/2026):** los nombres solo se muestran si el grupo tiene **50 participantes o menos** y la lista llega entera. Si no, solo el total («25.227 participantes»), sin botón ni nombres: unos pocos nombres de miles no dicen nada. Telegram ni siquiera pide los miembros de los supergrupos de más de 50.
     - Separador de día («Hoy», «Ayer», «lunes, 14 de diciembre»); la cabecera de cada mensaje lleva solo la hora. En los grupos, el nombre en negrita y con el color de cada participante.
     - «Laura y Pedro están escribiendo...» con varios a la vez.
     - Cuadro de escribir con barra (Zumbido y «Enviando como…») y botón Enviar en degradado.
     - **Chats de solo lectura (21/12/2026):** en los canales en los que no eres administrador (con permiso para publicar) y en los grupos que no dejan escribir a los miembros, **no hay cuadro de escribir, zumbido, adjuntos ni nota de voz** (tampoco se puede soltar un fichero): en su lugar, «Solo los administradores pueden publicar en este canal» (o «escribir en este grupo»). `ChatSummary.read_only` (columna `solo_lectura`, migración 6). **Telegram:** según tu estado en el grupo o canal (`updateBasicGroup`/`updateSupergroup`: creador, administrador con `can_post_messages` en los canales, restringido, fuera) y, si eres un miembro normal de un grupo, los permisos del chat (`can_send_basic_messages`, `updateChatPermissions`). Si cambia con la conversación abierta (te hacen administrador), se aplica al momento. En `zumby-mod-fake`, el canal.
     - **Cifrado en el pie (decidido el 16/12/2026): cada conversación dice si va cifrada de extremo a extremo, en cualquier servicio.** Candado cerrado y «Vía Telegram · cifrado de extremo a extremo», o candado abierto en ámbar y «Vía Telegram · sin cifrado de extremo a extremo: Telegram puede leer los mensajes». `ChatSummary.encryption` (`end_to_end`, `client_server` o sin dato), guardado en la tabla `chats` (columna `cifrado`, migración 2).
       - **Telegram:** solo los **chats secretos** son de extremo a extremo; los chats normales, los grupos y los canales van cifrados solo hasta sus servidores (MTProto). Los chats secretos son de un solo dispositivo: los creados en el móvil no llegan a Zumby.
       - **WhatsApp:** de extremo a extremo (protocolo de Signal), salvo los canales y los chats con empresas que usan el servicio en la nube de Meta (la app oficial lo avisa); el módulo tendrá que marcarlos.
       - **Signal:** siempre de extremo a extremo.
       - En la lista de contactos, los chats de extremo a extremo llevan un candadito verde tras el nombre.
   - **Tu estado y tu mensaje personal en Telegram (30/12/2026):** `src/perfil.rs`. Se quitan en Ajustes › Privacidad y datos (`compartir_estado` y `compartir_mensaje`, sí por defecto).
     - **En línea** solo con «Disponible» y actividad en una ventana de Zumby en el último minuto (`set_online`, capacidad `own_presence`). El núcleo lo repite al reconectar.
     - **El mensaje personal es la bio** (`set_about`, `own_about`): se manda solo al terminar de editarlo, nunca al arrancar, y se avisa de cuál había antes. Si cambia en el móvil, o si el de Zumby está vacío, se adopta el del servicio (evento `own_profile`).
     - Editar el mensaje personal, probado por el propietario con su cuenta real (31/12/2026). Prueba: `--accion perfil:TEXTO`, **nunca con la cuenta real**.
   - **Fotos de perfil (31/12/2026):** `src/fotos.rs`, el global `Fotos` y la pieza `Foto` de `comunes.slint`. Las tuyas, las de los chats y las de los participantes, en todas las ventanas que tenían iniciales o iconos; sin foto siguen saliendo. La lista clásica lleva iconos, como en el mockup, o imágenes con la presencia en la esquina: Ajustes › Apariencia › «Lista de chats del modo clásico» (`imagenes_lista`, no por defecto).
     - **Protocolo:** `ChatSummary.photo` (columna `foto`, migración 16), `ChatMemberInfo.photo` y `OwnProfile.photo`: un id para `download_file`, que contesta con la **ruta vacía si no hay foto**.
     - Se piden al dibujarse, o sea, solo las que se ven, y se guardan en memoria (500 como mucho). Lo que falla se vuelve a pedir pasado un minuto o al reconectar.
     - **El recorte redondo va en la imagen** (al tamaño justo, en otro hilo): el renderizador por software no sabe recortar en redondo. Cada ventana nueva tiene que llamar a `fotos::vestir`.
     - **Telegram:** la pequeña (160 px), que llega con el chat y con cada usuario. **Signal:** la de un grupo se sabe por su ficha; la de una persona, solo pidiendo su perfil, así que si la cambia se ve al volver a arrancar. presage guarda la última de cada uno.
     - Probado por el propietario con sus cuentas reales (31/12/2026).
     - `zumby-mod-fake`: las de `fotos/`, dibujadas con ffmpeg. Marc dice que tiene y no la tiene, como puede pasar en Signal.
   - **Aviso emergente y notificaciones (16/12/2026):** `ui/aviso.slint` (como `Aviso.dc.html`) y `src/avisos.rs`.
     - Sale con los mensajes **en directo** de otros, salvo que la conversación esté abierta y activa, el chat esté **silenciado en el servicio** (`ChatSummary.muted`, columna `silenciado`, migración 3; Telegram: ajuste del chat o, si no tiene, el de su ámbito: privados, grupos o canales), sea un **canal** o tu estado sea **Ocupado**. Un zumbido de un chat individual no lleva aviso: ya abre la conversación.
     - En la esquina de abajo a la derecha, encima del Dock (en macOS se lee la zona visible de la pantalla con `NSScreen`; en Windows y Linux, de momento, la pantalla menos 56 px). Como mucho 3, apilados hacia arriba con el más nuevo abajo; otro mensaje del mismo chat actualiza su aviso. Se cierran a los 7 s salvo con el ratón encima. Pulsarlo abre la conversación; abrirla de cualquier forma cierra su aviso.
     - **No se lleva el foco:** la ventana se crea sin activar y siempre encima (gancho de atributos de winit de Slint, solo para los avisos).
     - Preferencia `avisos` en `preferencias.json`: `zumby` (por defecto), `sistema` (notificación del sistema con `notify-rust`) o `ninguno`; para probar, `--avisos FORMA`. En Wayland siempre la del sistema (§15). Irá en Ajustes.
     - **Sonidos (decidido el 16/12/2026), en Ajustes › Notificaciones:** uno para cada momento: **mensaje con aviso** (aunque el aviso sea «ninguno»), **mensaje en la conversación abierta delante** (suave; mismas excepciones que los avisos) y **zumbido** (también al enviarlo). Cada uno se elige en una lista: «Sin sonido», los incluidos o los del usuario, con «Escuchar».
       - **Incluidos** (`assets/sonidos/`, sintetizados con ffmpeg, propios): Dos notas (aviso por defecto), Campanita, Gota, Suave (conversación abierta por defecto), Tic y Zumbido.
       - **Propios:** «Añadir…» abre el selector de ficheros (`rfd`, MIT) y copia el sonido a `<datos>/sonidos/` tras comprobar que se decodifica (WAV, MP3, OGG Vorbis o FLAC; rodio con symphonia), que ocupa ≤ 2 MB y dura ≤ 10 s (al sonar se corta a los 10 s). «Quitar» lo borra y donde se usaba vuelve el de por defecto. Igual que los paquetes de emojis, los importa cada usuario.
       - En `preferencias.json`: `sonido_aviso`, `sonido_chat`, `sonido_zumbido` (id del incluido, `ninguno` o `propio:<fichero>`; vacío, el de por defecto). Código en `src/sonidos.rs`.
     - **Notificación del sistema en macOS:** `notify-rust` (NSUserNotificationCenter) solo funciona desde la app instalada (`Zumby.app` con su identificador); desde el terminal macOS la atribuye al Finder y no la muestra, sin dar error (probado el 16/12/2026). Desde el 31/12/2026, `UNUserNotificationCenter` (`src/sistema.rs`), una por chat y sin sonido propio; pulsarla abre la conversación. macOS pide permiso al elegir la opción; se mira en cada aviso y, si está denegado, sale el de Zumby y Ajustes ofrece «Abrir Ajustes del Sistema». Probado por el propietario (31/12/2026). Fuera de `Zumby.app` la opción sigue desactivada.
     - **Contador en el Dock (macOS, 20/12/2026):** número de mensajes sin leer con `NSDockTile setBadgeLabel:` («999+» a partir de mil). Se recalcula al repintar la lista (cada mensaje nuevo y al leer) y solo se toca si cambia. **Ajustes › Notificaciones** (`contador` en `preferencias.json`): **No**; **Sí** (`todos`, los chats no silenciados, como las apps oficiales); **Sí, de las conversaciones individuales y los grupos (sin salas)** (`grupos_pequenos`: sin salas, canales ni bots; un grupo de tamaño desconocido cuenta; por defecto desde el 31/12/2026); **Sí, excepto grupos y salas** (`sin_grupos`: solo conversaciones individuales). Los silenciados no cuentan nunca.
       - Para eso `ChatSummary.members` (participantes de grupos y canales; columna `miembros`, migración 5; un aviso sin el dato no lo borra). **Telegram:** llega con `updateBasicGroup`, `updateSupergroup` y `updateSupergroupFullInfo`; como el de los supergrupos suele venir a 0, tras `list_chats` se pide `getSupergroupFullInfo` de los que falten, de uno en uno, y llega con `chat_updated`.
     - Pendiente: zona de trabajo exacta en Windows (`SPI_GETWORKAREA`) y X11, pulsar la notificación del sistema para abrir el chat, contador en la barra de tareas de Windows (`ITaskbarList3::SetOverlayIcon`) y en Linux.
     - **Icono en la barra de menús (macOS, 2/1/2027):** `ui/bandeja.slint` y `src/bandeja.rs`, con el `SystemTrayIcon` de Slint (feature `system-tray`). El número es el mismo que el del Dock; en el menú, los últimos 5 chats sin leer, tu estado, Ajustes y Salir.
       - **Con él, cerrar la lista (o la ventana del modo moderno) no cierra Zumby.** Vuelve desde el icono, el Dock o abriendo Zumby otra vez. Ajustes › General › Barra de menús (`icono_barra`, sí por defecto); sin él, cerrarla cierra la app.
       - En el modo moderno, al cerrarla se desmonta la pestaña activa (`Lite::esconder`): nada sigue sonando y lo que llegue no cuenta como leído.
       - `sistema::atender_a_macos`: volver a abrir la app (suceso `rapp`), guardar los borradores con ⌘Q (el proceso acaba sin volver a `main`) y que macOS no la duerma con las ventanas cerradas.
       - Pruebas: `--accion bandeja:cerrar,abrir,chat,estado=ausente,quitar,poner,cmd-q`, una cada 2 s. El suceso del Dock solo llega dentro de una `.app`.
     - Columna de imágenes con degradado: el contacto (100 px) o el grupo y sus 6 primeros participantes, y la tuya abajo (72 px).
   - **Ajustes (16/12/2026):** `ui/ajustes.slint` (como `Ajustes.dc.html` y `AjustesApariencia.dc.html`) y `src/ajustes.rs`; se abre con el botón de los deslizadores junto al de la persona. Los cambios se guardan en `preferencias.json` y se aplican al momento («Aceptar» solo cierra). Secciones:
     - **General:** «Abrir los vídeos» (§5); VLC sale desactivado si no está instalado y, en Linux, «dentro del chat».
     - **Apariencia y ventanas:** modo de ventanas (clásico o lite), imágenes a la derecha o a la izquierda (también en las ventanas abiertas), paquetes de emojis (solo Noto; importar, más adelante) y zumbidos (§8: de todos, solo favoritos o nadie —de los demás solo la línea—, abrir la conversación, temblar en grupos; el sonido, en Notificaciones; con esta última, un zumbido de grupo abre la conversación, suena y tiembla como uno individual, y no lleva aviso).
     - **Módulos y cuentas:** un bloque por servicio con interruptor y sus cuentas, con estado y **memoria de cada módulo** (huella física en macOS con `proc_pid_rusage`; RSS en Linux; Windows pendiente). WhatsApp y Signal, «próximamente».
       - **Pausar** una cuenta para su proceso (`EstadoCuenta::EnPausa`, distinta de la pausa por fallos) y **sus chats se siguen viendo**. Se recuerda en `cuentas.json` (`pausada`). **Desactivar un servicio** pausa todas sus cuentas y se recuerda en `preferencias.json`; al activarlo vuelven las que no se pausaron a mano.
       - **Cerrar sesión** (con confirmación): `logout` en el servicio, y la cuenta se quita con sus datos (`Nucleo::cerrar_sesion` → `Aviso::SesionCerrada`). Si la cuenta está en pausa, el servicio no se entera: se avisa de que hay que cerrarla también desde el móvil. Un id de cuenta cuya carpeta aún se está borrando no se reutiliza.
     - **Notificaciones:** aviso de Zumby, notificación del sistema o ninguno, y los sonidos (ver «Aviso emergente y notificaciones»).
     - **Rendimiento:** **Consumo** (17/12/2026), un administrador de tareas sencillo: CPU y memoria de Zumby (interfaz y núcleo, con las ventanas abiertas), de cada cuenta (las que están en pausa, «no se ejecuta»), de los demás procesos que abre Zumby (el visor de vídeo en ventana aparte) y el total, con una barra de la parte de memoria de cada uno. Se mide cada 2 s con la sección a la vista (`src/procesos.rs`: macOS con `proc_pid_rusage`, huella física y tiempos convertidos con `mach_timebase_info`; Linux con `/proc`; Windows pendiente). CPU como el Monitor de Actividad (100 % = un núcleo). Las ventanas no se pueden medir por separado (van en el mismo proceso) ni salen los procesos de WebKit del vídeo dentro del chat (los lanza el sistema, no Zumby); la nota lo explica. Debajo, el renderizado CPU/GPU (se aplica al reiniciar; `--render` sigue mandando) y «Animar los stickers siempre».
     - **Privacidad y datos:** carpeta de datos (con «Abrir carpeta») y dónde está la clave de cifrado.
     - Opción de prueba: `--ajustes N` abre la sección N y, con `--captura`, la guarda.
     - Pendiente: «Cerrar sesión» no se ha probado con la cuenta real de Telegram (cerraría la sesión de verdad).
   - **Vincular cuenta (17/12/2026):** `ui/vincular.slint` (como `VincularCuenta.dc.html`) y `src/vincular.rs`. Se abre con el botón de la persona, «+ Añadir cuenta de…» en Ajustes o sola si una cuenta pierde la sesión («Vincular de nuevo · Telegram»).
     - Pestañas de servicio: WhatsApp y Signal «(pronto)»; Pruebas solo con los datos de desarrollo. Elegir otra en una cuenta nueva quita la creada y crea otra en la misma ventana.
     - **Nombre de la cuenta** («Personal», «Trabajo»; hasta 24 letras): `CuentaGuardada.nombre` en `cuentas.json`. Sale en las secciones de la lista («Telegram · Trabajo»), en la etiqueta («TG·T», como WA·P y WA·T en los mockups), en el pie de la conversación y en Ajustes, donde se cambia con «Nombre…».
     - QR con los pasos para el móvil; abajo, el estado (punto ámbar esperando, rojo con error) y **«Usar número»**: número con prefijo del país (se aceptan espacios, guiones y `00`), código y, si hace falta, la contraseña de la verificación en dos pasos. «Cambiar número» y «Usar el código QR» para volver.
     - Errores del servicio explicados (número no válido, código incorrecto o caducado, demasiados intentos con el tiempo de espera…).
     - **Protocolo:** `login {method: "phone", phone_number}` → evento `code_needed {phone_number, delivery: app|sms|call|other, length, retry}` → `check_code {code}`. En el núcleo, `EstadoLogin::Codigo` y `EstadoLogin::Error` (los fallos de un paso van a la ventana, no al registro).
     - **Telegram:** desde el QR, TDLib no deja pasar al número (`setAuthenticationPhoneNumber` solo vale esperando número, código o contraseña). El módulo cierra ese cliente sin sesión (`logOut`) y crea otro en el mismo proceso, que empieza pidiendo el número; las actualizaciones del cliente viejo se descartan. El código llega normalmente a la app de Telegram en otro dispositivo.
     - **Probado con Telegram (17/12/2026):** con un número inexistente (+999…), Telegram contestó **«Too Many Requests: retry after 24439»**: unas 7 horas sin poder pedir códigos por número desde este `api_id`/IP. El QR usa otra petición. **No repetir pruebas de número contra Telegram**: usar `zumby-mod-fake --sin-vincular` (o `ZUMBY_FAKE_SIN_VINCULAR=1`): QR que no se escanea; número con prefijo, código 12345 y, si el número acaba en 0, contraseña «zumby».
     - Opciones de prueba: `--anadir telegram|pruebas` y `--vincular-numero TEL` (pasa a «Usar número» y, si TEL no está vacío, lo manda); con `--captura`, la ventana a los 12 s.
     - **Protocolo:** método `get_chat_info {chat_id}` → `ChatInfo` (total de participantes, unos cuantos con `is_self`, descripción). Telegram: grupo básico entero; supergrupo, los 50 más recientes (en los grupos que ocultan a sus miembros llegan menos); de un contacto, su bio. Probado con la cuenta real (~0,1 s). No se guarda: se pide al abrir la ventana.
   - **Modo lite (17/12/2026):** como `ModoLite.dc.html`. Es la misma `VentanaConversacion` con `lite: true` (`ui/lite.slint`: panel de la izquierda, pestañas y barra de cuentas) y `src/lite.rs`.
     - A la izquierda, el perfil, los botones «Cambiar a modo clásico» y Ajustes, el buscador («Buscar en todas las cuentas...») y los chats de todas las cuentas, del más reciente al más antiguo, con hora, vista previa, no leídos y etiqueta. Pulsar un chat lo abre en su pestaña. Abajo, un punto por cuenta y «1 ventana · 3 pestañas abiertas».
     - **Solo la pestaña activa tiene su `Conversacion` montada** (`Conversacion::montar` sobre la ventana que ya existe; `abrir` es crear la ventana y montar). Al cambiar de pestaña se guarda el borrador (en la base) y la distancia al final de la lista, y al volver se cargan las páginas necesarias para quedar en el mismo sitio. Al montar, la lista se pone arriba antes de cargar el chat nuevo (si no, conservaba la posición del anterior y no bajaba bien al final).
     - Una pestaña de atrás con mensajes nuevos (los no leídos de la base) parpadea en naranja 3 s y se queda naranja con el número, «Familia (2)». Sin reloj continuo: en reposo no se redibuja nada.
     - Un zumbido de un chat que no es la pestaña activa añade su pestaña (sin activarla) y tiembla la ventana entera (§8). Con la ventana lite delante, los mensajes de las pestañas abiertas no sacan el aviso de la esquina.
     - «Abrir en ventana» pasa la pestaña a una ventana como las del modo clásico; las dos cosas conviven.
     - **Cambiar de modo**, en Ajustes › Apariencia, con el botón de la lista o el del panel lite: las ventanas pasan a pestañas, o al revés. Se guarda como `modo` en `preferencias.json`. Para probar: `--modo lite|clasico` (no se guarda); con `--captura-lista`, se captura la ventana lite.
     - **Medido** (macOS, `--release`): con 5 pestañas, **78 MB** (en el clásico, con 5 ventanas, 116–122 MB).
     - **La primera pestaña no se veía (arreglado el 31/12/2026):** al volver a mostrar una ventana ya abierta, Slint 1.19 olvida el repintado pendiente y no lo vuelve a pedir: la app seguía funcionando, pero la ventana no se redibujaba hasta que algo la obligaba. **Toda ventana se muestra con `crate::mostrar`**, nunca con `show()`: lo pide otra vez. `take_snapshot` (o sea, `--captura`) no ve este fallo, porque dibuja siempre. Prueba: `--accion lista:abrir=CUENTA/CHAT` (abre el chat a los 3 s).
   - **Bienvenida (31/12/2026):** `ui/bienvenida.slint` y `src/bienvenida.rs`. Sale al arrancar **si no hay ninguna cuenta**, en lugar de la lista: idioma, diseño (moderno, clásico con fotos o clásico con iconos) y cuentas. «Finalizar» se activa con la primera vinculada; se pueden añadir varias. Lo elegido se guarda al momento y cerrarla cierra la app.
     - `CuentaGuardada.pendiente`: creada y aún sin vincular. Si la app se cierra así, al volver a arrancar se quita con sus datos (y, sin otra, sale la bienvenida).
     - Mientras está abierta no hay avisos ni zumbidos.
     - Si se cierra la sesión de la última cuenta, sale en el siguiente arranque.
     - En la interfaz el modo lite se llama **«Moderno»** (también en Ajustes); en el código y en `preferencias.json` sigue siendo `lite`.
     - Pruebas: una carpeta `--datos` con `cuentas.json` = `[]` (al desarrollar, sin ese fichero sale la cuenta de pruebas) y `--accion bienvenida:en,siguiente,lite,siguiente,anadir=pruebas,finalizar`.
4. **Módulo WhatsApp:** QR, guardar el history sync inicial, lista de chats, enviar y recibir texto.
5. **Contenido:** multimedia (con `zumby-web` para el vídeo), grupos, confirmaciones de lectura, "escribiendo…", texto enriquecido y vistas previas de enlaces.
   - **Responder y ✓✓ (21/12/2026):**
     - **Protocolo:** `ChatMessage.status` (`MessageStatus`: `sending`, `sent`, `delivered`, `read`; solo en los propios, `None` si el servicio no lo dice) y evento `receipt {chat_id, message_id, status, up_to}` (con `up_to`, también los propios anteriores). `send_text` y `send_media` ya llevaban `reply_to`.
     - **Núcleo:** columna `estado` en `mensajes` (migración 8; el número de `MessageStatus::numero`). **Solo avanza**: un mensaje leído no vuelve a «enviado» al guardarlo otra vez. `Almacen::confirmar` (con `up_to`, por `(fecha, orden)`, solo los que tienen estado) → `Aviso::Confirmados {ids, estado}`, que va solo a la conversación abierta. `Nucleo::mensaje` para leer el mensaje citado; `enviar_texto(…, respuesta)` y `Saliente.respuesta`.
     - **Telegram:** no hay «entregado»: ✓ si el id es mayor que el `last_read_outbox_message_id` del chat y ✓✓ si no (en los grupos, leído por al menos uno); cambia con `updateChatReadOutbox` → `receipt` con `up_to`. En los canales, sin marcas. Responde con `inputMessageReplyToMessage`. `message_format` 2: al actualizar se vuelven a pedir los mensajes guardados, para que tengan su estado.
     - **App:** encima de un mensaje que responde a otro, la **cita** (barra del color de quien lo escribió, su nombre —«Tú» si es tuyo— y un trozo en una línea; «Mensaje anterior» si no está guardado). **Clic derecho › «Responder»** en cualquier mensaje (el texto y los vídeos tienen su propio menú, que también lo lleva; en los chats de solo lectura no sale): encima del cuadro de escribir, «Respondiendo a Ana» con el trozo y ×; Esc lo quita. Responde lo siguiente que se envíe: el texto, el primer adjunto o la nota de voz. **✓ gris (enviado), ✓✓ gris (entregado), ✓✓ azul (leído)** abajo a la derecha de cada mensaje propio; un reloj mientras se envía. Pulsar la cita lleva al mensaje citado (ver «Escribir con formato y saltar a la cita»).
     - `zumby-mod-fake`: en el historial, algunos mensajes responden a otro; lo enviado llega con ✓ y pasa a ✓✓ cuando «lo leen», antes de contestar. Opción de prueba de la app: `--responder ID` (con `--enviar`, lo manda como respuesta). **Sin probar con la cuenta real de Telegram al enviar** (no se manda nada de prueba a chats reales).
   - **Editar y borrar (21/12/2026):**
     - **Protocolo:** `get_message_actions {chat_id, message_id}` → `MessageActions {can_edit, can_delete_for_me, can_delete_for_all}`; `edit {chat_id, message_id, text}` → el `ChatMessage` editado; `delete {chat_id, message_ids, for_all}`.
     - **Núcleo:** `Nucleo::acciones` → `Aviso::Acciones`; `editar` (guarda y avisa con `Aviso::Editado`); `borrar`: **para todos**, el mensaje se queda como borrado; **solo para mí**, se quita de la base (`Almacen::quitar_mensajes`) → `Aviso::Quitados`. Si falla, `Aviso::Fallo` («No se pudo editar: …»), que sale en rojo debajo de los mensajes. Al borrar o quitar, la vista previa del chat pasa al último mensaje que queda.
     - **Telegram:** `getMessageProperties` (`can_be_edited`, `can_be_deleted_only_for_self`, `can_be_deleted_for_all_users`), `editMessageText` o, con multimedia, `editMessageCaption`, y `deleteMessages` con `revoke`.
     - **App:** clic derecho › **«Editar»** (tuyos: texto, o «Editar el pie» en la multimedia; no stickers ni notas de voz) y **«Eliminar…»** (cualquiera que no esté borrado). Antes se pregunta al servicio. **Editar:** el texto pasa al cuadro, encima «Editando el mensaje» con × (Esc), «Enviar» pasa a «Guardar» y se desactivan zumbido, adjuntar y nota de voz; al terminar vuelve lo que había en el cuadro. El formato se edita con marcas (ver más abajo). **Eliminar:** diálogo con el trozo del mensaje y los botones que deje el servicio: «Para todos» y «Solo para mí» (si no deja ninguno, lo explica). Los tuyos borrados dicen «Has eliminado este mensaje.».
     - `zumby-mod-fake` contesta como Telegram (lo de los demás, solo para ti salvo en los chats individuales; en los canales, nada) y recuerda lo enviado en la sesión para editarlo. **Arranca de cero cada vez:** al reabrir, lo editado o quitado vuelve como estaba (con Telegram, no). Opción de prueba: `--accion ID:editar|eliminar` (con `--enviar`, guarda la edición; con `--borrar todos|mi`, confirma). **Sin probar con la cuenta real** (editar o borrar en un chat real lo ve la otra persona).
   - **Reacciones (22/12/2026):**
     - **Protocolo:** `ChatMessage.reactions` (`Reaction {emoji, count, chosen}`; `chosen`, la tuya); método `react {chat_id, message_id, emoji, add}`; evento `message_reactions {chat_id, message_id, reactions}` (todas, sustituyen a las que había); `MessageActions.reactions`, las que se pueden poner a ese mensaje.
     - **Núcleo:** columna `reacciones` (JSON, migración 9). `Almacen::poner_reacciones` solo cuenta un cambio si de verdad cambian → `Aviso::Reacciones`, solo a la conversación abierta. `Nucleo::reaccionar`; el resultado llega del servicio como un cambio más (si falla, `Aviso::Fallo`).
     - **Telegram:** las de `interactionInfo.reactions` con emoji (no las de emojis personalizados ni las de pago); en directo, `updateMessageInteractionInfo` (también llega por vistas y reenvíos: el núcleo descarta lo que no cambia). Las que se pueden poner, `getMessageAvailableReactions` (arriba, populares y recientes, sin las de Premium, como mucho 12). `addMessageReaction`/`removeMessageReaction`; sin Premium, una por persona (poner otra sustituye a la tuya). `message_format` 3.
     - **App:** debajo de cada mensaje, una ficha por reacción con el emoji y cuántos; la tuya, en azul. **Pulsar una ficha la pone o la quita.** Clic derecho › **«Reaccionar…»**: selector con las que deja el servicio (la tuya marcada; pulsarla la quita); fuera del selector, se cierra. Telegram manda «❤» sin U+FE0F: `texto::emoji` se lo añade para dibujarlo (a Telegram se le devuelve tal cual).
     - `zumby-mod-fake`: algunos mensajes del historial tienen reacciones (en los grupos, de más gente) y reacciona como Telegram sin Premium. Opción de prueba: `--accion ID:reaccionar --reaccion EMOJI`. **Sin probar con la cuenta real** (la otra persona ve la reacción).
   - **Vistas previas de enlaces (22/12/2026):**
     - **Protocolo:** `MessageContent::Text` gana `preview` (`LinkPreview {url, site_name, title, description, image, large, video, duration}`; `image`, un `MediaFile`). En `message_edited`, `content` y `edit_date` son opcionales: lo que falte no cambia, y **sin `edit_date` no es una edición** (ha llegado la vista previa). Antes, cualquier cambio de contenido marcaba el mensaje como «(editado)».
     - **Telegram:** la prepara su servidor (`messageText.link_preview`), así que **Zumby no visita la web ni revela tu IP**; al enviar, Telegram la añade solo y llega un momento después con `updateMessageContent`. La fecha de edición llega aparte, con `updateMessageEdited`. La imagen, de hasta 320 px (800 si va en grande). Sin título, descripción ni imagen no hay tarjeta. `message_format` 4.
     - **App:** tarjeta debajo del texto, como en `EnlacesStickers.dc.html`: la imagen a la izquierda (64×64) o, si lo dice el servicio o es un vídeo, en grande encima con el botón de reproducir y la duración. Título de hasta 2 líneas y descripción de hasta 3. Pulsarla abre el navegador, salvo **YouTube, que se ve en Zumby** según «Abrir los vídeos» (§5), desde el segundo del enlace (`t=`) y con las demás formas en el clic derecho. `src/enlaces.rs` reconoce `watch`, `youtu.be`, `shorts`, `live` y `embed` mirando el dominio de verdad. `src/video.rs` abre un `Video` (fichero o YouTube). YouTube empieza sin sonido (`mute=1`).
     - Los demás vídeos (TikTok, los de una publicación de Telegram…) se abren en el navegador. En WhatsApp, la vista previa la hace quien envía (§7): usará `zumby-previas`, con el ajuste de privacidad (pendiente).
     - **`crates/zumby-previas`: vistas previas leyendo la web de verdad**, para los servicios en los que la hace quien envía (WhatsApp) y para la cuenta de Pruebas. Open Graph, Twitter Cards, `<title>` y, sin portada, el icono de la web (no los SVG); YouTube y TikTok, por su oEmbed. Imagen en grande si es apaisada y de 400 px o más. HTTP con `ureq` (rustls). **Solo para los enlaces que envías** (visitar la web le enseña tu IP), nunca los que recibes. Límites: http/https, 8 s por petición, 5 redirecciones, 1 MB de página, 5 MB de imagen y nada de direcciones de la red local. User-Agent genérico. Para mirar una web: `cargo run -p zumby-previas --example ver -- URL`.
     - `zumby-mod-fake`: en los mensajes **que envías o editas, la vista previa es la real** (`zumby-previas`; al principio era una de ejemplo, igual para todos los enlaces, y confundía). En el historial inventado, de ejemplo; y, con `--medios`, una de YouTube, una de TikTok y una web con la imagen en grande en el chat con Ana (ids 387 a 389). Probado YouTube dentro del chat (`--abrir 1 --pulsar 387`): en marcha en 1,5 s.
   - **Escribir con formato y saltar a la cita (22/12/2026):**
     - **Marcas en el cuadro de escribir** (`src/formato.rs`): `*negrita*` (o `**`), `_cursiva_`, `__subrayado__`, `~tachado~` (o `~~`), `` `código` ``, ```` ```bloque``` ```` (con lenguaje), `||oculto||`, `[texto](web)` y `> ` al principio de una línea para citar. `leer` las convierte en entidades al enviar, al editar y en el pie de los adjuntos. Una marca solo cuenta pegada al texto por dentro y separada de las letras por fuera: `5*3*2`, `nombre_de_fichero`, `^_^` y las direcciones se quedan igual. El cuadro muestra las marcas, no el resultado.
     - **Editar conserva el formato:** `escribir` hace lo contrario (entidades → marcas) y comprueba que al volver a leerlo salga igual; si no (media palabra en negrita, unas marcas escritas tal cual), avisa «(puede cambiar el formato)».
     - **Barra de formato:** botón «Aa» de la barra del cuadro (se recuerda en `preferencias.json`, `barra_formato`, y vale para todas las ventanas). N, K, U, S, Código, Oculto, Cita y Enlace sobre lo seleccionado; otra vez, lo quitan; sin selección, el cursor queda entre las marcas. También en el clic derecho del cuadro y con ⌘/Ctrl+B, I, U, K (enlace), Mayús+X (tachado) y Mayús+M (código).
     - **Cuadro propio** (`ui/entrada.slint`, `EntradaTexto` sobre `TextInput`): el `TextEdit` de serie no dice qué hay seleccionado. Usa `cursor-position-byte-offset` y `anchor-position-byte-offset`, que Slint marca como **internas («only exposed for tests»)**: comprobarlas al actualizar Slint.
     - **Pulsar una cita** lleva a su mensaje y lo resalta en amarillo 1,8 s, aunque sea muy antiguo (ver «Buscar en los mensajes»); si no aparece, lo dice. Usa `ListView.ensure-row-visible`.
     - La lista también sigue abajo cuando cambia su alto visible (al salir la barra de responder o la de formato tapaba el último mensaje).
     - Pruebas: `--formato TIPO` y `--accion ID:citado` (`ultimo` vale como ID). **Sin probar con la cuenta real.**
   - **Buscar en los mensajes (31/12/2026):** `src/busqueda.rs` y `ui/busqueda.slint`. En el buscador de la lista (también en el modo lite), debajo de los chats, los mensajes de todas las cuentas; y dentro de una conversación, con la lupa o ⌘F (Intro, el anterior; Mayús+Intro, el siguiente).
     - **Al escribir solo se busca en lo guardado en este equipo.** «Buscar también en Telegram» le pregunta al servicio (y le manda el texto): `search_messages`, capacidad `message_search`. Signal no lo tiene: todo lo suyo ya está guardado.
     - **Saltar a un mensaje, por antiguo que sea** (también al pulsar una cita o una publicación): si está a menos de 5 páginas se sube hasta él; si no, se enseña ese trozo (`get_history` con `around`; `Almacen::guardar_tramo` marca los huecos de los dos lados). Mientras tanto la ventana está `lejos`: al bajar carga lo que sigue, los mensajes nuevos no se mezclan y sale «↓ Ir a lo último».
     - Pruebas: `--accion buscar:TEXTO+servicio+abrir` y `--accion en-chat:TEXTO+anterior`. **Sin probar con Telegram real.**
6. **Zumbidos y paquetes de emojis.** Hecho (23/12/2026).
   - **Importar paquetes (23/12/2026):** Ajustes › Apariencia › Paquetes de emojis: «Importar paquete…» (zip, o fuente TTF/OTF/TTC con CBDT, sbix PNG o COLR v0) o «Desde una carpeta…». El importado pasa a ser el principal; se pueden activar, subir y quitar. Noto está siempre, como respaldo. El cambio se ve al momento, sin reiniciar. En `preferencias.json`, `paquetes` (id y activo, en orden).
     - **Cada paquete de imágenes se convierte en una fuente sbix** (`src/fuente_emojis.rs`, con `write-fonts`): un PNG de 72×72 por emoji, los de un carácter en `cmap` y las secuencias como ligaduras (`GSUB`, `ccmp`), que ignoran U+FE0F. Twemoji entero (3.837): 0,8 s y 3,6 MB. Se guarda en `<datos>/packs/<id>/` (`fuente.ttf` y `paquete.json`) y se abre mapeada en memoria (`memmap2`), también Noto.
     - **Leer el paquete** (`src/importar_paquete.rs`): `manifest.json` (§10) o los nombres de los ficheros (Twemoji, Noto, OpenMoji…; si hay varios tamaños, la carpeta que mejor va). PNG, WebP, GIF (el primer fotograma) y SVG (`resvg`, sin abrir nada de fuera). El zip se lee en memoria, sin escribir sus rutas, y con límites de tamaño. Si trae solo algunas banderas o teclas, no se usa ninguna: taparían las del paquete siguiente.
     - **Emoticonos propios** (`:)`, `(L)`, `(zumby)`): se ven con su imagen (sin animar) y tienen su pestaña en el selector. Se envía el texto o, con «Enviarlos como emoji», su `unicode`. Los de una letra piden «También los de letras». Dentro del texto son una **marca**: 🟫 y su número en etiquetas invisibles, que la fuente del paquete une en una ligadura. Tiene que empezar por un emoji de verdad: con caracteres reservados o de uso privado, el motor de texto no mira la fuente de emojis. «Copiar» devuelve el texto original.
     - `src/paquetes.rs` registra las fuentes y las ordena en la familia genérica `Emoji`. Cada ventana nueva tiene que llamar a `paquetes::vestir`. Para que los textos ya dibujados busquen otra vez sus emojis se alterna `Estilo.fuente` («Segoe UI» / «segoe ui»).
     - Con un paquete principal incompleto, los emojis que también tienen las fuentes de texto (☺️ ✈️) salen con el paquete siguiente, en color.
     - Prueba: `--importar-paquete RUTA`; `ZUMBY_PAQUETE_PRUEBA=paquete.zip cargo test -p zumby-app paquete_de_verdad -- --nocapture`.
   - **Selector de emojis (22/12/2026):** la carita de la barra del cuadro de escribir (`ui/emojis.slint`, `src/emojis.rs`). Categorías, recientes (27), buscador en español por principio de palabra y sin acentos (Intro pone el primero) y tono de piel. Se queda abierto para poner varios; Esc, la carita o un clic en los mensajes lo cierran. El emoji va donde está el cursor (o en lugar de lo seleccionado). Recientes y tono, en `preferencias.json` (`emojis_recientes`, `tono_piel`).
     - Lista en `assets/emojis/emojis-es.tsv` (1.905 emojis), generada con `herramientas/generar-emojis.py` desde los datos de Unicode y CLDR (licencia Unicode v3, incluida). Hasta Emoji 16, porque los más nuevos no se ven en muchos móviles; sin 📳, que solo es un zumbido.
   - **Emoticonos de texto (22/12/2026):** `src/emoticonos.rs`, en Ajustes › Apariencia:
     - «Ver :) ;) :D <3 como emojis» (sí por defecto): solo cambia cómo se muestran (mensajes, pies, citas, lista y avisos). Separados del texto y nunca en código, enlaces ni menciones. `:)))` y `xDDD` también cuentan.
     - «También los de letras: (L) (Y) (H)» (sí por defecto desde el 31/12/2026; ojo: «la opción (A)» sale como un ángel).
     - «Enviarlos como emoji» (sí por defecto desde el 31/12/2026): se envía ya el emoji, para que lo vean los demás.
   - **☺️ y ✈️ en color dentro del texto (30/12/2026):** parley prueba primero la fuente del texto, y la de macOS trae algunos emojis en blanco y negro. **Parche propio de parley 0.12.0** (`parches/parley`, explicado en su `LEEME-ZUMBY.md`): en un emoji, primero la familia `Emoji`. Sin U+FE0F (☺, ✈, ©, los números) siguen como texto. **Al actualizar Slint, revisarlo.**
   - Pruebas: `--emojis TEXTO`.
7. **Canales, bots y estados.**
   - **Bots (23/12/2026):**
     - **Protocolo:** `ChatMessage.buttons` (filas de `BotButton`: avisar al bot, abrir una web, copiar un texto o «no soportado»), también en `message_edited`; método `press_button {chat_id, message_id, row, column, text}` → `{text, alert, url}` (si en ese sitio ya hay otro botón, no se pulsa); `ChatInfo.bot` (usuario y comandos) y `ChatInfo.keyboard`; evento `chat_keyboard`; entidad `bot_command`. En la base, columna `botones` (migración 10).
     - **Telegram:** `message_format` 6. Los teclados de un solo uso se quitan al enviar algo (`deleteChatReplyMarkup`). Mini apps, pagos, juegos y botones con contraseña: «Zumby todavía no sabe hacer lo que pide este botón». Los botones que piden el teléfono o la ubicación no salen.
     - **App** (`src/bots.rs`, `ui/bots.slint`): botones debajo del mensaje; «Has pulsado «…»» y lo que contesta el bot, en la línea de debajo de los mensajes, o en un diálogo si el bot lo pide así. **La web de un botón se enseña antes de abrirla** (el botón no dice a dónde va). Botón «Menú» y lista de comandos al escribir `/` (flechas, Intro envía, Tab lo escribe para añadirle datos, Esc). Los comandos dentro de un mensaje se pulsan (`zumby-comando:`; un enlace recibido con esa forma no se admite). Teclado del bot debajo del cuadro, con su botón para ocultarlo. «Reiniciar bot» envía `/start`.
     - Los bloques de código de varias líneas ya conservan los saltos de línea (en todos los chats).
     - `zumby-mod-fake`: «Despliegues» hace lo del mockup (`src/bot.rs`: `/estado`, `/desplegar`, `/logs`, `/ayuda`). Pruebas: `--escribir TEXTO` y `--boton ID:F:C`. **Sin probar con bots reales de Telegram.**
     - **Buscar con un bot (modo «inline», 23/12/2026):** escribir `@bot texto` (o pulsar un botón que lo pide) saca los resultados encima del cuadro, con miniatura; flechas, Intro o un clic envía el elegido. Se pregunta 400 ms después de la última tecla; mientras busca, Intro no envía el texto. Métodos `inline_query` y `send_inline_result`, `ButtonAction::Inline` y `PressButtonResult.compose`. **Por páginas:** al acercarse al final de la lista se pide la siguiente (`offset`/`next_offset`), hasta 500 resultados; cada página tiene su `query_id`, que es el que se manda al enviar uno suyo. Lo que se escribe tras `@bot ` le llega a ese bot (como en la app oficial).
     - **La lista sigue lo que hace el bot (23/12/2026):** si se había subido a leer un menú alto, lo que llegaba después quedaba por debajo sin verse (parecía que no llegaba nada hasta reabrir). Ahora, al pulsar un botón la lista vuelve a seguir el final (`seguir`, hasta que se desplace otra vez) y, en cualquier chat, si llega algo sin estar abajo sale **«↓ 1 mensaje nuevo»**.
     - **Lo que borra un bot desaparece**, como en el móvil; en los demás chats queda «Se eliminó este mensaje».
     - **Qué está haciendo el otro:** `TypingEvent.activity`: «está enviando un vídeo…», «está grabando una nota de voz…» (en todos los chats).
     - **Botón de compartir con otro chat (25/12/2026):** `ButtonAction::InlineOther`; se elige el chat y se abre con `@bot texto` en el cuadro, sin enviar nada.
     - **Comandos de los bots de un grupo (25/12/2026):** salen al escribir `/`, como `/estado@despliegues_bot` (`ChatInfo.group_bots`), para que solo conteste ese.
     - **Mini apps (25/12/2026):** desde un botón de un mensaje, del teclado del bot, el botón del bot al lado del cuadro («Panel»; sustituye a «Menú», y los comandos siguen con `/`) o un enlace `t.me/bot/app` o `?startapp`. `src/miniapps.rs` en la app y `miniapps.rs` en el módulo.
       - Se abren en `zumby-web miniapp`, **un proceso y una ventana aparte** (420×720), sin guardar nada de una vez para otra. `miniapp.rs` decide qué hace cada mensaje de la página; `ventana_miniapp.rs`, la ventana, con los botones y los diálogos que pide dibujados en otra vista que ella no puede tocar.
       - **La dirección dice quién eres:** la primera vez con cada bot se pregunta, y hasta entonces el módulo no la pide (`open_web_app`, con los bots de confianza; en `preferencias.json`, `miniapps`). Va por la entrada del proceso, nunca en la línea de órdenes ni en el registro.
       - A la app solo le llegan un texto para el bot (solo si se abrió desde su teclado), enlaces de Telegram y lo que guarda en la nube del bot (`web_app_request`). **Se niegan** el teléfono, el permiso para escribirte, pagos, portapapeles, cámara, micrófono, ubicación, descargas y biometría.
       - Comprobado con la página de demostración de Telegram (`https://webappcontent.telegram.org/demo`), sin cuenta: su biblioteca se entiende con la nuestra. Probado por el propietario con bots reales (31/12/2026). **Sin probar** en Windows y Linux (en Linux no salen los botones de abajo ni los diálogos).
       - Pruebas: `/panel` en el bot de pruebas; `--accion miniapp:menu|tecla` (con `-ya`, acepta) y `ZUMBY_MINIAPP_PROBAR=0,3` (pulsa esos botones de la página de pruebas); `zumby-web miniapp --registro` apunta lo que se dicen.
   - **Reenviar (25/12/2026):** clic derecho › «Reenviar…», a uno o varios chats de la misma cuenta en los que se pueda escribir (hasta 20), con buscador (`src/compartir.rs`, `ui/compartir.slint`; el mismo diálogo que el botón de compartir de los bots). Un álbum va entero.
     - `forward {chat_id, message_ids, to_chat_id}`, `MessageActions.can_forward` (hay chats que no lo dejan) y `Aviso::Reenviado`, con los chats a los que ha llegado y el error si falla alguno.
     - Encima del mensaje, «Reenviado de Ana» (`ChatMessage.forwarded_from`, columna `reenviado_de`, migración 15). Los guardados de antes dicen solo «Reenviado» hasta que se vuelven a pedir: `message_format` no cambia por esto.
     - Comprobado con Telegram real, solo leyendo: los nombres, los bots de los grupos y si se puede reenviar. **Sin probar:** reenviar en chats reales. Prueba: `--accion ultimo:reenviar` y `--accion ultimo:reenviar-a-2+5` (los envía).
   - **Chats dejados desde otro dispositivo (25/12/2026):** si sales de un grupo o canal (o lo archivas o borras) desde el móvil, sale también de la lista de Zumby: evento `chat_removed` con la app abierta y, al conectar, `check_chats` con los guardados que no vienen en `list_chats` (que no vengan no basta: solo llegan los 200 más recientes). Lo guardado se queda hasta el siguiente arranque, marcado como `sin_seguir`. Comprobado con Telegram real, solo leyendo.
   - **Canales (23/12/2026):** como `Canales.dc.html`, en la ventana de conversación de siempre (`canal` en `ui/conversacion.slint`; lo propio, en `ui/canales.slint` y `src/canales.rs`).
     - Cada publicación, en una tarjeta centrada, sin autor: reacciones (en varias líneas si no caben, con `FlexboxLayout`), «+» para reaccionar y, a la derecha, **las visualizaciones** y la hora. Sin columna de imágenes (el avatar va en la cabecera). «Canal · 48,2 mil seguidores · descripción». Los números grandes, recortados (`compacto`), también en las reacciones de los demás chats.
     - **Silenciar** (en el servicio, no solo en Zumby), **«Siguiendo»** (dejar de seguir, con confirmación: se quita en todos los dispositivos y se borra lo guardado; quien administra el canal no tiene el botón) y **«Compartir canal»** (copia el enlace público, si lo tiene).
     - **Protocolo:** `ChatMessage.views`, `ChatInfo.link`; métodos `view_messages` (cuentan como vistas y contesta con las visualizaciones), `set_chat_open`, `set_muted` y `leave_chat`; evento `message_views`. En la base, columna `vistas` (migración 11). Las publicaciones que se ven se mandan juntas cada 400 ms y una sola vez por ventana.
     - **`set_chat_open` (todos los chats):** TDLib solo manda todas las novedades de canales y supergrupos (ediciones, borrados, reacciones, visualizaciones) de los chats abiertos (`openChat`), y hasta ahora no se le decía. El núcleo lo repite al reconectar.
     - `message_format` no cambia: las visualizaciones de lo ya guardado llegan al verlo.
     - Pruebas: `--abrir 7 --accion canal:silenciar|compartir|dejar|dejar-ya` («compartir» cambia el portapapeles de verdad). **Sin probar con canales reales** (silenciar, dejar de seguir).
     - **Comentarios (24/12/2026):** «12 comentarios» o «Comentar» en el pie de la publicación (`ChatMessage.comments`, columna `comentarios`, migración 14; cambia con `message_views`). Se abren en su propia conversación (o pestaña), con la publicación arriba, y se escribe, se responde y se reacciona como en cualquier otra; sin zumbidos ni avisos.
       - **Son un chat aparte** (`ChatSummary.comments`, columna `son_comentarios`): `open_comments {chat_id, message_id}` contesta con él. No sale en la lista y se olvida al volver a arrancar, como los que se ven sin seguirlos.
       - **Telegram:** son un hilo del grupo del canal; el id del chat es «grupo#hilo» (`Hilo`) y se traduce en un solo sitio, al entrar la petición (`atender`) y al salir los eventos (`evento_de_chat`). Se quita la cita a la publicación, que llevan todos. Se puede comentar sin entrar en el grupo salvo que lo pida (`join_to_send_messages`).
       - Comprobado con canales reales, solo leyendo: recuento, orden y citas correctos. **Sin probar:** escribir uno en un canal real y los de un álbum. Prueba: `--abrir 7 --accion ultimo:comentarios`.
   - **Descubrir canales, grupos, bots y personas (23/12/2026; al principio solo canales, y faltaba lo que sí sale en el móvil):** botón debajo de la pestaña Canales, en Contactos mientras se busca y debajo de los chats en el modo lite → `ui/descubrir.slint` y `src/descubrir.rs`. Sin escribir, los **canales recomendados** por el servicio; filtros por tipo (Todo, Canales, Grupos, Bots, Personas); escribiendo, busca por nombre, `@nombre` o enlace `t.me` (Telegram pide 4 letras como mínimo). «✓ Verificado» y «Posible estafa», si lo dice el servicio. Los que ya están en la lista salen los primeros (como mucho 5).
     - **Lo que se escribe ahí se manda al servicio; el buscador de la lista, no** (solo filtra lo que ya sigues).
     - **Pulsar uno lo abre sin seguirlo**, con «Seguir», «Unirse» o, en un bot, «Iniciar» (`/start`) en la cabecera. Un bot o una persona pasan a la lista al escribirles. `ChatSummary.not_joined` (columna `sin_seguir`, migración 13): no sale en la lista ni cuenta como no leído, y se olvida al volver a arrancar (`olvidar_sin_seguir`).
     - Protocolo: `search_public {query}` → `FoundChat` (`chat`, `username`, `monthly_users`, `verified`, `suspicious`) y `join_chat`. Telegram: `getRecommendedChats`, `searchPublicChat` (el nombre exacto, primero) y `searchPublicChats`, que **no** devuelve los que ya tienes: esos los da `searchChatsOnServer` (misma petición, ya en caché). Con palabras se pregunta además por «… bot», porque Telegram da muy pocos bots con una palabra suelta. El módulo apunta en el registro cuántos de cada tipo, sin lo que se busca. Aun así, hay bots que en el móvil salen con una palabra y aquí solo por su nombre exacto; ni patrocinados, ni recientes, ni parecidos los traen (23/12/2026).
     - `zumby-mod-fake`: 5 canales, un grupo, un bot y una persona de prueba. Pruebas: `--descubrir TEXTO`, `--accion descubrir:ver|seguir|ver-y-seguir` y `--pestana 2`. **Sin probar con Telegram real.**
     - **Invitaciones a canales y grupos privados (24/12/2026):** pulsar un enlace `t.me/+…`, `t.me/joinchat/…` o `tg://join?invite=…` en un mensaje, o pegarlo en «Descubrir», enseña de qué chat es (nombre, participantes y descripción) y **no entra hasta pulsar «Unirse»** o «Pedir entrar» (si lo tiene que aceptar un administrador). Al entrar se abre la conversación. Las de pago no se admiten. `t.me/+34600…` es un teléfono, no una invitación (`enlaces::invitacion`). Protocolo: `search_public` con el enlace → `FoundChat` con `invite`, `needs_approval` y `description`; `join_invite {link}`; `null` si falta que te acepten. En el núcleo, `unirse_con_enlace` → `Aviso::Unido`. Pruebas: `t.me/+zumbyPrueba` y `t.me/+zumbyPermiso`.
     - **Salir de un grupo (24/12/2026):** «Salir» en la cabecera, con confirmación (avisa si es privado o si lo creaste tú, `ChatInfo.is_owner`; en Telegram, un supergrupo pasa a otra persona si quien lo creó no vuelve en 7 días). Se quita en todos los dispositivos y se borra lo guardado. Telegram: `leaveChat` y, en los grupos básicos, además `deleteChatHistory` solo para ti: si no, se quedan en la lista. Prueba: `--abrir 8 --accion canal:dejar`. **Sin probar en grupos reales.**
     - **Buscar en las publicaciones de los canales públicos (24/12/2026):** ficha «Publicaciones» de «Descubrir». `search_posts {query, offset}` → `FoundPosts`; con la consulta vacía, solo dice cuántas búsquedas quedan.
       - **Una `#etiqueta` se busca al escribir y no tiene límite. Por palabras, Telegram da 10 búsquedas gratis al día (cuenta real, 24/12/2026) y cobra las demás a 10 estrellas:** se buscan solo con Intro o «Buscar», se ve cuántas quedan y **Zumby nunca paga** (`star_count` siempre 0; sin gratis no se pregunta). «Ver más» no gasta.
       - Pulsar una abre el canal sin seguirlo y va a la publicación (`ir_a_mensaje`, como al pulsar una cita). `Aviso::AlDia` llega ahora siempre (`nuevos: None`, no se ha preguntado), porque hay que esperar a lo nuevo antes de buscar hacia atrás.
       - Comprobado con Telegram real por etiqueta (orden, páginas y llegar a la publicación). **Sin probar** por palabras, para no gastar las del usuario. Pruebas: `--descubrir TEXTO --accion descubrir:publicaciones|ver-publicacion`.
   - **Álbumes (23/12/2026):** varias fotos o vídeos enviados juntos salen en **un mosaico**, en todos los chats (`src/albumes.rs`; filas de 1 a 3 que llenan el ancho).
     - El servicio los manda como mensajes sueltos con el mismo `ChatMessage.album` (Telegram, `media_album_id`; columna `album`, migración 12; `message_format` 7). El mosaico va en la fila de la primera foto y las demás filas miden 0 (`oculto`): `Conversacion::juntar_album` lo rehace cada vez que entra, cambia o se quita una. Cada foto se abre, se descarga y se suelta de memoria por separado.
     - Eliminar borra el álbum entero (lo dice el diálogo). Responder y reaccionar van a la primera foto.
     - **Orden a igual fecha:** todas las fotos de un álbum llevan el mismo segundo y, al bajar páginas antiguas, el orden de llegada va al revés. Ahora desempata el número del mensaje (`CLAVE_ORDEN` en `almacen.rs`, con el índice `mensajes_en_orden`, que tiene que llevar la misma expresión).
     - `zumby-mod-fake --medios`: un álbum de 5 (con un vídeo) en el canal y otro de 3 en la sala.
   - **Estados (24/12/2026):** como `Estados.dc.html`: las historias de Telegram y, cuando esté el módulo, los estados de WhatsApp. `ui/estados.slint` y `src/historias.rs` (en el código se llaman «historias»: `Aviso::Estado` ya es el de la cuenta).
     - **Lista** en la pestaña Estados (con buscador, filtro por cuenta y contador de personas con algo nuevo) y en la ventana: «Mi estado» (solo si tienes alguno), Recientes, Vistos y Ocultos (los archivados en Telegram, plegados y sin contar). Un anillo con un trozo por estado, verde si no se ha visto. En el modo lite, un botón con un punto verde.
     - **Visor:** barras de progreso, pausa (espacio), anterior y siguiente (flechas), sonido y cerrar. Fotos y textos, 6 s; los vídeos, dentro de la ventana con `video::Integrado` (en Linux, aparte) y pasan al terminar. Al acabar los de alguien sigue con el siguiente de la misma sección. Escribir una respuesta o minimizar la ventana lo para. El siguiente se pide por adelantado.
     - **Se marca como visto solo al enseñarlo** (quien lo publicó puede saberlo, y la lista lo dice); pedirlo o descargarlo no cuenta. Se puede responder (va al chat con esa persona) y reaccionar (4 reacciones y la tuya). En los tuyos, las visualizaciones.
     - **Protocolo:** capacidad `statuses`; `list_stories` → `ChatStories`, evento `stories`, `get_story` → `Story` (texto con fondo —para WhatsApp—, foto, vídeo o «no soportado»), `set_story_open`, `react_story`, `reply_story`. En el núcleo, solo en memoria: se piden en cada `logged_in` y se olvidan al desconectarse.
     - **Telegram:** `loadActiveStories` (principal y archivo), `updateChatActiveStories`, `getStory` (no marca), `openStory`/`closeStory`. Del vídeo, la versión H.264 (`alternative_video`) si la hay. Los directos no salen. Las listas solo traen a tus contactos y a los canales que sigues: con la cuenta real (24/12/2026), ninguno, y una historia de alguien que no es contacto (`User.active_story_state`), que no sale.
     - Mandar `v.muted = false` a un vídeo que ya suena lo para 1 s: solo se repite el silencio.
     - Pruebas: `--estados CHAT` con `--accion estados:siguiente,pausar,reaccionar,responder` y `--espera`. Las capturas no incluyen el vídeo (vista nativa). **Sin abrir ninguno real de Telegram** (el autor lo vería).
     - **Publicar los tuyos (25/12/2026):** «Publicar un estado…» encima de la lista → panel en la misma ventana (`ui/publicar.slint`, `src/publicar.rs`) con la vista previa, el pie, la cuenta (si hay varias) y quién lo ve: contactos (por defecto), amigos íntimos o todo el mundo. 24 horas.
       - Las fotos se componen a 1080 × 1920 (entera sobre un fondo borroso de ella misma) y los vídeos a 720 × 1280 en H.265 con ffmpeg, como mucho el primer minuto. En macOS codifica el sistema (VideoToolbox, 2,5 Mbit/s): libx264 y libx265 son GPL y no van en el ffmpeg incluido.
       - `can_post_story` → `StoryPermission` (si se puede, por qué no y el máximo de letras), `post_story`. Si falla con la ventana cerrada, se vuelve a abrir para reintentarlo.
     - **En los tuyos:** «14 visualizaciones» abre la lista de quién lo ha visto, con su reacción (`story_viewers`, por páginas), y «Eliminar…», con confirmación (`delete_story`).
     - **Ocultar a alguien:** en el visor; se cambia en el servicio, también en el móvil (`hide_stories`).
     - **«Ver estado» en la conversación** de quien tenga alguno, también si no es contacto (`ChatStories.unlisted`: no sale en la lista; en Telegram se piden con `getChatActiveStories` al abrir el chat).
     - Pruebas: `--estados "" --accion estados:publicar=RUTA,publicar-ya`, y con `--estados yo`, `quien`, `mas` y `eliminar`. Comprobado con Telegram real, solo leyendo: el permiso para publicar y la lista de quién lo ha visto. **Sin probar:** publicar, eliminar y ocultar (a la cuenta del propietario, Telegram le pide Premium para publicar).
     - **El panel (31/12/2026):** «Plataforma» (una fila por cuenta, con su etiqueta) y «Tipo» («Foto o vídeo» o «Texto») van separados. Pulsar el hueco de la vista previa abre el selector de ficheros. Con la ventana baja, las opciones se desplazan. Prueba: `--accion estados:nuevo`.
     - **De solo texto (25/12/2026):** Telegram no los tiene, así que se dibujan sobre un color (8 fondos) y van como una foto (`src/estado_texto.rs`, con `resvg` y las fuentes de los paquetes de emojis). Hasta 500 letras; la letra se ajusta al hueco. Cada palabra y cada emoji van en su propio `<text>`: `usvg` mezcla mal varias fuentes en uno y con algunos emojis falla. Prueba: `--estados "" --accion estados:texto=TEXTO`. En Signal van como texto (fase 8).
     - **Quién los ve, persona a persona (31/12/2026), en Telegram:** «Excluir…» en «Mis contactos» y en «Todo el mundo», y «Solo algunas personas». Se recuerda por cuenta (`estados_quien` en `preferencias.json`). `PostStoryParams.people` y `ContactCard.id`; `list_contacts` da ahora también a quien no enseña el teléfono.
       - TDLib se salta sin avisar a quien no conoce, y entonces lo vería alguien excluido: el módulo los comprueba antes y, si falta alguno, no publica.
       - En Signal se elige en el móvil. **Sin probar con Telegram real** (pide Premium). Pruebas: `estados:publicar=RUTA,excluir,marcar,aceptar` (o `solo`).
8. **Módulo Signal.**
   - **Librería (decidido el 25/12/2026): presage** y, si diera problemas, **signalmeow** (Go, la del puente mautrix-signal; AGPL). **signal-cli, descartado**: obligaría a instalar Java.
   - **Prueba de concepto (25/12/2026, macOS, cuenta real):** `spikes/poc-signal`, un workspace aparte porque el `libsqlite3-sys` de presage choca con el del núcleo. Vincula con QR, sincroniza en ~0,9 s, recibe y envía a «Notas personales» (0,18 s). Recibiendo: **14 MB** y 0 % de CPU en reposo.
     - presage, desde git, fijado en `ce0802f` (22/12/2026): su última versión publicada (0.7.0) es de mayo de 2025.
     - Para compilar hace falta `protoc` en el `PATH` (la variable `PROTOC` no basta).
     - Hay que cerrar la base (`Store::close`) antes de salir; si no, el proceso se cae (SIGSEGV en el hilo de SQLite).
     - Su almacén no es `Send` (`LocalSet`), y no se debe enviar mientras se descifra (incidencia 524: se pierden mensajes).
     - Sin historial al vincular (propuesta 447; el módulo ya lo trae). «Escribiendo…» y confirmaciones de lectura, sin función propia (propuesta 540).
     - Al enviar un enlace, presage visita la web para la vista previa: tendrá que respetar el ajuste de privacidad.
     - Llega lo enviado desde el móvil, en «Notas personales» y en un grupo nuevo, que aparece solo con su título (no hay que pedirlo).
     - **No volver a ejecutar `poc-signal` con una cuenta real:** usa presage sin los parches de abajo y cambia ajustes de la cuenta.
   - **`zumby-mod-signal`, paso 1 (25/12/2026):** vincular con QR, lista de chats, enviar y recibir texto (con formato, menciones y respuestas), zumbidos, ✓/✓✓, leídos y «escribiendo…» de los demás. Vinculado con la cuenta real.
     - **Compilar:** `herramientas/compilar-signal.sh` (baja las fuentes a `.signal/`, pone los parches y compila en `target/release`; con argumentos, otra orden de cargo: `build`, `test`, `clippy --all-targets`). Es un **workspace aparte**, así que `cargo test --workspace` no lo incluye: pasar también el suyo antes de cada commit. Sin el binario, la app muestra Signal como «próximamente».
     - **Parches** (`parches/signal`; revisarlos al cambiar de versión):
       - `presage.patch` (su propuesta 503): sin él, un dispositivo vinculado manda los atributos de la cuenta en cada conexión y el servidor **quita el bloqueo de registro** y vuelve a dejar que te encuentren por tu número. Lleva también su propuesta 447 (`transfer_archive`) y tres cambios propios: publicar estados, los chats silenciados (`Settings.muted`) y `Contact.inbox_position`, que vale 1 en los contactos que enseña el móvil, 2 en los ocultos y 0 en el resto.
       - `libsignal-service.patch` (propio): cifrar y descifrar, de uno en uno en todo el proceso (incidencia 524: se perdían mensajes). Comprobado con los tests de su propuesta 488. También, enviar estados.
     - **Ids:** el mensaje, su marca de tiempo en milisegundos y dos cifras más (cuál de sus fotos es: un mensaje de Signal con varias son varios del mismo álbum en Zumby); el grupo, su identificador público. **La clave de un grupo da acceso a él y no sale del módulo.**
     - Guarda `signal.sqlite` (presage, cifrada) y `estado.bin` (AES-GCM, con la clave del núcleo): hasta dónde se ha leído cada chat y los mensajes temporales que están contando.
     - **Los mensajes temporales desaparecen también de Zumby** (`message_deleted` con `gone`): los recibidos cuentan desde que se leen; los tuyos, desde que se envían. Lo quitado «solo para mí» en el móvil, igual.
     - Al leer se avisa siempre a tus otros dispositivos y, a quien escribió, solo si tienes activadas las confirmaciones de lectura en el móvil. También manda el móvil en las vistas previas de los enlaces que envías.
     - Llamadas y lo de una sola visualización salen como «Mensaje no compatible: llamada». Las reacciones se ignoran.
     - Si se corta la conexión, reintenta a los 1, 2, 4… 60 s. Si quitas el dispositivo en el móvil, vuelve a pedir el QR.
     - **Chats silenciados (30/12/2026):** los del móvil lo están también en Zumby, y vuelven a avisar cuando se les acaba el tiempo.
       - **Silenciar desde Zumby (31/12/2026)** cambia la ficha del chat en los datos de la cuenta (el «storage service», compartido con el móvil) y avisa a tus otros dispositivos. `set_muted_until`, en los dos parches.
       - **Esos datos llevan también los contactos y los grupos:** solo se cambia ese campo, el resto se copia byte a byte (con campos que esta versión no conoce) y se comprueba antes de enviarlo. Si otro dispositivo ha escrito a la vez (409), se vuelve a leer. No escribir ahí nada de otra forma.
       - Tests sin red, en `storage_service.rs`. Ver los silenciados en el móvil, silenciar y quitar el silencio: probado por el propietario con su cuenta real (31/12/2026).
     - **Contactos:** salen todos salvo, si no hay mensajes, los ocultos y quien solo se conoce de un grupo. El número casi nunca viene: no sirve para distinguirlos.
     - **Historial al vincular (`src/historial.rs`):** el móvil solo lo ofrece si el QR lleva `capabilities=backup5`, y **solo al vincular**. Sube una copia cifrada con una clave de un solo uso; se baja, se lee con `libsignal-message-backup` (la misma etiqueta de libsignal que usa libsignal-service) y se guarda en la base de presage. Al acabar se repite `logged_in` para que el núcleo vuelva a pedir los chats. Sin reacciones todavía.
     - **Se ve por dónde va (25/12/2026):** evento `history_sync` (preparando, bajando con su %, guardando con los mensajes que lleva, listo o fallo) → `Aviso::HistorialDelMovil`, en la línea de debajo del mensaje personal o abajo en el modo lite. Prueba: `ZUMBY_FAKE_HISTORIAL_MOVIL=1` (o `fallo`).
     - Tests sin red, con una cuenta inventada (`src/tests.rs`). `ZUMBY_COPIA_PRUEBA=fichero.binproto` importa una copia sin cifrar.
   - **Paso 2, multimedia (25/12/2026):** recibir y enviar fotos, vídeos, GIF, notas de voz, audios y documentos; recibir stickers. `src/ficheros.rs`. `message_format` 1.
     - Se bajan a `modulo/ficheros/` al verse, con un nombre que no dice de quién son, y se borran con su mensaje (también los temporales). Id: `chat/marca/parte`; ni la clave ni la dirección salen del módulo.
     - **El servidor borra los ficheros a las pocas semanas:** los que ya no están se piden al móvil, que los vuelve a subir (`AttachmentBackfillRequest`; 40 s de espera y, si no contesta, 2 minutos sin pedir más). Los stickers se bajan de su paquete.
     - Al enviar: a las fotos se les quitan los metadatos (el lugar, el móvil), menos el giro; a los vídeos y documentos, no. Las notas de voz van en **MP3** (`mp3lame-encoder`, LGPL), porque los iPhone no reproducen OGG. 100 MB como mucho.
     - **Signal no manda la duración ni la onda de las notas de voz:** la app las calcula al verlas (`sonido::medir_nota`).
     - Pruebas: `ZUMBY_FOTOS_PRUEBA=carpeta` (fotos con «SECRETO» en sus metadatos) y `ZUMBY_NOTA_PRUEBA=nota.ogg`. **Sin probar:** enviar de verdad y pedir al móvil.
   - **Encuestas y contactos (25/12/2026), en Signal y en Telegram:** `MessageContent::Poll` y `Contact`, método `vote {chat_id, message_id, option, add}`; los votos llegan con `message_edited` sin fecha. `src/encuestas.rs` y `ui/encuestas.slint`: pulsar una opción la vota o quita el voto; pulsar un teléfono o un correo lo copia.
     - **Signal:** cada voto es un mensaje y vale el último de cada persona (`convertir::Votos`). Los del historial van en `estado.bin`. `message_format` 2.
     - **Telegram:** los votos de cada opción no se saben hasta votar; un cuestionario se contesta una vez. `message_format` 8.
     - Lo importado antes de esto no tiene las opciones, los datos ni los stickers: se completa volviendo a vincular (`convertir::incompleto`).
     - `zumby-mod-fake --medios`: una encuesta y un contacto en el chat con Ana (385 y 386). Prueba: `--accion 385:votar:1`. **Sin probar:** votar de verdad.
   - **Enviar encuestas y contactos (25/12/2026):** «Adjuntar» abre un menú: «Fotos y ficheros…», «Contacto…» y «Encuesta…» (`src/formularios.rs`, `ui/formularios.slint`). Con clic derecho en una tuya, «Cerrar la encuesta».
     - Protocolo: `send_poll`, `close_poll`, `send_contact`, `list_contacts` y `ChatInfo.polls` (`PollLimits`: si se puede, cuántas opciones, letras y si es anónima; sin ello, «Encuesta…» no sale). En el núcleo, `Aviso::TarjetaEnviada` y `Aviso::Agenda`. Si falla, el formulario se queda como estaba.
     - **Telegram:** no admite encuestas entre dos personas, solo en grupos y canales (con permiso; en los canales, siempre anónimas), con bots y en «Mensajes guardados». El correo, la empresa y los demás teléfonos de un contacto van en su vCard, que ahora también se lee.
     - **Signal:** solo en los grupos, como en sus apps; nunca son anónimas. Casi ningún contacto trae el teléfono, así que casi siempre hay que escribirlo.
     - Pruebas: `--accion formulario:encuesta|contacto` (con `-ya`, lo envía). **Sin probar con cuentas reales.**
   - **Avisar de que escribes (25/12/2026), en Telegram:** `set_typing`, repetido cada 4 s; se quita a los 5 s sin teclear, al enviar o al cerrar. Ajustes › Privacidad y datos › «Avisar de que estás escribiendo» (sí por defecto; `avisar_escribiendo`).
   - **Reaccionar, editar, borrar, reenviar y avisar de que escribes en Signal (25/12/2026):** `src/acciones.rs`. `message_format` 3.
     - En Signal todo son mensajes que apuntan a otro por su autor y su marca de tiempo; si está editado, a la de su última versión. Al recibirlos pueden apuntar a cualquiera de ellas (`Ediciones`).
     - Una reacción por persona. Editar y borrar para todos, durante 24 horas y como mucho 10 ediciones (en «Notas personales», sin plazo y solo borrar para ti). «Solo para mí» lo quita también del móvil. De los demás, un borrado solo vale si es de su autor o de quien administra el grupo.
     - **Al reenviar, el fichero se baja y se vuelve a subir.** Signal no marca lo reenviado. Las encuestas no se reenvían.
     - «Está escribiendo…» manda también el ajuste del móvil; en grupos de más de 30 no se avisa (va a cada uno por separado).
     - **Parche de presage:** los borrados los aplica el módulo (presage no miraba quién borraba ni las ediciones), las ediciones en grupos llevan su grupo y «escribiendo…» no se guarda para quien esté desconectado.
     - Las reacciones de antes de esta versión solo están en la copia del móvil: vuelven al vincular otra vez, junto con las encuestas, los contactos y los stickers antiguos.
     - Tests sin red. **Sin probar con la cuenta real** (se puede en «Notas personales» y «Grupo de pruebas»).
   - **Estados de Signal (25/12/2026):** `src/historias.rs`. Se ven los de tus contactos, los de los grupos (juntos, en el del grupo) y los tuyos; se reacciona y se contesta a los de contactos que lo permiten, y va al chat con esa persona, como en sus apps (una reacción no se puede quitar). Lo que contestan a los tuyos sale en su chat.
     - Se marcan como vistos solo al enseñarlos; quien lo publicó lo sabe si tienes activadas las confirmaciones de los estados en el móvil. Los ficheros van a `modulo/estados/` y se borran con ellos, a las 24 horas.
     - Si en el móvil están desactivados, no llegan.
     - Ocultar los de alguien, desde el móvil.
     - **Publicar los tuyos (30/12/2026):** foto, vídeo (H.264, 30 s como mucho: `StoryPermission.h264` y `video_max`) o solo texto, que va como texto de verdad (`PostStoryParams.text`) y no como un dibujo.
       - Van a «Mi historia» con **la privacidad que tiene en el móvil** (`historias::publico`): se lee de la cuenta cada vez, al abrir el panel y al publicar. Nunca a bloqueados, ocultos ni a quien solo se conoce de un grupo; si no se puede leer, o no se ha elegido aún en el móvil, no se publica. El panel enseña a cuántos llega (`StoryPermission.audience`) en lugar de las opciones de Telegram.
       - En `estado.bin`, a quién ha llegado cada uno y quién lo ha visto, 24 horas. **Eliminar** lo quita para todos y en el móvil; los de un grupo, solo desde el móvil. Lo que se publica o se elimina en el móvil también se ve en Zumby.
       - Quién lo ha visto, si tienes activadas las confirmaciones de los estados. Hay que publicarlo o recibirlo con esta versión.
       - En los parches: `Manager::story_records`, `send_story` y `delete_own_story` (presage) y el envío `SendStory` del servidor (libsignal-service), que no pide clave de acceso. Sin la marca de estado, Signal Desktop los descarta.
       - Pruebas: `ZUMBY_FAKE_ESTADOS_COMO_SIGNAL=1` (el panel como con Signal) y `--accion estados:cuenta=N`. Probado por el propietario con su cuenta real (30/12/2026).
   - **Con esto, el paso 2 está hecho.** Falta probar con la cuenta real lo que envía.
9. **Futuro:** módulos en Go basados en mautrix (Instagram, X; Discord con su riesgo de baneo). Ver la nota de §4. Juegos web en `zumby-web`.

**Siguiente tarea (17/12/2026):** las fases 1 y 2 están hechas y probadas con una cuenta real de Telegram, y la multimedia se ha adelantado (ver la fase 2: recibir, y desde el 17/12/2026 también enviar y grabar notas de voz, pendiente de probar con Telegram y el micrófono real). La fase 3 (interfaz estilo MSN) está hecha y probada. La fase 4 (WhatsApp), más adelante. Lo siguiente lo decide el propietario: la fase 5 (contenido), lo pendiente de la multimedia o la presencia. La UI se sigue desarrollando contra `zumby-mod-fake`.

### Sistemas soportados (decidido)

| Sistema | Mínimo |
|---|---|
| Windows | 10 o posterior |
| macOS | 13 (Ventura) o posterior |
| Linux | Ubuntu 22.04 / Fedora 39 o posteriores, con X11 o Wayland |

## 14. Pendiente de verificar

**Comprobado el 14, 15 y 17/12/2026:**
- ✅ Lottie (stickers TGS): `thorvg-sys` 0.4 (ThorVG 1.1.2, MIT) compila ThorVG desde su código y pinta los TGS por software (§13, fase 2). No hace falta `rlottie`.
- ✅ TDLib entrega los emojis sueltos con animación como `messageAnimatedEmoji` (ver §8).
- ✅ `whatsapp-rust` soporta canales (newsletters) y estados desde la 0.6.0 (ver §11).
- ✅ Repositorio oficial de `whatsapp-rust`: `oxidezap/whatsapp-rust`, licencia MIT, última versión 0.8.0 (ver §4).

- ✅ Slint 1.19 maqueta texto con entidades y selección (`StyledText`). No admite imágenes en línea, pero los emojis del paquete funcionan como fuente en mapa de bits (fase 0).
- ✅ `spellbook` + diccionario es_ES funcionan. El cuadro de texto de Slint no puede subrayar: las sugerencias van como fichas debajo.
- ✅ `symphonia` no decodifica Opus; `opus-decoder` (Rust puro) sí.
- ✅ El reproductor de YouTube funciona en `zumby-web` (macOS) abriéndolo directamente con Referer propio; en un iframe da el error 153.

**Sigue pendiente:**
- ✅ Los emojis con U+FE0F (✈️, ☺️) salen en color dentro de un texto, con el parche de parley (§13, fase 6). Los del plano astral sin U+FE0F (🕹, 🖥) salían en blanco: la app les añade U+FE0F al mostrarlos y salen en color (`apps/zumby-app/src/texto.rs`, 15/12/2026). Ahí mismo, las «letras matemáticas» decorativas (𝙍𝙀𝙏) se muestran como letras normales (NFKC), porque ninguna fuente de la app las tiene.
- Por qué Skia en macOS no dibuja las fuentes de emojis registradas por la app (§2), y si en Windows y Linux sí.
- Si `wry` funciona bien en una ventana propia de `tao` en Wayland, y si WebKitGTK reproduce MP4 H.264 con los plugins habituales de GStreamer (fase 0).
- YouTube y vídeo local en `zumby-web` en Windows (WebView2) y Linux (WebKitGTK). En macOS funcionan (§7).
- El estado actual de las APIs de `whatsapp-rust` (versión 0.x, cambia a menudo), `presage` y `tdlib-rs`.

## 15. Diferencias entre plataformas que afectan al diseño

| Tema | Windows | macOS | Linux |
|---|---|---|---|
| Mover la ventana (temblor, aviso en la esquina) | Sí | Sí | Sí en X11; **no en Wayland** |
| Petición de atención | Parpadeo en la barra de tareas | Rebote en el Dock | Depende del escritorio; en Wayland puede no hacer nada |
| Ventana transparente (nativa, `winit`) | Sí | Sí, sin APIs privadas | Depende del compositor |
| Webview de `zumby-web` | WebView2 (Chromium) | WKWebView | WebKitGTK (necesita GTK; códecs según GStreamer) |
| Grabación de audio | Rust (`cpal`) | Rust (`cpal`), con permiso de micrófono | Rust (`cpal`) |

- **Aviso emergente de la esquina (`Aviso.dc.html`):** es una ventana propia siempre encima y sin marco. No debe robar el foco. En Wayland no se puede colocar en la esquina; allí se usa la notificación del sistema.

## 16. Distribución y decisiones pendientes

### Distribución (decidido: sin certificados de pago ni tiendas, de momento)

No se paga a Apple (Developer Program, 99 $/año) ni certificados de firma de Windows. **No impide distribuir**; solo añade un paso la primera vez que el usuario abre la app.

| Sistema | Formato | Qué pasa sin certificado |
|---|---|---|
| macOS | `.dmg` (y `.app` dentro) | Firma con un certificado propio, gratis (Apple Silicon exige alguna). Gatekeeper bloquea la primera apertura: el usuario va a Ajustes del Sistema › Privacidad y seguridad › "Abrir igualmente". Documentarlo con capturas en la web de descarga. |
| Windows | `.msi` o `.exe` (instalador NSIS) | SmartScreen muestra "Windows protegió su PC": "Más información" › "Ejecutar de todas formas". El aviso se reduce a medida que el fichero gana descargas. |
| Linux | AppImage, `.deb`, `.rpm`; Flatpak en Flathub más adelante | No hay firma obligatoria. Flathub es gratis. |

- **macOS, hecho (31/12/2026): `herramientas/empaquetar-macos.sh`** deja `dist/Zumby.app` y `dist/Zumby-<versión>-arm64.dmg`. Script propio y no `cargo-packager`: hay que meter TDLib, los módulos y ffmpeg, y firmarlos de dentro afuera.
  - Compila en `target/dist` con `ZUMBY_DISTRIBUIDA=1` (`sistema::DISTRIBUIDA`): los datos van a `~/Library/Application Support/dev.klausus.zumby`, la clave al llavero, los recursos salen de `Contents/Resources` y el registro va a `~/Library/Logs/Zumby/zumby.log` (el del último arranque, y `zumby-anterior.log`). **En el registro, nunca nombres de chats, textos de mensajes ni enlaces**: es lo que se pide a quien tiene un fallo. Nunca usa `datos-dev`, aunque exista.
  - Todo desde macOS 13, solo arm64. TDLib y OpenSSL se compilan aparte para eso, en `.tdlib/1.8.61-macos13` (los de Homebrew solo valen para el macOS de quien compila) y sin rutas de ese equipo dentro. El script comprueba la versión mínima y que nada dependa de fuera.
  - Las credenciales de Telegram entran al compilar, desde `dev.env`. `zumby-mod-fake` no va.
  - **Comprobado:** arranca con la bienvenida y sin tocar `datos-dev`; los módulos arrancan con el entorno vacío; stickers, emojis y corrector, con lo de dentro. Probado por el propietario en su Mac con sus cuentas reales (31/12/2026): Telegram con la TDLib recompilada, notificaciones del sistema, notas de voz y abrirse al iniciar sesión. **Sin probar:** otro Mac (o macOS 13).
  - Al probar las notificaciones, no cerrar la app con la pregunta de macOS sin contestar: queda como denegado.
  - Icono: `assets/icono/zumby.svg` → `herramientas/generar-icono.sh`. Licencias: `herramientas/juntar-licencias.py` y `assets/licencias`; se ven en Ajustes › Acerca de, con la atribución a Slint que pide su licencia.
  - Ajustes › General › «Abrir Zumby al iniciar sesión» (`SMAppService`). Sí por defecto (31/12/2026): se pone sola una vez, con la primera cuenta y fuera del `.dmg`; si se quita, no vuelve (`al_iniciar_puesto`).
  - La versión está en el `Cargo.toml` del workspace y en el del módulo de Signal.
  - **Antes de dársela a otras personas:** publicar el código (lo piden la AGPL y la LGPL de ffmpeg y LAME).
- **Web (`zumby.klausus.dev`), en `web/` (31/12/2026):** HTML, CSS y JavaScript a mano, sin framework ni compilación, en Cloudflare Pages (proyecto `zumby`, también en `zumby.pages.dev`; carpeta de salida `web`, sin orden de compilación). Solo se publica al subir a `main` cambios dentro de `web/` (*Build watch paths*: `web/*`); las demás ramas, nunca. Para que se publique sola, la app «Cloudflare Workers and Pages» de GitHub tiene que tener acceso a este repositorio. El botón y las capturas cambian según el sistema de quien entra; Windows y Linux, «próximamente».
  - **No carga nada de fuera** (la fuente, Figtree, OFL-1.1, va en `web/fuentes`) y `web/_headers` lo impide: nada de estilos ni scripts en línea.
  - **No se toca al publicar una versión:** los dos enlaces van a `releases/latest/download/Zumby-arm64.dmg`, que es siempre la última, y el número de versión no sale.
  - Todo lo que haya en `web/` queda público: no dejar ahí notas ni borradores.
  - **Capturas:** `herramientas/capturas-web/capturar.sh DESTINO` (~40 s): la app de verdad, con gente inventada (`modulo.py`, un módulo en Python) y dibujos propios (`dibujos.py`). Salen los tres diseños y los estados, con los botones de Zumby y con los de macOS (`--botones mac`). Usa `--capturas CARPETA`, que guarda todas las ventanas abiertas. Después, `a-la-web.sh DESTINO` las pasa a `web/capturas` y rehace la imagen para compartir (`web/compartir.png`).
- **Actualizaciones (1/1/2027), en macOS:** `crates/zumby-actualizar` (buscar, comprobar y descargar), `src/actualizar.rs` (cuándo y qué se ve) y `src/sustituir.rs` (el cambio). Propio: Sparkle es solo para Mac y `cargo-packager` no resuelve lo del llavero. La 0.1.0 no lo lleva: de ella se pasa a mano.
  - **Tres condiciones obligatorias, también al buscar a mano (decidido por el propietario):** versión **más nueva**, **firma válida** (minisign, Ed25519) y que el `.dmg` venga del **repositorio oficial**. La dirección la construye la app (`releases/download/vX.Y.Z/Zumby-X.Y.Z-arm64.dmg`), nunca se lee del fichero firmado, y las redirecciones se siguen una a una: solo ese repositorio y los almacenes de GitHub. No añadir formas de saltárselas.
  - Se busca a los 20 s de arrancar y una vez al día (`buscar_actualizaciones`, sí por defecto) o con Ajustes › General › «Buscar ahora». Se descarga sola; **se instala solo al pulsar «Reiniciar y actualizar»** (Ajustes o la tira verde de la lista). No se manda nada de quien la usa; GitHub ve la IP.
  - **El cambio:** lo hace la versión que se va, en otro proceso sin ventanas (`--sustituir`), ya cerrada la app. Intercambia las dos `.app` de golpe (`renamex_np`), le pasa la clave a la nueva y espera a que diga que ha arrancado. Si se cae antes, **vuelve a la anterior** y no la ofrece más sola. Una versión anterior no abre las bases que ya ha cambiado una nueva, así que antes se copian (en APFS, al instante); las de los módulos no se copian ni se tocan, porque la sesión de Signal no se puede hacer retroceder.
  - **El llavero:** sin certificado de Apple, cada versión es para macOS otra app y no puede leer la entrada de la anterior (comprobado; un certificado propio no lo arregla). Por eso cada versión tiene la suya, `clave-datos-<versión>-<azar>`, y `llavero.json` dice cuál es la de ahora. Si se actualiza a mano, macOS pregunta una vez.
  - **Firma de la app:** certificado propio (`herramientas/crear-certificado.sh`, en `~/.config/zumby/firma-mac.p12`), para que no vuelva a pedir el micrófono en cada versión. **Sin comprobar** con el micrófono real.
  - **La clave de las actualizaciones:** `herramientas/crear-clave.sh`, una vez. La privada, en `~/.config/zumby/actualizaciones.key`, con contraseña y **con copia en otro sitio**: si se pierde, las instaladas no se actualizan solas nunca más. La pública, en `crates/zumby-actualizar/clave.pub`.
  - **Publicar:** versión nueva en los dos `Cargo.toml`, `docs/novedades/X.Y.Z.json` (`{"es": […], "en": […]}`), commit y push, `empaquetar-macos.sh` y `herramientas/publicar.sh`, que pide la contraseña y una confirmación. Sube el `.dmg` de la versión, otro igual con nombre fijo (`releases/latest/download/Zumby-arm64.dmg`, siempre el último; no en una carpeta del repositorio, que guardaría los 37 MB de cada uno) y `actualizacion.json` con su firma.
  - **Prueba:** `herramientas/probar-actualizacion.sh` (~3 min; `--sin-compilar`, ~1): una actualización entera y la vuelta atrás desde una versión rota, con otro identificador, otros datos y un servidor de este equipo. Hay que pasarla al tocar algo de esto. Usa la feature `actualizar-pruebas`, que no va en lo que se distribuye. La interfaz: `--accion actualizar:lista|descargando|error|al-dia`.
  - **Probado de verdad (2/1/2027):** el propietario pasó de la 0.2.0 a la 0.2.1 desde GitHub, con sus cuentas; la clave pasó a la nueva y la entrada anterior se borró.
  - **Pendiente:** Windows y Linux (el formato ya lo prevé: un fichero por sistema).
- Se distribuyen juntos `zumby-app`, `zumby-web` y los binarios de los módulos.
- **Alternativas gratis para más adelante:**
  - **SignPath Foundation** firma gratis el código de proyectos open source en Windows (cuando el repositorio sea público).
  - **Microsoft Store**: la cuenta de desarrollador individual es gratis desde 2025 y la tienda firma el paquete (sin aviso de SmartScreen). Comprobar las condiciones cuando toque.
  - Homebrew ya no acepta apps sin notarizar, así que en macOS no es una opción sin pagar a Apple.
- WebView2 viene con Windows 10/11; el instalador comprueba que esté.
- Linux: `zumby-web` depende de WebKitGTK; si no está instalado, la app funciona igual y el vídeo y las webs se abren en el navegador del sistema.
- Pendiente: icono en la bandeja de Windows y Linux, arranque automático en Windows y Linux, y registro del esquema `zumby://`.

### Decisiones pendientes (las toma el propietario del proyecto)

- **Telegram y la base de mensajes de TDLib:** duplicar en el core o pedir a TDLib bajo demanda (§3).

## 17. Repositorio y convenciones

- **Repositorio:** git, rama `main`, en GitHub, **público** desde el 31/12/2026 (`Klausus/zumby`): nada de nombres reales de chats ni de personas, tampoco en los tests. Sin organización (§0).
- **Identidad de git del repositorio:** `Klausus` con el correo *noreply* de GitHub, para no publicar un correo personal cuando el repositorio sea público.
- **Estructura:** `crates/` (librerías), `apps/` (`zumby-app`, `zumby-web`), `web/` (la página, §16; no confundir con `zumby-web`), `modules/` (un binario por servicio), `assets/` (sonidos e imágenes propios), `docs/mockup/`, `parches/` (softbuffer y parley, copias parcheadas con `[patch.crates-io]`; Signal, dos ficheros `.patch`; ver §13).
- **Idioma del código:** comentarios y documentación en español. Identificadores en español en el core y la app (`es_zumbido`, `Modulo::saludar`), **salvo el protocolo**, cuyos nombres viajan por el cable y están en inglés (`hello`, `send_text`, `ChatSummary`).
- **Antes de cada commit:** `cargo fmt --all`, `cargo clippy --workspace --all-targets` sin avisos y `cargo test --workspace`.
- **Secretos:** nunca en el repositorio (`api_id`/`api_hash` de Telegram, sesiones, bases de datos). El `.gitignore` ya excluye `.env*`, `*.session`, `*.sqlite`, `*.db` y `datos-dev/`.
- **Credenciales de desarrollo:** en **`~/.config/zumby/dev.env`**, fuera del repositorio (carpeta con permisos `700` y fichero con `600`, solo legible por el usuario). Variables:
  - `ZUMBY_TG_API_ID`
  - `ZUMBY_TG_API_HASH`

  Los módulos las leen de las variables de entorno; para desarrollo se cargan desde ese fichero. Claude no debe mostrar sus valores en la conversación ni copiarlos a ningún fichero del repositorio.
  - Para las versiones publicadas, el `api_id` y el `api_hash` irán dentro del binario (es lo normal en los clientes de Telegram open source; Telegram pide que cada fork use los suyos). Se meterán al compilar, desde variables de entorno, nunca escritos en el código.
- **Herramientas instaladas a nivel de sistema** en el Mac de desarrollo (sirven para otros proyectos): Rust con `rustup` (`clippy`, `rustfmt`, `rust-analyzer`), `cmake`, `pkg-config` y `openssl@3` con Homebrew, `ffmpeg`, `gh`.
- **presage** (para compilar `zumby-mod-signal`): `herramientas/compilar-signal.sh`, que también consigue `protoc` si falta.
- **TDLib** (para compilar `zumby-mod-telegram`): `herramientas/compilar-tdlib.sh` la deja en `.tdlib/1.8.61`. Sin ella, `cargo build --workspace` falla en ese crate. En el Mac de desarrollo las fuentes están en `~/.local/src/td` y la instalación en `~/.local/tdlib/1.8.61` (`.tdlib/1.8.61` es un enlace a ella).
- **Emojis y diccionarios:** `herramientas/bajar-recursos.sh` los deja en `datos-dev/descargas`. Sin ellos, emojis del sistema y sin corrector.
- **ffmpeg** (stickers WebM y vídeos de los estados): `herramientas/compilar-ffmpeg.sh`. Sin compilarlo se usa el del sistema, pero en macOS tiene que llevar VideoToolbox (el de Homebrew lo lleva).

---

## Anexo A. Plan B: Tauri 2 + Svelte 5

Solo aplica si la fase 0 descarta la interfaz nativa. Lo que cambia respecto al plan nativo:

- **Interfaz:** frontend Svelte 5 en el webview. `zumby-core` sigue siendo la misma librería; `zumby-app` pasa a ser una app Tauri. `zumby-web` deja de hacer falta (el vídeo y las webs van en el propio webview).
- **Coste:** cada ventana de conversación del modo clásico es un proceso de webview (30–60 MB). El modo lite sería la opción recomendada para quien quiera gastar poco, y se puede usar una ventana oculta precargada para abrir conversaciones al instante.
- **Eventos:** `emit_to` para mandar cada evento **solo a la ventana** que tiene ese chat abierto.
- **Multimedia:** protocolo propio (`register_asynchronous_uri_scheme_protocol` o el asset protocol). **Nunca base64 por IPC.**
  - La URL cambia según la plataforma: `media://localhost/...` en macOS y Linux, `http://media.localhost/...` en Windows. Usar un helper (como `convertFileSrc`).
  - El manejador tiene que soportar peticiones con **Range (206)**; si no, `<video>` y `<audio>` fallan en WebKit.
- **Seguridad:** el texto de los mensajes nunca se inserta como HTML; CSP estricta (`self`, el protocolo `media` y `youtube-nocookie.com`); permisos de Tauri (capabilities) mínimos por ventana; enlaces al navegador del sistema.
- **Ventanas sin marco:** `decorations: false`, `transparent: true`. **En macOS, la transparencia del webview exige `macos-private-api`, que impide publicar en la App Store.**
- **Temblor:** `set_position`; en Wayland, temblor del contenido con CSS (`transform`).
- **Emojis:** `Intl.Segmenter` + `\p{RGI_Emoji}` (necesita la bandera `v` de las expresiones regulares: Safari 17+ y WebKitGTK reciente); imágenes servidas por `media://emoji/<paquete>/<código>.png`; los SVG limpios de scripts y siempre en `<img>`.
- **Stickers TGS:** dotLottie con WASM (ThorVG) mejor que lottie-web, que es pesado.
- **Traducciones:** `fluent-rs` en Rust y `@fluent/bundle` en el frontend.
- **Diferencias de webview:** WebM VP9 con transparencia y OGG Opus por comprobar en WebKit (macOS y Linux); si fallan, convertir en el backend.
- **Distribución:** módulos como `externalBin` de Tauri; actualizaciones con `tauri-plugin-updater`.
