//! Grabar notas de voz (§7): el micrófono con `cpal`, codificado a Opus (libopus, compilada con
//! la app) y empaquetado en OGG, que es lo que usan WhatsApp y Telegram.
//!
//! - La captura llega en el formato del micrófono (44,1 o 48 kHz, uno o dos canales): se pasa a
//!   mono y, al terminar, a 48 kHz, que es la frecuencia de Opus.
//! - Se codifica en un hilo aparte (un minuto tarda unos 50 ms) en tramas de 20 ms a 32 kbit/s.
//! - La onda son 100 valores de 0 a 31, como la que manda Telegram.
//! - En macOS, la primera vez el sistema pide permiso para el micrófono. Si se deniega, `cpal` no
//!   da error: llegan ceros. Una grabación en silencio absoluto se trata como permiso denegado.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};

/// Frecuencia de Opus.
const FRECUENCIA: u32 = 48_000;
/// Tramas de 20 ms.
const TRAMA: usize = 960;
/// Lo más largo que se graba (luego se envía sola).
pub const MAXIMO_SEGUNDOS: u64 = 15 * 60;
/// Valores de la onda.
const ONDA: usize = 100;

/// Una grabación en marcha. Vive en el hilo de la interfaz (el `Stream` de cpal no siempre se
/// puede mover de hilo).
pub struct Grabacion {
    _stream: cpal::Stream,
    muestras: Arc<Mutex<Vec<f32>>>,
    frecuencia: u32,
    /// Pico del último trozo (× 1000), para el medidor.
    nivel: Arc<AtomicU32>,
    inicio: Instant,
}

/// Una nota ya codificada, lista para enviar.
#[derive(Debug, Clone)]
pub struct Nota {
    pub ruta: PathBuf,
    pub segundos: u32,
    pub onda: Vec<u8>,
}

impl Grabacion {
    /// Empieza a grabar del micrófono por defecto.
    pub fn empezar() -> Result<Self, String> {
        // TODO(i18n): con Fluent (§9).
        let dispositivo = cpal::default_host().default_input_device().ok_or("No se encuentra ningún micrófono.")?;
        let config = dispositivo.default_input_config().map_err(|e| format!("El micrófono no responde: {e}"))?;
        let frecuencia = config.sample_rate();
        let canales = usize::from(config.channels()).max(1);
        let muestras = Arc::new(Mutex::new(Vec::with_capacity(frecuencia as usize * 30)));
        let nivel = Arc::new(AtomicU32::new(0));
        let tope = frecuencia as usize * MAXIMO_SEGUNDOS as usize;
        let formato = config.sample_format();
        let config: cpal::StreamConfig = config.into();
        let error = |e: cpal::Error| eprintln!("[zumby] micrófono: {e}");
        let (m, n) = (muestras.clone(), nivel.clone());
        let stream = match formato {
            SampleFormat::F32 => {
                dispositivo.build_input_stream(config, captar::<f32>(m, n, canales, tope), error, None)
            }
            SampleFormat::I16 => {
                dispositivo.build_input_stream(config, captar::<i16>(m, n, canales, tope), error, None)
            }
            SampleFormat::I32 => {
                dispositivo.build_input_stream(config, captar::<i32>(m, n, canales, tope), error, None)
            }
            SampleFormat::U16 => {
                dispositivo.build_input_stream(config, captar::<u16>(m, n, canales, tope), error, None)
            }
            otro => return Err(format!("El micrófono usa un formato que Zumby no sabe leer ({otro}).")),
        }
        .map_err(|e| format!("No se puede abrir el micrófono: {e}"))?;
        stream.play().map_err(|e| format!("No se puede abrir el micrófono: {e}"))?;
        Ok(Self { _stream: stream, muestras, frecuencia, nivel, inicio: Instant::now() })
    }

    pub fn segundos(&self) -> u64 {
        self.inicio.elapsed().as_secs()
    }

    /// De 0 a 1.
    pub fn nivel(&self) -> f32 {
        self.nivel.load(Ordering::Relaxed) as f32 / 1000.0
    }

