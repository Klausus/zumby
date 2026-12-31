//! Stickers WebM (VP9 con transparencia, los «stickers de vídeo» de Telegram).
//!
//! No hay decodificador de VP9 con transparencia en Rust puro ni en AVFoundation, así que se
//! convierten **una vez** con ffmpeg a PNG animado (APNG), ya al tamaño del hueco,
//! y se guardan en la caché. Después se reproducen como cualquier otra animación
//! (`animacion.rs`), sin ningún ffmpeg abierto. Sin ffmpeg se queda la imagen fija.
//!
//! Hay que pedir el decodificador `libvpx-vp9`: el VP9 propio de ffmpeg se salta la capa de
//! transparencia (iría con el fondo negro).

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

/// Carpeta de la caché de los stickers convertidos (la fija `main.rs` al arrancar).
static CACHE: OnceLock<PathBuf> = OnceLock::new();

pub fn usar_cache(carpeta: PathBuf) {
    let _ = CACHE.set(carpeta);
}

fn cache() -> PathBuf {
    CACHE.get().cloned().unwrap_or_else(|| std::env::temp_dir().join("zumby-stickers"))
}

/// Si el fichero es Matroska/WebM, por su cabecera EBML.
pub fn es_webm(cabecera: &[u8]) -> bool {
    cabecera.starts_with(&[0x1a, 0x45, 0xdf, 0xa3])
}

/// El ffmpeg mínimo de Zumby (`herramientas/compilar-ffmpeg.sh`), que va junto a los demás binarios.
/// Se usa siempre ese, aunque haya otro: así funciona igual en todas partes. Solo si no está (al
/// desarrollar sin compilarlo, o en Windows y Linux de momento) se busca el del sistema: en el
/// `PATH` y donde lo deja Homebrew.
pub fn ffmpeg() -> Option<&'static Path> {
    static FFMPEG: OnceLock<Option<PathBuf>> = OnceLock::new();
    FFMPEG
        .get_or_init(|| {
            let propio = format!("zumby-ffmpeg{}", std::env::consts::EXE_SUFFIX);
            let mut candidatos = vec![crate::carpeta_binarios().join(&propio)];
            if !crate::sistema::DISTRIBUIDA {
                candidatos.push(crate::repositorio().join(".ffmpeg").join(&propio));
            }
            let nombre = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
            if let Some(p) = std::env::var_os("PATH") {
                candidatos.extend(std::env::split_paths(&p).map(|c| c.join(&nombre)));
            }
            if cfg!(target_os = "macos") {
                candidatos.extend(["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"].map(PathBuf::from));
            }
            candidatos.into_iter().find(|r| r.is_file())
        })
        .as_deref()
}

/// El sticker convertido a APNG de `lado` px como mucho: de la caché o recién convertido.
pub fn convertir(ruta: &Path, lado: u32) -> Result<PathBuf, String> {
    let destino = fichero_cache(ruta, lado).ok_or("no se puede leer el sticker")?;
    if destino.is_file() {
        return Ok(destino);
    }
    let ffmpeg = ffmpeg().ok_or("no hay ffmpeg para los stickers WebM")?;
    // De uno en uno: una conversación llena de stickers no lanza diez ffmpeg a la vez, y el
    // mismo sticker dos veces en pantalla se convierte una sola.
    static UNO_A_UNO: Mutex<()> = Mutex::new(());
    let _turno = UNO_A_UNO.lock().unwrap_or_else(|e| e.into_inner());
    if destino.is_file() {
        return Ok(destino);
    }
    std::fs::create_dir_all(destino.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    // Se escribe aparte y se renombra: así nunca queda en la caché un fichero a medias.
    let temporal = destino.with_extension(format!("{}.tmp", std::process::id()));
    // Como mucho 30 fps (como los TGS) y sin agrandar los pequeños.
    let filtro =
        format!("fps=30,scale='min({lado},iw)':'min({lado},ih)':force_original_aspect_ratio=decrease:flags=bicubic");
    // Telegram usa VP9; `libvpx` (VP8) por si llega alguno antiguo. Los dos guardan la transparencia.
    let mut error = String::new();
    for decodificador in ["libvpx-vp9", "libvpx"] {
        let salida = Command::new(ffmpeg)
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-c:v", decodificador, "-i"])
            .arg(ruta)
            .args(["-an", "-vf", &filtro, "-pix_fmt", "rgba", "-plays", "0", "-f", "apng", "-y"])
            .arg(&temporal)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("no se pudo lanzar ffmpeg: {e}"))?;
        if salida.status.success() {
            std::fs::rename(&temporal, &destino).map_err(|e| e.to_string())?;
            return Ok(destino);
        }
        error = String::from_utf8_lossy(&salida.stderr).lines().last().unwrap_or("").to_string();
    }
    let _ = std::fs::remove_file(&temporal);
    Err(format!("ffmpeg no pudo convertir el sticker: {error}"))
}

