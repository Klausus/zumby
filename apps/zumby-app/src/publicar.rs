//! Publicar un estado (`ui/publicar.slint`): preparar la foto o el vídeo y mandarlo.
//!
//! Los servicios los quieren verticales y de un tamaño fijo. Las fotos se colocan enteras sobre un
//! fondo borroso de ellas mismas; los vídeos, igual, con ffmpeg (el mismo que
//! convierte los stickers WebM), en el formato que pida el servicio y como mucho el primer minuto. Los
//! de solo texto se dibujan sobre un color (`estado_texto`); donde no los hay, van como una foto.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use image::imageops::{self, FilterType};
use image::{DynamicImage, RgbImage};
use slint::{Brush, Color, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel};
use zumby_core::protocolo::{
    ChatKind, ContactCard, FormattedText, PostStoryParams, StoryAudience, StoryPermission, StoryText,
};

use crate::conversacion::{colores_avatar, iniciales};
use crate::lista::{self, QuienVe};
use crate::{
    App, CuentaEstado, Destino, EstadoNuevo, VentanaEstados, cuentas, estado_texto, fotograma, historias, visor, webm,
};
use zumby_i18n::t;

const FOTO: (u32, u32) = (1080, 1920);
const VIDEO: (u32, u32) = (720, 1280);
const SEGUNDOS_MAXIMO: u32 = 60;
/// Lo que se espera sin escribir para dibujar el texto.
const ESPERA_TEXTO: Duration = Duration::from_millis(200);

/// Cómo quiere los vídeos el servicio.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Formato {
    h264: bool,
    segundos: u32,
}

impl Formato {
    fn de(p: Option<&StoryPermission>) -> Self {
        let segundos = p.and_then(|p| p.video_max).unwrap_or(SEGUNDOS_MAXIMO);
        Self { h264: p.is_some_and(|p| p.h264), segundos }
    }
}

/// Un fichero ya preparado. Se borra al soltarlo (el núcleo manda una copia).
struct Listo {
    ruta: PathBuf,
    video: bool,
    ms: u32,
}

impl Drop for Listo {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.ruta);
    }
}

/// El diálogo de las personas que no lo verán, o de las únicas que lo verán.
struct Personas {
    quien: i32,
    /// En el orden en que se han marcado.
    marcadas: Vec<String>,
    /// Las que ya lo estaban al abrirlo: salen primero.
    antes: Vec<String>,
    busqueda: String,
    /// (id, nombre, foto); `None`, todavía no se sabe.
    conocidas: Option<Vec<(String, String, String)>>,
}

type Preparado = (Listo, SharedPixelBuffer<Rgba8Pixel>);

#[derive(Default)]
pub struct Publicar {
    cuentas: RefCell<Vec<String>>,
    cuenta: Cell<usize>,
    permiso: RefCell<Option<StoryPermission>>,
    /// Quién lo verá, en la cuenta elegida.
    quien: RefCell<QuienVe>,
    personas: RefCell<Option<Personas>>,
    fichero: RefCell<Option<Listo>>,
    /// El vídeo elegido y cómo se ha preparado: puede haber que repetirlo para otra cuenta.
    video: RefCell<Option<(PathBuf, Formato)>>,
    vista: RefCell<Image>,
    /// Solo texto: lo escrito y el fondo.
    texto: RefCell<Option<(String, usize)>>,
    espera_texto: Timer,
    /// Cambia con cada fichero elegido: lo que llegue de otro se tira.
    turno: Cell<u64>,
    preparando: Cell<bool>,
    publicando: Cell<bool>,
    /// (texto, es un error).
    aviso: RefCell<(String, bool)>,
}

impl Publicar {
    /// Empieza uno nuevo (o vuelve al que se está publicando).
    pub fn empezar(&self, app: &App, w: &VentanaEstados) {
        if !self.publicando.get() {
            self.olvidar();
            // En el mismo orden que en el resto de la app.
            let mut cuentas = app.nucleo.cuentas_con_historias();
            cuentas.sort_by_key(|c| app.guardadas.borrow().iter().position(|g| g.id == *c));
            *self.cuentas.borrow_mut() = cuentas;
            self.cuenta.set(0);
            self.pedir_permiso(app);
            w.invoke_poner_pie(SharedString::new());
        }
        self.pintar(w);
    }

