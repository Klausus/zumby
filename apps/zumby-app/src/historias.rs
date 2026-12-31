//! Estados (historias, CLAUDE.md §11): la lista con sus anillos y el visor (`ui/estados.slint`).
//!
//! - Un estado solo se marca como visto cuando se enseña de verdad: descargarlo o preparar el
//!   siguiente no cuenta.
//! - Las fotos y los textos pasan solos a los [`SEGUNDOS`]; los vídeos, al terminar. Escribir una
//!   respuesta o minimizar la ventana lo para.
//! - El vídeo va dentro de la ventana, como en el chat (`video.rs`); en Linux, en una aparte.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use slint::{
    Color, ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode, VecModel,
};
use zumby_core::nucleo::HechoHistoria;
use zumby_core::protocolo::{ChatStories, FormattedText, Story, StoryContent, StoryRef, StoryViewers};

use crate::publicar::Publicar;
use crate::video::{Integrado, Video};
use crate::{App, FilaEspectador, FilaEstado, ReaccionEstado, VentanaEstados, conversacion, cuentas, lista, visor};
use zumby_i18n::t;

/// Lo que se ve una foto o un texto.
const SEGUNDOS: f32 = 6.0;
const PASO: Duration = Duration::from_millis(100);
/// Cuántas reacciones se ofrecen.
const REACCIONES: usize = 4;

#[derive(Default)]
pub struct Historias {
    visor: RefCell<Option<Rc<Visor>>>,
    /// Se ven los ocultos (plegados, por defecto).
    ocultos: Cell<bool>,
    /// El estado que se está preparando o publicando (sigue aunque se cierre la ventana).
    publicar: Publicar,
}

/// Quién se está viendo y por dónde se va.
struct Actual {
    cuenta: String,
    de: ChatStories,
    indice: usize,
    /// El de `indice` ya se ha enseñado (y se ha dicho al servicio).
    visto: bool,
}

impl Actual {
    fn historia(&self) -> StoryRef {
        StoryRef { chat_id: self.de.chat_id.clone(), story_id: self.de.stories[self.indice].id.clone() }
    }
}

struct Visor {
    ventana: VentanaEstados,
    actual: RefCell<Option<Actual>>,
    /// Los de la misma sección, para pasar al siguiente: (cuenta, chat).
    cola: RefCell<Vec<(String, String)>>,
    /// Los ya pedidos de quien se está viendo, por su id.
    pedidas: RefCell<HashMap<String, Story>>,
    /// Cambia con cada estado: lo que llega tarde de otro se descarta.
    turno: Cell<u64>,
    reloj: Timer,
    /// Segundos que se llevan viendo y los que dura.
    segundos: Cell<(f32, f32)>,
    pausado: Cell<bool>,
    escribiendo: Cell<bool>,
    sin_sonido: Cell<bool>,
    video: Rc<Integrado>,
    aviso: Timer,
    /// Se está mirando quién lo ha visto: los que han llegado y desde dónde pedir más.
    viendo_quien: Cell<bool>,
    espectadores: Rc<VecModel<FilaEspectador>>,
    mas_espectadores: RefCell<String>,
}

// ───────────────────────────── La lista ─────────────────────────────

#[derive(Clone, Copy, PartialEq, PartialOrd, Eq, Ord, Debug)]
enum Seccion {
    Propios,
    Recientes,
    Vistos,
    Ocultos,
    /// De quien no sigues: solo se ven desde su conversación.
    Sueltos,
}

fn seccion(h: &ChatStories) -> Seccion {
    if h.is_self {
        Seccion::Propios
    } else if h.unlisted {
        Seccion::Sueltos
    } else if h.hidden {
        Seccion::Ocultos
    } else if h.stories.iter().any(|s| !s.seen) {
        Seccion::Recientes
    } else {
        Seccion::Vistos
    }
}

fn ultima(h: &ChatStories) -> i64 {
    h.stories.last().map_or(0, |s| s.date)
}

/// Cierra la ventana, si está abierta.
pub fn cerrar() {
    con(|_, v| v.ventana.invoke_cerrar());
}

/// Por secciones y, dentro de cada una, primero lo último publicado.
fn ordenar(todas: &mut [(String, ChatStories)]) {
    todas.sort_by_key(|(_, h)| (seccion(h), std::cmp::Reverse(ultima(h))));
}

/// «hace 20 min», «hace 3 h», «ayer».
fn hace(fecha: i64, ahora: i64) -> String {
    match (ahora - fecha).max(0) {
        s if s < 60 => t!("ahora mismo").into(),
        s if s < 3600 => t!("hace {} min", s / 60),
        s if s < 86_400 => t!("hace {} h", s / 3600),
        _ => conversacion::hora_corta(fecha),
    }
}

/// El anillo en trozos, uno por estado: (los nuevos, los vistos), como dibujos de 48 × 48.
fn anillo(vistos: &[bool]) -> (String, String) {
    const RADIO: f32 = 22.0;
    let n = vistos.len() as f32;
    let vuelta = std::f32::consts::TAU;
    // Con muchos, sin separación: no se distinguirían.
    let hueco = if vistos.len() > 1 && vistos.len() <= 24 { 4.0 / RADIO } else { 0.0 };
    let punto = |angulo: f32| format!("{:.2} {:.2}", 24.0 + RADIO * angulo.sin(), 24.0 - RADIO * angulo.cos());
    let (mut nuevos, mut viejos) = (String::new(), String::new());
    for (i, visto) in vistos.iter().enumerate() {
        let (desde, hasta) = (vuelta * i as f32 / n + hueco / 2.0, vuelta * (i + 1) as f32 / n - hueco / 2.0);
        let medio = (desde + hasta) / 2.0;
        // En dos arcos: uno solo no puede dar la vuelta entera.
        let trozo = format!("M {} A 22 22 0 0 1 {} A 22 22 0 0 1 {} ", punto(desde), punto(medio), punto(hasta));
        if *visto { &mut viejos } else { &mut nuevos }.push_str(&trozo);
    }
    (nuevos, viejos)
}

