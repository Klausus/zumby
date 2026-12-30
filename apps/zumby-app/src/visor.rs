//! Visor de fotos propio (`ui/visor.slint`). Pulsar una foto de la conversación la abre aquí en
//! grande, ajustada a la ventana, también las pequeñas, que se agrandan hasta llenarla (se puede
//! desmarcar «Ampliar a la ventana» y se recuerda) y con zoom; con las flechas se pasa por las demás fotos cargadas de esa conversación.
//! «Abrir fuera» la abre con la aplicación del sistema y «Guardar como…» la copia donde se elija.
//!
//! Hay un solo visor: abrir otra foto cambia la que se ve. La foto se decodifica en otro hilo,
//! con el giro de su EXIF aplicado y reducida a [`LADO_MAXIMO`] como mucho (más no se aprecia y
//! una foto de 8000 px serían 256 MB). Si aún no está descargada, se pide al núcleo.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, SharedString};

use crate::{App, VentanaVisor};

/// Lado mayor con el que se decodifica una foto (4096² son 64 MB).
const LADO_MAXIMO: u32 = 4096;

/// Una foto de la conversación.
#[derive(Clone, Debug)]
pub struct Foto {
    /// Id del fichero en el servicio (para descargarlo).
    pub fichero: String,
    pub ruta: Option<PathBuf>,
    /// Quién la envió.
    pub autor: String,
    /// "Hoy a las 12:41".
    pub cuando: String,
    pub pie: String,
    /// Fecha del mensaje (segundos), para el nombre al guardarla.
    pub fecha: i64,
}

pub struct Visor {
    pub ventana: VentanaVisor,
    cuenta: RefCell<String>,
    fotos: RefCell<Vec<Foto>>,
    actual: Cell<usize>,
    /// Cada foto pedida lleva un número: lo que llega de una anterior se descarta.
    turno: Cell<u64>,
}

/// Abre el visor (o cambia la foto del que ya está abierto) en la foto `indice` de `fotos`.
pub fn abrir(app: &App, cuenta: &str, fotos: Vec<Foto>, indice: usize) {
    let existente = app.visor.borrow().clone();
    let visor = match existente {
        Some(v) => v,
        None => match Visor::crear() {
            Ok(v) => {
                v.ventana.set_ampliar(!app.prefs().visor_tamano_real);
                *app.visor.borrow_mut() = Some(v.clone());
                v
            }
            Err(e) => return eprintln!("[zumby] no se pudo abrir el visor de fotos: {e}"),
        },
    };
    *visor.cuenta.borrow_mut() = cuenta.to_string();
    *visor.fotos.borrow_mut() = fotos;
    visor.mostrar(app, indice);
    let w = visor.ventana.window();
    w.set_minimized(false);
    if let Err(e) = visor.ventana.show() {
        eprintln!("[zumby] no se pudo mostrar el visor: {e}");
    }
    crate::en_srgb(&visor.ventana);
}

/// Con el visor, si está abierto.
fn con(f: impl FnOnce(&App, &Rc<Visor>)) {
    let Some(app) = crate::APP.with(|a| a.borrow().clone()) else { return };
    let visor = app.visor.borrow().clone();
    if let Some(v) = visor {
        f(&app, &v);
    }
}

