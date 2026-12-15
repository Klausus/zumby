//! Sonidos de la app (de momento, el del zumbido, §8).

use std::io::Cursor;

/// Sonido propio, sintetizado con ffmpeg (no es el de MSN).
const ZUMBIDO: &[u8] = include_bytes!("../../../assets/sonidos/zumbido.wav");

/// Salida de audio. Si no hay dispositivo, la app sigue sin sonido.
pub struct Sonido {
    salida: Option<rodio::MixerDeviceSink>,
}

impl Sonido {
    pub fn nuevo() -> Self {
        let salida = rodio::DeviceSinkBuilder::open_default_sink()
            .map(|mut s| {
                s.log_on_drop(false);
                s
            })
            .map_err(|e| eprintln!("[zumby] sin salida de audio: {e}"))
            .ok();
        Self { salida }
    }

    pub fn zumbido(&self) {
        let Some(salida) = &self.salida else { return };
        match rodio::Decoder::new(Cursor::new(ZUMBIDO)) {
            Ok(sonido) => salida.mixer().add(sonido),
            Err(e) => eprintln!("[zumby] no se pudo decodificar el zumbido: {e}"),
        }
    }
}
