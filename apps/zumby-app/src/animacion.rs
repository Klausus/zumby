//! Animaciones dentro de la conversación: stickers WebP, TGS (Lottie) y WebM, GIF y las animaciones
//! MP4 (los GIF de Telegram y WhatsApp, que son vídeos sin sonido). Las tres se comportan igual (CLAUDE.md §5):
//! se animan solas al verse, dan 3 vueltas y se paran en el primer fotograma; vuelven a
//! animarse al pasar el ratón por encima o al pulsarlas.
//!
//! Se decodifican **mientras se ven**, en un hilo por animación, sin guardar los fotogramas: un
//! GIF de 10 s a 30 fps serían más de 100 MB. Cada fotograma se reduce al tamaño del hueco y se
//! manda a la interfaz cuando le toca. El MP4 lo decodifica el sistema (en macOS, AVFoundation,
//! con la GPU); WebP y GIF, el crate `image`; los TGS se pintan con ThorVG (`lottie.rs`); los
//! WebM se convierten una vez a PNG animado con ffmpeg (`webm.rs`).

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder, DynamicImage, RgbaImage};
use slint::{Rgba8Pixel, SharedPixelBuffer};

/// Un fotograma y cuánto se ve.
type Fotograma = Result<(RgbaImage, Duration), String>;

/// Lo que el hilo manda a la interfaz.
pub enum Evento {
    Fotograma(SharedPixelBuffer<Rgba8Pixel>),
    /// Se acabaron las vueltas (o falló): se queda el primer fotograma.
    Fin(Option<SharedPixelBuffer<Rgba8Pixel>>),
}

/// Una animación sonando. Al soltarla, su hilo para.
pub struct Reproduccion {
    parar: Arc<AtomicBool>,
}

impl Drop for Reproduccion {
    fn drop(&mut self) {
        self.parar.store(true, Ordering::Relaxed);
    }
}

/// Qué es el fichero, por su cabecera (no por la extensión).
enum Tipo {
    WebP,
    Gif,
    Video,
    Tgs,
    WebM,
    Otro,
}

fn tipo(ruta: &Path) -> Tipo {
    let mut cabecera = [0u8; 12];
    if File::open(ruta).and_then(|mut f| f.read_exact(&mut cabecera)).is_err() {
        return Tipo::Otro;
    }
    match &cabecera {
        c if &c[..4] == b"RIFF" && &c[8..] == b"WEBP" => Tipo::WebP,
        c if &c[..4] == b"GIF8" => Tipo::Gif,
        c if &c[4..8] == b"ftyp" => Tipo::Video,
        c if crate::lottie::es_tgs(c) => Tipo::Tgs,
        c if crate::webm::es_webm(c) => Tipo::WebM,
        _ => Tipo::Otro,
    }
}

/// Reproduce `ruta` dando `vueltas`, con los fotogramas reducidos a `lado` px. `entregar` se
/// llama desde el hilo de la animación con cada evento.
pub fn reproducir(ruta: PathBuf, lado: u32, vueltas: u32, entregar: impl Fn(Evento) + Send + 'static) -> Reproduccion {
    let parar = Arc::new(AtomicBool::new(false));
    let p = parar.clone();
    let lanzado = std::thread::Builder::new().name("zumby-animacion".into()).spawn(move || {
        let primero = bucle(&ruta, lado, vueltas, &p, &entregar);
        if !p.load(Ordering::Relaxed) {
            entregar(Evento::Fin(primero));
        }
    });
    if let Err(e) = lanzado {
        eprintln!("[zumby] no se pudo crear el hilo de la animación: {e}");
    }
    Reproduccion { parar }
}

/// Las vueltas. Devuelve el primer fotograma.
fn bucle(
    ruta: &Path,
    lado: u32,
    vueltas: u32,
    parar: &AtomicBool,
    entregar: &impl Fn(Evento),
) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let mut primero = None;
    for _ in 0..vueltas.max(1) {
        let fotogramas = match abrir(ruta, lado) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("[zumby] no se pudo abrir la animación {}: {e}", ruta.display());
                return primero;
            }
        };
        let inicio = Instant::now();
        let mut momento = Duration::ZERO;
        let mut cuantos = 0;
        for fotograma in fotogramas {
            if parar.load(Ordering::Relaxed) {
                return primero;
            }
            let (imagen, dura) = match fotograma {
                Ok(f) => f,
                Err(e) => {
                    eprintln!("[zumby] error en la animación {}: {e}", ruta.display());
                    return primero;
                }
            };
            let buffer = a_buffer(reducir(imagen, lado));
            if primero.is_none() {
                primero = Some(buffer.clone());
            }
            esperar_hasta(inicio + momento, parar);
            entregar(Evento::Fotograma(buffer));
            // Como los navegadores: los retardos de 0–10 ms de los GIF son 100 ms.
            momento += if dura < Duration::from_millis(11) { Duration::from_millis(100) } else { dura };
            cuantos += 1;
        }
        // Una imagen fija (un sticker sin animación): no hay vueltas que dar.
        if cuantos <= 1 {
            break;
        }
        esperar_hasta(inicio + momento, parar);
    }
    primero
}

