//! Sticker animado (WebP) y audio (zumbido en WAV, nota de voz en OGG Opus).

use std::fs::File;
use std::io::{BufReader, Cursor};
use std::num::NonZero;
use std::path::Path;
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
    nota: Option<rodio::buffer::SamplesBuffer>,
}

impl Audio {
    pub fn nuevo(ruta_nota: &Path) -> Self {
        let salida =
            rodio::DeviceSinkBuilder::open_default_sink().map_err(|e| eprintln!("[poc] sin salida de audio: {e}")).ok();
        let t = std::time::Instant::now();
        let nota = decodificar_opus(ruta_nota).map_err(|e| eprintln!("[poc] no se pudo leer la nota de voz: {e}")).ok();
        if let Some(nota) = &nota {
            use rodio::Source;
            eprintln!(
                "[poc] nota de voz OGG Opus decodificada en Rust puro: {:?} de audio en {:?}",
                nota.total_duration().unwrap_or_default(),
                t.elapsed()
            );
        }
        Self { salida, nota }
    }

    pub fn zumbido(&self) {
        let Some(salida) = &self.salida else { return };
        match rodio::Decoder::new(Cursor::new(SONIDO_ZUMBIDO)) {
            Ok(sonido) => salida.mixer().add(sonido),
            Err(e) => eprintln!("[poc] no se pudo decodificar el zumbido: {e}"),
        }
    }

    pub fn nota_de_voz(&self) {
        if let (Some(salida), Some(nota)) = (&self.salida, &self.nota) {
            salida.mixer().add(nota.clone());
        }
    }
}

/// Decodifica un OGG Opus completo a PCM con `ogg` + `opus-decoder` (Rust puro, sin libopus).
fn decodificar_opus(ruta: &Path) -> Resultado<rodio::buffer::SamplesBuffer> {
    const FRECUENCIA: u32 = 48_000;
    let mut lector = ogg::PacketReader::new(BufReader::new(File::open(ruta)?));
    let mut decodificador = opus_decoder::OpusDecoder::new(FRECUENCIA, 1).map_err(|e| format!("{e:?}"))?;
    let mut pcm: Vec<f32> = Vec::new();
    let mut bloque = vec![0f32; 5760];
    let mut paquetes = 0;
    while let Some(paquete) = lector.read_packet()? {
        paquetes += 1;
        // Los dos primeros paquetes son cabeceras (OpusHead y OpusTags).
        if paquetes <= 2 {
            continue;
        }
        let muestras = decodificador.decode_float(&paquete.data, &mut bloque, false).map_err(|e| format!("{e:?}"))?;
        pcm.extend_from_slice(&bloque[..muestras]);
    }
    Ok(rodio::buffer::SamplesBuffer::new(
        NonZero::new(1).expect("1 no es cero"),
        NonZero::new(FRECUENCIA).expect("48000 no es cero"),
        pcm,
    ))
}
