//! Buscar en los mensajes (§3): desde el buscador de la lista, en todas las cuentas, y dentro de una
//! conversación.
//!
//! Mientras se escribe solo se mira en lo que Zumby tiene guardado: no se manda nada a nadie. Si el
//! servicio sabe buscar en lo demás (Telegram), hay un botón para preguntárselo.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{Color, ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};
use zumby_core::almacen::Encontrado;
use zumby_core::protocolo::{ChatKind, ChatSummary, FoundMessage, FoundMessages};

use crate::conversacion::{self, Conversacion};
use crate::lista::{CANALES, ESTADOS, normalizar};
use crate::{App, FilaResultado, TipoResultado, VentanaConversacion};

/// Con menos letras saldría casi todo.
const MINIMO: usize = 2;
/// Mensajes que se enseñan en la lista y los que se recorren en una conversación.
const EN_LA_LISTA: u32 = 100;
const EN_UN_CHAT: u32 = 500;
/// Lo que se espera sin teclear para buscar.
const ESPERA: Duration = Duration::from_millis(180);
/// Letras que se enseñan delante de lo encontrado.
const DELANTE: usize = 22;

thread_local! {
    static TURNO: Cell<u64> = const { Cell::new(0) };
}

/// Cada búsqueda lleva un número: lo que contesta una anterior no cuenta.
fn otro_turno() -> u64 {
    TURNO.with(|t| {
        t.set(t.get() + 1);
        t.get()
    })
}

fn sirve(texto: &str) -> bool {
    texto.trim().chars().count() >= MINIMO
}

/// Lo que se sabe de un servicio que puede buscar por su cuenta.
enum Pregunta {
    SinHacer,
    Buscando,
    Fallo(String),
    Hecha { mensajes: Vec<FoundMessage>, siguiente: Option<String> },
}

/// Lo que hace cada fila al pulsarla.
#[derive(Clone)]
enum Accion {
    Nada,
    Mensaje {
        cuenta: String,
        chat: String,
        id: String,
    },
    /// El mensaje `j` de los que ha encontrado el servicio de la cuenta `i`.
    DelServicio(usize, usize),
    Preguntar(usize),
}

/// La búsqueda de la lista de contactos (o del panel del modo lite).
#[derive(Default)]
pub struct Busqueda {
    texto: RefCell<String>,
    turno: Cell<u64>,
    espera: Timer,
    /// Ya han llegado los guardados.
    hecha: Cell<bool>,
    guardados: RefCell<Vec<(String, Encontrado)>>,
    servicios: RefCell<Vec<(String, Pregunta)>>,
    filas: Rc<VecModel<FilaResultado>>,
    acciones: RefCell<Vec<Accion>>,
}

impl Busqueda {
    pub fn modelo(&self) -> ModelRc<FilaResultado> {
        ModelRc::from(self.filas.clone())
    }

    /// Ha cambiado lo escrito en el buscador de la lista.
    pub fn cambia(&self, app: &Rc<App>, texto: &str) {
        self.turno.set(otro_turno());
        self.hecha.set(false);
        self.guardados.borrow_mut().clear();
        self.servicios.borrow_mut().clear();
        *self.texto.borrow_mut() = texto.trim().to_string();
        if !sirve(texto) {
            self.espera.stop();
            return self.pintar(app);
        }
        // Lo de antes se queda a la vista hasta que llegue lo nuevo: no parpadea al escribir.
        let app = Rc::downgrade(app);
        self.espera.start(TimerMode::SingleShot, ESPERA, move || {
            let Some(app) = app.upgrade() else { return };
            let b = &app.busqueda;
            app.nucleo.buscar_mensajes(&b.texto.borrow(), None, EN_LA_LISTA, b.turno.get());
        });
    }