impl Visor {
    fn crear() -> Result<Rc<Self>, slint::PlatformError> {
        let ventana = VentanaVisor::new()?;
        crate::paquetes::vestir(&ventana);
        crate::fotos::vestir(&ventana);
        let v = Rc::new(Self {
            ventana,
            cuenta: RefCell::default(),
            fotos: RefCell::default(),
            actual: Cell::new(0),
            turno: Cell::new(0),
        });
        let w = &v.ventana;
        w.on_arrastrar(|| con(|_, v| crate::arrastrar(v.ventana.window())));
        w.on_minimizar(|| con(|_, v| v.ventana.window().set_minimized(true)));
        w.on_maximizar(|| con(|_, v| crate::alternar_maximizada(v.ventana.window())));
        w.on_cerrar(|| {
            con(|app, v| {
                let _ = v.ventana.hide();
                // Se suelta en otro momento: aquí aún se está dentro de su callback.
                let visor = app.visor.borrow_mut().take();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || drop(visor));
            })
        });
        w.on_anterior(|| con(|app, v| v.mostrar(app, v.actual.get().saturating_sub(1))));
        w.on_siguiente(|| con(|app, v| v.mostrar(app, v.actual.get() + 1)));
        w.on_guardar(|| con(|_, v| v.guardar()));
        w.on_ampliar_cambiado(|ampliar| {
            con(|app, _| {
                app.prefs.borrow_mut().visor_tamano_real = !ampliar;
                app.guardar_preferencias();
            })
        });
        w.on_abrir_sistema(|| {
            con(|_, v| {
                if let Some(ruta) = v.ruta_actual()
                    && let Err(e) = crate::abrir_con_sistema(&ruta)
                {
                    eprintln!("[zumby] no se pudo abrir {}: {e}", ruta.display());
                }
            })
        });
        Ok(v)
    }

    fn ruta_actual(&self) -> Option<PathBuf> {
        self.fotos.borrow().get(self.actual.get()).and_then(|f| f.ruta.clone())
    }

    /// Enseña la foto `i`: decodificándola o, si no está, descargándola primero.
    fn mostrar(&self, app: &App, i: usize) {
        let fotos = self.fotos.borrow();
        let Some(foto) = fotos.get(i) else { return };
        self.actual.set(i);
        let w = &self.ventana;
        w.set_titulo(foto.autor.as_str().into());
        w.set_subtitulo(foto.cuando.as_str().into());
        w.set_pie(foto.pie.as_str().into());
        // TODO(i18n): con Fluent (§9).
        w.set_posicion(if fotos.len() > 1 { format!("{} de {}", i + 1, fotos.len()).into() } else { "".into() });
        w.set_hay_anterior(i > 0);
        w.set_hay_siguiente(i + 1 < fotos.len());
        w.set_zoom(0.0);
        w.set_hay_foto(false);
        w.set_foto(Image::default());
        let turno = self.turno.get() + 1;
        self.turno.set(turno);
        match &foto.ruta {
            Some(ruta) => {
                w.set_estado("Cargando…".into());
                decodificar(ruta.clone(), turno);
            }
            None => {
                w.set_estado("Descargando…".into());
                app.nucleo.descargar(&self.cuenta.borrow(), &foto.fichero);
            }
        }
    }

    /// Ha terminado una descarga de `cuenta` (por `Aviso::Descargado`).
    pub fn descargado(&self, cuenta: &str, fichero: &str, ruta: &Result<PathBuf, String>) {
        if *self.cuenta.borrow() != cuenta {
            return;
        }
        let mut es_la_actual = false;
        for (i, f) in self.fotos.borrow_mut().iter_mut().enumerate() {
            if f.fichero == fichero {
                f.ruta = ruta.as_ref().ok().cloned();
                es_la_actual |= i == self.actual.get();
            }
        }
        if !es_la_actual {
            return;
        }
        match ruta {
            Ok(r) => {
                self.ventana.set_estado("Cargando…".into());
                decodificar(r.clone(), self.turno.get());
            }
            Err(_) => self.ventana.set_estado("No se pudo descargar la foto".into()),
        }
    }

    /// Ha llegado la foto decodificada (o el error).
    fn lista(&self, turno: u64, foto: Result<SharedPixelBuffer<Rgba8Pixel>, String>) {
        if turno != self.turno.get() {
            return; // Ya se está viendo otra.
        }
        match foto {
            Ok(buffer) => {
                self.ventana.set_foto(Image::from_rgba8(buffer));
                self.ventana.set_hay_foto(true);
                self.ventana.set_estado(SharedString::new());
            }
            Err(e) => {
                eprintln!("[zumby] no se pudo abrir la foto: {e}");
                self.ventana.set_estado("No se pudo abrir la foto".into());
            }
        }
    }

    /// «Guardar como…»: copia el fichero donde diga el usuario.
    fn guardar(&self) {
        let fotos = self.fotos.borrow();
        let Some(foto) = fotos.get(self.actual.get()) else { return };
        let Some(ruta) = foto.ruta.clone() else { return };
        let nombre = nombre_para_guardar(&ruta, foto.fecha);
        drop(fotos);
        // TODO(i18n): con Fluent (§9).
        let Some(destino) = rfd::FileDialog::new().set_title("Guardar la foto").set_file_name(nombre).save_file()
        else {
            return;
        };
        if let Err(e) = std::fs::copy(&ruta, &destino) {
            eprintln!("[zumby] no se pudo guardar la foto en {}: {e}", destino.display());
            self.ventana.set_estado(format!("No se pudo guardar: {e}").into());
        }
    }
}

