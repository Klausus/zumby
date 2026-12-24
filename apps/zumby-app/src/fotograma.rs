//! Un fotograma de un vídeo, para usarlo de miniatura cuando el servicio no la manda como
//! imagen (las animaciones de Telegram, los GIF convertidos a MP4, traen como miniatura otro
//! MP4 pequeño, o nada).
//!
//! Se decodifica con el sistema (H.264 y HEVC sin meter un decodificador propio ni sus
//! patentes): en macOS, AVFoundation. Windows (Media Foundation) y Linux (GStreamer), pendientes:
//! allí el hueco sigue oscuro con el botón de reproducir.
//!
//! Los fotogramas se guardan en disco (CLAUDE.md §5: las miniaturas se generan una vez).

use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};

use image::RgbaImage;

/// Si el fichero es un vídeo MP4 o MOV (por su cabecera `ftyp`, no por la extensión: las
/// miniaturas de TDLib no siempre la llevan).
pub fn es_video(ruta: &Path) -> bool {
    let mut cabecera = [0u8; 8];
    std::fs::File::open(ruta).and_then(|mut f| f.read_exact(&mut cabecera)).is_ok() && &cabecera[4..] == b"ftyp"
}

/// El fotograma reducido a `lado` px como mucho, del disco si ya se generó.
pub fn miniatura(ruta: &Path, lado: u32, cache: &Path) -> Result<RgbaImage, String> {
    let guardada = fichero_cache(ruta, lado, cache);
    if let Some(g) = &guardada
        && let Ok(imagen) = image::open(g)
    {
        return Ok(imagen.into_rgba8());
    }
    let imagen = extraer(ruta, lado)?;
    if let Some(g) = guardada {
        let _ = std::fs::create_dir_all(cache);
        // JPEG: un vídeo no tiene transparencia y ocupa mucho menos que PNG.
        if let Err(e) = image::DynamicImage::ImageRgba8(imagen.clone()).into_rgb8().save(&g) {
            eprintln!("[zumby] no se pudo guardar el fotograma {}: {e}", g.display());
        }
    }
    Ok(imagen)
}

/// Nombre en la caché: depende del fichero (ruta, tamaño y fecha) y del lado pedido.
fn fichero_cache(ruta: &Path, lado: u32, cache: &Path) -> Option<PathBuf> {
    let datos = std::fs::metadata(ruta).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (ruta, datos.len(), datos.modified().ok(), lado).hash(&mut h);
    Some(cache.join(format!("{:016x}.jpg", h.finish())))
}

#[cfg(target_os = "macos")]
pub fn extraer(ruta: &Path, lado: u32) -> Result<RgbaImage, String> {
    use objc2_av_foundation::{AVAssetImageGenerator, AVURLAsset};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo,
    };
    use objc2_core_media::CMTime;
    use objc2_foundation::{NSString, NSURL};

    objc2::rc::autoreleasepool(|_| {
        // SAFETY: llamadas a AVFoundation y Core Graphics con objetos válidos que viven en este
        // bloque; el búfer de píxeles mide lo que se le dice al contexto y lo sobrevive.
        unsafe {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&ruta.to_string_lossy()));
            let video = AVURLAsset::URLAssetWithURL_options(&url, None);
            let generador = AVAssetImageGenerator::assetImageGeneratorWithAsset(&video);
            generador.setAppliesPreferredTrackTransform(true);
            generador.setMaximumSize(CGSize::new(f64::from(lado), f64::from(lado)));
            // Un poco después del principio (muchos vídeos empiezan en negro), sin pasar de 1 s.
            let total = video.duration().seconds();
            let segundo = if total.is_finite() && total > 0.0 { (total * 0.1).min(1.0) } else { 0.0 };
            #[allow(deprecated)] // La alternativa asíncrona es de macOS 13+ con bloques; esta va bien.
            let imagen = generador
                .copyCGImageAtTime_actualTime_error(CMTime::with_seconds(segundo, 600), std::ptr::null_mut())
                .map_err(|e| e.localizedDescription().to_string())?;

            let (ancho, alto) = (CGImage::width(Some(&imagen)), CGImage::height(Some(&imagen)));
            if ancho == 0 || alto == 0 {
                return Err("fotograma vacío".into());
            }
            let mut pixeles = vec![0u8; ancho * alto * 4];
            let espacio = CGColorSpace::new_device_rgb();
            let contexto = CGBitmapContextCreate(
                pixeles.as_mut_ptr().cast(),
                ancho,
                alto,
                8,
                ancho * 4,
                espacio.as_deref(),
                CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0,
            )
            .ok_or("no se pudo crear el contexto de dibujo")?;
            let rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(ancho as f64, alto as f64));
            CGContext::draw_image(Some(&contexto), rect, Some(&imagen));
            drop(contexto);
            RgbaImage::from_raw(ancho as u32, alto as u32, pixeles).ok_or_else(|| "medidas incoherentes".into())
        }
    })
}

/// Duración y medidas de un vídeo, tal como se ve (con el giro aplicado: los vídeos del móvil
/// en vertical se graban apaisados y con un giro de 90°).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DatosVideo {
    pub segundos: u32,
    pub ancho: u32,
    pub alto: u32,
}

