//! Enviar multimedia desde la conversación: adjuntar ficheros (con el botón o arrastrándolos a la
//! ventana) y grabar notas de voz (§7).
//!
//! - Los adjuntos se preparan debajo de la barra del cuadro de escribir, con su miniatura, y se
//!   envían con «Enviar». El texto que haya va como pie del primero.
//! - JPEG, PNG y WebP de hasta 10 MB van como foto (el servicio la comprime); MP4, M4V y MOV,
//!   como vídeo, con su duración, medidas y una miniatura que saca el sistema (si no se puede
//!   leer, como documento); los GIF de hasta 20 MB, como animación (se animan solos, sin abrir un
//!   reproductor); los audios, como audio; lo demás, como documento.
//! - El núcleo copia cada fichero a la carpeta de la cuenta y llama a `send_media`. Mientras,
//!   debajo de los mensajes sale «Enviando…»; si falla, el error en rojo.
//! - La nota de voz se graba con `grabar.rs`, se codifica en otro hilo y se guarda directamente en
//!   la carpeta de la cuenta (así el núcleo no la copia).

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use slint::{ComponentHandle, Image, ModelRc, SharedString, Timer, TimerMode, VecModel};
use zumby_core::nucleo::Saliente;
use zumby_core::protocolo::{FormattedText, MediaKind};

use crate::conversacion::Conversacion;
use crate::grabar::{self, Grabacion};
use crate::medios::{Decodificada, Peticion};
use crate::{Adjunto, App};

/// Telegram no admite ficheros más grandes (4 GB con Premium).
const MAXIMO_FICHERO: u64 = 2 * 1024 * 1024 * 1024;
/// Las fotos más grandes van como documento (límite de Telegram para fotos).
const MAXIMO_FOTO: u64 = 10 * 1024 * 1024;
/// Los GIF más grandes van como documento (como al recibirlos, `MAX_ANIMACION`).
const MAXIMO_GIF: u64 = 20 * 1024 * 1024;
/// Lado de la miniatura que se manda con un vídeo (Telegram pide 320 px como mucho).
const LADO_MINIATURA_VIDEO: u32 = 320;
/// Adjuntos a la vez.
const MAXIMO_ADJUNTOS: usize = 10;
/// Lado de la miniatura, en píxeles físicos (36 px lógicos en pantallas de doble densidad).
const LADO_MINIATURA: u32 = 72;

/// Un fichero preparado para enviar.
struct Preparado {
    ruta: PathBuf,
    tipo: MediaKind,
    nombre: String,
    tamano: u64,
    ancho: Option<u32>,
    alto: Option<u32>,
    mime: Option<String>,
    miniatura: Option<Image>,
    /// Duración de un audio o un vídeo.
    segundos: u32,
}

#[derive(Default)]
pub struct Envio {
    adjuntos: RefCell<Vec<Preparado>>,
    grabacion: RefCell<Option<Grabacion>>,
    reloj: Rc<Timer>,
    /// Envíos en marcha (hasta que el núcleo contesta con `Aviso::Enviado`).
    en_marcha: Cell<u32>,
    borrar_aviso: Timer,
}

impl Envio {
    /// «Adjuntar»: el selector de ficheros del sistema (se pueden elegir varios).
    pub fn elegir(&self, c: &Conversacion, app: &App) {
        // TODO(i18n): con Fluent (§9).
        let Some(rutas) = rfd::FileDialog::new().set_title("Adjuntar").pick_files() else { return };
        for ruta in rutas {
            self.anadir(c, app, &ruta);
        }
    }