    /// Suelta lo elegido.
    pub fn olvidar(&self) {
        self.turno.set(self.turno.get() + 1);
        self.preparando.set(false);
        self.fichero.borrow_mut().take();
        self.video.borrow_mut().take();
        self.texto.borrow_mut().take();
        self.espera_texto.stop();
        *self.vista.borrow_mut() = Image::default();
        self.avisar("", false);
    }

    /// Se deja de publicar (salvo que ya se esté enviando).
    pub fn soltar(&self) {
        if !self.publicando.get() {
            self.olvidar();
        }
    }

    fn avisar(&self, texto: &str, error: bool) {
        *self.aviso.borrow_mut() = (zumby_i18n::traducir(texto), error);
    }

    fn cuenta_elegida(&self) -> Option<String> {
        self.cuentas.borrow().get(self.cuenta.get()).cloned()
    }

    fn pedir_permiso(&self, app: &App) {
        self.permiso.borrow_mut().take();
        if let Some(c) = self.cuenta_elegida() {
            *self.quien.borrow_mut() = app.prefs().estados_quien.get(&c).cloned().unwrap_or_default();
            app.nucleo.permiso_historia(&c);
        }
    }

    pub fn cambiar_cuenta(&self, app: &App, w: &VentanaEstados, i: i32) {
        self.cuenta.set(usize::try_from(i).unwrap_or(0));
        self.avisar("", false);
        self.pedir_permiso(app);
        self.pintar(w);
    }

    pub fn permiso(&self, w: &VentanaEstados, cuenta: &str, resultado: Result<StoryPermission, String>) {
        if self.cuenta_elegida().as_deref() != Some(cuenta) {
            return;
        }
        match resultado {
            Ok(p) => {
                if !p.allowed {
                    self.avisar(p.reason.as_deref().unwrap_or(t!("Ahora no se puede publicar en esta cuenta.")), true);
                }
                *self.permiso.borrow_mut() = Some(p);
                let formato = Formato::de(self.permiso.borrow().as_ref());
                let otro = self.video.borrow().clone().filter(|(_, f)| *f != formato);
                if let Some((ruta, _)) = otro.filter(|_| !self.publicando.get()) {
                    return self.preparar(w, ruta);
                }
            }
            Err(e) => self.avisar(&t!("No se sabe si se puede publicar: {e}"), true),
        }
        self.pintar(w);
    }

    /// El selector de ficheros del sistema.
    pub fn elegir(&self, w: &VentanaEstados) {
        let extensiones = ["jpg", "jpeg", "png", "webp", "mp4", "m4v", "mov"];
        let d = rfd::FileDialog::new()
            .set_title(t!("Elige una foto o un vídeo"))
            .add_filter(t!("Foto o vídeo"), &extensiones);
        if let Some(ruta) = d.pick_file() {
            self.preparar(w, ruta);
        }
    }

    pub fn preparar(&self, w: &VentanaEstados, ruta: PathBuf) {
        self.olvidar();
        self.preparando.set(true);
        let video = fotograma::es_video(&ruta);
        self.avisar(
            if video { t!("Preparando el vídeo… Puede tardar un poco.") } else { t!("Preparando la foto…") },
            false,
        );
        self.pintar(w);
        let turno = self.turno.get();
        let formato = Formato::de(self.permiso.borrow().as_ref());
        *self.video.borrow_mut() = video.then(|| (ruta.clone(), formato));
        let lanzado = std::thread::Builder::new().name("zumby-publicar".into()).spawn(move || {
            let resultado = if video { preparar_video(&ruta, turno, formato) } else { preparar_foto(&ruta, turno) };
            let _ = slint::invoke_from_event_loop(move || {
                historias::con_publicar(|_, p, w| p.preparado(w, turno, resultado));
            });
        });
        if let Err(e) = lanzado {
            self.preparando.set(false);
            self.avisar(&t!("No se pudo preparar: {e}"), true);
            self.pintar(w);
        }
    }