    /// Para el micrófono y devuelve lo grabado (mono) y su frecuencia.
    pub fn terminar(self) -> (Vec<f32>, u32) {
        let frecuencia = self.frecuencia;
        let muestras = std::mem::take(&mut *self.muestras.lock().unwrap_or_else(|e| e.into_inner()));
        (muestras, frecuencia)
    }
}

/// La función que recibe cada trozo del micrófono: lo pasa a mono y lo guarda.
fn captar<T>(
    muestras: Arc<Mutex<Vec<f32>>>,
    nivel: Arc<AtomicU32>,
    canales: usize,
    tope: usize,
) -> impl FnMut(&[T], &cpal::InputCallbackInfo) + Send + 'static
where
    T: SizedSample,
    f32: FromSample<T>,
{
    move |datos: &[T], _| {
        let mut pico = 0f32;
        let mut m = muestras.lock().unwrap_or_else(|e| e.into_inner());
        for trama in datos.chunks(canales) {
            let v = trama.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / canales as f32;
            pico = pico.max(v.abs());
            if m.len() < tope {
                m.push(v);
            }
        }
        nivel.store((pico.min(1.0) * 1000.0) as u32, Ordering::Relaxed);
    }
}

/// Codifica la grabación a OGG Opus en `ruta`.
pub fn codificar(muestras: &[f32], frecuencia: u32, ruta: &Path) -> Result<Nota, String> {
    // TODO(i18n): con Fluent (§9).
    if muestras.len() < frecuencia as usize / 2 {
        return Err("La nota es demasiado corta.".into());
    }
    if muestras.iter().all(|s| *s == 0.0) {
        return Err("No llega sonido del micrófono. Revisa que Zumby (o el terminal) tenga permiso en \
                    Ajustes del Sistema › Privacidad y seguridad › Micrófono."
            .into());
    }
    let audio = a_48khz(muestras, frecuencia);
    let segundos = (audio.len() as f32 / FRECUENCIA as f32).round().max(1.0) as u32;
    escribir_ogg(&audio, ruta)?;
    Ok(Nota { ruta: ruta.to_path_buf(), segundos, onda: onda(&audio) })
}

/// Remuestreo lineal a 48 kHz (para voz, de sobra).
fn a_48khz(muestras: &[f32], frecuencia: u32) -> Vec<f32> {
    if frecuencia == FRECUENCIA || muestras.is_empty() {
        return muestras.to_vec();
    }
    let paso = frecuencia as f64 / FRECUENCIA as f64;
    let total = (muestras.len() as f64 / paso) as usize;
    (0..total)
        .map(|i| {
            let x = i as f64 * paso;
            let (j, f) = (x as usize, (x.fract()) as f32);
            let a = muestras[j.min(muestras.len() - 1)];
            let b = muestras[(j + 1).min(muestras.len() - 1)];
            a + (b - a) * f
        })
        .collect()
}

/// 100 valores de 0 a 31: el pico de cada tramo, relativo al pico de toda la nota.
pub fn onda(audio: &[f32]) -> Vec<u8> {
    let tramo = audio.len().div_ceil(ONDA).max(1);
    let picos: Vec<f32> = audio.chunks(tramo).map(|c| c.iter().fold(0f32, |p, s| p.max(s.abs()))).collect();
    let maximo = picos.iter().copied().fold(0f32, f32::max).max(1e-6);
    picos.iter().map(|p| ((p / maximo) * 31.0).round() as u8).collect()
}

