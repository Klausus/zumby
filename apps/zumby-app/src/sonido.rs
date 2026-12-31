//! Sonidos de la app: avisos, mensajes y zumbidos (cuál suena con cada cosa lo dice
//! `sonidos.rs`) y las notas de voz.
//!
//! Las notas de voz y los audios se decodifican mientras suenan. OGG Opus, paquete a paquete,
//! con `ogg` + `opus-decoder` (Rust puro; viene de la prueba de la fase 0, §7), porque symphonia
//! no lo decodifica; MP3, OGG Vorbis, FLAC, WAV, AIFF y M4A (AAC, ALAC), con rodio + symphonia.
//! Suena uno a la vez.

use std::cell::RefCell;
use std::fs::File;
use std::io::{BufReader, Cursor};
use std::num::NonZero;
use std::path::Path;
use std::time::Duration;

use crate::sonidos::{Fuente, MAX_DURACION};
use zumby_i18n::t;

/// Salida de audio. Si no hay dispositivo, la app sigue sin sonido.
pub struct Sonido {
    salida: Option<rodio::MixerDeviceSink>,
    /// La nota que suena (o está en pausa): su clave y el reproductor.
    nota: RefCell<Option<(String, rodio::Player, Option<Duration>)>>,
}

/// Cómo va la nota de voz que tiene el reproductor.
#[derive(Clone, Debug, PartialEq)]
pub struct EstadoNota {
    pub clave: String,
    pub sonando: bool,
    pub progreso: f32,
    pub terminada: bool,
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
        Self { salida, nota: RefCell::new(None) }
    }

    /// Reproduce, pausa o continúa la nota o el audio `clave` (el fichero `ruta`). Si suena
    /// otro, lo para. `duracion` es la del mensaje, por si el fichero no la dice.
    pub fn alternar_nota(&self, clave: &str, ruta: &Path, duracion: Option<Duration>) {
        let Some(salida) = &self.salida else { return };
        let mut nota = self.nota.borrow_mut();
        if let Some((actual, reproductor, _)) = nota.as_ref()
            && actual == clave
            && !reproductor.empty()
        {
            if reproductor.is_paused() {
                reproductor.play();
            } else {
                reproductor.pause();
            }
            return;
        }
        match abrir_audio(ruta) {
            Ok((fuente, del_fichero)) => {
                let reproductor = rodio::Player::connect_new(salida.mixer());
                reproductor.append(fuente);
                *nota = Some((clave.to_string(), reproductor, del_fichero.or(duracion)));
            }
            Err(e) => eprintln!("[zumby] no se pudo abrir el audio {}: {e}", ruta.display()),
        }
    }

    /// Para la nota (o el audio) que suene y la suelta.
    pub fn parar_nota(&self) {
        if let Some((_, reproductor, _)) = self.nota.borrow_mut().take() {
            reproductor.stop();
        }
    }

    pub fn clave_nota(&self) -> Option<String> {
        self.nota.borrow().as_ref().map(|(clave, ..)| clave.clone())
    }

    /// Cómo va la nota. Al terminar se suelta (y se devuelve con `terminada`).
    pub fn estado_nota(&self) -> Option<EstadoNota> {
        let mut nota = self.nota.borrow_mut();
        let (clave, reproductor, duracion) = nota.as_ref()?;
        if reproductor.empty() {
            let clave = clave.clone();
            *nota = None;
            return Some(EstadoNota { clave, sonando: false, progreso: 0.0, terminada: true });
        }
        let progreso = duracion
            .filter(|d| !d.is_zero())
            .map_or(0.0, |total| (reproductor.get_pos().as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0));
        Some(EstadoNota { clave: clave.clone(), sonando: !reproductor.is_paused(), progreso, terminada: false })
    }

    /// Un sonido corto (aviso, mensaje, zumbido). Los del usuario se cortan a los 10 s.
    pub fn reproducir(&self, fuente: Fuente) {
        let Some(salida) = &self.salida else { return };
        let decodificado = match fuente {
            Fuente::Incluido(wav) => rodio::Decoder::new(Cursor::new(wav.to_vec())),
            Fuente::Fichero(ruta) => match std::fs::read(&ruta) {
                Ok(bytes) => rodio::Decoder::new(Cursor::new(bytes)),
                Err(e) => {
                    eprintln!("[zumby] no se pudo leer el sonido {}: {e}", ruta.display());
                    return;
                }
            },
        };
        match decodificado {
            Ok(sonido) => salida.mixer().add(rodio::Source::take_duration(sonido, MAX_DURACION)),
            Err(e) => eprintln!("[zumby] no se pudo decodificar un sonido: {e}"),
        }
    }
}

/// Abre un audio para que suene mientras se decodifica, con su duración si se sabe.
fn abrir_audio(ruta: &Path) -> Result<(Box<dyn rodio::Source + Send>, Option<Duration>), String> {
    if es_opus(ruta) {
        return Ok((Box::new(NotaOpus::abrir(ruta)?), duracion_opus(ruta)));
    }
    let fichero = File::open(ruta).map_err(|e| e.to_string())?;
    let decodificador = rodio::Decoder::try_from(fichero).map_err(|e| e.to_string())?;
    let duracion = rodio::Source::total_duration(&decodificador);
    Ok((Box::new(decodificador), duracion))
}