fn cabecera(titulo: &str, detalle: String, plegable: bool, plegada: bool) -> FilaEstado {
    FilaEstado {
        cabecera: true,
        titulo: titulo.into(),
        detalle: detalle.into(),
        plegable,
        plegada,
        ..Default::default()
    }
}

fn filas(todas: &[(String, ChatStories)], activa: Option<(&str, &str)>, ocultos: bool, ahora: i64) -> Vec<FilaEstado> {
    let mut filas = Vec::new();
    let mut anterior = Seccion::Propios;
    for (cuenta, h) in todas {
        let de = seccion(h);
        if de != anterior {
            anterior = de;
            filas.push(match de {
                Seccion::Recientes => cabecera(t!("Recientes"), String::new(), false, false),
                Seccion::Ocultos => {
                    let n = todas.iter().filter(|(_, h)| seccion(h) == de).count();
                    cabecera(t!("Ocultos"), format!("({n})"), true, !ocultos)
                }
                _ => cabecera(t!("Vistos"), String::new(), false, false),
            });
        }
        if de == Seccion::Ocultos && !ocultos {
            continue;
        }
        let vistos: Vec<bool> = h.stories.iter().map(|s| s.seen || h.is_self).collect();
        let (anillo_nuevos, anillo_vistos) = anillo(&vistos);
        let (fondo, tinta) = conversacion::colores_avatar(&h.title);
        let (etiqueta, color_etiqueta) = cuentas::etiqueta(cuenta);
        let mut detalle = hace(ultima(h), ahora);
        if h.stories.len() > 1 {
            detalle = t!("{detalle} · {} estados", h.stories.len());
        }
        filas.push(FilaEstado {
            cuenta: cuenta.as_str().into(),
            id: h.chat_id.as_str().into(),
            titulo: if h.is_self { t!("Mi estado").into() } else { crate::texto::titulo(&h.title).into() },
            detalle: detalle.into(),
            iniciales: conversacion::iniciales(&h.title).into(),
            fondo,
            tinta,
            anillo_nuevos: anillo_nuevos.into(),
            anillo_vistos: anillo_vistos.into(),
            nuevos: vistos.contains(&false),
            propio: h.is_self,
            activa: activa == Some((cuenta.as_str(), h.chat_id.as_str())),
            etiqueta: etiqueta.into(),
            color_etiqueta,
            ..Default::default()
        });
    }
    filas
}

/// La foto de quien tiene estados: la de su chat o la tuya.
fn foto_de(app: &App, cuenta: &str, chat: &str, propio: bool) -> SharedString {
    if propio {
        return app.foto_propia(cuenta);
    }
    let chat = app.nucleo.chat(cuenta, chat).ok().flatten();
    crate::fotos::clave(cuenta, chat.as_ref().and_then(|c| c.photo.as_deref()))
}

fn con_fotos(app: &App, mut filas: Vec<FilaEstado>) -> Vec<FilaEstado> {
    for f in filas.iter_mut().filter(|f| !f.id.is_empty()) {
        f.foto = foto_de(app, &f.cuenta, &f.id, f.propio);
    }
    filas
}

/// Para la conversación con alguien: 0 no tiene estados, 1 vistos, 2 alguno nuevo.
fn marca(todas: &[(String, ChatStories)], cuenta: &str, chat: &str) -> i32 {
    let suyos = todas.iter().find(|(c, h)| c == cuenta && h.chat_id == chat && !h.is_self && !h.stories.is_empty());
    suyos.map_or(0, |(_, h)| if h.stories.iter().any(|s| !s.seen) { 2 } else { 1 })
}

pub fn marca_de(app: &App, cuenta: &str, chat: &str) -> i32 {
    marca(&app.nucleo.historias(), cuenta, chat)
}

/// Pinta la lista en la pestaña «Estados», en la ventana (si está abierta) y los contadores.
pub fn pintar(app: &App) {
    let mut todas = app.nucleo.historias();
    for c in app.conversaciones.borrow().values() {
        c.ventana.set_con_estados(marca(&todas, &c.cuenta, &c.chat));
    }
    todas.retain(|(_, h)| !h.unlisted);
    let publica = !app.nucleo.cuentas_con_historias().is_empty();
    app.principal.set_puede_publicar(publica);
    // Las que solo tenían un directo se quedan sin nada.
    todas.retain(|(_, h)| !h.stories.is_empty());
    ordenar(&mut todas);
    let nuevas = todas.iter().filter(|(_, h)| seccion(h) == Seccion::Recientes).count() as i32;
    app.principal.set_estados_nuevos(nuevas);
    if let Some(l) = app.lite() {
        l.ventana.set_estados_nuevos(nuevas);
    }
    let (ahora, ocultos) = (crate::ahora(), app.historias.ocultos.get());
    let visor = app.historias.visor.borrow().clone();
    if let Some(v) = visor {
        v.ventana.set_puede_publicar(publica);
        let actual = v.actual.borrow();
        let activa = actual.as_ref().map(|a| (a.cuenta.as_str(), a.de.chat_id.as_str()));
        v.ventana.set_filas(ModelRc::new(VecModel::from(con_fotos(app, filas(&todas, activa, ocultos, ahora)))));
    }
    let (filtro, busqueda) = app.filtro_y_busqueda();
    let habia = !todas.is_empty();
    let busqueda = lista::normalizar(busqueda.trim());
    todas.retain(|(c, h)| {
        filtro.as_ref().is_none_or(|f| f == c)
            && (busqueda.is_empty() || lista::normalizar(&h.title).contains(&busqueda))
    });
    let vacio = if habia && !busqueda.is_empty() {
        t!("No hay estados de nadie que se llame así.")
    } else {
        t!("No hay estados recientes.")
    };
    app.principal.set_estados(ModelRc::new(VecModel::from(con_fotos(app, filas(&todas, None, ocultos, ahora)))));
    app.principal.set_estados_vacio(vacio.into());
}

pub fn plegar(app: &App) {
    app.historias.ocultos.set(!app.historias.ocultos.get());
    pintar(app);
}

