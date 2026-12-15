//! Sticker animado (WebP) y audio (zumbido en WAV, nota de voz en OGG Opus).

use std::cell::RefCell;
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::time::Duration;

use image::AnimationDecoder;
use image::codecs::webp::WebPDecoder;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

type Resultado<T> = Result<T, Box<dyn std::error::Error>>;

/// Fotogramas ya decodificados de un sticker animado.
pub struct Sticker {
    pub fotogramas: Vec<Image>,
    pub retardo: Duration,
}

pub fn cargar_sticker(ruta: &Path) -> Resultado<Sticker> {
    let decodificador = WebPDecoder::new(BufReader::new(File::open(ruta)?))?;
    let mut fotogramas = Vec::new();
    let mut retardo = Duration::from_millis(50);
    for fotograma in decodificador.into_frames().collect_frames()? {
        let (num, den) = fotograma.delay().numer_denom_ms();
        if den != 0 && num != 0 {
            retardo = Duration::from_millis(u64::from(num / den).max(16));
        }
        let buffer = fotograma.into_buffer();
        let pixeles =
            SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(buffer.as_raw(), buffer.width(), buffer.height());
        fotogramas.push(Image::from_rgba8(pixeles));
    }
    if fotogramas.is_empty() {
        return Err("el sticker no tiene fotogramas".into());
    }
    Ok(Sticker { fotogramas, retardo })
}

const SONIDO_ZUMBIDO: &[u8] = include_bytes!("../../../assets/sonidos/zumbido.wav");

/// Salida de audio. Si no hay dispositivo, la prueba sigue sin sonido.
pub struct Audio {
    salida: Option<rodio::MixerDeviceSink>,
    ruta_nota: PathBuf,
    duracion_nota: Option<Duration>,
    /// Una sola nota de voz suena a la vez, como en WhatsApp.
    nota: RefCell<Option<rodio::Player>>,
}

/// Estado de la nota de voz, para pintar el botón y la onda.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct EstadoNota {
    pub sonando: bool,
    pub progreso: f32,
}

impl Audio {
    pub fn nuevo(ruta_nota: &Path) -> Self {
        let salida = rodio::DeviceSinkBuilder::open_default_sink()
            .map(|mut s| {
                s.log_on_drop(false);
                s
            })
            .map_err(|e| eprintln!("[poc] sin salida de audio: {e}"))
            .ok();
        let duracion_nota = duracion_opus(ruta_nota);
        Self { salida, ruta_nota: ruta_nota.to_path_buf(), duracion_nota, nota: RefCell::new(None) }
    }

    pub fn zumbido(&self) {
        let Some(salida) = &self.salida else { return };
        match rodio::Decoder::new(Cursor::new(SONIDO_ZUMBIDO)) {
            Ok(sonido) => salida.mixer().add(sonido),
            Err(e) => eprintln!("[poc] no se pudo decodificar el zumbido: {e}"),
        }
    }

    /// Botón de la nota de voz: reproducir, pausar o continuar. Si ya había terminado, vuelve
    /// a empezar. La nota se decodifica mientras suena (no entera de golpe).
    pub fn alternar_nota(&self) {
        let Some(salida) = &self.salida else { return };
        let mut nota = self.nota.borrow_mut();
        match nota.as_ref() {
            Some(reproductor) if !reproductor.empty() => {
                if reproductor.is_paused() {
                    reproductor.play();
                    eprintln!("[poc] nota de voz: continúa en {:?}", reproductor.get_pos());
                } else {
                    reproductor.pause();
                    eprintln!("[poc] nota de voz: en pausa en {:?}", reproductor.get_pos());
                }
            }
            _ => match NotaOpus::abrir(&self.ruta_nota) {
                Ok(fuente) => {
                    let reproductor = rodio::Player::connect_new(salida.mixer());
                    reproductor.append(fuente);
                    *nota = Some(reproductor);
                    eprintln!("[poc] nota de voz: desde el principio (decodificada en streaming)");
                }
                Err(e) => eprintln!("[poc] no se pudo abrir la nota de voz: {e}"),
            },
        }
    }

    pub fn estado_nota(&self) -> EstadoNota {
        let mut nota = self.nota.borrow_mut();
        let Some(reproductor) = nota.as_ref() else { return EstadoNota::default() };
        if reproductor.empty() {
            // Ha terminado: se suelta y el botón vuelve a "reproducir" desde el principio.
            *nota = None;
            return EstadoNota::default();
        }
        let progreso = self
            .duracion_nota
            .map_or(0.0, |total| (reproductor.get_pos().as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0));
        EstadoNota { sonando: !reproductor.is_paused(), progreso }
    }
}

