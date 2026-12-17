//! Decodificar imágenes fuera del hilo de la interfaz (CLAUDE.md §5: se decodifican al
//! aparecer en pantalla).
//!
//! Cada imagen se reduce al tamaño en que se muestra (por la escala de la pantalla): una foto de
//! 1280 px se queda en lo que ocupa su hueco, no en 6 MB de píxeles. Los stickers WebP animados
//! se decodifican con todos sus fotogramas (también reducidos). De un vídeo (MP4/MOV) se saca
//! un fotograma (`fotograma.rs`).

use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use image::codecs::webp::WebPDecoder;
use image::{AnimationDecoder, DynamicImage, RgbaImage};
use slint::{Rgba8Pixel, SharedPixelBuffer};

/// Máximo de fotogramas que se guardan de una animación, y de memoria entre todos ellos: un
/// sticker de 280×280 px ocupa 300 KB por fotograma.
const MAX_FOTOGRAMAS: usize = 150;
const MAX_BYTES_ANIMACION: usize = 12 << 20;

pub struct Peticion {
    pub cuenta: String,
    pub chat: String,
    /// Id del mensaje.
    pub id: String,
    pub ruta: PathBuf,
    /// Lado máximo en píxeles físicos.
    pub lado: u32,
    /// Si es un sticker WebP, se miran sus fotogramas.
    pub animable: bool,
}

pub enum Decodificada {
    Fija(SharedPixelBuffer<Rgba8Pixel>),
    Animada { fotogramas: Vec<SharedPixelBuffer<Rgba8Pixel>>, retardo: Duration },
}

/// Lanza el hilo. Cada resultado se entrega en el hilo de la interfaz a `App::imagen_lista`.
/// `fotogramas` es la carpeta donde se guardan los fotogramas sacados de los vídeos.
pub fn hilo(fotogramas: PathBuf) -> mpsc::Sender<Peticion> {
    let (tx, rx) = mpsc::channel::<Peticion>();
    std::thread::Builder::new()
        .name("zumby-imagenes".into())
        .spawn(move || {
            for p in rx {
                let resultado = decodificar(&p, &fotogramas).map_err(|e| e.to_string());
                if let Err(e) = &resultado {
                    eprintln!("[zumby] no se pudo decodificar {}: {e}", p.ruta.display());
                }
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = crate::APP.with(|a| a.borrow().clone()) {
                        app.imagen_lista(&p.cuenta, &p.chat, &p.id, resultado.ok());
                    }
                });
            }
        })
        .expect("no se pudo crear el hilo de imágenes");
    tx
}

fn decodificar(p: &Peticion, fotogramas: &std::path::Path) -> Result<Decodificada, Box<dyn std::error::Error>> {
    // La miniatura de un vídeo que no vino como imagen: un fotograma.
    if crate::fotograma::es_video(&p.ruta) {
        let imagen = crate::fotograma::miniatura(&p.ruta, p.lado, fotogramas)?;
        return Ok(Decodificada::Fija(a_buffer(&reducir(DynamicImage::ImageRgba8(imagen), p.lado))));
    }
    // Si un sticker no resulta ser WebP, se lee como imagen normal (adivinando el formato).
    if p.animable
        && let Ok(decodificador) = WebPDecoder::new(BufReader::new(File::open(&p.ruta)?))
        && decodificador.has_animation()
    {
        let mut fotogramas = Vec::new();
        let mut retardo = Duration::from_millis(50);
        let mut bytes = 0;
        for fotograma in decodificador.into_frames().take(MAX_FOTOGRAMAS) {
            if bytes > MAX_BYTES_ANIMACION {
                break;
            }
            let fotograma = fotograma?;
            let (num, den) = fotograma.delay().numer_denom_ms();
            if den != 0 && num != 0 {
                retardo = Duration::from_millis(u64::from(num / den).max(16));
            }
            let buffer = a_buffer(&reducir(DynamicImage::ImageRgba8(fotograma.into_buffer()), p.lado));
            bytes += buffer.as_bytes().len();
            fotogramas.push(buffer);
        }
        if !fotogramas.is_empty() {
            return Ok(Decodificada::Animada { fotogramas, retardo });
        }
    }
    let imagen = image::ImageReader::open(&p.ruta)?.with_guessed_format()?.decode()?;
    Ok(Decodificada::Fija(a_buffer(&reducir(imagen, p.lado))))
}

fn reducir(imagen: DynamicImage, lado: u32) -> RgbaImage {
    if imagen.width().max(imagen.height()) > lado { imagen.thumbnail(lado, lado) } else { imagen }.to_rgba8()
}

fn a_buffer(imagen: &RgbaImage) -> SharedPixelBuffer<Rgba8Pixel> {
    SharedPixelBuffer::clone_from_slice(imagen.as_raw(), imagen.width(), imagen.height())
}
