# Zumby · Chat con Zumbidos

Cliente de mensajería de escritorio para WhatsApp, Telegram y Signal, con la experiencia de los messengers clásicos: lista de contactos con estados, una ventana por conversación y zumbidos.

> Estado: **fase 0** (pruebas de concepto). Repositorio privado hasta la v1.0. El diseño completo está en [`CLAUDE.md`](CLAUDE.md).

## Estructura

| Ruta | Qué es |
|---|---|
| `crates/zumby-protocol` | Tipos del protocolo JSON-RPC (un mensaje por línea) entre el core y los módulos |
| `crates/zumby-core` | Librería con el estado, el supervisor de módulos y los zumbidos. No depende de la interfaz |
| `apps/zumby-app` | La app: interfaz nativa con Slint |
| `apps/zumby-web` | Webview bajo demanda (vídeo, YouTube, webs), en su propio proceso |
| `modules/zumby-mod-fake` | Módulo de pruebas con datos falsos |
| `assets/` | Sonidos e imágenes propios |
| `docs/mockup/` | Mockups de referencia |

## Requisitos

- Rust estable (`rustup`), `cmake` y `pkg-config`.
- Linux: además, las librerías de desarrollo de GTK 3 y WebKitGTK (para `zumby-web`).

## Compilar y probar

```sh
cargo build --workspace      # compila todo (la app busca los módulos junto a su binario)
cargo test --workspace       # tests, incluido el de punta a punta core ↔ módulo de pruebas
cargo run -p zumby-app       # abre la lista de contactos con los chats de prueba
cargo run -p zumby-web -- https://example.com
```

Antes de subir cambios: `cargo fmt --all` y `cargo clippy --workspace --all-targets`.

## Licencia

Pendiente: será una licencia libre, que se decidirá antes de publicar la v1.0 según las dependencias.
