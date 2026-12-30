# parley 0.12.0 con un parche de Zumby

Copia de [parley](https://github.com/linebender/parley) 0.12.0 (MIT o Apache-2.0, ver `LICENSE-MIT`
y `LICENSE-APACHE`) con un único cambio en `src/shape/mod.rs`, marcado con «Parche de Zumby». Se
usa desde el `Cargo.toml` del workspace con `[patch.crates-io]`.

**Problema:** para dibujar un emoji, el motor probaba primero las fuentes del texto y solo al final
la de emojis. Las de macOS traen algunos (☺️ ✈️ ❤️) en blanco y negro, así que dentro de un texto
salían sin color, y no con el paquete elegido.

**Cambio:** en los emojis, la fuente de emojis va la primera. Solo cuenta como emoji lo que Unicode
presenta así: los que lo son siempre (😀) y los que llevan U+FE0F (☺️). Un ☺ sin él, un número o
un © siguen saliendo con la fuente del texto.

Al subir de versión de Slint o parley hay que volver a aplicar el cambio.