/// Nombre en la caché: depende del fichero (ruta, tamaño y fecha) y del lado pedido.
fn fichero_cache(ruta: &Path, lado: u32) -> Option<PathBuf> {
    let datos = std::fs::metadata(ruta).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (ruta, datos.len(), datos.modified().ok(), lado).hash(&mut h);
    Some(cache().join(format!("{:016x}.png", h.finish())))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un WebM VP9 con transparencia hecho con ffmpeg: una bola sobre fondo transparente.
    /// El de Zumby no codifica WebM: hace falta el del sistema. Sin él, el test no hace nada.
    fn bola_webm(carpeta: &Path) -> Option<PathBuf> {
        let ffmpeg = "ffmpeg";
        let ruta = carpeta.join("bola.webm");
        let ok = Command::new(ffmpeg)
            .args(["-nostdin", "-loglevel", "error", "-f", "lavfi", "-i"])
            .arg("color=c=0x00000000:s=256x256:r=30:d=1,format=rgba,geq=r=255:g=80:b=0:a='if(lt(hypot(X-128,Y-128),60),255,0)'")
            .args(["-c:v", "libvpx-vp9", "-pix_fmt", "yuva420p", "-auto-alt-ref", "0", "-y"])
            .arg(&ruta)
            .status()
            .is_ok_and(|s| s.success());
        ok.then_some(ruta)
    }

    #[test]
    fn un_webm_se_convierte_con_transparencia() {
        let carpeta = std::env::temp_dir().join(format!("zumby-webm-{}", std::process::id()));
        std::fs::create_dir_all(&carpeta).unwrap();
        let Some(webm) = bola_webm(&carpeta) else {
            eprintln!("sin ffmpeg con libvpx-vp9: no se prueba");
            return;
        };
        assert!(es_webm(&std::fs::read(&webm).unwrap()[..4]));
        let png = convertir(&webm, 100).expect("convierte");
        // La segunda vez sale de la caché, sin volver a convertir.
        let modificado = std::fs::metadata(&png).unwrap().modified().unwrap();
        assert_eq!(convertir(&webm, 100).unwrap(), png);
        assert_eq!(std::fs::metadata(&png).unwrap().modified().unwrap(), modificado);

        use image::AnimationDecoder;
        let lector = std::io::BufReader::new(std::fs::File::open(&png).unwrap());
        let decodificador = image::codecs::png::PngDecoder::new(lector).unwrap();
        assert!(decodificador.is_apng().unwrap());
        let fotogramas: Vec<_> = decodificador.apng().unwrap().into_frames().collect::<Result<_, _>>().unwrap();
        assert_eq!(fotogramas.len(), 30);
        let primero = fotogramas[0].buffer();
        assert_eq!(primero.dimensions(), (100, 100));
        assert_eq!(primero.get_pixel(2, 2)[3], 0, "la esquina es transparente");
        let centro = primero.get_pixel(50, 50);
        assert!(centro[3] > 250 && centro[0] > 200 && centro[2] < 60, "la bola, opaca: {centro:?}");
        let _ = std::fs::remove_dir_all(&carpeta);
        let _ = std::fs::remove_file(png);
    }
}