/// Los segundos y la onda de una nota de voz que ha llegado sin esos datos (Signal no los manda).
/// La decodifica entera: fuera del hilo de la interfaz.
pub fn medir_nota(ruta: &Path) -> Result<(u32, Vec<u8>), String> {
    /// Con el pico de cada trozo basta, y no hay que guardar todas las muestras.
    const TROZO: usize = 480;
    /// Una nota no dura más (2 horas a 48 kHz).
    const MAXIMO: usize = 2 * 3600 * 48_000;
    let (fuente, _) = abrir_audio(ruta)?;
    let por_segundo = u64::from(fuente.sample_rate().get()) * u64::from(fuente.channels().get());
    let (mut picos, mut pico, mut muestras) = (Vec::new(), 0f32, 0u64);
    for m in fuente.take(MAXIMO) {
        pico = pico.max(m.abs());
        muestras += 1;
        if muestras.is_multiple_of(TROZO as u64) {
            picos.push(std::mem::take(&mut pico));
        }
    }
    if muestras == 0 {
        return Err(t!("no tiene sonido").into());
    }
    picos.push(pico);
    Ok((muestras.div_ceil(por_segundo) as u32, crate::grabar::onda(&picos)))
}

/// Si el fichero es un OGG con Opus dentro (las notas de voz, los `.opus`).
pub(crate) fn es_opus(ruta: &Path) -> bool {
    use std::io::Read;
    let mut inicio = [0u8; 128];
    let Ok(leidos) = File::open(ruta).and_then(|mut f| f.read(&mut inicio)) else { return false };
    let inicio = &inicio[..leidos];
    inicio.starts_with(b"OggS") && inicio.windows(8).any(|w| w == b"OpusHead")
}

/// Duración de un audio (para enviarlo): de la cabecera, sin decodificarlo entero. `None` si
/// no se puede leer como audio.
pub(crate) fn duracion_audio(ruta: &Path) -> Option<Duration> {
    abrir_audio(ruta).ok()?.1
}

/// Duración de un OGG Opus sin decodificarlo: posición (granule) de la última página menos el
/// pre-skip de la cabecera OpusHead, a 48 kHz.
pub(crate) fn duracion_opus(ruta: &Path) -> Option<Duration> {
    let datos = std::fs::read(ruta).ok()?;
    let cabecera = datos.windows(8).position(|w| w == b"OpusHead")?;
    let pre_skip = u16::from_le_bytes(datos.get(cabecera + 10..cabecera + 12)?.try_into().ok()?);
    let ultima = datos.windows(4).rposition(|w| w == b"OggS")?;
    let granule = u64::from_le_bytes(datos.get(ultima + 6..ultima + 14)?.try_into().ok()?);
    Some(Duration::from_secs_f64(granule.saturating_sub(pre_skip.into()) as f64 / 48_000.0))
}

/// Muestras que salen al decodificar una nota entera (para los tests de la grabación).
#[cfg(test)]
pub(crate) fn muestras_decodificadas(ruta: &Path) -> Option<usize> {
    NotaOpus::abrir(ruta).ok().map(Iterator::count)
}

/// Fuente de audio que lee un OGG Opus paquete a paquete y lo decodifica al vuelo.
struct NotaOpus {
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

    fn abrir(ruta: &Path) -> Result<Self, String> {
        Ok(Self {
            lector: ogg::PacketReader::new(BufReader::new(File::open(ruta).map_err(|e| e.to_string())?)),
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
                    eprintln!("[zumby] error leyendo el OGG: {e}");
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
                    eprintln!("[zumby] error decodificando Opus: {e:?}");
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
        let cabecera = duracion_opus(&ruta).unwrap().as_secs_f32();
        assert!((cabecera - segundos).abs() < 0.1, "cabecera {cabecera} s, decodificado {segundos} s");
    }
}

#[cfg(test)]
mod tests_formatos {
    use super::*;

    /// Un WAV de 1 s (16 bits, mono, 8 kHz) se abre con su duración y suena; la nota de voz
    /// va por el decodificador de Opus.
    #[test]
    fn un_wav_se_abre_con_su_duracion() {
        let ruta = std::env::temp_dir().join(format!("zumby-tono-{}.wav", std::process::id()));
        let muestras: Vec<i16> = (0..8000).map(|i| ((i as f32 * 0.35).sin() * 8000.0) as i16).collect();
        let mut wav = Vec::new();
        let datos = (muestras.len() * 2) as u32;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + datos).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&8000u32.to_le_bytes());
        wav.extend_from_slice(&16000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&datos.to_le_bytes());
        for m in muestras {
            wav.extend_from_slice(&m.to_le_bytes());
        }
        std::fs::write(&ruta, wav).unwrap();
        assert!(!es_opus(&ruta));
        assert_eq!(duracion_audio(&ruta), Some(Duration::from_secs(1)));
        let (fuente, _) = abrir_audio(&ruta).unwrap();
        assert!(fuente.count() >= 8000);
        let _ = std::fs::remove_file(ruta);
    }

    /// Con `ZUMBY_AUDIOS_PRUEBA=carpeta` (tonos en varios formatos, hechos con ffmpeg): cada
    /// uno se abre, da su duración y suena. Sin la variable no hace nada.
    #[test]
    fn formatos_de_audio() {
        let Ok(carpeta) = std::env::var("ZUMBY_AUDIOS_PRUEBA") else { return };
        for entrada in std::fs::read_dir(carpeta).unwrap() {
            let ruta = entrada.unwrap().path();
            let (fuente, duracion) = abrir_audio(&ruta).unwrap_or_else(|e| panic!("{}: {e}", ruta.display()));
            assert!(duracion.is_some(), "{}", ruta.display());
            assert!(fuente.take(4800).count() > 0, "{}", ruta.display());
            let (segundos, onda) = super::medir_nota(&ruta).unwrap();
            assert!(duracion.unwrap().as_secs().abs_diff(segundos.into()) <= 1, "{}: {segundos}", ruta.display());
            assert!(onda.len() > 1 && onda.len() <= 100);
        }
    }
}