    fn guardados_encontrados(&self, app: &App, resultados: Vec<(String, Encontrado)>) {
        *self.guardados.borrow_mut() = resultados;
        *self.servicios.borrow_mut() =
            app.nucleo.cuentas_que_buscan().into_iter().map(|c| (c, Pregunta::SinHacer)).collect();
        self.hecha.set(true);
        self.pintar(app);
    }

    fn del_servicio(&self, app: &App, cuenta: &str, resultado: Result<FoundMessages, String>) {
        if let Some((_, p)) = self.servicios.borrow_mut().iter_mut().find(|(c, _)| c == cuenta) {
            let antes = match std::mem::replace(p, Pregunta::Buscando) {
                Pregunta::Hecha { mensajes, .. } => mensajes,
                _ => Vec::new(),
            };
            *p = match resultado {
                Ok(f) => {
                    let mut mensajes = antes;
                    mensajes.extend(f.messages);
                    Pregunta::Hecha { mensajes, siguiente: f.next_offset }
                }
                Err(e) => Pregunta::Fallo(e),
            };
        }
        self.pintar(app);
    }

    /// Vuelve a hacer las filas (también si cambian la pestaña o el filtro de cuentas).
    pub fn pintar(&self, app: &App) {
        if !sirve(&self.texto.borrow()) {
            self.filas.set_vec(Vec::new());
            self.acciones.borrow_mut().clear();
            return;
        }
        if !self.hecha.get() {
            return;
        }
        let chats = app.nucleo.chats().unwrap_or_default();
        let (pestana, filtro) = app.donde_se_busca();
        if pestana == Some(ESTADOS) {
            return;
        }
        let entra = |cuenta: &str, tipo: ChatKind| {
            filtro.as_deref().is_none_or(|f| f == cuenta)
                && pestana.is_none_or(|p| (tipo == ChatKind::Channel) == (p == CANALES))
        };
        let consulta = self.texto.borrow();
        let (mut filas, mut acciones) = (Vec::new(), Vec::new());
        // TODO(i18n): textos (§9).
        for (cuenta, e) in self.guardados.borrow().iter() {
            // Los que no salen en la lista (comentarios, canales sin seguir), tampoco aquí.
            let Some((_, chat)) = chats.iter().find(|(c, x)| c == cuenta && x.id == e.chat) else { continue };
            if entra(cuenta, chat.kind) {
                filas.push(fila(cuenta, chat, e.fecha, e.propio, e.autor.as_deref(), &e.texto, &consulta));
                acciones.push(Accion::Mensaje { cuenta: cuenta.clone(), chat: e.chat.clone(), id: e.id.clone() });
            }
        }
        let cuantos = filas.len();
        let titulo = match cuantos {
            0 => "Mensajes: ninguno en este equipo".to_string(),
            n if n >= EN_LA_LISTA as usize => format!("Mensajes (los {n} más recientes)"),
            n => format!("Mensajes ({n})"),
        };
        filas.insert(0, suelta(TipoResultado::Cabecera, titulo));
        acciones.insert(0, Accion::Nada);
        for (i, (cuenta, pregunta)) in self.servicios.borrow().iter().enumerate() {
            if filtro.as_deref().is_some_and(|f| f != cuenta) {
                continue;
            }
            let nombre = crate::nombre_cuenta(cuenta);
            let mut meter = |tipo, texto: String, accion| {
                filas.push(suelta(tipo, texto));
                acciones.push(accion);
            };
            match pregunta {
                Pregunta::SinHacer => {
                    meter(TipoResultado::Boton, format!("Buscar también en {nombre}"), Accion::Preguntar(i));
                    let nota = format!("{} recibirá lo que has escrito.", crate::cuentas::servicio(cuenta));
                    meter(TipoResultado::Nota, nota, Accion::Nada);
                }
                Pregunta::Buscando => {
                    meter(TipoResultado::Nota, format!("Buscando en {nombre}…"), Accion::Nada);
                }
                Pregunta::Fallo(e) => {
                    meter(TipoResultado::Nota, format!("No se pudo buscar en {nombre}: {e}"), Accion::Nada);
                    meter(TipoResultado::Boton, "Probar otra vez".into(), Accion::Preguntar(i));
                }
                Pregunta::Hecha { mensajes, siguiente } => {
                    // Sin los que ya están arriba.
                    let guardados = self.guardados.borrow();
                    let ya = |m: &FoundMessage| {
                        guardados.iter().any(|(c, e)| c == cuenta && e.chat == m.chat.id && e.id == m.message.id)
                    };
                    let nuevos: Vec<(usize, &FoundMessage)> =
                        mensajes.iter().enumerate().filter(|(_, m)| !ya(m) && entra(cuenta, m.chat.kind)).collect();
                    let titulo = match nuevos.len() {
                        0 => format!("En {nombre}: ninguno más"),
                        n => format!("En {nombre} ({n} más)"),
                    };
                    meter(TipoResultado::Cabecera, titulo, Accion::Nada);
                    for (j, FoundMessage { chat, message: m }) in nuevos {
                        let texto = match m.content.text() {
                            "" => conversacion::descripcion(&m.content),
                            t => t.to_string(),
                        };
                        let autor = m.sender_name.as_deref();
                        filas.push(fila(cuenta, chat, m.date, m.outgoing, autor, &texto, &consulta));
                        acciones.push(Accion::DelServicio(i, j));
                    }
                    if siguiente.is_some() {
                        filas.push(suelta(TipoResultado::Boton, "Ver más".into()));
                        acciones.push(Accion::Preguntar(i));
                    }
                }
            }
        }
        self.filas.set_vec(filas);
        *self.acciones.borrow_mut() = acciones;
    }