    /// Prepara un fichero (elegido o soltado sobre la ventana).
    pub fn anadir(&self, c: &Conversacion, app: &App, ruta: &Path) {
        // TODO(i18n): con Fluent (§9).
        if self.grabacion.borrow().is_some() {
            return;
        }
        let nombre = ruta.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let tamano = match std::fs::metadata(ruta) {
            Ok(m) if m.is_file() => m.len(),
            Ok(_) => {
                return self.avisar(c, format!("«{nombre}» es una carpeta: solo se pueden enviar ficheros."), true);
            }
            Err(e) => return self.avisar(c, format!("No se puede leer «{nombre}»: {e}"), true),
        };
        if tamano == 0 {
            return self.avisar(c, format!("«{nombre}» está vacío."), true);
        }
        if tamano > MAXIMO_FICHERO {
            return self.avisar(c, format!("«{nombre}» es demasiado grande (el máximo son 2 GB)."), true);
        }
        if self.adjuntos.borrow().len() >= MAXIMO_ADJUNTOS {
            return self.avisar(c, format!("Como mucho {MAXIMO_ADJUNTOS} ficheros a la vez."), true);
        }
        if self.adjuntos.borrow().iter().any(|a| a.ruta == ruta) {
            return;
        }
        let (mut tipo, mut mime) = clasificar(ruta, tamano);
        // Un audio que no se puede leer (o de un formato raro) va como documento.
        let mut segundos = 0;
        if tipo == MediaKind::Audio {
            match crate::sonido::duracion_audio(ruta) {
                Some(d) => segundos = d.as_secs_f64().round() as u32,
                None => (tipo, mime) = (MediaKind::Document, None),
            }
        }
        let (mut ancho, mut alto) = (None, None);
        match tipo {
            MediaKind::Photo | MediaKind::Animation => {
                (ancho, alto) = image::image_dimensions(ruta).map_or((None, None), |(a, b)| (Some(a), Some(b)));
            }
            // Un vídeo que el sistema no sabe leer va como documento.
            MediaKind::Video => match crate::fotograma::datos_video(ruta) {
                Some(d) => (segundos, ancho, alto) = (d.segundos, Some(d.ancho), Some(d.alto)),
                None => (tipo, mime) = (MediaKind::Document, None),
            },
            _ => {}
        }
        if matches!(tipo, MediaKind::Photo | MediaKind::Video | MediaKind::Animation) {
            let _ = app.imagenes.send(Peticion {
                cuenta: c.cuenta.clone(),
                chat: c.chat.clone(),
                id: id_miniatura(ruta),
                ruta: ruta.to_path_buf(),
                lado: LADO_MINIATURA,
            });
        }
        self.adjuntos.borrow_mut().push(Preparado {
            ruta: ruta.to_path_buf(),
            tipo,
            nombre,
            tamano,
            ancho,
            alto,
            mime,
            miniatura: None,
            segundos,
        });
        self.limpiar_aviso(c);
        self.pintar(c);
        c.ventana.invoke_enfocar_entrada();
    }

    pub fn quitar(&self, c: &Conversacion, i: usize) {
        if i < self.adjuntos.borrow().len() {
            self.adjuntos.borrow_mut().remove(i);
            self.pintar(c);
        }
    }

    /// Ha llegado la miniatura de un adjunto (por `App::imagen_lista`).
    pub fn miniatura(&self, c: &Conversacion, id: &str, imagen: Option<Decodificada>) {
        let Some(ruta) = id.strip_prefix("adjunto:") else { return };
        if let Some(Decodificada::Fija(b)) = imagen
            && let Some(a) = self.adjuntos.borrow_mut().iter_mut().find(|a| a.ruta.as_os_str() == ruta)
        {
            a.miniatura = Some(Image::from_rgba8(b));
        }
        self.pintar(c);
    }

    pub fn hay_adjuntos(&self) -> bool {
        !self.adjuntos.borrow().is_empty()
    }

    /// «Enviar» con adjuntos: cada uno es un mensaje y el texto va como pie del primero.
    pub fn enviar(&self, c: &Conversacion, app: &App, texto: &str) {
        let adjuntos = std::mem::take(&mut *self.adjuntos.borrow_mut());
        let total = adjuntos.len();
        let carpeta = app.datos.join("cuentas").join(&c.cuenta).join("enviados");
        // Si se está respondiendo, responde el primero (el que lleva el texto).
        let mut respuesta = c.tomar_respuesta();
        for (i, a) in adjuntos.into_iter().enumerate() {
            let pie = if i == 0 { crate::emoticonos::enviar(texto) } else { FormattedText::default() };
            // La miniatura del vídeo (~25 ms), directamente en la carpeta de la cuenta. Sin ella
            // se envía igual.
            let miniatura = (a.tipo == MediaKind::Video).then(|| miniatura_video(&a.ruta, &carpeta)).flatten();
            let saliente = Saliente {
                tipo: a.tipo,
                origen: a.ruta,
                pie,
                duracion: a.segundos,
                onda: None,
                ancho: a.ancho,
                alto: a.alto,
                mime: a.mime,
                miniatura,
                respuesta: respuesta.take(),
            };
            app.nucleo.enviar_medio(&c.cuenta, &c.chat, saliente);
            self.empieza(c, if total == 1 { Some(&a.nombre) } else { None });
        }
        self.pintar(c);
    }

