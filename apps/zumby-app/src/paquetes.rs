//! Los paquetes de emojis (CLAUDE.md §10): el incluido (Noto) y los que importa el usuario.
//!
//! Cada uno es una fuente (`<datos>/packs/<id>/fuente.ttf`, hecha por `importar_paquete.rs`) con
//! su ficha (`paquete.json`). Los activos se prueban en el orden del usuario: el primero es el
//! principal y, si le falta un emoji, sale del siguiente. Noto está siempre.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use slint::fontique_012::fontique;
use slint::{ComponentHandle, Global, ModelRc, SharedString, VecModel};

use crate::importar_paquete::{self, Emoticono, marca};
use crate::lista::Preferencias;
use crate::{App, Estilo, FilaPaquete, VentanaAjustes};
use zumby_i18n::t;

pub const NOTO: &str = "noto";
const FICHA: &str = "paquete.json";

/// Un paquete en las preferencias: su sitio en la lista es su prioridad.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Elegido {
    pub id: String,
    pub activo: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Ficha {
    nombre: String,
    #[serde(default)]
    autor: String,
    emojis: usize,
    #[serde(default)]
    emoticonos: Vec<Emoticono>,
}

struct Paquete {
    id: String,
    ficha: Ficha,
    /// El nombre con el que se registra la fuente (uno propio, para no chocar con las del sistema).
    familia: String,
    familia_id: fontique::FamilyId,
    fichero: PathBuf,
}

#[derive(Default)]
pub struct Paquetes(Vec<Paquete>);

/// La fuente de los emojis sueltos y la de los textos, para las ventanas (`vestir`).
struct Fuentes {
    emojis: String,
    texto: &'static str,
}

thread_local! {
    static FUENTES: RefCell<Fuentes> = const { RefCell::new(Fuentes { emojis: String::new(), texto: TEXTO[0] }) };
}

/// La misma fuente escrita de dos formas: al cambiar de una a otra, los textos se vuelven a
/// maquetar (y buscan los emojis en los paquetes de ahora).
const TEXTO: [&str; 2] = ["Segoe UI", "segoe ui"];