// ───────────────────────────── El visor ─────────────────────────────

/// Abre la ventana de estados. Con `quien` (cuenta, chat), por el primero sin ver.
pub fn abrir(app: &Rc<App>, quien: Option<(&str, &str)>) {
    let existente = app.historias.visor.borrow().clone();
    let v = match existente {
        Some(v) => v,
        None => match Visor::crear() {
            Ok(v) => {
                *app.historias.visor.borrow_mut() = Some(v.clone());
                v
            }
            Err(e) => return eprintln!("[zumby] no se pudo abrir la ventana de estados: {e}"),
        },
    };
    v.ventana.window().set_minimized(false);
    if let Err(e) = crate::mostrar(&v.ventana) {
        eprintln!("[zumby] no se pudo mostrar la ventana de estados: {e}");
    }
    v.ventana.invoke_enfocar();
    match quien {
        Some((cuenta, chat)) => v.ver(app, cuenta, chat),
        None => pintar(app),
    }
}

/// Abre la ventana para publicar un estado.
pub fn publicar(app: &Rc<App>) {
    abrir(app, None);
    con(|app, v| {
        v.dejar(app);
        app.historias.publicar.empezar(app, &v.ventana);
        v.ventana.set_tipo(5);
        pintar(app);
    });
}

/// Con lo que se está publicando, si la ventana está abierta.
pub fn con_publicar(f: impl FnOnce(&Rc<App>, &Publicar, &VentanaEstados)) {
    con(|app, v| f(app, &app.historias.publicar, &v.ventana));
}

/// Ha terminado de publicarse. Si no se ha podido, se vuelve a enseñar para reintentarlo.
pub fn publicada(app: &Rc<App>, error: Option<String>) {
    if error.is_some() && app.historias.visor.borrow().is_none() {
        abrir(app, None);
    }
    let visor = app.historias.visor.borrow().clone();
    // Se cerró la ventana y ha salido bien: no hay nada que decir.
    let Some(v) = visor else { return app.historias.publicar.soltar() };
    let bien = app.historias.publicar.terminado(&v.ventana, error);
    if bien && v.ventana.get_tipo() == 5 {
        v.avisar_en_grande(t!("Estado publicado. Lo tienes en «Mi estado»."));
    } else if !bien && v.ventana.get_tipo() != 5 {
        v.dejar(app);
        v.ventana.set_tipo(5);
    }
}

/// Una página de quién ha visto el estado (tuyo) que se está mirando.
pub fn espectadores(cuenta: &str, historia: &StoryRef, primera: bool, resultado: Result<StoryViewers, String>) {
    con(|_, v| {
        let es_la_actual = v.actual.borrow().as_ref().is_some_and(|a| a.cuenta == cuenta && a.historia() == *historia);
        if !es_la_actual || !v.viendo_quien.get() {
            return;
        }
        if primera {
            v.espectadores.set_vec(Vec::new());
        }
        match resultado {
            Ok(p) => {
                let ahora = crate::ahora();
                v.espectadores.extend(p.viewers.iter().map(|q| {
                    let nombre =
                        if q.name.is_empty() { t!("Alguien").into() } else { crate::texto::una_linea(&q.name) };
                    let (fondo, tinta) = conversacion::colores_avatar(&nombre);
                    FilaEspectador {
                        detalle: hace(q.date, ahora).into(),
                        reaccion: q.reaction.as_deref().map(crate::texto::emoji).unwrap_or_default().into(),
                        iniciales: conversacion::iniciales(&nombre).into(),
                        nombre: nombre.into(),
                        fondo,
                        tinta,
                    }
                }));
                v.ventana.set_espectadores_aviso(t!("Todavía no lo ha visto nadie.").into());
                v.ventana.set_mas_espectadores(!p.next_offset.is_empty());
                *v.mas_espectadores.borrow_mut() = p.next_offset;
            }
            Err(e) => {
                v.ventana.set_espectadores_aviso(t!("No se puede saber: {e}").into());
                v.ventana.set_mas_espectadores(false);
            }
        }
    });
}

/// Con el visor, si está abierto.
fn con(f: impl FnOnce(&Rc<App>, &Rc<Visor>)) {
    let Some(app) = crate::APP.with(|a| a.borrow().clone()) else { return };
    let visor = app.historias.visor.borrow().clone();
    if let Some(v) = visor {
        f(&app, &v);
    }
}

/// Ha llegado un estado pedido.
pub fn recibida(app: &Rc<App>, cuenta: &str, historia: &StoryRef, resultado: Result<Box<Story>, String>) {
    con(|_, v| {
        let es_la_actual = match v.actual.borrow().as_ref() {
            Some(a) if a.cuenta == cuenta && a.de.chat_id == historia.chat_id => a.historia() == *historia,
            _ => return,
        };
        match resultado {
            Ok(h) => {
                v.pedidas.borrow_mut().insert(historia.story_id.clone(), *h);
                if es_la_actual {
                    v.mostrar(app);
                } else {
                    // El siguiente: que su fichero esté cuando toque.
                    v.descargar_si_falta(app, &historia.story_id);
                }
            }
            Err(e) if es_la_actual => {
                eprintln!("[zumby] {cuenta}: no se pudo pedir un estado: {e}");
                v.avisar_en_grande(t!("No se puede ver: quizá ya ha caducado."));
            }
            Err(_) => {}
        }
    });
}

pub fn descargado(app: &Rc<App>, cuenta: &str, fichero: &str, ruta: &Result<PathBuf, String>) {
    con(|_, v| {
        if v.actual.borrow().as_ref().is_none_or(|a| a.cuenta != cuenta) {
            return;
        }
        let mut era = None;
        for (id, h) in v.pedidas.borrow_mut().iter_mut() {
            if let StoryContent::Photo { file } | StoryContent::Video { file, .. } = &mut h.content
                && file.id == fichero
            {
                file.path = ruta.as_ref().ok().map(|r| r.display().to_string());
                era = Some(id.clone());
            }
        }
        if era.is_none() || era != v.actual.borrow().as_ref().map(|a| a.historia().story_id) {
            return;
        }
        match ruta {
            Ok(_) => v.mostrar(app),
            Err(_) => v.avisar_en_grande(t!("No se pudo descargar.")),
        }
    });
}