    /// Se ha pulsado una fila.
    pub fn pulsar(&self, app: &Rc<App>, i: usize) {
        let Some(accion) = self.acciones.borrow().get(i).cloned() else { return };
        let (cuenta, chat, id) = match accion {
            Accion::Nada => return,
            Accion::Mensaje { cuenta, chat, id } => (cuenta, chat, id),
            Accion::Preguntar(i) => return self.preguntar(app, i),
            Accion::DelServicio(i, j) => {
                let servicios = self.servicios.borrow();
                let Some((cuenta, Pregunta::Hecha { mensajes, .. })) = servicios.get(i) else { return };
                let Some(m) = mensajes.get(j) else { return };
                if let Err(e) = app.nucleo.preparar_chat(cuenta, &m.chat) {
                    return eprintln!("[zumby] no se pudo guardar el chat de un mensaje: {e}");
                }
                (cuenta.clone(), m.chat.id.clone(), m.message.id.clone())
            }
        };
        if let Some(c) = app.abrir_conversacion(&cuenta, &chat) {
            c.ir_a_mensaje(app, &id);
        }
    }

    fn preguntar(&self, app: &App, i: usize) {
        let (cuenta, desde) = {
            let mut servicios = self.servicios.borrow_mut();
            let Some((cuenta, p)) = servicios.get_mut(i) else { return };
            let desde = match p {
                Pregunta::Hecha { siguiente, .. } => siguiente.take().unwrap_or_default(),
                _ => {
                    *p = Pregunta::Buscando;
                    String::new()
                }
            };
            (cuenta.clone(), desde)
        };
        app.nucleo.buscar_mensajes_en_el_servicio(&cuenta, &self.texto.borrow(), None, &desde, self.turno.get());
        self.pintar(app);
    }

    /// Para las pruebas.
    fn pulsar_primera(&self, app: &Rc<App>, cumple: impl Fn(&FilaResultado) -> bool) {
        if let Some(i) = (0..self.filas.row_count()).find(|i| self.filas.row_data(*i).is_some_and(|f| cumple(&f))) {
            self.pulsar(app, i);
        }
    }
}

fn suelta(tipo: TipoResultado, titulo: String) -> FilaResultado {
    FilaResultado { tipo, titulo: titulo.into(), ..FilaResultado::default() }
}