/// Lo lee el sistema (en macOS, AVFoundation). `None` si no es un vídeo que sepa abrir.
#[cfg(target_os = "macos")]
pub fn datos_video(ruta: &Path) -> Option<DatosVideo> {
    use objc2_av_foundation::{AVMediaTypeVideo, AVURLAsset};
    use objc2_foundation::{NSString, NSURL};

    objc2::rc::autoreleasepool(|_| {
        // SAFETY: objetos de AVFoundation creados aquí y usados según su documentación.
        unsafe {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&ruta.to_string_lossy()));
            let video = AVURLAsset::URLAssetWithURL_options(&url, None);
            #[allow(deprecated)] // La alternativa es asíncrona (loadTracks).
            let pista = video.tracksWithMediaType(AVMediaTypeVideo?).firstObject()?;
            let natural = pista.naturalSize();
            let giro = pista.preferredTransform();
            let (mut ancho, mut alto) = (natural.width.abs(), natural.height.abs());
            if giro.a.abs() < giro.b.abs() {
                std::mem::swap(&mut ancho, &mut alto);
            }
            let total = video.duration().seconds();
            if ancho < 1.0 || alto < 1.0 || !total.is_finite() || total < 0.0 {
                return None;
            }
            Some(DatosVideo { segundos: total.round() as u32, ancho: ancho.round() as u32, alto: alto.round() as u32 })
        }
    })
}

#[cfg(not(target_os = "macos"))]
pub fn datos_video(_ruta: &Path) -> Option<DatosVideo> {
    None
}

/// Una miniatura JPEG de `lado` px como mucho para mandarla con el vídeo (Telegram pide JPEG de
/// 320 px como mucho).
pub fn guardar_miniatura(ruta: &Path, lado: u32, destino: &Path) -> Result<(), String> {
    let imagen = extraer(ruta, lado)?;
    let rgb = image::DynamicImage::ImageRgba8(imagen).into_rgb8();
    let mut fichero = std::fs::File::create(destino).map_err(|e| e.to_string())?;
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut fichero, 85).encode_image(&rgb).map_err(|e| e.to_string())
}

#[cfg(not(target_os = "macos"))]
pub fn extraer(_ruta: &Path, _lado: u32) -> Result<RgbaImage, String> {
    Err("las miniaturas de vídeo aún no se generan en este sistema".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Con `ZUMBY_VIDEO_PRUEBA=fichero.mp4`: sale un fotograma de su tamaño y se guarda en la
    /// caché. Sin la variable no hace nada.
    #[test]
    fn fotograma_de_un_mp4() {
        let Ok(video) = std::env::var("ZUMBY_VIDEO_PRUEBA") else { return };
        let video = PathBuf::from(video);
        assert!(es_video(&video));
        let cache = std::env::temp_dir().join(format!("zumby-fotogramas-{}", std::process::id()));
        let imagen = miniatura(&video, 320, &cache).unwrap();
        assert!(imagen.width() <= 320 && imagen.height() <= 320 && imagen.width() > 0);
        // No es negro entero.
        assert!(imagen.pixels().any(|p| p.0[0] > 40 || p.0[1] > 40 || p.0[2] > 40));
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 1);
        // La segunda vez sale de la caché, igual.
        assert_eq!(miniatura(&video, 320, &cache).unwrap().dimensions(), imagen.dimensions());
        let _ = std::fs::remove_dir_all(cache);
    }

    /// Con `ZUMBY_VIDEO_PRUEBA` (un vídeo apaisado de 3 s o más): su duración y medidas, y una
    /// miniatura JPEG para enviarlo.
    #[test]
    fn datos_y_miniatura_para_enviar() {
        let Ok(video) = std::env::var("ZUMBY_VIDEO_PRUEBA") else { return };
        let datos = datos_video(Path::new(&video)).expect("es un vídeo");
        assert!(datos.segundos >= 3 && datos.ancho > datos.alto, "{datos:?}");
        let jpeg = std::env::temp_dir().join(format!("zumby-miniatura-{}.jpg", std::process::id()));
        guardar_miniatura(Path::new(&video), 320, &jpeg).unwrap();
        let (ancho, alto) = image::image_dimensions(&jpeg).unwrap();
        assert!(ancho == 320 && alto < 320, "{ancho}×{alto}");
        let _ = std::fs::remove_file(jpeg);
    }

    #[test]
    fn un_audio_no_tiene_datos_de_video() {
        let ruta = std::env::temp_dir().join(format!("zumby-no-video-{}.mp4", std::process::id()));
        std::fs::write(&ruta, b"no es un mp4").unwrap();
        assert_eq!(datos_video(&ruta), None);
        let _ = std::fs::remove_file(ruta);
    }

    #[test]
    fn una_imagen_no_es_un_video() {
        let ruta = std::env::temp_dir().join(format!("zumby-no-video-{}.png", std::process::id()));
        std::fs::write(&ruta, b"\x89PNG\r\n\x1a\n0000").unwrap();
        assert!(!es_video(&ruta));
        let _ = std::fs::remove_file(ruta);
    }
}