/// Se ha contestado o reaccionado (o no se ha podido).
pub fn hecho(cuenta: &str, historia: &StoryRef, resultado: Result<HechoHistoria, String>) {
    con(|app, v| {
        let es_la_actual = v.actual.borrow().as_ref().is_some_and(|a| a.cuenta == cuenta && a.historia() == *historia);
        match resultado {
            Ok(HechoHistoria::Respondida) => v.avisar(t!("Respuesta enviada")),
            Ok(HechoHistoria::Reaccion(emoji)) if es_la_actual => {
                if let Some(h) = v.pedidas.borrow_mut().get_mut(&historia.story_id) {
                    h.chosen_reaction = emoji;
                    v.pintar_reacciones(h);
                }
            }
            Ok(HechoHistoria::Reaccion(_)) => {}
            Ok(HechoHistoria::Eliminada) => {
                if es_la_actual {
                    v.dejar(app);
                    v.avisar_en_grande(t!("Estado eliminado."));
                    pintar(app);
                }
            }
            Ok(HechoHistoria::Ocultas(si)) => {
                if es_la_actual {
                    v.ventana.set_oculto(si);
                    v.avisar(if si {
                        t!("Ahora está en «Ocultos», también en el móvil")
                    } else {
                        t!("Vuelve a salir con los demás")
                    });
                }
            }
            Err(e) => v.avisar(&t!("No se ha podido: {e}")),
        }
    });
}

impl Visor {
    fn crear() -> Result<Rc<Self>, slint::PlatformError> {
        let ventana = VentanaEstados::new()?;
        crate::paquetes::vestir(&ventana);
        crate::fotos::vestir(&ventana);
        let v = Rc::new(Self {
            ventana,
            actual: RefCell::default(),
            cola: RefCell::default(),
            pedidas: RefCell::default(),
            turno: Cell::new(0),
            reloj: Timer::default(),
            segundos: Cell::new((0.0, SEGUNDOS)),
            pausado: Cell::new(false),
            escribiendo: Cell::new(false),
            sin_sonido: Cell::new(false),
            video: Rc::default(),
            aviso: Timer::default(),
            viendo_quien: Cell::new(false),
            espectadores: Rc::default(),
            mas_espectadores: RefCell::default(),
        });
        let w = &v.ventana;
        w.set_espectadores(ModelRc::from(v.espectadores.clone()));
        w.on_publicar(|| con(|app, _| publicar(app)));
        w.on_elegir_fichero(|| con_publicar(|_, p, w| p.elegir(w)));
        w.on_cambiar_cuenta(|i| con_publicar(|app, p, w| p.cambiar_cuenta(app, w, i)));
        w.on_publicar_ya(|pie| con_publicar(|app, p, w| p.publicar(app, w, &pie)));
        w.on_elegir_quien(|q| con_publicar(|app, p, w| p.elegir_quien(app, w, q)));
        w.on_elegir_personas(|q| con_publicar(|app, p, w| p.elegir_personas(app, w, q)));
        w.on_buscar_persona(|t| con_publicar(|app, p, w| p.buscar_persona(app, w, &t)));
        w.on_marcar_persona(|id| con_publicar(|_, p, w| p.marcar_persona(w, &id)));
        w.on_aceptar_personas(|| con_publicar(|app, p, w| p.aceptar_personas(app, w)));
        w.on_cerrar_personas(|| con_publicar(|_, p, w| p.cerrar_personas(w)));
        w.on_solo_texto(|si| con_publicar(|app, p, w| p.solo_texto(app, w, si)));
        w.on_texto_nuevo(|t| con_publicar(|_, p, w| p.cambiar_texto(w, Some(&t), None)));
        w.on_fondo_nuevo(|f| con_publicar(|_, p, w| p.cambiar_texto(w, None, Some(f))));
        w.on_cancelar_publicar(|| {
            con(|app, v| {
                v.dejar(app);
                app.historias.publicar.soltar();
                v.ventana.invoke_enfocar();
                pintar(app);
            })
        });
        w.on_ver_quien(|| con(|app, v| v.ver_quien(app, !v.viendo_quien.get())));
        w.on_ver_mas_espectadores(|| con(|app, v| v.pedir_espectadores(app)));
        w.on_eliminar(|| con(|app, v| v.con_actual(|a| app.nucleo.eliminar_historia(&a.cuenta, a.historia()))));
        w.on_ocultar(|| {
            con(|app, v| {
                let oculto = v.ventana.get_oculto();
                v.con_actual(|a| app.nucleo.ocultar_historias(&a.cuenta, a.historia(), !oculto));
            })
        });
        w.on_arrastrar(|| con(|_, v| crate::arrastrar(v.ventana.window())));
        w.on_minimizar(|| {
            con(|_, v| {
                v.poner_pausa(true);
                v.ventana.window().set_minimized(true);
            })
        });
        w.on_maximizar(|| con(|_, v| crate::alternar_maximizada(v.ventana.window())));
        w.on_cerrar(|| {
            con(|app, v| {
                v.dejar(app);
                app.historias.publicar.soltar();
                let _ = v.ventana.hide();
                // Se suelta en otro momento: aquí aún se está dentro de su callback.
                let visor = app.historias.visor.borrow_mut().take();
                Timer::single_shot(Duration::ZERO, move || drop(visor));
            })
        });
        w.window().on_close_requested(|| {
            con(|_, v| v.ventana.invoke_cerrar());
            slint::CloseRequestResponse::HideWindow
        });
        w.on_abrir(|cuenta, chat| con(|app, v| v.ver(app, &cuenta, &chat)));
        w.on_plegar(|| con(|app, _| plegar(app)));
        w.on_anterior(|| con(|app, v| v.pasar(app, false)));
        w.on_siguiente(|| con(|app, v| v.pasar(app, true)));
        w.on_pausar(|| con(|_, v| v.poner_pausa(!v.pausado.get())));
        w.on_escribiendo(|si| {
            con(|_, v| {
                v.escribiendo.set(si);
                v.aplicar_pausa();
            })
        });
        w.on_sonido(|| {
            con(|_, v| {
                v.sin_sonido.set(!v.sin_sonido.get());
                v.ventana.set_sin_sonido(v.sin_sonido.get());
                v.aplicar_sonido();
            })
        });
        w.on_dejar_de_ver(|| {
            con(|app, v| {
                v.dejar(app);
                pintar(app);
            })
        });
        w.on_reaccionar(|emoji| con(|app, v| v.reaccionar(app, &emoji)));
        w.on_responder(|texto| con(|app, v| v.responder(app, &texto)));
        w.on_abrir_video_fuera(|| {
            con(|app, v| {
                if let Some(ruta) = v.ruta_actual() {
                    v.poner_pausa(true);
                    v.marcar_visto(app);
                    crate::video::abrir_ventana(&Video::Fichero(ruta), 0.0);
                }
            })
        });
        Ok(v)
    }