fn fila(
    cuenta: &str,
    chat: &ChatSummary,
    fecha: i64,
    propio: bool,
    autor: Option<&str>,
    texto: &str,
    consulta: &str,
) -> FilaResultado {
    let (etiqueta, color_etiqueta): (String, Color) = crate::cuentas::etiqueta(cuenta);
    // En los chats de dos basta con el nombre del chat.
    let autor = match autor {
        _ if propio => "Tú: ".to_string(),
        Some(a) if chat.kind == ChatKind::Group => {
            format!("{}: ", crate::texto::una_linea(a.split_whitespace().next().unwrap_or(a)))
        }
        _ => String::new(),
    };
    let (antes, encontrado, despues) = trozo(texto, consulta);
    FilaResultado {
        tipo: TipoResultado::Mensaje,
        titulo: crate::texto::una_linea(&chat.title).into(),
        hora: conversacion::hora_corta(fecha).into(),
        autor: autor.into(),
        antes: crate::texto::para_mostrar(&antes).into(),
        encontrado: crate::texto::para_mostrar(&encontrado).into(),
        despues: crate::texto::para_mostrar(&despues).into(),
        etiqueta: etiqueta.into(),
        color_etiqueta,
    }
}

/// El mensaje en una línea, partido por lo primero que coincide: lo de delante (recortado), lo
/// encontrado y lo de detrás. Coincide el principio de una palabra, como en el buscador.
fn trozo(texto: &str, consulta: &str) -> (String, String, String) {
    let texto = texto.split_whitespace().collect::<Vec<_>>().join(" ");
    let consulta = normalizar(consulta);
    let buscadas: Vec<&str> = consulta.split(|c: char| !c.is_alphanumeric()).filter(|p| !p.is_empty()).collect();
    let mut anterior_es_letra = false;
    for (i, c) in texto.char_indices() {
        let empieza = c.is_alphanumeric() && !anterior_es_letra;
        anterior_es_letra = c.is_alphanumeric();
        if !empieza {
            continue;
        }
        let resto = &texto[i..];
        let palabra = &resto[..resto.find(|c: char| !c.is_alphanumeric()).unwrap_or(resto.len())];
        let normal = normalizar(palabra);
        let Some(buscada) = buscadas.iter().find(|b| normal.starts_with(**b)) else { continue };
        // Lo justo de la palabra para cubrir lo buscado («é» son dos letras sin componer).
        let largo = palabra
            .char_indices()
            .map(|(j, c)| j + c.len_utf8())
            .find(|j| normalizar(&palabra[..*j]).len() >= buscada.len())
            .unwrap_or(palabra.len());
        let mut antes = texto[..i].to_string();
        let sobran = antes.chars().count().saturating_sub(DELANTE);
        if sobran > 0 {
            let corte = antes.char_indices().nth(sobran).map_or(0, |(j, _)| j);
            // Mejor desde el principio de una palabra.
            let corte = antes[corte..].find(' ').map_or(corte, |j| corte + j + 1);
            antes = format!("…{}", &antes[corte..]);
        }
        return (antes, resto[..largo].to_string(), resto[largo..].to_string());
    }
    (String::new(), String::new(), texto)
}

// ───────────────────────────── En una conversación ─────────────────────────────

