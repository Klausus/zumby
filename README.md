<div align="center">

<img src="assets/icono/zumby.svg" width="128" alt="">

# Zumby

**Chat con zumbidos.** Telegram y Signal en una sola app de escritorio, con su lista de contactos, una ventana por conversación y el zumbido que la hace temblar.

[**Descargar para Mac**](https://github.com/Klausus/zumby/releases/latest) · [Web](https://zumby.klausus.dev) · [Avisar de un fallo](https://github.com/Klausus/zumby/issues)

<img src="web/capturas/mac-iconos.webp" width="33%" alt="Lista de contactos de Zumby, con favoritos, grupos y contactos de Telegram y Signal"> <img src="web/capturas/mac-lucia.webp" width="58%" alt="Una conversación de Zumby, con una foto, una reacción y dos zumbidos">

</div>

## Qué hace

- **Zumbidos.** Si la otra persona usa Zumby, le tiembla la ventana. Si no, recibe un 📳.
- **Todo en una lista.** Contactos, grupos, canales y bots de todas tus cuentas, también con varias del mismo servicio.
- **Lo de siempre.** Fotos, vídeos, notas de voz, encuestas, respuestas, reacciones y estados.
- **Búsqueda** en todas las conversaciones a la vez.
- **Paquetes de emojis** que puedes importar, y emoticonos como `:)` y `<3`.
- **Ligera.** Está hecha en Rust, con interfaz nativa en lugar de una web empaquetada.
- **Tus mensajes, en tu equipo.** Zumby no tiene servidores y guarda los mensajes cifrados.

| Servicio | Estado |
|---|---|
| Telegram | Chats, grupos, canales, bots, mini apps, comentarios y estados |
| Signal | Chats, grupos y estados, con el historial del móvil al vincular |
| WhatsApp | Próximamente |

## Clásica o moderna

El diseño se elige la primera vez y se cambia cuando quieras en Ajustes.

<div align="center">

<img src="web/capturas/mac-moderno.webp" width="92%" alt="Diseño moderno: los chats a la izquierda y las conversaciones en pestañas">

<em>Moderno: todo en una ventana, con pestañas</em>

<img src="web/capturas/mac-fotos.webp" width="33%" alt="Lista de contactos con la foto de cada persona y de cada grupo"> <img src="web/capturas/mac-grupo.webp" width="58%" alt="Conversación de un grupo, con una encuesta">

<em>Clásico con fotos: una ventana por conversación</em>

</div>

La gente de las capturas es inventada.

## Instalar

| Sistema | Descarga |
|---|---|
| **macOS** 13 o posterior, con chip de Apple | [Descargar el `.dmg`](https://github.com/Klausus/zumby/releases/latest) |
| **Windows** | Próximamente |
| **Linux** | Próximamente |

La primera vez, macOS avisa de que no puede comprobar quién ha hecho la app, porque no lleva un certificado de pago de Apple:

1. Abre el `.dmg` y arrastra Zumby a Aplicaciones.
2. Abre Zumby y cierra el aviso.
3. En **Ajustes del Sistema › Privacidad y seguridad**, pulsa **«Abrir igualmente»**. Solo hace falta una vez.

## Compilar

De momento solo se ha probado en macOS. Hacen falta [Rust](https://rustup.rs) estable, `cmake`, `pkg-config` y `gperf`.

```sh
git clone https://github.com/Klausus/zumby.git
cd zumby
herramientas/bajar-recursos.sh     # emojis y diccionarios
herramientas/compilar-tdlib.sh     # la librería de Telegram
cargo build --release --workspace
herramientas/compilar-signal.sh    # el módulo de Signal
cargo run --release -p zumby-app
```

La librería de Telegram se compila una sola vez y tarda entre 10 y 40 minutos.

- **Sin cuentas:** al desarrollar se abre con una cuenta de pruebas y chats inventados, así que se puede trabajar en la interfaz sin tocar ninguna cuenta real.
- **Telegram** necesita tus propias credenciales de [my.telegram.org](https://my.telegram.org), en las variables `ZUMBY_TG_API_ID` y `ZUMBY_TG_API_HASH`.
- **Stickers de vídeo:** usan `ffmpeg`, el del sistema o el mínimo que hace `herramientas/compilar-ffmpeg.sh`.
- **La app instalable** la hace `herramientas/empaquetar-macos.sh`.

Antes de enviar cambios: `cargo fmt --all`, `cargo clippy --workspace --all-targets` y `cargo test --workspace`.

## Cómo está hecha

Cada cuenta va en su propio proceso, y habla con la app por JSON-RPC. Si una falla, se reinicia sola y las demás siguen.

| Carpeta | Qué hay |
|---|---|
| `apps/zumby-app` | La app, con interfaz en [Slint](https://slint.dev) |
| `apps/zumby-web` | El visor de vídeos, YouTube y mini apps |
| `crates/zumby-core` | Las cuentas, los mensajes guardados y los zumbidos, sin nada de interfaz |
| `crates/zumby-protocol` | Los mensajes entre la app y los módulos |
| `crates/zumby-i18n` | Las traducciones: español e inglés |
| `modules/` | Un módulo por servicio: Telegram ([TDLib](https://github.com/tdlib/td)), Signal ([presage](https://github.com/whisperfish/presage)) y el de pruebas |
| `web/` | La página web |

Las decisiones de diseño, con sus pruebas y medidas, están en [`CLAUDE.md`](CLAUDE.md).

## Licencia

[AGPL 3.0](LICENSE) o posterior. Puedes usar Zumby, estudiarla, cambiarla y compartirla. Si distribuyes una versión tuya, tiene que llevar también su código. Las copias de otros proyectos en `parches/` conservan sus licencias.

Zumby es un proyecto personal, sin relación con Telegram, Signal ni WhatsApp. Sus nombres son marcas de sus propietarios.

<div align="center">

Hecho con ❤️ en Rust + Slint

</div>