    /// Pasa a escribir uno de solo texto, o vuelve a las fotos.
    pub fn solo_texto(&self, app: &App, w: &VentanaEstados, si: bool) {
        self.olvidar();
        self.avisar_permiso();
        if si {
            *self.texto.borrow_mut() = Some(Default::default());
            self.dibujar_texto(app);
        }
        w.invoke_poner_pie(SharedString::new());
        self.pintar(w);
    }

    /// Ha cambiado lo escrito (`None`: solo el fondo). Se dibuja al dejar de escribir.
    pub fn cambiar_texto(&self, w: &VentanaEstados, texto: Option<&str>, fondo: Option<i32>) {
        {
            let mut actual = self.texto.borrow_mut();
            let Some((t, f)) = actual.as_mut() else { return };
            if let Some(texto) = texto {
                *t = texto.to_string();
            }
            if let Some(fondo) = fondo.and_then(|f| usize::try_from(f).ok()) {
                *f = fondo;
            }
        }
        // Lo dibujado ya no vale, aunque se siga viendo.
        self.turno.set(self.turno.get() + 1);
        self.fichero.borrow_mut().take();
        self.espera_texto.start(TimerMode::SingleShot, ESPERA_TEXTO, || {
            historias::con_publicar(|app, p, _| p.dibujar_texto(app));
        });
        self.pintar(w);
    }

    fn dibujar_texto(&self, app: &App) {
        let Some((texto, fondo)) = self.texto.borrow().clone() else { return };
        self.turno.set(self.turno.get() + 1);
        let (turno, emojis) = (self.turno.get(), app.fuentes_de_emojis());
        let lanzado = std::thread::Builder::new().name("zumby-publicar".into()).spawn(move || {
            let resultado = estado_texto::componer(&texto, fondo, &emojis).and_then(|i| guardar_foto(&i, turno));
            let resultado = resultado.map_err(|e| t!("No se pudo dibujar el texto: {e}"));
            let _ = slint::invoke_from_event_loop(move || {
                historias::con_publicar(|_, p, w| p.preparado(w, turno, resultado));
            });
        });
        if let Err(e) = lanzado {
            self.avisar(&t!("No se pudo dibujar el texto: {e}"), true);
        }
    }

    /// Lo que se ha avisado de la cuenta (que no se puede publicar) sigue valiendo.
    fn avisar_permiso(&self) {
        let no_deja = self.permiso.borrow().as_ref().filter(|p| !p.allowed).and_then(|p| p.reason.clone());
        self.avisar(no_deja.as_deref().unwrap_or(""), no_deja.is_some());
    }

    fn preparado(&self, w: &VentanaEstados, turno: u64, resultado: Result<Preparado, String>) {
        if self.turno.get() != turno {
            return;
        }
        self.preparando.set(false);
        self.avisar_permiso();
        match resultado {
            Ok((listo, vista)) => {
                let maximo = Formato::de(self.permiso.borrow().as_ref()).segundos;
                if listo.ms + 100 >= maximo * 1000 && !self.aviso.borrow().1 {
                    self.avisar(&t!("Los vídeos son de {maximo} segundos como máximo: solo va el principio."), false);
                }
                *self.vista.borrow_mut() = Image::from_rgba8(vista);
                *self.fichero.borrow_mut() = Some(listo);
            }
            Err(e) => self.avisar(&e, true),
        }
        self.pintar(w);
    }

    pub fn publicar(&self, app: &App, w: &VentanaEstados, pie: &str) {
        let (Some(cuenta), fichero) = (self.cuenta_elegida(), self.fichero.borrow()) else { return };
        let Some(f) = fichero.as_ref().filter(|_| self.se_puede()) else { return };
        let (audience, people) = a_quien(&self.quien.borrow());
        let texto = self.texto.borrow().as_ref().map(|(t, f)| StoryText {
            text: t.trim().to_string(),
            colors: estado_texto::FONDOS[f % estado_texto::FONDOS.len()],
        });
        let nueva = PostStoryParams {
            path: f.ruta.display().to_string(),
            video: f.video,
            duration_ms: f.ms,
            // Sin formato: Telegram solo lo admite con Premium.
            // En los de solo texto, lo escrito ya está en la imagen.
            caption: FormattedText::plain(if texto.is_some() { "" } else { pie.trim() }),
            text: texto,
            audience,
            people,
        };
        app.nucleo.publicar_historia(&cuenta, nueva);
        self.publicando.set(true);
        self.avisar(t!("Publicando…"), false);
        self.pintar(w);
    }