    /// Empieza a ver los de alguien, por el primero que no se ha visto.
    fn ver(&self, app: &Rc<App>, cuenta: &str, chat: &str) {
        let mut todas = app.nucleo.historias();
        ordenar(&mut todas);
        let Some((_, de)) = todas.iter().find(|(c, h)| c == cuenta && h.chat_id == chat && !h.stories.is_empty())
        else {
            return;
        };
        let suya = seccion(de);
        let cola = todas
            .iter()
            // Los de quien no sigues, sueltos: al acabar no se pasa a otra persona.
            .filter(|(c, h)| seccion(h) == suya && (suya != Seccion::Sueltos || (c == cuenta && h.chat_id == chat)))
            .map(|(c, h)| (c.clone(), h.chat_id.clone()));
        *self.cola.borrow_mut() = cola.collect();
        let de = de.clone();
        self.empezar(app, cuenta, de);
    }

    fn empezar(&self, app: &Rc<App>, cuenta: &str, de: ChatStories) {
        self.dejar(app);
        let indice = de.stories.iter().position(|s| !s.seen).unwrap_or(0);
        let w = &self.ventana;
        let (fondo, tinta) = conversacion::colores_avatar(&de.title);
        let nombre = crate::texto::titulo(&de.title);
        w.set_iniciales(conversacion::iniciales(&de.title).into());
        w.set_foto_perfil(foto_de(app, cuenta, &de.chat_id, de.is_self));
        w.set_fondo(fondo);
        w.set_tinta(tinta);
        w.set_nombre_corto(nombre.split(' ').next().unwrap_or_default().into());
        w.set_titulo(if de.is_self { t!("Mi estado").into() } else { nombre.into() });
        w.set_total(de.stories.len() as i32);
        w.set_propio(de.is_self);
        w.set_oculto(de.hidden);
        w.set_puede_ocultar(!de.is_self && !de.unlisted);
        *self.actual.borrow_mut() = Some(Actual { cuenta: cuenta.into(), de, indice, visto: false });
        self.poner_pausa(false);
        self.cargar(app);
        pintar(app);
    }

    /// Suelta lo que se está viendo.
    fn dejar(&self, app: &App) {
        self.soltar(app);
        self.actual.borrow_mut().take();
        self.pedidas.borrow_mut().clear();
        self.ventana.set_tipo(0);
    }

    /// Lo del estado actual: el vídeo, la foto y el aviso al servicio de que ya no se ve.
    fn soltar(&self, app: &App) {
        self.turno.set(self.turno.get() + 1);
        self.reloj.stop();
        self.aviso.stop();
        self.video.cerrar();
        self.ventana.set_foto(Image::default());
        self.ventana.set_aviso(SharedString::new());
        self.ventana.invoke_vaciar_respuesta();
        self.ventana.set_eliminando(false);
        self.ver_quien(app, false);
        if let Some(a) = self.actual.borrow_mut().as_mut()
            && std::mem::take(&mut a.visto)
        {
            app.nucleo.historia_abierta(&a.cuenta, a.historia(), false);
        }
    }

    /// El siguiente o el anterior: de la misma persona o, si no hay más, de otra.
    fn pasar(&self, app: &Rc<App>, adelante: bool) {
        let otra = {
            let mut actual = self.actual.borrow_mut();
            let Some(a) = actual.as_mut() else { return };
            let nuevo = if adelante { a.indice.checked_add(1) } else { a.indice.checked_sub(1) };
            match nuevo.filter(|n| *n < a.de.stories.len()) {
                Some(n) => {
                    drop(actual);
                    self.soltar(app);
                    if let Some(a) = self.actual.borrow_mut().as_mut() {
                        a.indice = n;
                    }
                    self.cargar(app);
                    return;
                }
                None => (a.cuenta.clone(), a.de.chat_id.clone()),
            }
        };
        let cola = self.cola.borrow().clone();
        let todas = app.nucleo.historias();
        let sitio = cola.iter().position(|x| *x == otra);
        // Se salta a quien se haya quedado sin ninguno.
        let vivo = |(c, chat): &&(String, String)| {
            todas.iter().find(|(c2, h)| c2 == c && h.chat_id == *chat && !h.stories.is_empty()).is_some()
        };
        let siguiente = match sitio {
            Some(i) if adelante => cola[i + 1..].iter().find(vivo),
            Some(i) => cola[..i].iter().rev().find(vivo),
            None => None,
        };
        match siguiente.and_then(|(c, chat)| todas.iter().find(|(c2, h)| c2 == c && h.chat_id == *chat)) {
            Some((c, h)) => self.empezar(app, c, h.clone()),
            // El primero de todos: se queda donde está.
            None if !adelante => {}
            None => {
                self.dejar(app);
                pintar(app);
            }
        }
    }