thread_local! {
    /// Los botones de las ventanas, como los de macOS (Ajustes › Apariencia y `--botones`).
    pub static BOTONES_MAC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Las fuentes de los paquetes en una ventana. Cada ventana tiene su propio `Estilo`: llamarla al
/// crearla.
pub fn vestir<C>(ventana: &C)
where
    C: ComponentHandle,
    for<'a> Estilo<'a>: Global<'a, C>,
{
    let e = ventana.global::<Estilo>();
    FUENTES.with_borrow(|f| {
        e.set_fuente_emojis(f.emojis.as_str().into());
        e.set_fuente(f.texto.into());
        e.set_botones_mac(BOTONES_MAC.get());
    });
}

fn carpeta(datos: &Path) -> PathBuf {
    datos.join("packs")
}

/// La colección de fuentes de Slint. En las pruebas, una aparte: esa crea el bucle de eventos.
fn coleccion() -> fontique::Collection {
    if cfg!(test) { fontique::Collection::new(Default::default()) } else { slint::fontique_012::shared_collection() }
}

/// Registra una fuente sin copiarla a la memoria.
fn registrar(ruta: &Path, id: &str) -> Result<(String, fontique::FamilyId), String> {
    let f = std::fs::File::open(ruta).map_err(|e| e.to_string())?;
    // SAFETY: el fichero no se modifica nunca: un paquete que se importa otra vez va a otra
    // carpeta, y al quitarlo se borra (los datos siguen ahí mientras estén mapeados).
    let datos = unsafe { memmap2::Mmap::map(&f) }.map_err(|e| e.to_string())?;
    let familia = format!("Zumby {id}");
    let nombre = fontique::FontInfoOverride { family_name: Some(&familia), ..Default::default() };
    let hechas = coleccion().register_fonts(fontique::Blob::new(Arc::new(datos)), Some(nombre));
    let familia_id = hechas.first().ok_or(t!("no es una fuente válida"))?.0;
    Ok((familia, familia_id))
}

impl Paquetes {
    /// Noto y los importados. Lo que quedó a medias de borrar se termina de borrar.
    pub fn cargar(datos: &Path, recursos: &Path) -> Self {
        let mut lista = Vec::new();
        let fichero = recursos.join("NotoColorEmoji.ttf");
        match registrar(&fichero, NOTO) {
            Ok((familia, familia_id)) => {
                let ficha =
                    Ficha { nombre: "Noto Color Emoji".into(), autor: String::new(), emojis: 0, emoticonos: vec![] };
                lista.push(Paquete { id: NOTO.into(), ficha, familia, familia_id, fichero });
            }
            Err(e) => eprintln!("[zumby] sin paquete de emojis ({e}); se usan los del sistema"),
        }
        let mut p = Self(lista);
        for c in std::fs::read_dir(carpeta(datos)).into_iter().flatten().flatten() {
            let id = c.file_name().to_string_lossy().into_owned();
            if !c.path().is_dir() || !es_id(&id) {
                continue;
            }
            if !c.path().join(FICHA).exists() {
                let _ = std::fs::remove_dir_all(c.path());
            } else if let Err(e) = p.anadir(datos, &id) {
                eprintln!("[zumby] no se pudo cargar el paquete de emojis {id}: {e}");
            }
        }
        p
    }

    fn anadir(&mut self, datos: &Path, id: &str) -> Result<(), String> {
        let c = carpeta(datos).join(id);
        let ficha = std::fs::read(c.join(FICHA)).map_err(|e| e.to_string())?;
        let ficha: Ficha = serde_json::from_slice(&ficha).map_err(|e| e.to_string())?;
        let fichero = c.join("fuente.ttf");
        let (familia, familia_id) = registrar(&fichero, id)?;
        self.0.push(Paquete { id: id.into(), ficha, familia, familia_id, fichero });
        Ok(())
    }

    /// Todos, en el orden de las preferencias, y si se usan. Los que no salen en ellas, al final.
    fn en_orden(&self, p: &Preferencias) -> Vec<(&Paquete, bool)> {
        let sitio = |id: &str| p.paquetes.iter().position(|e| e.id == id);
        let mut r: Vec<(&Paquete, bool)> =
            self.0.iter().map(|q| (q, q.id == NOTO || sitio(&q.id).is_none_or(|i| p.paquetes[i].activo))).collect();
        r.sort_by_key(|(q, _)| sitio(&q.id).unwrap_or(usize::MAX));
        r
    }

    /// Pone en marcha los paquetes activos: emojis y emoticonos.
    pub fn aplicar(&self, p: &Preferencias) {
        let activos: Vec<&Paquete> =
            self.en_orden(p).into_iter().filter(|(_, activo)| *activo).map(|(q, _)| q).collect();
        let Some(principal) = activos.first() else { return };
        coleccion().set_generic_families(fontique::GenericFamily::Emoji, activos.iter().map(|q| q.familia_id));
        crate::emoticonos::poner_propios(activos.iter().flat_map(|q| q.ficha.emoticonos.iter().cloned()).collect());
        FUENTES.with_borrow_mut(|f| {
            f.emojis.clone_from(&principal.familia);
            f.texto = if f.texto == TEXTO[0] { TEXTO[1] } else { TEXTO[0] };
        });
    }

    /// Los ficheros de las fuentes que se usan, la principal primero.
    pub fn ficheros(&self, p: &Preferencias) -> Vec<PathBuf> {
        self.en_orden(p).into_iter().filter(|(_, activo)| *activo).map(|(q, _)| q.fichero.clone()).collect()
    }

    /// El primer número de emoticono sin usar.
    fn libre(&self) -> u32 {
        let usados = self.0.iter().flat_map(|q| q.ficha.emoticonos.iter().map(|e| e.numero));
        usados.max().map_or(0, |m| m + 1)
    }

    fn filas(&self, p: &Preferencias) -> Vec<FilaPaquete> {
        self.en_orden(p)
            .into_iter()
            .enumerate()
            .map(|(i, (q, activo))| {
                let f = &q.ficha;
                let vistos: BTreeSet<u32> = f.emoticonos.iter().map(|e| e.numero).collect();
                let detalle = if q.id == NOTO {
                    t!("Estilo Android · incluido").to_string()
                } else {
                    let mut d: Vec<String> = Vec::new();
                    if f.emojis > 0 {
                        d.push(if f.emojis == 1 { t!("1 emoji").into() } else { t!("{} emojis", f.emojis) });
                    }
                    if !vistos.is_empty() {
                        d.push(t!("{} emoticonos", vistos.len()));
                    }
                    if !f.autor.is_empty() {
                        d.push(f.autor.clone());
                    }
                    d.join(" · ")
                };
                let propios = vistos.iter().map(|n| marca(*n).into());
                let normales = ["😀", "😂", "😍", "🤔", "👍", "❤\u{FE0F}"].map(SharedString::from);
                let muestra: Vec<SharedString> = if q.id == NOTO || f.emojis > 0 {
                    normales.into_iter().take(6 - vistos.len().min(3)).chain(propios.take(3)).collect()
                } else {
                    propios.take(6).collect()
                };
                FilaPaquete {
                    id: q.id.as_str().into(),
                    nombre: f.nombre.as_str().into(),
                    detalle: detalle.into(),
                    muestra: ModelRc::new(VecModel::from(muestra)),
                    familia: q.familia.as_str().into(),
                    activo,
                    incluido: q.id == NOTO,
                    primero: i == 0,
                    principal: false,
                }
            })
            .scan(false, |hay, mut f| {
                f.principal = f.activo && !*hay;
                *hay |= f.activo;
                Some(f)
            })
            .collect()
    }
}

/// Solo lo que crea `instalar`: nada que pueda salir de la carpeta.
fn es_id(id: &str) -> bool {
    id != NOTO && !id.is_empty() && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Convierte el paquete y lo guarda. Devuelve su id. Tarda (~1 s con 4.000 imágenes): en otro hilo.
fn instalar(datos: &Path, origen: &Path, libre: u32, avance: &(dyn Fn(usize, usize) + Sync)) -> Result<String, String> {
    let p = importar_paquete::leer(origen, libre, avance)?;
    let base: String = crate::lista::normalizar(&p.nombre)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(30)
        .collect();
    let base = base.split('-').filter(|t| !t.is_empty()).collect::<Vec<_>>().join("-");
    let base = if base.is_empty() || base == NOTO { "paquete".into() } else { base };
    let raiz = carpeta(datos);
    let id = (1..)
        .map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") })
        .find(|id| !raiz.join(id).exists())
        .expect("siempre hay un nombre libre");
    let c = raiz.join(&id);
    let ficha = Ficha { nombre: p.nombre, autor: p.autor, emojis: p.emojis, emoticonos: p.emoticonos };
    let guardar = || -> std::io::Result<()> {
        std::fs::create_dir_all(&c)?;
        std::fs::write(c.join("fuente.ttf"), &p.fuente)?;
        // La ficha, al final: sin ella, el paquete está a medias.
        std::fs::write(c.join(FICHA), serde_json::to_vec_pretty(&ficha)?)
    };
    guardar().map_err(|e| {
        let _ = std::fs::remove_dir_all(&c);
        t!("No se pudo guardar el paquete: {e}")
    })?;
    Ok(id)
}

/// Borra lo de un paquete. Primero la ficha: si algo falla (en Windows, la fuente en uso), se
/// termina al arrancar.
fn borrar(datos: &Path, id: &str) {
    if es_id(id) {
        let c = carpeta(datos).join(id);
        let _ = std::fs::remove_file(c.join(FICHA));
        let _ = std::fs::remove_dir_all(c);
    }
}

impl App {
    /// Las fuentes de emojis que se usan, para dibujar con ellas fuera de las ventanas.
    pub fn fuentes_de_emojis(&self) -> Vec<PathBuf> {
        self.paquetes.borrow().ficheros(&self.prefs())
    }

    pub fn refrescar_paquetes(&self, v: &VentanaAjustes) {
        v.set_paquetes(ModelRc::new(VecModel::from(self.paquetes.borrow().filas(&self.prefs()))));
    }

    /// Los cambios de los paquetes, en todo lo que está a la vista.
    fn paquetes_cambiados(&self) {
        self.paquetes.borrow().aplicar(&self.prefs());
        self.guardar_preferencias();
        self.vestir_ventanas();
        for c in self.conversaciones.borrow().values() {
            c.recargar_todo(self);
        }
        if let Some(a) = self.ajustes.borrow().as_ref() {
            self.refrescar_paquetes(&a.ventana);
        }
        self.refrescar_chats();
    }

    /// Las fuentes y los botones de ahora, en todas las ventanas abiertas.
    pub fn vestir_ventanas(&self) {
        vestir(&self.principal);
        self.conversaciones.borrow().values().for_each(|c| vestir(&c.ventana));
        self.vinculaciones.borrow().values().for_each(|v| vestir(&v.ventana));
        if let Some(l) = self.lite.borrow().as_ref() {
            vestir(&l.ventana);
        }
        if let Some(a) = self.ajustes.borrow().as_ref() {
            vestir(&a.ventana);
        }
        if let Some(v) = self.visor.borrow().as_ref() {
            vestir(&v.ventana);
        }
        if let Some(d) = self.descubrir.borrow().as_ref() {
            vestir(&d.ventana);
        }
        crate::historias::vestir(self);
    }

    fn cambiar_paquetes(&self, f: impl FnOnce(&mut Vec<Elegido>)) {
        {
            let mut p = self.prefs.borrow_mut();
            // Completa, para poder mover cualquiera.
            let mut lista: Vec<Elegido> = self
                .paquetes
                .borrow()
                .en_orden(&p)
                .iter()
                .map(|(q, activo)| Elegido { id: q.id.clone(), activo: *activo })
                .collect();
            f(&mut lista);
            p.paquetes = lista;
        }
        self.paquetes_cambiados();
    }

    pub fn activar_paquete(&self, id: &str, activo: bool) {
        self.cambiar_paquetes(|l| {
            if let Some(e) = l.iter_mut().find(|e| e.id == id) {
                e.activo = activo;
            }
        });
    }

    /// Un puesto más arriba.
    pub fn subir_paquete(&self, id: &str) {
        self.cambiar_paquetes(|l| {
            if let Some(i) = l.iter().position(|e| e.id == id).filter(|i| *i > 0) {
                l.swap(i - 1, i);
            }
        });
    }

    pub fn quitar_paquete(&self, id: &str) {
        if !es_id(id) {
            return;
        }
        self.paquetes.borrow_mut().0.retain(|q| q.id != id);
        self.cambiar_paquetes(|_| ());
        borrar(&self.datos, id);
        self.avisar_paquetes("", false);
    }

    fn avisar_paquetes(&self, texto: &str, error: bool) {
        if let Some(a) = self.ajustes.borrow().as_ref() {
            a.ventana.set_aviso_paquetes(texto.into());
            a.ventana.set_error_paquetes(error);
        }
    }

    /// «Importar…»: elige un zip o una fuente, o una carpeta.
    pub fn elegir_paquete(self: &Rc<Self>, de_carpeta: bool) {
        let d = rfd::FileDialog::new().set_title(t!("Elige un paquete de emojis"));
        let elegido = if de_carpeta {
            d.pick_folder()
        } else {
            d.add_filter(t!("Paquete de emojis"), &["zip", "ttf", "otf", "ttc"]).pick_file()
        };
        if let Some(origen) = elegido {
            self.importar_paquete(origen);
        }
    }

    pub fn importar_paquete(self: &Rc<Self>, origen: PathBuf) {
        if self.importando_paquete.replace(true) {
            return;
        }
        self.avisar_paquetes(t!("Leyendo el paquete…"), false);
        let en_app = |f: EnApp| {
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(app) = crate::APP.with(|a| a.borrow().clone()) {
                    f(&app);
                }
            });
        };
        let (datos, libre) = (self.datos.clone(), self.paquetes.borrow().libre());
        let hilo = std::thread::Builder::new().name("zumby-paquete".into()).spawn(move || {
            let avance = |van: usize, total: usize| {
                en_app(Box::new(move |app| {
                    app.avisar_paquetes(&t!("Convirtiendo las imágenes: {van} de {total}…"), false);
                }));
            };
            let r = instalar(&datos, &origen, libre, &avance);
            en_app(Box::new(move |app| app.paquete_importado(r)));
        });
        if let Err(e) = hilo {
            self.paquete_importado(Err(t!("No se pudo importar: {e}")));
        }
    }

    fn paquete_importado(&self, r: Result<String, String>) {
        self.importando_paquete.set(false);
        let r = r.and_then(|id| {
            let puesto = self.paquetes.borrow_mut().anadir(&self.datos, &id);
            puesto.map_err(|e| t!("No se pudo cargar el paquete: {e}")).inspect_err(|_| borrar(&self.datos, &id))?;
            Ok(id)
        });
        let id = match r {
            Ok(id) => id,
            Err(e) => {
                eprintln!("[zumby] importar un paquete de emojis: {e}");
                return self.avisar_paquetes(&e, true);
            }
        };
        // Otra versión del mismo paquete: la sustituye.
        let (nombre, de_letras, viejos) = {
            let p = self.paquetes.borrow();
            let ficha = p.0.last().map(|q| q.ficha.clone()).expect("se acaba de añadir");
            let viejos: Vec<String> =
                p.0.iter()
                    .filter(|q| es_id(&q.id) && q.id != id && q.ficha.nombre == ficha.nombre)
                    .map(|q| q.id.clone())
                    .collect();
            let de_letras = ficha.emoticonos.iter().any(|e| crate::emoticonos::es_de_letra(&e.codigo));
            (ficha.nombre, de_letras, viejos)
        };
        self.paquetes.borrow_mut().0.retain(|q| !viejos.contains(&q.id));
        self.cambiar_paquetes(|l| {
            l.retain(|e| e.id != id);
            l.insert(0, Elegido { id, activo: true });
        });
        for v in &viejos {
            borrar(&self.datos, v);
        }
        let mut aviso = t!("«{nombre}» es ahora el paquete principal.");
        if de_letras && !self.prefs().emoticonos_letras {
            aviso.push_str(t!(" Para ver sus emoticonos de letras, como (L), marca «También los de letras»."));
        }
        self.avisar_paquetes(&aviso, false);
    }
}