/// OGG Opus (RFC 7845): OpusHead, OpusTags y una trama de 20 ms por paquete.
fn escribir_ogg(audio: &[f32], ruta: &Path) -> Result<(), String> {
    let error = |e: opus::Error| format!("No se pudo codificar la nota: {e}");
    let mut codificador =
        opus::Encoder::new(FRECUENCIA, opus::Channels::Mono, opus::Application::Voip).map_err(error)?;
    codificador.set_bitrate(opus::Bitrate::Bits(32_000)).map_err(error)?;
    let previo = codificador.get_lookahead().map_err(error)?.max(0) as u16;

    let fichero = File::create(ruta).map_err(|e| format!("No se pudo guardar la nota: {e}"))?;
    let mut ogg = ogg::PacketWriter::new(BufWriter::new(fichero));
    let serie = 0x5a75_6d62; // "Zumb"
    let escribir = |ogg: &mut ogg::PacketWriter<'_, BufWriter<File>>, datos: Vec<u8>, fin, posicion| {
        ogg.write_packet(datos, serie, fin, posicion).map_err(|e| format!("No se pudo guardar la nota: {e}"))
    };

    let mut cabecera = b"OpusHead".to_vec();
    cabecera.push(1); // versión
    cabecera.push(1); // canales
    cabecera.extend_from_slice(&previo.to_le_bytes());
    cabecera.extend_from_slice(&FRECUENCIA.to_le_bytes()); // frecuencia original
    cabecera.extend_from_slice(&0i16.to_le_bytes()); // ganancia
    cabecera.push(0); // familia de canales
    escribir(&mut ogg, cabecera, ogg::PacketWriteEndInfo::EndPage, 0)?;

    let vendedor = b"Zumby";
    let mut etiquetas = b"OpusTags".to_vec();
    etiquetas.extend_from_slice(&(vendedor.len() as u32).to_le_bytes());
    etiquetas.extend_from_slice(vendedor);
    etiquetas.extend_from_slice(&0u32.to_le_bytes());
    escribir(&mut ogg, etiquetas, ogg::PacketWriteEndInfo::EndPage, 0)?;

    let tramas = audio.len().div_ceil(TRAMA);
    let mut salida = vec![0u8; 4000];
    let mut trama = [0f32; TRAMA];
    for i in 0..tramas {
        let trozo = &audio[i * TRAMA..((i + 1) * TRAMA).min(audio.len())];
        trama.fill(0.0);
        trama[..trozo.len()].copy_from_slice(trozo);
        let n = codificador.encode_float(&trama, &mut salida).map_err(error)?;
        // La posición cuenta las muestras decodificadas, con el pre-skip.
        let posicion = (i + 1) as u64 * TRAMA as u64 + u64::from(previo);
        let ultima = i + 1 == tramas;
        let posicion = if ultima { audio.len() as u64 + u64::from(previo) } else { posicion };
        let fin = if ultima { ogg::PacketWriteEndInfo::EndStream } else { ogg::PacketWriteEndInfo::NormalPacket };
        escribir(&mut ogg, salida[..n].to_vec(), fin, posicion)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn una_nota_se_codifica_y_se_vuelve_a_leer() {
        // 2 s de un tono de 440 Hz que sube de volumen, a 44,1 kHz (como muchos micrófonos).
        let f = 44_100;
        let muestras: Vec<f32> = (0..f * 2)
            .map(|i| (i as f32 / f as f32 * 440.0 * std::f32::consts::TAU).sin() * (i as f32 / (f * 2) as f32))
            .collect();
        let carpeta = std::env::temp_dir().join(format!("zumby-grabar-{}", std::process::id()));
        std::fs::create_dir_all(&carpeta).unwrap();
        let ruta = carpeta.join("nota.ogg");
        let nota = codificar(&muestras, f, &ruta).unwrap();
        assert_eq!(nota.segundos, 2);
        assert_eq!(nota.onda.len(), ONDA);
        // Sube de volumen: la onda empieza baja y acaba arriba.
        assert!(nota.onda[2] < 5 && nota.onda[ONDA - 1] == 31, "{:?}", nota.onda);
        // Unos 8 KB (32 kbit/s).
        let tam = std::fs::metadata(&ruta).unwrap().len();
        assert!((6_000..12_000).contains(&tam), "{tam} bytes");
        // La lee el reproductor de las notas de voz, con su duración.
        let duracion = crate::sonido::duracion_opus(&ruta).unwrap();
        assert!((duracion.as_secs_f32() - 2.0).abs() < 0.05, "{duracion:?}");
        assert_eq!(crate::sonido::muestras_decodificadas(&ruta).unwrap() / 48, 2000);
        std::fs::remove_dir_all(carpeta).unwrap();
    }

    #[test]
    fn silencio_y_notas_cortas() {
        let ruta = std::env::temp_dir().join("zumby-no-se-escribe.ogg");
        assert!(codificar(&vec![0.0; 48_000], 48_000, &ruta).unwrap_err().contains("permiso"));
        assert!(codificar(&[0.1; 1000], 48_000, &ruta).unwrap_err().contains("corta"));
    }
}