    /// Pide el estado actual (o lo enseña, si ya está) y el siguiente, para que no haya que esperar.
    fn cargar(&self, app: &Rc<App>) {
        let (cuenta, historia, fecha, indice, siguiente) = {
            let actual = self.actual.borrow();
            let Some(a) = actual.as_ref() else { return };
            let siguiente = a.de.stories.get(a.indice + 1).map(|s| StoryRef { story_id: s.id.clone(), ..a.historia() });
            (a.cuenta.clone(), a.historia(), a.de.stories[a.indice].date, a.indice, siguiente)
        };
        let w = &self.ventana;
        w.set_actual(indice as i32);
        w.set_progreso(0.0);
        w.set_pie(SharedString::new());
        w.set_puede_responder(false);
        w.set_reacciones(ModelRc::default());
        w.set_visualizaciones(t!("Visualizaciones").into());
        w.set_puede_ver_quien(false);
        w.set_detalle(format!("{} · {}", hace(fecha, crate::ahora()), cuentas::nombre(&cuenta)).into());
        self.avisar_en_grande(t!("Cargando…"));
        if self.pedidas.borrow().contains_key(&historia.story_id) {
            self.mostrar(app);
        } else {
            app.nucleo.pedir_historia(&cuenta, historia);
        }
        if let Some(s) = siguiente.filter(|s| !self.pedidas.borrow().contains_key(&s.story_id)) {
            app.nucleo.pedir_historia(&cuenta, s);
        }
    }

    fn descargar_si_falta(&self, app: &App, id: &str) {
        let pedidas = self.pedidas.borrow();
        let actual = self.actual.borrow();
        if let (Some(a), Some(h)) = (actual.as_ref(), pedidas.get(id))
            && let StoryContent::Photo { file } | StoryContent::Video { file, .. } = &h.content
            && file.path.is_none()
        {
            app.nucleo.descargar(&a.cuenta, &file.id);
        }
    }

    fn ruta_actual(&self) -> Option<PathBuf> {
        let id = self.actual.borrow().as_ref()?.historia().story_id;
        match &self.pedidas.borrow().get(&id)?.content {
            StoryContent::Photo { file } | StoryContent::Video { file, .. } => file.path.as_ref().map(PathBuf::from),
            _ => None,
        }
    }