    /// «Nota de voz»: empieza a grabar.
    pub fn grabar(&self, c: &Rc<Conversacion>) {
        if self.grabacion.borrow().is_some() || self.hay_adjuntos() {
            return;
        }
        match Grabacion::empezar() {
            Ok(g) => *self.grabacion.borrow_mut() = Some(g),
            Err(e) => return self.avisar(c, e, true),
        }
        self.limpiar_aviso(c);
        c.ventana.set_grabando(true);
        c.ventana.set_tiempo_grabacion("0:00".into());
        c.ventana.set_nivel_grabacion(0.0);
        // El tiempo y el medidor, 10 veces por segundo (solo mientras se graba).
        let debil = Rc::downgrade(c);
        self.reloj.start(TimerMode::Repeated, Duration::from_millis(100), move || {
            let Some(c) = debil.upgrade() else { return };
            let (segundos, nivel) = match c.envio.grabacion.borrow().as_ref() {
                Some(g) => (g.segundos(), g.nivel()),
                None => return,
            };
            c.ventana.set_tiempo_grabacion(minutos(segundos).into());
            c.ventana.set_nivel_grabacion(nivel);
            if segundos >= grabar::MAXIMO_SEGUNDOS {
                let c2 = c.clone();
                Timer::single_shot(Duration::ZERO, move || {
                    if let Some(app) = crate::APP.with(|a| a.borrow().clone()) {
                        c2.envio.terminar_grabacion(&c2, &app);
                    }
                });
            }
        });
    }

    /// «Cancelar»: se tira lo grabado.
    pub fn cancelar(&self, c: &Conversacion) {
        self.reloj.stop();
        drop(self.grabacion.borrow_mut().take());
        c.ventana.set_grabando(false);
        c.ventana.invoke_enfocar_entrada();
    }

    /// «Enviar nota»: para el micrófono, codifica en otro hilo y la envía.
    pub fn terminar_grabacion(&self, c: &Conversacion, app: &App) {
        self.reloj.stop();
        let Some(g) = self.grabacion.borrow_mut().take() else { return };
        c.ventana.set_grabando(false);
        c.ventana.invoke_enfocar_entrada();
        let (muestras, frecuencia) = g.terminar();
        let carpeta = app.datos.join("cuentas").join(&c.cuenta).join("enviados");
        let marca = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let ruta = carpeta.join(format!("nota-{marca}.ogg"));
        let (cuenta, chat) = (c.cuenta.clone(), c.chat.clone());
        // TODO(i18n): con Fluent (§9).
        self.avisar(c, "Preparando la nota de voz…".into(), false);
        let hilo = std::thread::Builder::new().name("zumby-nota".into()).spawn(move || {
            let nota = std::fs::create_dir_all(&carpeta)
                .map_err(|e| format!("No se pudo guardar la nota: {e}"))
                .and_then(|()| grabar::codificar(&muestras, frecuencia, &ruta));
            let _ = slint::invoke_from_event_loop(move || nota_lista(&cuenta, &chat, nota));
        });
        if let Err(e) = hilo {
            self.avisar(c, format!("No se pudo preparar la nota: {e}"), true);
        }
    }

    /// Se quita de la ventana (otra pestaña del modo lite, o se cierra): una grabación a medias
    /// se tira.
    pub fn soltar(&self, c: &Conversacion) {
        if self.grabacion.borrow().is_some() {
            self.cancelar(c);
        }
    }

    /// El núcleo ha terminado un envío.
    pub fn terminado(&self, c: &Conversacion, error: Option<&str>) {
        self.en_marcha.set(self.en_marcha.get().saturating_sub(1));
        match error {
            // TODO(i18n): con Fluent (§9).
            Some(e) => self.avisar(c, format!("No se pudo enviar: {e}"), true),
            None if self.en_marcha.get() == 0 => self.limpiar_aviso(c),
            None => self.pintar_en_marcha(c, None),
        }
    }

    fn empieza(&self, c: &Conversacion, nombre: Option<&str>) {
        self.en_marcha.set(self.en_marcha.get() + 1);
        self.pintar_en_marcha(c, nombre);
    }

