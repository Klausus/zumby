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
fn extraer(ruta: &Path, lado: u32) -> Result<RgbaImage, String> {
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

#[cfg(not(target_os = "macos"))]
fn extraer(_ruta: &Path, _lado: u32) -> Result<RgbaImage, String> {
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

    #[test]
    fn una_imagen_no_es_un_video() {
        let ruta = std::env::temp_dir().join(format!("zumby-no-video-{}.png", std::process::id()));
        std::fs::write(&ruta, b"\x89PNG\r\n\x1a\n0000").unwrap();
        assert!(!es_video(&ruta));
        let _ = std::fs::remove_file(ruta);
    }
}