    /// Enseña el estado actual, que ya ha llegado. Si falta su fichero, lo pide.
    fn mostrar(&self, app: &Rc<App>) {
        let Some(id) = self.actual.borrow().as_ref().map(|a| a.historia().story_id) else { return };
        let Some(h) = self.pedidas.borrow().get(&id).cloned() else { return };
        let w = &self.ventana;
        w.set_pie(crate::texto::para_mostrar(&h.caption.text).into());
        w.set_puede_responder(h.can_reply);
        self.pintar_reacciones(&h);
        w.set_visualizaciones(match h.views {
            // El servicio no lo dice (en Signal, con las confirmaciones desactivadas).
            None if !h.can_see_viewers => t!("Visualizaciones: no se sabe").into(),
            Some(1) => t!("1 visualización").into(),
            n => t!("{} visualizaciones", n.unwrap_or(0)).into(),
        });
        w.set_puede_ver_quien(h.can_see_viewers);
        match &h.content {
            StoryContent::Text { text, background } => {
                let c = background.unwrap_or(0x2b_4c_7e);
                w.set_texto(crate::texto::para_mostrar(text).into());
                w.set_fondo_texto(Color::from_rgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8));
                w.set_tipo(2);
                self.en_marcha(app, SEGUNDOS);
            }
            StoryContent::Unsupported => {
                // No se contesta a algo que no se ha visto.
                w.set_puede_responder(false);
                w.set_reacciones(ModelRc::default());
                self.avisar_en_grande(t!("Zumby todavía no sabe enseñar este estado. Ábrelo en el móvil."));
            }
            StoryContent::Photo { file } => match &file.path {
                Some(ruta) => decodificar(ruta.into(), self.turno.get()),
                None => self.descargar_si_falta(app, &id),
            },
            StoryContent::Video { file, duration } => match &file.path {
                Some(ruta) => self.mostrar_video(app, Path::new(ruta), *duration),
                None => self.descargar_si_falta(app, &id),
            },
        }
    }

    fn mostrar_video(&self, app: &Rc<App>, ruta: &Path, duracion: u32) {
        let w = &self.ventana;
        w.set_tipo(3);
        w.set_video_fuera(cfg!(target_os = "linux"));
        if cfg!(target_os = "linux") {
            return;
        }
        let (turno, ruta, app) = (self.turno.get(), ruta.to_path_buf(), Rc::downgrade(app));
        // Cuando la ventana ya ha repartido el sitio (con el pie, el hueco es más bajo).
        Timer::single_shot(Duration::from_millis(30), move || {
            con(|_, v| {
                let Some(app) = app.upgrade().filter(|_| v.turno.get() == turno) else { return };
                match v.video.abrir(v.ventana.window(), &Video::Fichero(ruta), 0.0, v.hueco()) {
                    Ok(()) => v.en_marcha(&app, duracion.max(1) as f32),
                    Err(e) => {
                        eprintln!("[zumby] no se pudo abrir el vídeo de un estado: {e}");
                        v.ventana.set_video_fuera(true);
                    }
                }
            });
        });
    }

    fn hueco(&self) -> wry::Rect {
        let w = &self.ventana;
        wry::Rect {
            position: wry::dpi::LogicalPosition::new(w.get_hueco_x(), w.get_hueco_y()).into(),
            size: wry::dpi::LogicalSize::new(w.get_hueco_ancho().max(1.0), w.get_hueco_alto().max(1.0)).into(),
        }
    }

    /// Ya se ve: cuenta como visto y empieza a correr el tiempo.
    fn en_marcha(&self, app: &App, duracion: f32) {
        self.marcar_visto(app);
        self.segundos.set((0.0, duracion));
        let turno = self.turno.get();
        self.reloj.start(TimerMode::Repeated, PASO, move || {
            con(|app, v| {
                if v.turno.get() == turno {
                    v.tic(app);
                }
            })
        });
    }

    fn marcar_visto(&self, app: &App) {
        if let Some(a) = self.actual.borrow_mut().as_mut()
            && !a.visto
            && !a.de.is_self
        {
            a.visto = true;
            app.nucleo.historia_abierta(&a.cuenta, a.historia(), true);
        }
    }

    fn tic(&self, app: &Rc<App>) {
        // Sin nadie mirando no se pasa al siguiente: contaría como visto.
        if self.ventana.window().is_minimized() && !self.pausado.get() {
            self.poner_pausa(true);
        }
        if self.video.abierto() {
            // El tiempo lo lleva el vídeo, y su hueco cambia con la ventana.
            self.video.colocar(self.hueco());
            let turno = self.turno.get();
            self.video.estado(move |segundo, terminado| {
                let _ = slint::invoke_from_event_loop(move || {
                    con(|app, v| {
                        if v.turno.get() == turno {
                            v.tiempo_video(app, segundo as f32, terminado);
                        }
                    })
                });
            });
            return;
        }
        if self.parado() {
            return;
        }
        let (van, total) = self.segundos.get();
        let van = van + PASO.as_secs_f32();
        self.segundos.set((van, total));
        self.ventana.set_progreso(van / total);
        if van >= total {
            self.pasar(app, true);
        }
    }

    fn tiempo_video(&self, app: &Rc<App>, segundo: f32, terminado: bool) {
        // Un vídeo nuevo arranca solo y con sonido: se le repite lo que toca.
        if self.sin_sonido.get() {
            self.aplicar_sonido();
        }
        if self.parado() {
            self.aplicar_pausa();
        }
        self.ventana.set_progreso(segundo / self.segundos.get().1);
        if terminado && !self.escribiendo.get() && !self.viendo_quien.get() {
            self.pasar(app, true);
        }
    }

    fn parado(&self) -> bool {
        self.pausado.get() || self.escribiendo.get() || self.viendo_quien.get()
    }

    fn con_actual(&self, f: impl FnOnce(&Actual)) {
        if let Some(a) = self.actual.borrow().as_ref() {
            f(a);
        }
    }

    /// Enseña u oculta la lista de quién ha visto este estado. Mientras, no corre el tiempo.
    fn ver_quien(&self, app: &App, si: bool) {
        if self.viendo_quien.replace(si) == si {
            return;
        }
        self.espectadores.set_vec(Vec::new());
        self.mas_espectadores.borrow_mut().clear();
        self.ventana.set_viendo_quien(si);
        self.ventana.set_mas_espectadores(false);
        if si {
            self.ventana.set_espectadores_aviso(t!("Cargando…").into());
            self.pedir_espectadores(app);
        }
        self.aplicar_pausa();
    }

    fn pedir_espectadores(&self, app: &App) {
        // Hasta que llegue la página no se puede pedir otra.
        self.ventana.set_mas_espectadores(false);
        let desde = self.mas_espectadores.borrow().clone();
        self.con_actual(|a| app.nucleo.espectadores(&a.cuenta, a.historia(), desde));
    }

    fn poner_pausa(&self, si: bool) {
        self.pausado.set(si);
        self.ventana.set_pausado(si);
        self.aplicar_pausa();
    }

    fn aplicar_pausa(&self) {
        self.video.pausar(self.parado());
    }

    fn aplicar_sonido(&self) {
        self.video.silenciar(self.sin_sonido.get());
    }

    fn avisar_en_grande(&self, texto: &str) {
        self.ventana.set_estado(texto.into());
        self.ventana.set_tipo(4);
    }

    /// Una línea que se va sola.
    fn avisar(&self, texto: &str) {
        self.ventana.set_aviso(texto.into());
        self.aviso.start(TimerMode::SingleShot, Duration::from_secs(5), || {
            con(|_, v| v.ventana.set_aviso(SharedString::new()));
        });
    }

    fn pintar_reacciones(&self, h: &Story) {
        let mut emojis: Vec<&String> = h.reactions.iter().take(REACCIONES).collect();
        // La tuya siempre se ve, aunque no sea de las primeras.
        if let Some(mia) = h.chosen_reaction.as_ref().filter(|m| !emojis.contains(m)) {
            emojis.truncate(REACCIONES - 1);
            emojis.push(mia);
        }
        let fichas = emojis.into_iter().map(|e| ReaccionEstado {
            emoji: e.as_str().into(),
            dibujo: crate::texto::emoji(e).into(),
            elegida: h.chosen_reaction.as_ref() == Some(e),
        });
        self.ventana.set_reacciones(ModelRc::new(VecModel::from(fichas.collect::<Vec<_>>())));
    }

    fn reaccionar(&self, app: &App, emoji: &str) {
        let actual = self.actual.borrow();
        let Some(a) = actual.as_ref() else { return };
        let ya = self.pedidas.borrow().get(&a.historia().story_id).and_then(|h| h.chosen_reaction.clone());
        let nueva = (ya.as_deref() != Some(emoji)).then(|| emoji.to_string());
        app.nucleo.reaccionar_historia(&a.cuenta, a.historia(), nueva);
    }

    fn responder(&self, app: &App, texto: &str) {
        let texto = texto.trim();
        let actual = self.actual.borrow();
        let Some(a) = actual.as_ref().filter(|_| !texto.is_empty()) else { return };
        app.nucleo.responder_historia(&a.cuenta, a.historia(), FormattedText::plain(texto));
        self.ventana.invoke_vaciar_respuesta();
        self.ventana.invoke_enfocar();
        self.avisar(t!("Enviando…"));
    }
}

/// La foto, en otro hilo.
fn decodificar(ruta: PathBuf, turno: u64) {
    let lanzado = std::thread::Builder::new().name("zumby-estados".into()).spawn(move || {
        let foto = visor::cargar(&ruta);
        let _ = slint::invoke_from_event_loop(move || con(|app, v| foto_lista(app, v, turno, foto)));
    });
    if let Err(e) = lanzado {
        eprintln!("[zumby] no se pudo crear el hilo de los estados: {e}");
    }
}