/// Algo que hacer en el hilo de la interfaz.
type EnApp = Box<dyn FnOnce(&Rc<App>) + Send>;

/// Los callbacks de la sección, en Ajustes.
pub fn conectar(v: &VentanaAjustes, app: &Rc<App>) {
    let con = {
        let debil = Rc::downgrade(app);
        move |f: &dyn Fn(&Rc<App>)| {
            if let Some(app) = debil.upgrade() {
                f(&app);
            }
        }
    };
    v.on_activar_paquete({
        let con = con.clone();
        move |id: SharedString, activo| con(&|app| app.activar_paquete(&id, activo))
    });
    v.on_subir_paquete({
        let con = con.clone();
        move |id: SharedString| con(&|app| app.subir_paquete(&id))
    });
    v.on_quitar_paquete({
        let con = con.clone();
        move |id: SharedString| con(&|app| app.quitar_paquete(&id))
    });
    v.on_importar_paquete(move |de_carpeta| con(&|app| app.elegir_paquete(de_carpeta)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn se_instala_y_se_borra() {
        let datos = std::env::temp_dir().join(format!("zumby-packs-{}", std::process::id()));
        let origen = datos.join("Mis Emojis");
        std::fs::create_dir_all(&origen).unwrap();
        image::RgbaImage::from_pixel(72, 72, image::Rgba([9, 9, 9, 255])).save(origen.join("1f600.png")).unwrap();
        let instalar = || instalar(&datos, &origen, 0, &|_, _| ()).unwrap();
        assert_eq!((instalar(), instalar()), ("mis-emojis".into(), "mis-emojis-2".into()));

        let mut p = Paquetes::cargar(&datos, &datos);
        assert_eq!(p.0.len(), 2);
        let mut prefs = Preferencias {
            paquetes: vec![
                Elegido { id: "mis-emojis-2".into(), activo: false },
                Elegido { id: "mis-emojis".into(), activo: true },
            ],
            ..Preferencias::default()
        };
        let filas = p.filas(&prefs);
        assert_eq!((filas[0].id.as_str(), filas[0].principal, filas[1].principal), ("mis-emojis-2", false, true));
        assert_eq!(filas[1].detalle, "1 emoji");
        prefs.paquetes.clear();
        assert!(p.filas(&prefs).iter().all(|f| f.activo));

        borrar(&datos, "mis-emojis");
        borrar(&datos, "../Mis Emojis");
        assert!(origen.exists());
        p = Paquetes::cargar(&datos, &datos);
        assert_eq!(p.0.len(), 1);
        std::fs::remove_dir_all(&datos).unwrap();
    }
}