    pub fn elegir_quien(&self, app: &App, w: &VentanaEstados, quien: i32) {
        if quien == 3 && self.quien.borrow().solo.is_empty() {
            return self.elegir_personas(app, w, 3);
        }
        self.quien.borrow_mut().quien = quien as u8;
        self.recordar_quien(app);
        self.pintar(w);
    }

    fn recordar_quien(&self, app: &App) {
        if let Some(c) = self.cuenta_elegida() {
            app.prefs.borrow_mut().estados_quien.insert(c, self.quien.borrow().clone());
            app.guardar_preferencias();
        }
    }

    /// Abre el diálogo de las personas de esa opción.
    pub fn elegir_personas(&self, app: &App, w: &VentanaEstados, quien: i32) {
        let Some(cuenta) = self.cuenta_elegida() else { return };
        let marcadas = lista_de(&mut self.quien.borrow_mut(), quien).clone();
        w.set_personas_titulo(if quien == 3 { t!("Quién lo verá") } else { t!("Quién no lo verá") }.into());
        w.set_personas_aviso(t!("Cargando…").into());
        *self.personas.borrow_mut() =
            Some(Personas { quien, antes: marcadas.clone(), marcadas, busqueda: String::new(), conocidas: None });
        self.pintar_personas(w);
        w.set_eligiendo_personas(true);
        app.nucleo.agenda(&cuenta);
    }

    /// Han llegado los contactos.
    pub fn agenda(&self, app: &App, w: &VentanaEstados, cuenta: &str, contactos: &Result<Vec<ContactCard>, String>) {
        if self.cuenta_elegida().as_deref() != Some(cuenta) {
            return;
        }
        if let Some(p) = self.personas.borrow_mut().as_mut() {
            match contactos {
                Ok(c) => {
                    let chats = app.nucleo.chats().unwrap_or_default();
                    let chats: Vec<_> =
                        chats.into_iter().filter(|(c, ch)| c == cuenta && ch.kind == ChatKind::Direct).collect();
                    let yo = app.nombres.borrow().get(cuenta).cloned().unwrap_or_default();
                    let foto = |id: &str| {
                        let chat = chats.iter().find(|(_, ch)| ch.id == id);
                        crate::fotos::clave(cuenta, chat.and_then(|(_, ch)| ch.photo.as_deref())).to_string()
                    };
                    let mut v: Vec<(String, String, String)> = c
                        .iter()
                        .filter_map(|c| c.id.clone().map(|id| (id.clone(), c.name.clone(), foto(&id))))
                        .collect();
                    // De quien no es un contacto solo tiene sentido con «Todo el mundo».
                    for (_, ch) in chats.iter().filter(|(_, ch)| p.quien == 0 && ch.title != yo) {
                        if !v.iter().any(|(id, ..)| *id == ch.id) {
                            v.push((ch.id.clone(), ch.title.clone(), foto(&ch.id)));
                        }
                    }
                    // Que se vea a quién se eligió, aunque ya no esté.
                    for id in &p.antes {
                        if !v.iter().any(|(i, ..)| i == id) {
                            v.push((id.clone(), t!("Ya no está en tus contactos").into(), String::new()));
                        }
                    }
                    p.conocidas = Some(v);
                    w.set_personas_aviso(t!("Ningún contacto con ese nombre.").into());
                }
                Err(e) => w.set_personas_aviso(t!("No se pueden ver tus contactos: {e}").into()),
            }
        }
        self.pintar_personas(w);
    }

    pub fn buscar_persona(&self, _app: &App, w: &VentanaEstados, texto: &str) {
        if let Some(p) = self.personas.borrow_mut().as_mut() {
            p.busqueda = lista::normalizar(texto.trim());
        }
        self.pintar_personas(w);
    }

    pub fn marcar_persona(&self, w: &VentanaEstados, id: &str) {
        if let Some(p) = self.personas.borrow_mut().as_mut() {
            match p.marcadas.iter().position(|m| m == id) {
                Some(i) => drop(p.marcadas.remove(i)),
                None => p.marcadas.push(id.into()),
            }
        }
        self.pintar_personas(w);
    }