    fn pintar_en_marcha(&self, c: &Conversacion, nombre: Option<&str>) {
        // TODO(i18n): con Fluent (§9).
        let texto = match (self.en_marcha.get(), nombre) {
            (0, _) => return,
            (1, Some(n)) => format!("Enviando «{n}»…"),
            (1, None) => "Enviando 1 fichero…".into(),
            (n, _) => format!("Enviando {n} ficheros…"),
        };
        self.borrar_aviso.stop();
        c.ventana.set_error_envio(false);
        c.ventana.set_estado_envio(texto.into());
    }

    /// La línea de debajo de los mensajes. Los errores se borran solos a los 10 s.
    pub fn avisar(&self, c: &Conversacion, texto: String, error: bool) {
        c.ventana.set_estado_envio(texto.into());
        c.ventana.set_error_envio(error);
        if error {
            let v = c.ventana.as_weak();
            self.borrar_aviso.start(TimerMode::SingleShot, Duration::from_secs(10), move || {
                if let Some(v) = v.upgrade() {
                    v.set_estado_envio(SharedString::new());
                    v.set_error_envio(false);
                }
            });
        } else {
            self.borrar_aviso.stop();
        }
    }

    /// Un aviso que no es un error y se va solo. Vacío, quita el que haya.
    pub fn avisar_un_rato(&self, c: &Conversacion, texto: String, cuanto: Duration) {
        self.avisar(c, texto.clone(), false);
        if texto.is_empty() {
            return self.limpiar_aviso(c);
        }
        let v = c.ventana.as_weak();
        self.borrar_aviso.start(TimerMode::SingleShot, cuanto, move || {
            if let Some(v) = v.upgrade() {
                v.set_estado_envio(SharedString::new());
            }
        });
    }

    fn limpiar_aviso(&self, c: &Conversacion) {
        self.borrar_aviso.stop();
        if self.en_marcha.get() == 0 {
            c.ventana.set_estado_envio(SharedString::new());
            c.ventana.set_error_envio(false);
        } else {
            self.pintar_en_marcha(c, None);
        }
    }

    fn pintar(&self, c: &Conversacion) {
        let filas: Vec<Adjunto> = self
            .adjuntos
            .borrow()
            .iter()
            .map(|a| Adjunto {
                nombre: a.nombre.as_str().into(),
                detalle: format!("{} · {}", crate::conversacion::tamano(a.tamano), tipo_texto(a.tipo)).into(),
                miniatura: a.miniatura.clone().unwrap_or_default(),
                imagen: a.miniatura.is_some(),
            })
            .collect();
        c.ventana.set_adjuntos(ModelRc::new(VecModel::from(filas)));
    }
}

/// La nota está codificada (o falló): se envía aunque se haya cerrado la conversación.
fn nota_lista(cuenta: &str, chat: &str, nota: Result<grabar::Nota, String>) {
    let Some(app) = crate::APP.with(|a| a.borrow().clone()) else { return };
    let c = app.conversaciones.borrow().get(&(cuenta.to_string(), chat.to_string())).cloned();
    match nota {
        Ok(nota) => {
            let saliente = Saliente {
                tipo: MediaKind::Voice,
                origen: nota.ruta,
                pie: FormattedText::default(),
                duracion: nota.segundos,
                onda: Some(nota.onda),
                ancho: None,
                alto: None,
                mime: Some("audio/ogg".into()),
                miniatura: None,
                respuesta: c.as_ref().and_then(|c| c.tomar_respuesta()),
            };
            app.nucleo.enviar_medio(cuenta, chat, saliente);
            if let Some(c) = c {
                c.envio.empieza(&c, Some("nota de voz"));
            }
        }
        Err(e) => match c {
            Some(c) => c.envio.avisar(&c, e, true),
            None => eprintln!("[zumby] {cuenta}: no se pudo enviar la nota: {e}"),
        },
    }
}

/// Saca la miniatura de un vídeo para mandarla con él.
fn miniatura_video(video: &Path, carpeta: &Path) -> Option<PathBuf> {
    let marca = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let destino = carpeta.join(format!("miniatura-{marca}.jpg"));
    let hecha = std::fs::create_dir_all(carpeta)
        .map_err(|e| e.to_string())
        .and_then(|()| crate::fotograma::guardar_miniatura(video, LADO_MINIATURA_VIDEO, &destino));
    match hecha {
        Ok(()) => Some(destino),
        Err(e) => {
            eprintln!("[zumby] sin miniatura para {}: {e}", video.display());
            None
        }
    }
}