/// "foto 2026-12-14 12.41.jpg" (la extensión, la del fichero).
fn nombre_para_guardar(ruta: &Path, fecha: i64) -> String {
    use chrono::TimeZone;
    let extension = ruta.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_else(|| "jpg".into());
    let cuando = chrono::Local.timestamp_opt(fecha, 0).single().map(|t| t.format("%Y-%m-%d %H.%M").to_string());
    match cuando {
        Some(c) => format!("foto {c}.{extension}"),
        None => format!("foto.{extension}"),
    }
}

/// Decodifica en otro hilo y la entrega al visor.
fn decodificar(ruta: PathBuf, turno: u64) {
    let lanzado = std::thread::Builder::new().name("zumby-visor".into()).spawn(move || {
        let foto = cargar(&ruta);
        let _ = slint::invoke_from_event_loop(move || con(|_, v| v.lista(turno, foto)));
    });
    if let Err(e) = lanzado {
        eprintln!("[zumby] no se pudo crear el hilo del visor: {e}");
    }
}

/// La foto, con su giro (EXIF).
pub fn leer(ruta: &Path) -> Result<image::DynamicImage, String> {
    use image::ImageDecoder;
    let lector = image::ImageReader::open(ruta).and_then(|l| l.with_guessed_format()).map_err(|e| e.to_string())?;
    let mut decodificador = lector.into_decoder().map_err(|e| e.to_string())?;
    let giro = decodificador.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut imagen = image::DynamicImage::from_decoder(decodificador).map_err(|e| e.to_string())?;
    imagen.apply_orientation(giro);
    Ok(imagen)
}

/// La foto con su giro (EXIF) y reducida a `LADO_MAXIMO` como mucho.
pub fn cargar(ruta: &Path) -> Result<SharedPixelBuffer<Rgba8Pixel>, String> {
    let mut imagen = leer(ruta)?;
    if imagen.width().max(imagen.height()) > LADO_MAXIMO {
        imagen = imagen.resize(LADO_MAXIMO, LADO_MAXIMO, image::imageops::FilterType::Triangle);
    }
    let rgba = imagen.into_rgba8();
    Ok(SharedPixelBuffer::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nombre_al_guardar() {
        let nombre = nombre_para_guardar(Path::new("/datos/fotos/5_1234.JPG"), 1_765_000_000);
        assert!(nombre.starts_with("foto 2025-12-") && nombre.ends_with(".jpg"), "{nombre}");
        assert_eq!(nombre_para_guardar(Path::new("sin-extension"), 0).rsplit('.').next(), Some("jpg"));
    }

    #[test]
    fn las_fotos_enormes_se_reducen() {
        let ruta = std::env::temp_dir().join(format!("zumby-visor-{}.png", std::process::id()));
        image::RgbaImage::from_pixel(5000, 100, image::Rgba([10, 20, 30, 255])).save(&ruta).unwrap();
        let foto = cargar(&ruta).unwrap();
        assert_eq!((foto.width(), foto.height()), (4096, 82));
        let _ = std::fs::remove_file(ruta);
        assert!(cargar(Path::new("/no/existe.jpg")).is_err());
    }
}