fn esperar_hasta(cuando: Instant, parar: &AtomicBool) {
    loop {
        let falta = cuando.saturating_duration_since(Instant::now());
        if falta.is_zero() || parar.load(Ordering::Relaxed) {
            return;
        }
        std::thread::sleep(falta.min(Duration::from_millis(50)));
    }
}

fn abrir(ruta: &Path, lado: u32) -> Result<Box<dyn Iterator<Item = Fotograma>>, String> {
    let lector = || File::open(ruta).map(BufReader::new).map_err(|e| e.to_string());
    let de_image = |f: image::ImageResult<image::Frame>| -> Fotograma {
        let f = f.map_err(|e| e.to_string())?;
        let retardo = Duration::from(f.delay());
        Ok((f.into_buffer(), retardo))
    };
    match tipo(ruta) {
        Tipo::WebP => {
            let decodificador = WebPDecoder::new(lector()?).map_err(|e| e.to_string())?;
            if decodificador.has_animation() {
                Ok(Box::new(decodificador.into_frames().map(de_image)))
            } else {
                let imagen = DynamicImage::from_decoder(decodificador).map_err(|e| e.to_string())?;
                Ok(Box::new(std::iter::once(Ok((imagen.to_rgba8(), Duration::ZERO)))))
            }
        }
        Tipo::Gif => {
            let decodificador = GifDecoder::new(lector()?).map_err(|e| e.to_string())?;
            Ok(Box::new(decodificador.into_frames().map(de_image)))
        }
        Tipo::Video => video::abrir(ruta, lado),
        Tipo::Tgs => Ok(Box::new(crate::lottie::Lottie::abrir(ruta, lado)?)),
        Tipo::WebM => {
            let png = crate::webm::convertir(ruta, lado)?;
            let lector = File::open(png).map(BufReader::new).map_err(|e| e.to_string())?;
            let decodificador = PngDecoder::new(lector).map_err(|e| e.to_string())?;
            let apng = decodificador.apng().map_err(|e| e.to_string())?;
            Ok(Box::new(apng.into_frames().map(de_image)))
        }
        Tipo::Otro => Err("formato no reconocido".into()),
    }
}

fn reducir(imagen: RgbaImage, lado: u32) -> RgbaImage {
    if imagen.width().max(imagen.height()) <= lado {
        return imagen;
    }
    // Triangle: rápido y suficiente para algo que se mueve.
    let escala = f64::from(lado) / f64::from(imagen.width().max(imagen.height()));
    let ancho = ((f64::from(imagen.width()) * escala).round() as u32).max(1);
    let alto = ((f64::from(imagen.height()) * escala).round() as u32).max(1);
    image::imageops::resize(&imagen, ancho, alto, image::imageops::FilterType::Triangle)
}

fn a_buffer(imagen: RgbaImage) -> SharedPixelBuffer<Rgba8Pixel> {
    SharedPixelBuffer::clone_from_slice(imagen.as_raw(), imagen.width(), imagen.height())
}

#[cfg(target_os = "macos")]
mod video {
    //! MP4 con AVAssetReader: el sistema decodifica (H.264 o HEVC, con la GPU) y da cada
    //! fotograma en BGRA, ya reducido al tamaño del hueco (así no se convierten ni se reducen
    //! en Rust los píxeles de un vídeo de 720p).

    use std::path::Path;
    use std::time::Duration;

    use image::RgbaImage;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2_av_foundation::{
        AVAssetReader, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVMediaTypeVideo, AVURLAsset,
    };
    use objc2_core_video::{
        CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
        CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelBufferHeightKey,
        kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA,
    };
    use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

    use super::Fotograma;