    pub fn aceptar_personas(&self, app: &App, w: &VentanaEstados) {
        let Some(p) = self.personas.borrow_mut().take() else { return };
        {
            let mut quien = self.quien.borrow_mut();
            // Sin nadie, «Solo algunas personas» no vale: se queda la opción que había.
            if p.quien != 3 || !p.marcadas.is_empty() {
                quien.quien = p.quien as u8;
            } else if quien.quien == 3 {
                quien.quien = 1;
            }
            *lista_de(&mut quien, p.quien) = p.marcadas;
        }
        self.recordar_quien(app);
        self.cerrar_personas(w);
        self.pintar(w);
    }

    pub fn cerrar_personas(&self, w: &VentanaEstados) {
        self.personas.borrow_mut().take();
        w.set_eligiendo_personas(false);
        w.set_personas(ModelRc::default());
        w.invoke_enfocar();
    }

    fn pintar_personas(&self, w: &VentanaEstados) {
        use slint::Model;
        let personas = self.personas.borrow();
        let Some(p) = personas.as_ref() else { return };
        let mut v: Vec<_> = p
            .conocidas
            .iter()
            .flatten()
            .map(|(id, nombre, foto)| (id, crate::texto::una_linea(nombre), foto))
            .map(|(id, nombre, foto)| (!p.antes.contains(id), lista::normalizar(&nombre), id, nombre, foto))
            .filter(|(_, n, ..)| n.contains(&p.busqueda))
            .collect();
        v.sort();
        let filas: Vec<Destino> = v
            .into_iter()
            .map(|(_, _, id, nombre, foto)| {
                let (fondo, tinta) = colores_avatar(&nombre);
                Destino {
                    id: id.into(),
                    iniciales: iniciales(&nombre).into(),
                    titulo: nombre.into(),
                    foto: foto.into(),
                    fondo,
                    tinta,
                    elegido: p.marcadas.contains(id),
                    ..Default::default()
                }
            })
            .collect();
        w.set_personas_elegidas(p.marcadas.len() as i32);
        // Al marcar una, las mismas filas: que la lista no se mueva.
        let actuales = w.get_personas();
        if actuales.row_count() == filas.len() && actuales.iter().zip(&filas).all(|(a, b)| a.id == b.id) {
            for (i, f) in filas.into_iter().enumerate() {
                if actuales.row_data(i).is_some_and(|a| a.elegido != f.elegido) {
                    actuales.set_row_data(i, f);
                }
            }
        } else {
            w.set_personas(ModelRc::new(VecModel::from(filas)));
        }
    }

    /// Ha terminado. Devuelve si se ha publicado.
    pub fn terminado(&self, w: &VentanaEstados, error: Option<String>) -> bool {
        self.publicando.set(false);
        match &error {
            Some(e) => self.avisar(&t!("No se pudo publicar: {e}"), true),
            None => self.olvidar(),
        }
        self.pintar(w);
        error.is_none()
    }

    fn se_puede(&self) -> bool {
        self.fichero.borrow().is_some()
            && self.texto.borrow().as_ref().is_none_or(|(t, _)| !t.trim().is_empty())
            && !self.publicando.get()
            && !matches!(&*self.quien.borrow(), QuienVe { quien: 3, solo, .. } if solo.is_empty())
            && self.permiso.borrow().as_ref().is_some_and(|p| p.allowed)
    }