fn foto_lista(app: &Rc<App>, v: &Visor, turno: u64, foto: Result<SharedPixelBuffer<Rgba8Pixel>, String>) {
    if v.turno.get() != turno {
        return;
    }
    match foto {
        Ok(b) => {
            v.ventana.set_foto(Image::from_rgba8(b));
            v.ventana.set_tipo(1);
            v.en_marcha(app, SEGUNDOS);
        }
        Err(e) => {
            eprintln!("[zumby] no se pudo abrir la foto de un estado: {e}");
            v.avisar_en_grande(t!("No se pudo abrir la foto."));
        }
    }
}

/// Para las pruebas (`--estados`, con `--accion estados:QUE`).
pub fn probar(que: &str) {
    if let Some(ruta) = que.strip_prefix("publicar=") {
        return con(|app, _| {
            publicar(app);
            con_publicar(|_, p, w| p.preparar(w, ruta.into()));
        });
    }
    if let Some(i) = que.strip_prefix("cuenta=").and_then(|i| i.parse().ok()) {
        return con_publicar(|app, p, w| p.cambiar_cuenta(app, w, i));
    }
    if let Some(texto) = que.strip_prefix("texto=") {
        return con(|app, v| {
            publicar(app);
            v.ventana.invoke_solo_texto(true);
            v.ventana.invoke_poner_pie(texto.into());
            v.ventana.invoke_texto_nuevo(texto.into());
            v.ventana.invoke_fondo_nuevo(3);
        });
    }
    con(|app, v| match que {
        "siguiente" => v.pasar(app, true),
        "pausar" => v.poner_pausa(true),
        "reaccionar" => {
            use slint::Model;
            if let Some(r) = v.ventana.get_reacciones().row_data(0) {
                v.reaccionar(app, &r.emoji);
            }
        }
        "responder" => v.responder(app, "¡Qué envidia!"),
        "nuevo" => publicar(app),
        "excluir" => v.ventana.invoke_elegir_personas(1),
        "solo" => v.ventana.invoke_elegir_quien(3),
        "marcar" => {
            use slint::Model;
            for p in v.ventana.get_personas().iter().skip(1).take(2) {
                v.ventana.invoke_marcar_persona(p.id);
            }
        }
        "aceptar" => v.ventana.invoke_aceptar_personas(),
        "publicar-ya" => {
            v.ventana.invoke_poner_pie("Desde Zumby 🎉".into());
            v.ventana.invoke_mandar();
        }
        "mio" => {
            let mio = app.nucleo.historias().into_iter().find(|(_, h)| h.is_self);
            mio.into_iter().for_each(|(c, h)| v.ver(app, &c, &h.chat_id));
        }
        "quien" => v.ver_quien(app, true),
        "mas" => v.pedir_espectadores(app),
        "eliminar" => v.ventana.set_eliminando(true),
        "eliminar-ya" => v.ventana.invoke_eliminar(),
        "ocultar" => v.ventana.invoke_ocultar(),
        _ => eprintln!("[zumby] no se sabe probar «{que}» en los estados"),
    });
}

pub fn vestir(app: &App) {
    if let Some(v) = app.historias.visor.borrow().as_ref() {
        crate::paquetes::vestir(&v.ventana);
    }
}

pub fn capturar(app: &App, ruta: &Path) {
    if let Some(v) = app.historias.visor.borrow().as_ref() {
        crate::guardar_captura(v.ventana.window(), ruta);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zumby_core::protocolo::{ChatKind, StoryItem};

    fn de(nombre: &str, fechas: &[(i64, bool)]) -> ChatStories {
        let stories = fechas.iter().enumerate().map(|(i, (date, seen))| StoryItem {
            id: i.to_string(),
            date: *date,
            seen: *seen,
        });
        ChatStories {
            chat_id: nombre.into(),
            title: nombre.into(),
            kind: ChatKind::Direct,
            is_self: nombre == "yo",
            hidden: nombre == "oculto",
            unlisted: false,
            stories: stories.collect(),
        }
    }

    #[test]
    fn orden_y_secciones() {
        let mut todas: Vec<(String, ChatStories)> = [
            de("visto", &[(900, true)]),
            de("antiguo", &[(100, false)]),
            de("oculto", &[(950, false)]),
            de("nuevo", &[(100, true), (800, false)]),
            de("yo", &[(50, true)]),
        ]
        .map(|h| ("tg-1".to_string(), h))
        .into();
        ordenar(&mut todas);
        let titulos =
            |ocultos| filas(&todas, None, ocultos, 1000).iter().map(|f| f.titulo.to_string()).collect::<Vec<_>>();
        assert_eq!(titulos(false), ["Mi estado", "Recientes", "nuevo", "antiguo", "Vistos", "visto", "Ocultos"]);
        assert_eq!(titulos(true).last().unwrap(), "oculto");
        let nuevo = &filas(&todas, None, false, 1000)[2];
        assert_eq!(nuevo.detalle, "hace 3 min · 2 estados");
        assert!(nuevo.nuevos && !nuevo.anillo_vistos.is_empty() && !nuevo.anillo_nuevos.is_empty());
    }

    #[test]
    fn anillos() {
        // Uno solo: la vuelta entera, de arriba a arriba.
        let (nuevos, vistos) = anillo(&[false]);
        assert_eq!(nuevos.trim(), "M 24.00 2.00 A 22 22 0 0 1 24.00 46.00 A 22 22 0 0 1 24.00 2.00");
        assert!(vistos.is_empty());
        let (nuevos, vistos) = anillo(&[true, true, false]);
        assert_eq!((nuevos.matches('M').count(), vistos.matches('M').count()), (1, 2));
    }

    #[test]
    fn cuanto_hace() {
        let casos = [(30, "ahora mismo"), (1200, "hace 20 min"), (10_800, "hace 3 h"), (-5, "ahora mismo")];
        for (s, texto) in casos {
            assert_eq!(hace(1_000_000 - s, 1_000_000), texto);
        }
    }
}