/// Duración de un OGG Opus sin decodificarlo: posición (granule) de la última página menos
/// el pre-skip de la cabecera OpusHead, a 48 kHz.
fn duracion_opus(ruta: &Path) -> Option<Duration> {
    let datos = std::fs::read(ruta).ok()?;
    let cabecera = datos.windows(8).position(|w| w == b"OpusHead")?;
    let pre_skip = u16::from_le_bytes(datos.get(cabecera + 10..cabecera + 12)?.try_into().ok()?);
    let ultima = datos.windows(4).rposition(|w| w == b"OggS")?;
    let granule = u64::from_le_bytes(datos.get(ultima + 6..ultima + 14)?.try_into().ok()?);
    Some(Duration::from_secs_f64(granule.saturating_sub(pre_skip.into()) as f64 / 48_000.0))
}

/// Fuente de audio que lee un OGG Opus paquete a paquete y lo decodifica al vuelo con
/// `ogg` + `opus-decoder` (Rust puro, sin libopus).
pub struct NotaOpus {
    lector: ogg::PacketReader<BufReader<File>>,
    decodificador: opus_decoder::OpusDecoder,
    bloque: Vec<f32>,
    listas: usize,
    posicion: usize,
    paquetes: u32,
    terminada: bool,
}

impl NotaOpus {
    const FRECUENCIA: u32 = 48_000;

    pub fn abrir(ruta: &Path) -> Resultado<Self> {
        Ok(Self {
            lector: ogg::PacketReader::new(BufReader::new(File::open(ruta)?)),
            decodificador: opus_decoder::OpusDecoder::new(Self::FRECUENCIA, 1).map_err(|e| format!("{e:?}"))?,
            // Máximo de un paquete Opus: 120 ms a 48 kHz.
            bloque: vec![0.0; 5760],
            listas: 0,
            posicion: 0,
            paquetes: 0,
            terminada: false,
        })
    }

    /// Decodifica el siguiente paquete. Devuelve `false` al acabar o si hay un error.
    fn siguiente_paquete(&mut self) -> bool {
        loop {
            let paquete = match self.lector.read_packet() {
                Ok(Some(paquete)) => paquete,
                Ok(None) => return false,
                Err(e) => {
                    eprintln!("[poc] error leyendo el OGG: {e}");
                    return false;
                }
            };
            self.paquetes += 1;
            // Los dos primeros paquetes son cabeceras (OpusHead y OpusTags).
            if self.paquetes <= 2 {
                continue;
            }
            match self.decodificador.decode_float(&paquete.data, &mut self.bloque, false) {
                Ok(muestras) => {
                    self.listas = muestras;
                    self.posicion = 0;
                    return true;
                }
                Err(e) => {
                    eprintln!("[poc] error decodificando Opus: {e:?}");
                    return false;
                }
            }
        }
    }
}

impl Iterator for NotaOpus {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<Self::Item> {
        while self.posicion >= self.listas {
            if self.terminada || !self.siguiente_paquete() {
                self.terminada = true;
                return None;
            }
        }
        let muestra = self.bloque[self.posicion];
        self.posicion += 1;
        Some(muestra as rodio::Sample)
    }
}

impl rodio::Source for NotaOpus {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        NonZero::new(1).expect("1 no es cero")
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        NonZero::new(Self::FRECUENCIA).expect("48000 no es cero")
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{NotaOpus, duracion_opus};
    use std::path::Path;

    /// Usa la nota de prueba de `datos-dev/` si está (no va al repositorio).
    #[test]
    fn la_nota_se_decodifica_entera_en_streaming() {
        let ruta = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../datos-dev/descargas/nota.ogg");
        if !ruta.exists() {
            eprintln!("sin nota de prueba, se omite");
            return;
        }
        let muestras = NotaOpus::abrir(&ruta).unwrap().count();
        let segundos = muestras as f32 / 48_000.0;
        assert!((3.0..4.0).contains(&segundos), "duración inesperada: {segundos} s");
        // La duración leída de la cabecera coincide con lo decodificado (±0,1 s).
        let cabecera = duracion_opus(&ruta).unwrap().as_secs_f32();
        assert!((cabecera - segundos).abs() < 0.1, "cabecera {cabecera} s, decodificado {segundos} s");
    }
}