/// La barra de buscar de una conversación (⌘F).
#[derive(Default)]
pub struct EnChat {
    texto: RefCell<String>,
    turno: Cell<u64>,
    espera: Timer,
    /// Los encontrados (id y fecha), del más reciente al más antiguo, y por cuál se va.
    ids: RefCell<Vec<(String, i64)>>,
    actual: Cell<usize>,
    hecha: Cell<bool>,
    servicio: Cell<Servicio>,
    siguiente: RefCell<String>,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Servicio {
    #[default]
    SinPreguntar,
    Buscando,
    HayMas,
    Terminado,
}

impl EnChat {
    pub fn conectar(c: &Rc<Conversacion>, app: &Rc<App>) {
        let v = &c.ventana;
        let (debil, app) = (Rc::downgrade(c), Rc::downgrade(app));
        let con = Rc::new(move |f: &dyn Fn(&Rc<Conversacion>, &Rc<App>)| {
            if let (Some(c), Some(app)) = (debil.upgrade(), app.upgrade()) {
                f(&c, &app);
            }
        });
        v.on_buscar_en_chat({
            let con = con.clone();
            move |texto| con(&|c, app| c.busqueda.cambia(c, app, &texto))
        });
        v.on_mover_busqueda({
            let con = con.clone();
            move |pasos| con(&|c, app| c.busqueda.mover(c, app, pasos))
        });
        v.on_buscar_en_servicio({
            let con = con.clone();
            move || con(&|c, app| c.busqueda.preguntar(c, app))
        });
        v.on_cerrar_busqueda(move || con(&|c, _| c.busqueda.cerrar(c)));
    }

    /// Como recién abierta, sin nada escrito (otra conversación en la misma ventana).
    pub fn limpiar(v: &VentanaConversacion) {
        v.set_buscando(false);
        v.set_busqueda_cuenta("".into());
        v.set_busqueda_servicio("".into());
        v.set_busqueda_anterior(false);
        v.set_busqueda_siguiente(false);
    }

    fn vaciar(&self) {
        self.turno.set(otro_turno());
        self.espera.stop();
        self.ids.borrow_mut().clear();
        self.actual.set(0);
        self.hecha.set(false);
        self.servicio.set(Servicio::SinPreguntar);
        self.siguiente.borrow_mut().clear();
    }

    fn cerrar(&self, c: &Conversacion) {
        self.vaciar();
        Self::limpiar(&c.ventana);
        c.ventana.invoke_enfocar_entrada();
    }

    pub fn cambia(&self, c: &Rc<Conversacion>, app: &Rc<App>, texto: &str) {
        self.vaciar();
        *self.texto.borrow_mut() = texto.trim().to_string();
        self.pintar(c, app);
        if !sirve(texto) {
            return;
        }
        let (c, app) = (Rc::downgrade(c), Rc::downgrade(app));
        self.espera.start(TimerMode::SingleShot, ESPERA, move || {
            let (Some(c), Some(app)) = (c.upgrade(), app.upgrade()) else { return };
            let en = Some((c.cuenta.clone(), c.chat.clone()));
            app.nucleo.buscar_mensajes(&c.busqueda.texto.borrow(), en, EN_UN_CHAT, c.busqueda.turno.get());
        });
    }

    fn guardados(&self, c: &Conversacion, app: &App, resultados: Vec<(String, Encontrado)>) {
        *self.ids.borrow_mut() = resultados.into_iter().map(|(_, e)| (e.id, e.fecha)).collect();
        self.hecha.set(true);
        self.pintar(c, app);
        self.ir(c, app);
    }

    fn mover(&self, c: &Conversacion, app: &App, pasos: i32) {
        let nuevo = self.actual.get() as i64 + i64::from(pasos);
        if nuevo < 0 || nuevo >= self.ids.borrow().len() as i64 {
            return;
        }
        self.actual.set(nuevo as usize);
        self.pintar(c, app);
        self.ir(c, app);
    }

    fn ir(&self, c: &Conversacion, app: &App) {
        let id = self.ids.borrow().get(self.actual.get()).map(|(id, _)| id.clone());
        if let Some(id) = id {
            c.ir_a_mensaje(app, &id);
        }
    }

    fn preguntar(&self, c: &Conversacion, app: &App) {
        self.servicio.set(Servicio::Buscando);
        self.pintar(c, app);
        let (texto, desde) = (self.texto.borrow(), self.siguiente.borrow());
        app.nucleo.buscar_mensajes_en_el_servicio(&c.cuenta, &texto, Some(&c.chat), &desde, self.turno.get());
    }