/// Audios que Zumby sabe reproducir (y que se envían como audio).
pub const EXTENSIONES_AUDIO: &[&str] = &["mp3", "m4a", "aac", "ogg", "oga", "opus", "flac", "wav", "aif", "aiff"];

/// Qué se envía (foto, vídeo, animación, audio o documento) y su tipo MIME si se sabe.
fn clasificar(ruta: &Path, tamano: u64) -> (MediaKind, Option<String>) {
    let extension = ruta.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let foto = match extension.as_str() {
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "webp" => Some("image/webp"),
        _ => None,
    };
    if let Some(m) = foto
        && tamano <= MAXIMO_FOTO
    {
        return (MediaKind::Photo, Some(m.into()));
    }
    match extension.as_str() {
        "mp4" | "m4v" => return (MediaKind::Video, Some("video/mp4".into())),
        "mov" => return (MediaKind::Video, Some("video/quicktime".into())),
        "gif" if tamano <= MAXIMO_GIF => return (MediaKind::Animation, Some("image/gif".into())),
        _ => {}
    }
    let audio = match extension.as_str() {
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "aif" | "aiff" => "audio/aiff",
        _ => return (MediaKind::Document, None),
    };
    (MediaKind::Audio, Some(audio.into()))
}

fn id_miniatura(ruta: &Path) -> String {
    format!("adjunto:{}", ruta.display())
}

/// TODO(i18n): con Fluent (§9).
fn tipo_texto(tipo: MediaKind) -> &'static str {
    match tipo {
        MediaKind::Photo => "foto",
        MediaKind::Video => "vídeo",
        MediaKind::Voice => "nota de voz",
        MediaKind::Audio => "audio",
        MediaKind::Document => "documento",
        MediaKind::Animation => "GIF",
    }
}

/// "0:07", "12:30".
fn minutos(segundos: u64) -> String {
    format!("{}:{:02}", segundos / 60, segundos % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fotos_y_documentos() {
        let foto = |nombre: &str, tam| clasificar(Path::new(nombre), tam).0;
        assert_eq!(foto("Vacaciones.JPG", 3_000_000), MediaKind::Photo);
        assert_eq!(foto("captura.png", 500_000), MediaKind::Photo);
        // Demasiado grande para foto, o formato que no es de foto.
        assert_eq!(foto("panorama.jpg", 20_000_000), MediaKind::Document);
        assert_eq!(foto("panorama.gif", 30_000_000), MediaKind::Document);
        assert_eq!(foto("informe.pdf", 100_000), MediaKind::Document);
        assert_eq!(foto("sin-extension", 100), MediaKind::Document);
        assert_eq!(clasificar(Path::new("a.jpeg"), 1).1.as_deref(), Some("image/jpeg"));
    }

    #[test]
    fn videos_y_gif() {
        let tipo = |nombre: &str, tam| clasificar(Path::new(nombre), tam);
        assert_eq!(tipo("viaje.MP4", 50_000_000), (MediaKind::Video, Some("video/mp4".into())));
        assert_eq!(tipo("IMG_0001.MOV", 50_000_000), (MediaKind::Video, Some("video/quicktime".into())));
        assert_eq!(tipo("gato.gif", 2_000_000), (MediaKind::Animation, Some("image/gif".into())));
        assert_eq!(tipo("pelicula.mkv", 50_000_000).0, MediaKind::Document);
    }

    #[test]
    fn audios() {
        let tipo = |nombre: &str| clasificar(Path::new(nombre), 5_000_000);
        for nombre in ["canción.MP3", "podcast.m4a", "nota.ogg", "voz.opus", "disco.flac", "toma.wav"] {
            assert_eq!(tipo(nombre).0, MediaKind::Audio, "{nombre}");
        }
        assert_eq!(tipo("canción.mp3").1.as_deref(), Some("audio/mpeg"));
        assert_eq!(tipo("antiguo.wma").0, MediaKind::Document);
    }

    #[test]
    fn tiempo_de_grabacion() {
        assert_eq!(minutos(7), "0:07");
        assert_eq!(minutos(750), "12:30");
    }
}
