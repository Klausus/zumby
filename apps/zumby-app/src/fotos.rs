//! Fotos de perfil: tuyas, de los chats y de los participantes de los grupos.
//!
//! La interfaz las pide al dibujarlas (el global `Fotos` de `comunes.slint`), así que solo se bajan
//! las que se ven. Mientras no llegan, o si no hay, se ven las iniciales. Se decodifican en otro
//! hilo, al tamaño justo y con las esquinas ya redondeadas.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Global, Image, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode};

use crate::Fotos;

/// Si no se pudo bajar, se vuelve a pedir pasado este rato.
const OTRA_VEZ: Duration = Duration::from_secs(60);
/// Imágenes decodificadas en memoria (unos 20 KB cada una; las grandes, 130).
const MAXIMO: usize = 500;

/// Tamaño y radio de las esquinas, en píxeles de la pantalla.
type Medida = (u32, u32);

enum Fichero {
    Pedido,
    Esta(PathBuf),
    NoTiene,
    Fallo(Instant),
}

struct Peticion {
    clave: String,
    medida: Medida,
    ruta: PathBuf,
}

#[derive(Default)]
struct Estado {
    ficheros: HashMap<String, Fichero>,
    /// `None`: decodificándose, o el fichero no vale.
    imagenes: HashMap<(String, Medida), Option<Image>>,
    version: i32,
    /// Avisa a cada ventana de que hay fotos nuevas. `false`: ya no existe.
    ventanas: Vec<Box<dyn Fn(i32) -> bool>>,
    hilo: Option<mpsc::Sender<Peticion>>,
    aviso: Timer,
}

thread_local! {
    static ESTADO: RefCell<Estado> = RefCell::default();
}

/// Lo que la interfaz usa para pedir una foto: la cuenta y el id del fichero en su módulo.
pub fn clave(cuenta: &str, foto: Option<&str>) -> SharedString {
    foto.map(|f| format!("{cuenta}/{f}")).unwrap_or_default().into()
}

/// Prepara una ventana. Cada una tiene su propio `Fotos`: llamarla al crearla.
pub fn vestir<C>(ventana: &C)
where
    C: ComponentHandle + 'static,
    for<'a> Fotos<'a>: Global<'a, C>,
{
    let f = ventana.global::<Fotos>();
    let debil = ventana.as_weak();
    f.on_imagen(move |clave, lado, radio, _| {
        let escala = debil.upgrade().map_or(1.0, |v| v.window().scale_factor());
        let medida = ((lado * escala).round().max(0.0) as u32, (radio * escala).round().max(0.0) as u32);
        imagen(&clave, medida)
    });
    let debil = ventana.as_weak();
    ESTADO.with_borrow_mut(|e| {
        f.set_version(e.version);
        e.ventanas
            .push(Box::new(move |version| debil.upgrade().map(|v| v.global::<Fotos>().set_version(version)).is_some()));
    });
}

fn imagen(clave: &str, medida: Medida) -> Image {
    if clave.is_empty() || medida.0 == 0 {
        return Image::default();
    }
    let pedir = ESTADO.with_borrow_mut(|e| {
        if let Some(i) = e.imagenes.get(&(clave.to_string(), medida)) {
            return Err(i.clone().unwrap_or_default());
        }
        match e.ficheros.get(clave) {
            Some(Fichero::Esta(ruta)) => {
                let p = Peticion { clave: clave.into(), medida, ruta: ruta.clone() };
                if e.imagenes.len() >= MAXIMO {
                    e.imagenes.clear();
                }
                e.imagenes.insert((clave.into(), medida), None);
                let _ = e.hilo.get_or_insert_with(hilo).send(p);
                Err(Image::default())
            }
            Some(Fichero::Pedido | Fichero::NoTiene) => Err(Image::default()),
            Some(Fichero::Fallo(cuando)) if cuando.elapsed() < OTRA_VEZ => Err(Image::default()),
            _ => Ok(()),
        }
    });
    if let Err(imagen) = pedir {
        return imagen;
    }
    let app = crate::APP.with(|a| a.borrow().clone());
    if let (Some(app), Some((cuenta, fichero))) = (app, clave.split_once('/')) {
        ESTADO.with_borrow_mut(|e| e.ficheros.insert(clave.into(), Fichero::Pedido));
        app.nucleo.descargar(cuenta, fichero);
    }
    Image::default()
}

/// Ha llegado un fichero (o ha fallado). `true`: era una foto de perfil.
pub fn descargado(cuenta: &str, fichero: &str, ruta: &Result<PathBuf, String>) -> bool {
    ESTADO.with_borrow_mut(|e| {
        let Some(f) = e.ficheros.get_mut(&format!("{cuenta}/{fichero}")) else { return false };
        *f = match ruta {
            Ok(r) if r.as_os_str().is_empty() => Fichero::NoTiene,
            Ok(r) => Fichero::Esta(r.clone()),
            Err(_) => Fichero::Fallo(Instant::now()),
        };
        true
    }) && {
        avisar();
        true
    }
}