    fn del_servicio(&self, c: &Conversacion, app: &App, resultado: Result<FoundMessages, String>) {
        let f = match resultado {
            Ok(f) => f,
            Err(e) => {
                self.servicio.set(Servicio::SinPreguntar);
                self.pintar(c, app);
                return c.envio.avisar(c, format!("No se pudo buscar: {e}"), true);
            }
        };
        self.servicio.set(if f.next_offset.is_some() { Servicio::HayMas } else { Servicio::Terminado });
        *self.siguiente.borrow_mut() = f.next_offset.unwrap_or_default();
        let habia = {
            let mut ids = self.ids.borrow_mut();
            let actual = ids.get(self.actual.get()).cloned();
            for m in f.messages {
                if !ids.iter().any(|(id, _)| *id == m.message.id) {
                    ids.push((m.message.id, m.message.date));
                }
            }
            ids.sort_by_key(|(_, fecha)| std::cmp::Reverse(*fecha));
            // Se sigue en el que se estaba viendo.
            self.actual.set(actual.as_ref().and_then(|a| ids.iter().position(|x| x == a)).unwrap_or(0));
            actual.is_some()
        };
        self.pintar(c, app);
        if !habia {
            self.ir(c, app);
        }
    }

    fn pintar(&self, c: &Conversacion, app: &App) {
        let v = &c.ventana;
        let (n, i) = (self.ids.borrow().len(), self.actual.get());
        let buscando = self.servicio.get() == Servicio::Buscando;
        // TODO(i18n): textos (§9).
        let cuenta = match n {
            _ if buscando => "Buscando…".into(),
            _ if !self.hecha.get() => String::new(),
            0 => "Sin resultados".into(),
            _ => format!("{} de {n}", i + 1),
        };
        v.set_busqueda_cuenta(cuenta.into());
        v.set_busqueda_anterior(i + 1 < n);
        v.set_busqueda_siguiente(i > 0 && n > 0);
        // Los comentarios de un canal no son un chat para el servicio.
        let puede = self.hecha.get() && !c.chat.contains('#') && app.nucleo.cuentas_que_buscan().contains(&c.cuenta);
        let nombre = crate::cuentas::servicio(&c.cuenta);
        let boton = match self.servicio.get() {
            Servicio::SinPreguntar if puede => format!("Buscar también en {nombre}"),
            Servicio::HayMas => "Buscar más atrás".into(),
            _ => String::new(),
        };
        v.set_busqueda_servicio(boton.into());
    }
}

// ───────────────────────────── Lo que contesta el núcleo ─────────────────────────────

/// Los guardados que se han encontrado, para quien los haya pedido.
pub fn encontrados(app: &App, turno: u64, resultados: Vec<(String, Encontrado)>) {
    if app.busqueda.turno.get() == turno {
        return app.busqueda.guardados_encontrados(app, resultados);
    }
    if let Some(c) = de_turno(app, turno) {
        c.busqueda.guardados(&c, app, resultados);
    }
}

pub fn del_servicio(app: &App, cuenta: &str, turno: u64, resultado: Result<FoundMessages, String>) {
    if app.busqueda.turno.get() == turno {
        return app.busqueda.del_servicio(app, cuenta, resultado);
    }
    if let Some(c) = de_turno(app, turno) {
        c.busqueda.del_servicio(&c, app, resultado);
    }
}

fn de_turno(app: &App, turno: u64) -> Option<Rc<Conversacion>> {
    app.conversaciones.borrow().values().find(|c| c.busqueda.turno.get() == turno).cloned()
}

// ───────────────────────────── Para las pruebas (`--accion`) ─────────────────────────────

/// Hace cada paso separado por «+», uno detrás de otro.
fn por_pasos(que: &str, hacer: impl Fn(usize, &str) + 'static) {
    let hacer = Rc::new(hacer);
    for (i, paso) in que.split('+').enumerate() {
        let (hacer, paso) = (hacer.clone(), paso.to_string());
        Timer::single_shot(Duration::from_millis(3000 + 1200 * i as u64), move || hacer(i, &paso));
    }
}

pub fn probar(app: &Rc<App>, que: &str) {
    let app = app.clone();
    por_pasos(que, move |i, paso| match paso {
        texto if i == 0 => match app.lite() {
            Some(l) => {
                l.ventana.set_busqueda_lite(texto.into());
                l.ventana.invoke_buscar_lite(texto.into());
            }
            None => {
                app.principal.set_texto_busqueda(texto.into());
                app.principal.invoke_buscar(texto.into());
            }
        },
        "servicio" => app.busqueda.pulsar_primera(&app, |f| f.tipo == TipoResultado::Boton),
        "abrir" => app.busqueda.pulsar_primera(&app, |f| f.tipo == TipoResultado::Mensaje),
        _ => {
            // El último: el más antiguo de los del servicio.
            let n = app.busqueda.filas.row_count();
            let ultimo = |i: &usize| app.busqueda.filas.row_data(*i).is_some_and(|f| f.tipo == TipoResultado::Mensaje);
            if let Some(i) = (0..n).rev().find(ultimo) {
                app.busqueda.pulsar(&app, i);
            }
        }
    });
}

pub fn probar_en_chat(c: &Rc<Conversacion>, que: &str) {
    let v = c.ventana.as_weak();
    por_pasos(que, move |i, paso| {
        let Some(v) = v.upgrade() else { return };
        match paso {
            texto if i == 0 => {
                v.set_buscando(true);
                v.invoke_buscar_en_chat(texto.into());
            }
            "anterior" => v.invoke_mover_busqueda(1),
            "siguiente" => v.invoke_mover_busqueda(-1),
            "atras" => v.invoke_mover_busqueda(14),
            "servicio" => v.invoke_buscar_en_servicio(),
            "bajar" => v.invoke_poner_desde_abajo(0.0),
            _ => v.invoke_volver_al_final(),
        }
        let m = v.get_mensajes();
        let extremos = (m.row_data(0), m.row_data(m.row_count().saturating_sub(1)));
        eprintln!(
            "[prueba] {paso}: {} mensajes, del {} al {}, {}, {}",
            m.row_count(),
            extremos.0.map(|m| m.id).unwrap_or_default(),
            extremos.1.map(|m| m.id).unwrap_or_default(),
            v.get_busqueda_cuenta(),
            if v.get_lejos() { "lejos" } else { "enlaza con lo último" },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_trozo_con_lo_encontrado() {
        let partes = |t: &str, q: &str| {
            let (a, b, c) = trozo(t, q);
            [a, b, c]
        };
        assert_eq!(partes("¿Café mañana a las 9?", "cafe"), ["¿", "Café", " mañana a las 9?"]);
        assert_eq!(partes("Hola,\n  mañana   sí", "man"), ["Hola, ", "mañ", "ana sí"]);
        // Solo el principio de las palabras, como el buscador.
        assert_eq!(partes("descafeinado o café", "café"), ["descafeinado o ", "café", ""]);
        // La primera de las palabras buscadas que aparezca.
        assert_eq!(partes("el informe y el café", "café informe"), ["el ", "informe", " y el café"]);
        // Lo de delante se recorta por una palabra entera.
        let [antes, encontrado, _] = partes("una frase bastante larga antes de llegar al informe final", "informe");
        assert_eq!((antes.as_str(), encontrado.as_str()), ("…antes de llegar al ", "informe"));
        // El servicio puede encontrar otras formas de la palabra.
        assert_eq!(partes("nada parecido", "correr"), ["", "", "nada parecido"]);
        assert!(sirve("ab") && !sirve(" a "));
    }
}
