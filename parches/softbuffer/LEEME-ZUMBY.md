# softbuffer 0.4.8 con un parche de Zumby

Copia de [softbuffer](https://github.com/rust-windowing/softbuffer) 0.4.8 (MIT o Apache-2.0,
ver `LICENSE-MIT` y `LICENSE-APACHE`) con un único cambio en `src/backends/cg.rs` (macOS),
marcado con «Parche de Zumby». Se usa desde el `Cargo.toml` del workspace con `[patch.crates-io]`.

**Problema:** en macOS, `buffer_mut()` daba cada vez un búfer nuevo lleno de ceros y `age()`
devolvía siempre 0, así que el renderizador por software de Slint tenía que pintar **la ventana
entera en cada fotograma**: el parpadeo del cursor, cada paso del scroll o cada fotograma de un
sticker animado.

**Cambio:** al presentar se guarda una copia del fotograma (el búfer original pasa a la
`CGImage` y ya no se puede tocar) y el siguiente `buffer_mut()` del mismo tamaño empieza con ella
y devuelve `age() == 1`. Slint (`RepaintBufferType::ReusedBuffer`) solo repinta entonces las
zonas que han cambiado. Cuesta una copia de memoria por fotograma (~6 MB en una ventana de
1320×1160 píxeles físicos).

Al subir de versión de Slint o softbuffer hay que volver a aplicar el cambio (o quitarlo si
softbuffer ya conserva el búfer en macOS).