/// La cuenta vuelve a estar conectada: lo que falló sin conexión se pide otra vez.
pub fn reintentar(cuenta: &str) {
    let suya = |clave: &str| clave.split_once('/').is_some_and(|(c, _)| c == cuenta);
    ESTADO.with_borrow_mut(|e| e.ficheros.retain(|k, f| !(suya(k) && matches!(f, Fichero::Fallo(_)))));
    avisar();
}

/// Repinta las fotos. Suelen llegar muchas seguidas: se espera un poco para juntarlas.
fn avisar() {
    ESTADO.with_borrow(|e| {
        if e.aviso.running() {
            return;
        }
        e.aviso.start(TimerMode::SingleShot, Duration::from_millis(60), || {
            // Fuera del préstamo: al cambiar la versión, las ventanas piden las imágenes.
            let (version, ventanas) = ESTADO.with_borrow_mut(|e| {
                e.version += 1;
                (e.version, std::mem::take(&mut e.ventanas))
            });
            let quedan: Vec<_> = ventanas.into_iter().filter(|v| v(version)).collect();
            ESTADO.with_borrow_mut(|e| e.ventanas.extend(quedan));
        });
    });
}

fn hilo() -> mpsc::Sender<Peticion> {
    let (tx, rx) = mpsc::channel::<Peticion>();
    let _ = std::thread::Builder::new().name("fotos".into()).spawn(move || {
        for p in rx {
            let Some(pixeles) = decodificar(&p.ruta, p.medida) else {
                eprintln!("[zumby] una foto de perfil no se puede leer");
                continue;
            };
            let _ = slint::invoke_from_event_loop(move || {
                ESTADO.with_borrow_mut(|e| {
                    e.imagenes.insert((p.clave, p.medida), Some(Image::from_rgba8(pixeles)));
                });
                avisar();
            });
        }
    });
    tx
}

/// Cuadrada (el centro de la foto) y con las esquinas redondeadas.
fn decodificar(ruta: &Path, (lado, radio): Medida) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let mut lector = image::ImageReader::open(ruta).ok()?.with_guessed_format().ok()?;
    let mut limites = image::Limits::default();
    limites.max_image_width = Some(8192);
    limites.max_image_height = Some(8192);
    limites.max_alloc = Some(256 * 1024 * 1024);
    lector.limits(limites);
    let foto = lector.decode().ok()?;
    let mut foto = foto.resize_to_fill(lado, lado, image::imageops::FilterType::CatmullRom).to_rgba8();
    for (x, y, p) in foto.enumerate_pixels_mut() {
        p.0[3] = (f32::from(p.0[3]) * dentro(x, y, lado, radio)).round() as u8;
    }
    Some(SharedPixelBuffer::clone_from_slice(foto.as_raw(), lado, lado))
}

/// Qué parte de un píxel queda dentro del cuadrado redondeado (de 0 a 1).
fn dentro(x: u32, y: u32, lado: u32, radio: u32) -> f32 {
    if radio == 0 {
        return 1.0;
    }
    let (lado, radio) = (lado as f32, (radio as f32).min(lado as f32 / 2.0));
    // Distancia hacia fuera desde el centro de la esquina más cercana.
    let fuera = |v: u32| {
        let v = v as f32 + 0.5;
        (radio - v).max(v - (lado - radio)).max(0.0)
    };
    (radio - fuera(x).hypot(fuera(y)) + 0.5).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esquinas_redondeadas() {
        // Un círculo de 40 píxeles: las esquinas fuera, el centro y los lados dentro.
        assert_eq!(dentro(0, 0, 40, 20), 0.0);
        assert_eq!(dentro(39, 39, 40, 20), 0.0);
        assert_eq!(dentro(20, 20, 40, 20), 1.0);
        assert!(dentro(20, 0, 40, 20) > 0.9);
        // Con poco radio, solo la punta.
        assert!(dentro(0, 0, 100, 8) < 0.1);
        assert_eq!(dentro(8, 0, 100, 8), 1.0);
        // Sin radio no se toca nada.
        assert_eq!(dentro(0, 0, 10, 0), 1.0);
    }

    #[test]
    fn cuadrada_y_al_tamano() {
        let ruta = std::env::temp_dir().join(format!("zumby-foto-{}.png", std::process::id()));
        image::RgbImage::from_pixel(90, 60, image::Rgb([200, 10, 10])).save(&ruta).unwrap();
        let p = decodificar(&ruta, (32, 16)).unwrap();
        assert_eq!((p.width(), p.height()), (32, 32));
        assert_eq!(p.as_slice()[0].a, 0);
        let centro = p.as_slice()[16 * 32 + 16];
        assert_eq!((centro.a, centro.r > 190), (255, true));
        let _ = std::fs::remove_file(&ruta);
    }
}