    pub fn abrir(ruta: &Path, lado: u32) -> Result<Box<dyn Iterator<Item = Fotograma>>, String> {
        autoreleasepool(|_| {
            // SAFETY: objetos de AVFoundation creados aquí y usados según su documentación.
            unsafe {
                let url = NSURL::fileURLWithPath(&NSString::from_str(&ruta.to_string_lossy()));
                let video = AVURLAsset::URLAssetWithURL_options(&url, None);
                let tipo = AVMediaTypeVideo.ok_or("sin AVMediaTypeVideo")?;
                #[allow(deprecated)] // La alternativa es asíncrona (loadTracks); esta va en su hilo.
                let pista = video.tracksWithMediaType(tipo).firstObject().ok_or("el fichero no tiene vídeo")?;
                let fps = pista.nominalFrameRate();
                let lector = AVAssetReader::assetReaderWithAsset_error(&video)
                    .map_err(|e| e.localizedDescription().to_string())?;
                // Las claves de Core Video son CFString: se usan como NSString (son lo mismo).
                let clave = |c: &objc2_core_foundation::CFString| -> &NSString { &*(c as *const _ as *const NSString) };
                // Medidas de salida: las del vídeo encajadas en `lado` (pares, como piden los códecs).
                let natural = pista.naturalSize();
                let (ancho, alto) = (natural.width.abs().max(1.0), natural.height.abs().max(1.0));
                let escala = (f64::from(lado) / ancho.max(alto)).min(1.0);
                let medida = |v: f64| (((v * escala) / 2.0).round() as u32 * 2).max(2);
                let formato = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
                let ancho = NSNumber::new_u32(medida(ancho));
                let alto = NSNumber::new_u32(medida(alto));
                let ajustes = NSDictionary::<NSString, AnyObject>::from_slices(
                    &[
                        clave(kCVPixelBufferPixelFormatTypeKey),
                        clave(kCVPixelBufferWidthKey),
                        clave(kCVPixelBufferHeightKey),
                    ],
                    &[&*formato as &AnyObject, &*ancho as &AnyObject, &*alto as &AnyObject],
                );
                let salida =
                    AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(&pista, Some(&ajustes));
                salida.setAlwaysCopiesSampleData(false);
                lector.addOutput(&salida);
                if !lector.startReading() {
                    let error = lector.error().map(|e| e.localizedDescription().to_string());
                    return Err(error.unwrap_or_else(|| "no se pudo leer el vídeo".into()));
                }
                let por_fotograma = if fps > 1.0 { 1.0 / f64::from(fps) } else { 1.0 / 25.0 };
                Ok(Box::new(Lector { lector, salida, siguiente: None, por_fotograma, acabado: false })
                    as Box<dyn Iterator<Item = Fotograma>>)
            }
        })
    }

    struct Lector {
        lector: Retained<AVAssetReader>,
        salida: Retained<AVAssetReaderTrackOutput>,
        /// El fotograma leído de antemano (para saber cuánto dura el anterior) y su momento.
        siguiente: Option<(RgbaImage, f64)>,
        por_fotograma: f64,
        acabado: bool,
    }

    impl Lector {
        /// Lee un fotograma y su momento en segundos. `None` al acabar.
        fn leer(&mut self) -> Option<Result<(RgbaImage, f64), String>> {
            autoreleasepool(|_| {
                // SAFETY: el búfer se bloquea antes de leerlo y se desbloquea después; las
                // medidas y el paso de fila son los que da Core Video.
                unsafe {
                    let muestra = self.salida.copyNextSampleBuffer()?;
                    let momento = muestra.presentation_time_stamp().seconds();
                    let Some(pixeles) = muestra.image_buffer() else {
                        return Some(Err("muestra sin imagen".into()));
                    };
                    CVPixelBufferLockBaseAddress(&pixeles, CVPixelBufferLockFlags::ReadOnly);
                    let (ancho, alto) = (CVPixelBufferGetWidth(&pixeles), CVPixelBufferGetHeight(&pixeles));
                    let paso = CVPixelBufferGetBytesPerRow(&pixeles);
                    let base = CVPixelBufferGetBaseAddress(&pixeles) as *const u8;
                    let mut rgba = Vec::with_capacity(ancho * alto * 4);
                    if !base.is_null() {
                        for fila in 0..alto {
                            let origen = std::slice::from_raw_parts(base.add(fila * paso), ancho * 4);
                            for p in origen.as_chunks::<4>().0 {
                                rgba.extend_from_slice(&[p[2], p[1], p[0], 255]);
                            }
                        }
                    }
                    CVPixelBufferUnlockBaseAddress(&pixeles, CVPixelBufferLockFlags::ReadOnly);
                    let imagen = RgbaImage::from_raw(ancho as u32, alto as u32, rgba)?;
                    Some(Ok((imagen, if momento.is_finite() { momento } else { 0.0 })))
                }
            })
        }
    }

    impl Iterator for Lector {
        type Item = Fotograma;