    fn pintar(&self, w: &VentanaEstados) {
        let cuenta = |c: &String| {
            let (etiqueta, color) = cuentas::etiqueta(c);
            CuentaEstado { nombre: cuentas::nombre(c).into(), etiqueta: etiqueta.into(), color }
        };
        let cuentas: Vec<_> = self.cuentas.borrow().iter().map(cuenta).collect();
        let fichero = self.fichero.borrow();
        let (aviso, error) = self.aviso.borrow().clone();
        let texto = self.texto.borrow();
        let quien = self.quien.borrow();
        let menos = |v: &[String], nadie: &'static str| match v.len() {
            0 => nadie.to_string(),
            1 => t!("Menos 1 persona").into(),
            n => t!("Menos {n} personas"),
        };
        let color = |c: u32| Color::from_argb_encoded(0xFF00_0000 | c);
        let fondos: Vec<Brush> = estado_texto::FONDOS.iter().map(|(a, _)| Brush::from(color(*a))).collect();
        let maximo = match texto.is_some() {
            true => estado_texto::MAXIMO as u32,
            false => self.permiso.borrow().as_ref().and_then(|p| p.caption_max).unwrap_or(0),
        };
        w.set_nuevo(EstadoNuevo {
            vista: self.vista.borrow().clone(),
            hay_vista: fichero.is_some() || (texto.is_some() && self.vista.borrow().size().width > 0),
            solo_texto: texto.is_some(),
            fondo: texto.as_ref().map_or(0, |(_, f)| *f as i32),
            fondos: ModelRc::new(VecModel::from(fondos)),
            video: fichero.as_ref().is_some_and(|f| f.video),
            aviso: aviso.into(),
            error,
            ocupado: self.preparando.get() || self.publicando.get(),
            listo: self.se_puede(),
            cuentas: ModelRc::new(VecModel::from(cuentas)),
            cuenta: self.cuenta.get() as i32,
            maximo: maximo as i32,
            quien: quien.quien.into(),
            detalle_todos: menos(&quien.menos_todos, t!("También quien no conoces")).into(),
            detalle_contactos: menos(&quien.menos_contactos, t!("Los que tienes guardados")).into(),
            detalle_solo: match quien.solo.len() {
                0 => t!("Eliges quién").into(),
                1 => t!("1 persona").into(),
                n => t!("{n} personas").into(),
            },
            audiencia: self
                .permiso
                .borrow()
                .as_ref()
                .and_then(|p| p.audience.as_deref().map(zumby_i18n::traducir))
                .unwrap_or_default()
                .into(),
        });
    }
}

/// Las personas de una opción.
fn lista_de(q: &mut QuienVe, quien: i32) -> &mut Vec<String> {
    match quien {
        0 => &mut q.menos_todos,
        3 => &mut q.solo,
        _ => &mut q.menos_contactos,
    }
}

/// Lo elegido, como lo pide el protocolo.
fn a_quien(q: &QuienVe) -> (StoryAudience, Vec<String>) {
    match q.quien {
        0 => (StoryAudience::Everyone, q.menos_todos.clone()),
        2 => (StoryAudience::CloseFriends, Vec::new()),
        3 => (StoryAudience::Selected, q.solo.clone()),
        _ => (StoryAudience::Contacts, q.menos_contactos.clone()),
    }
}

fn destino(turno: u64, extension: &str) -> PathBuf {
    std::env::temp_dir().join(format!("zumby-estado-{}-{turno}.{extension}", std::process::id()))
}

fn a_pantalla(imagen: &RgbImage) -> SharedPixelBuffer<Rgba8Pixel> {
    let rgba = DynamicImage::ImageRgb8(imagen.clone()).into_rgba8();
    SharedPixelBuffer::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height())
}

fn preparar_foto(ruta: &Path, turno: u64) -> Result<Preparado, String> {
    let foto = visor::leer(ruta).map_err(|e| t!("No se pudo abrir la foto: {e}"))?;
    guardar_foto(&componer(&foto, FOTO), turno).map_err(|e| t!("No se pudo preparar la foto: {e}"))
}

fn guardar_foto(lista: &RgbImage, turno: u64) -> Result<Preparado, String> {
    let listo = Listo { ruta: destino(turno, "jpg"), video: false, ms: 0 };
    let f = std::fs::File::create(&listo.ruta).map_err(|e| e.to_string())?;
    let mut f = std::io::BufWriter::new(f);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 90).encode_image(lista).map_err(|e| e.to_string())?;
    Ok((listo, a_pantalla(lista)))
}

/// La foto entera en `ancho` × `alto`, sobre un fondo borroso y oscuro de ella misma. Si ya es casi
/// de esa forma, lo llena.
fn componer(foto: &DynamicImage, (ancho, alto): (u32, u32)) -> RgbImage {
    let entera = foto.resize(ancho, alto, FilterType::CatmullRom).into_rgb8();
    let (a, b) = entera.dimensions();
    if u64::from(a) * u64::from(b) * 100 >= u64::from(ancho) * u64::from(alto) * 92 {
        return foto.resize_to_fill(ancho, alto, FilterType::CatmullRom).into_rgb8();
    }
    // En pequeño: borroso no se nota y es mucho más rápido.
    let pequena = foto.resize_to_fill(ancho / 10, alto / 10, FilterType::Triangle).into_rgb8();
    let mut fondo = imageops::blur(&pequena, 5.0);
    fondo.pixels_mut().flat_map(|p| p.0.iter_mut()).for_each(|c| *c = (u16::from(*c) * 55 / 100) as u8);
    let mut lienzo = imageops::resize(&fondo, ancho, alto, FilterType::Triangle);
    imageops::overlay(&mut lienzo, &entera, i64::from((ancho - a) / 2), i64::from((alto - b) / 2));
    lienzo
}

fn preparar_video(ruta: &Path, turno: u64, formato: Formato) -> Result<Preparado, String> {
    let ffmpeg = webm::ffmpeg().ok_or(t!("Para publicar vídeos hace falta tener ffmpeg instalado."))?;
    let mut listo = Listo { ruta: destino(turno, "mp4"), video: true, ms: 0 };
    let (an, al) = VIDEO;
    let filtro = format!(
        "split[a][b];\
         [a]scale={an}:{al}:force_original_aspect_ratio=increase,crop={an}:{al},gblur=17,lutyuv=y=clip(val-51\\,16\\,235)[f];\
         [b]scale={an}:{al}:force_original_aspect_ratio=decrease[v];\
         [f][v]overlay=(W-w)/2:(H-h)/2,fps=30,setsar=1,format=yuv420p"
    );
    // En macOS codifica el sistema; en los demás, de momento, el ffmpeg que haya. Telegram pide un
    // fotograma clave por segundo.
    let codec: &[&str] = match (cfg!(target_os = "macos"), formato.h264) {
        (true, true) => &["-c:v", "h264_videotoolbox", "-allow_sw", "1", "-b:v", "2500k", "-g", "60", "-tag:v", "avc1"],
        (true, false) => {
            &["-c:v", "hevc_videotoolbox", "-allow_sw", "1", "-b:v", "2500k", "-g", "30", "-tag:v", "hvc1"]
        }
        (false, true) => &["-c:v", "libx264", "-preset", "fast", "-crf", "23", "-g", "60", "-tag:v", "avc1"],
        (false, false) => &[
            "-c:v",
            "libx265",
            "-preset",
            "fast",
            "-crf",
            "26",
            "-x265-params",
            "log-level=error:keyint=30:min-keyint=30",
            "-tag:v",
            "hvc1",
        ],
    };
    let salida = Command::new(ffmpeg)
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(ruta)
        .args(["-t", &formato.segundos.to_string(), "-map", "0:v:0", "-map", "0:a:0?", "-vf", &filtro])
        .args(codec)
        .args(["-maxrate", "3500k", "-bufsize", "7000k"])
        .args(["-c:a", "aac", "-b:a", "128k", "-ac", "2", "-movflags", "+faststart"])
        .args(["-progress", "pipe:1", "-y"])
        .arg(&listo.ruta)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| t!("No se pudo lanzar ffmpeg: {e}"))?;
    if !salida.status.success() {
        let error = String::from_utf8_lossy(&salida.stderr).lines().last().unwrap_or("").to_string();
        return Err(t!("No se pudo preparar el vídeo: {error}"));
    }
    listo.ms = duracion_ms(&String::from_utf8_lossy(&salida.stdout)).ok_or(t!("El vídeo está vacío."))?;
    // Sin fotograma (en Windows y Linux, de momento) se ve el hueco oscuro.
    let vista = match fotograma::extraer(&listo.ruta, VIDEO.1) {
        Ok(f) => SharedPixelBuffer::clone_from_slice(f.as_raw(), f.width(), f.height()),
        Err(_) => a_pantalla(&RgbImage::new(9, 16)),
    };
    Ok((listo, vista))
}