        fn next(&mut self) -> Option<Fotograma> {
            if self.acabado {
                return None;
            }
            let (actual, momento) = match self.siguiente.take() {
                Some(f) => f,
                None => match self.leer()? {
                    Ok(f) => f,
                    Err(e) => return Some(Err(e)),
                },
            };
            // Lo que dura este fotograma: hasta el siguiente (o el normal, si es el último).
            let dura = match self.leer() {
                Some(Ok((imagen, siguiente))) => {
                    let dura = siguiente - momento;
                    self.siguiente = Some((imagen, siguiente));
                    if dura > 0.0 { dura } else { self.por_fotograma }
                }
                _ => {
                    self.acabado = true;
                    // SAFETY: consultar el estado del lector.
                    if unsafe { self.lector.status() } == AVAssetReaderStatus::Failed {
                        eprintln!("[zumby] el lector de vídeo falló a medias");
                    }
                    self.por_fotograma
                }
            };
            Some(Ok((actual, Duration::from_secs_f64(dura))))
        }
    }

    impl Drop for Lector {
        fn drop(&mut self) {
            // SAFETY: cancelar un lector que puede estar leyendo o ya acabado.
            unsafe { self.lector.cancelReading() };
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod video {
    use std::path::Path;

    pub fn abrir(_ruta: &Path, _lado: u32) -> Result<Box<dyn Iterator<Item = super::Fotograma>>, String> {
        Err("las animaciones de vídeo aún no se reproducen en este sistema".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Reproduce y cuenta lo que llega.
    fn contar(ruta: &Path, vueltas: u32) -> (usize, bool) {
        let llegados = Arc::new(Mutex::new((0usize, false)));
        let (tx, rx) = std::sync::mpsc::channel();
        let l = llegados.clone();
        let _r = reproducir(ruta.to_path_buf(), 200, vueltas, move |e| {
            let mut l = l.lock().unwrap();
            match e {
                Evento::Fotograma(f) => {
                    assert!(f.width() <= 200 && f.height() <= 200);
                    l.0 += 1;
                }
                Evento::Fin(primero) => {
                    l.1 = primero.is_some();
                    let _ = tx.send(());
                }
            }
        });
        rx.recv_timeout(Duration::from_secs(30)).expect("no acabó");
        *llegados.lock().unwrap()
    }

    #[test]
    fn un_gif_da_sus_vueltas() {
        // GIF de 3 fotogramas de 4×4 hecho a mano con el codificador de `image`.
        let ruta = std::env::temp_dir().join(format!("zumby-anim-{}.gif", std::process::id()));
        {
            let mut f = File::create(&ruta).unwrap();
            let mut gif = image::codecs::gif::GifEncoder::new(&mut f);
            for i in 0..3u8 {
                let imagen = RgbaImage::from_pixel(4, 4, image::Rgba([i * 80, 0, 0, 255]));
                let retardo = image::Delay::from_numer_denom_ms(20, 1);
                gif.encode_frame(image::Frame::from_parts(imagen, 0, 0, retardo)).unwrap();
            }
        }
        assert!(matches!(tipo(&ruta), Tipo::Gif));
        let inicio = Instant::now();
        assert_eq!(contar(&ruta, 2), (6, true));
        assert!(inicio.elapsed() >= Duration::from_millis(100), "respeta los retardos");
        let _ = std::fs::remove_file(ruta);
    }

    #[test]
    fn parar_al_soltarla() {
        let ruta = std::env::temp_dir().join(format!("zumby-anim-parar-{}.gif", std::process::id()));
        {
            let mut f = File::create(&ruta).unwrap();
            let mut gif = image::codecs::gif::GifEncoder::new(&mut f);
            for _ in 0..2 {
                let imagen = RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 255]));
                gif.encode_frame(image::Frame::from_parts(imagen, 0, 0, image::Delay::from_numer_denom_ms(200, 1)))
                    .unwrap();
            }
        }
        let fin = Arc::new(AtomicBool::new(false));
        let f = fin.clone();
        let r = reproducir(ruta.clone(), 100, u32::MAX, move |e| {
            if matches!(e, Evento::Fin(_)) {
                f.store(true, Ordering::Relaxed);
            }
        });
        std::thread::sleep(Duration::from_millis(300));
        drop(r);
        std::thread::sleep(Duration::from_millis(400));
        assert!(!fin.load(Ordering::Relaxed), "al pararla no avisa de Fin");
        let _ = std::fs::remove_file(ruta);
    }

    /// Con `ZUMBY_VIDEO_PRUEBA=fichero.mp4` (de 3 s a 25 fps): salen sus fotogramas.
    #[test]
    fn un_mp4_se_reproduce() {
        let Ok(video) = std::env::var("ZUMBY_VIDEO_PRUEBA") else { return };
        let (cuantos, primero) = contar(Path::new(&video), 1);
        assert!(primero);
        assert!(cuantos > 50, "{cuantos} fotogramas");
    }
}