/// Lo que dura, del último `out_time_us` del progreso de ffmpeg.
fn duracion_ms(progreso: &str) -> Option<u32> {
    let us: u64 = progreso.lines().rev().find_map(|l| l.strip_prefix("out_time_us=")?.trim().parse().ok())?;
    u32::try_from(us / 1000).ok().filter(|ms| *ms > 0).map(|ms| ms.min(SEGUNDOS_MAXIMO * 1000))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cada_opcion_con_sus_personas() {
        let v = |s: &str| vec![s.to_string()];
        let mut q = QuienVe { quien: 0, menos_todos: v("a"), menos_contactos: v("b"), solo: v("c") };
        assert_eq!(a_quien(&q), (StoryAudience::Everyone, v("a")));
        q.quien = 1;
        assert_eq!(a_quien(&q), (StoryAudience::Contacts, v("b")));
        // Los amigos íntimos se eligen en el móvil: no se manda a nadie más.
        q.quien = 2;
        assert_eq!(a_quien(&q), (StoryAudience::CloseFriends, vec![]));
        q.quien = 3;
        assert_eq!(a_quien(&q), (StoryAudience::Selected, v("c")));
        lista_de(&mut q, 3).clear();
        assert_eq!(a_quien(&q).1, Vec::<String>::new());
        assert_eq!(a_quien(&QuienVe::default()), (StoryAudience::Contacts, vec![]));
    }

    #[test]
    fn la_foto_va_entera_sobre_un_fondo() {
        let roja = DynamicImage::ImageRgb8(RgbImage::from_pixel(400, 200, image::Rgb([200, 0, 0])));
        let lista = componer(&roja, FOTO);
        assert_eq!(lista.dimensions(), FOTO);
        // En el centro, la foto; arriba, el fondo oscuro.
        assert_eq!(lista.get_pixel(540, 960).0, [200, 0, 0]);
        assert!((100..=115).contains(&lista.get_pixel(540, 50).0[0]), "{:?}", lista.get_pixel(540, 50));
        // Casi vertical: lo llena.
        let alta = DynamicImage::ImageRgb8(RgbImage::from_pixel(900, 1650, image::Rgb([0, 200, 0])));
        assert_eq!(componer(&alta, FOTO).get_pixel(0, 0).0, [0, 200, 0]);
    }

    #[test]
    fn duracion_del_progreso() {
        assert_eq!(
            duracion_ms("out_time_us=1000000\nprogress=continue\nout_time_us=2533000\nprogress=end\n"),
            Some(2533)
        );
        assert_eq!(duracion_ms("out_time_us=N/A\nprogress=end"), None);
    }

    /// Con ffmpeg: un vídeo apaisado con sonido queda vertical, en el formato pedido y sin pasarse.
    #[test]
    fn el_video_queda_vertical() {
        if webm::ffmpeg().is_none() {
            return eprintln!("sin ffmpeg: no se prueba");
        }
        let origen = std::env::temp_dir().join(format!("zumby-publicar-{}.mp4", std::process::id()));
        // El vídeo de muestra, con el del sistema: el de Zumby no sabe inventárselo.
        let hecho = Command::new("ffmpeg")
            .args(["-nostdin", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=s=320x180:r=25:d=1.5"])
            .args(["-f", "lavfi", "-i", "sine=d=1.5", "-shortest", "-y"])
            .arg(&origen)
            .status();
        if !hecho.is_ok_and(|h| h.success()) {
            return eprintln!("sin ffmpeg en el sistema: no se prueba");
        }
        let corto = preparar_video(&origen, 999_998, Formato { h264: true, segundos: 1 }).unwrap().0;
        assert!((950..=1100).contains(&corto.ms), "{}", corto.ms);
        let lleva = |l: &Listo, marca: &[u8]| std::fs::read(&l.ruta).unwrap().windows(4).any(|v| v == marca);
        assert!(lleva(&corto, b"avc1") && !lleva(&corto, b"hvc1"));
        let (listo, _) = preparar_video(&origen, 999_999, Formato::de(None)).unwrap();
        assert!(listo.video && (1400..=1700).contains(&listo.ms), "{}", listo.ms);
        assert!(lleva(&listo, b"hvc1"));
        #[cfg(target_os = "macos")]
        {
            let d = fotograma::datos_video(&listo.ruta).unwrap();
            assert_eq!((d.ancho, d.alto), VIDEO);
        }
        let ruta = listo.ruta.clone();
        drop(listo);
        assert!(!ruta.exists(), "el preparado se borra al soltarlo");
        std::fs::remove_file(origen).unwrap();
    }
}
