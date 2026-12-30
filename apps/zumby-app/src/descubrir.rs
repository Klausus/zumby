//! «Descubrir» (CLAUDE.md §13, fase 7): una ventana que busca canales, grupos, bots y personas en
//! el servicio o, sin escribir nada, enseña los canales que recomienda. Pulsar uno lo abre sin
//! seguirlo.
//!
//! Lo que se escribe aquí se manda al servicio (como en su app). El buscador de la lista de
//! contactos no manda nada: solo mira en lo que ya sigues.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use zumby_core::protocolo::{ChatKind, ChatSummary, FoundChat, FoundPost, FoundPosts, PostSearchLimits};

use crate::canales::compacto;
use crate::{App, FiltroCuenta, VentanaDescubrir, conversacion, cuentas, enlaces, lista};

/// Se busca pasado este rato desde la última tecla.
const RETARDO: Duration = Duration::from_millis(400);
/// Telegram no busca con menos letras (límite de su servidor).
const MINIMO: usize = 4;
/// Cuántos de los que ya tienes se enseñan como mucho, para no tapar los nuevos.
const TUYOS: usize = 5;
/// El tipo que no filtra chats: busca en lo que publican los canales.
const PUBLICACIONES: &str = "publicaciones";

pub struct Descubrir {
    pub ventana: VentanaDescubrir,
    cuenta: RefCell<String>,
    consulta: RefCell<String>,
    /// Solo los de este tipo («canales», «grupos», «bots» o «personas»); vacío, todos.
    tipo: RefCell<String>,
    /// Lo que ha contestado el servicio.
    encontrados: RefCell<Vec<FoundChat>>,
    /// Las publicaciones encontradas, por dónde seguir y cuántas búsquedas quedan hoy.
    publicaciones: RefCell<Vec<FoundPost>>,
    siguiente: RefCell<Option<String>>,
    limites: Cell<Option<PostSearchLimits>>,
    /// Cada búsqueda lleva un número: lo que llega de una anterior se descarta.
    turno: Cell<u64>,
    espera: Timer,
}

/// Abre la ventana (o trae la que hay), buscando `texto`.
pub fn abrir(app: &Rc<App>, texto: &str) {
    let existente = app.descubrir.borrow().clone();
    let d = match existente {
        Some(d) => d,
        None => match Descubrir::crear() {
            Ok(d) => {
                *app.descubrir.borrow_mut() = Some(d.clone());
                d
            }
            Err(e) => return eprintln!("[zumby] no se pudo abrir «Descubrir canales»: {e}"),
        },
    };
    let Some(cuenta) = d.elegir_cuenta(app) else { return };
    *d.cuenta.borrow_mut() = cuenta;
    d.pintar_cuentas(app);
    d.ventana.set_consulta(texto.into());
    d.cambiar(app, texto, Duration::ZERO);
    d.ventana.window().set_minimized(false);
    if let Err(e) = d.ventana.show() {
        eprintln!("[zumby] no se pudo mostrar «Descubrir canales»: {e}");
    }
    crate::en_srgb(&d.ventana);
    d.ventana.invoke_enfocar();
}

/// Enseña de qué chat es un enlace de invitación. No se entra hasta pulsar «Unirse».
pub fn abrir_invitacion(app: &Rc<App>, cuenta: &str, enlace: &str) {
    abrir(app, "");
    let d = app.descubrir.borrow().clone();
    if let Some(d) = d {
        *d.cuenta.borrow_mut() = cuenta.to_string();
        d.tipo.borrow_mut().clear();
        d.pintar_cuentas(app);
        d.ventana.set_consulta(enlace.into());
        d.cambiar(app, enlace, Duration::ZERO);
    }
}

/// Con la ventana, si está abierta.
fn con(f: impl FnOnce(&Rc<App>, &Rc<Descubrir>)) {
    let Some(app) = crate::APP.with(|a| a.borrow().clone()) else { return };
    let d = app.descubrir.borrow().clone();
    if let Some(d) = d {
        f(&app, &d);
    }
}

impl Descubrir {
    fn crear() -> Result<Rc<Self>, slint::PlatformError> {
        let ventana = VentanaDescubrir::new()?;
        crate::paquetes::vestir(&ventana);
        crate::fotos::vestir(&ventana);
        let d = Rc::new(Self {
            ventana,
            cuenta: RefCell::default(),
            consulta: RefCell::default(),
            tipo: RefCell::default(),
            encontrados: RefCell::default(),
            publicaciones: RefCell::default(),
            siguiente: RefCell::default(),
            limites: Cell::default(),
            turno: Cell::new(0),
            espera: Timer::default(),
        });
        let w = &d.ventana;
        w.on_arrastrar(|| con(|_, d| crate::arrastrar(d.ventana.window())));
        w.on_minimizar(|| con(|_, d| d.ventana.window().set_minimized(true)));
        w.on_cerrar(|| {
            con(|app, d| {
                let _ = d.ventana.hide();
                // Se suelta en otro momento: aquí aún se está dentro de su callback.
                let vieja = app.descubrir.borrow_mut().take();
                Timer::single_shot(Duration::ZERO, move || drop(vieja));
            })
        });
        w.window().on_close_requested(|| {
            con(|_, d| d.ventana.invoke_cerrar());
            slint::CloseRequestResponse::HideWindow
        });
        w.on_buscar(|texto| con(|app, d| d.cambiar(app, &texto, RETARDO)));
        w.on_filtrar(|cuenta| {
            con(|app, d| {
                *d.cuenta.borrow_mut() = cuenta.to_string();
                d.pintar_cuentas(app);
                let texto = d.consulta.borrow().clone();
                d.cambiar(app, &texto, Duration::ZERO);
            })
        });
        w.on_elegir_tipo(|tipo| {
            con(|app, d| {
                let antes = d.tipo.replace(tipo.to_string());
                // Entre publicaciones y lo demás cambia lo que se pregunta.
                if antes != *tipo && (antes == PUBLICACIONES || tipo == PUBLICACIONES) {
                    let texto = d.consulta.borrow().clone();
                    d.cambiar(app, &texto, Duration::ZERO);
                }
                d.pintar(app);
            })
        });
        w.on_buscar_ya(|| {
            con(|app, d| {
                let consulta = d.consulta.borrow().clone();
                if d.en_publicaciones() && !consulta.is_empty() && !es_etiqueta(&consulta) {
                    d.pedir_publicaciones(app, &consulta, Duration::ZERO);
                }
            })
        });
        w.on_mas(|| {
            con(|app, d| {
                let Some(desde) = d.siguiente.borrow_mut().take() else { return };
                d.ventana.set_hay_mas(false);
                app.nucleo.buscar_publicaciones(&d.cuenta.borrow(), &d.consulta.borrow(), &desde, d.turno.get());
            })
        });
        w.on_ver_publicacion(|i| con(|app, d| d.ver_publicacion(app, i as usize)));
        w.on_ver(|id: SharedString| con(|app, d| d.ver(app, &id)));
        w.on_seguir(|id: SharedString| {
            con(|app, d| {
                d.ventana.set_error(SharedString::new());
                let invitacion =
                    d.encontrados.borrow().iter().find(|e| e.chat.id == *id).and_then(|e| e.invite.clone());
                match invitacion {
                    Some(enlace) => app.nucleo.unirse_con_enlace(&d.cuenta.borrow(), &enlace),
                    None => app.nucleo.unirse(&d.cuenta.borrow(), &id),
                }
            })
        });
        Ok(d)
    }

    /// La cuenta en la que se busca: la que ya había, la que se está filtrando en la lista o la
    /// primera de verdad (la de Pruebas, solo si no hay otra).
    fn elegir_cuenta(&self, app: &App) -> Option<String> {
        let cuentas = app.cuentas_encendidas();
        let actual = self.cuenta.borrow().clone();
        let filtro = app.filtro_de_cuenta();
        [Some(actual), filtro]
            .into_iter()
            .flatten()
            .find(|c| cuentas.contains(c))
            .or_else(|| cuentas.iter().find(|c| !c.starts_with("fake")).cloned())
            .or_else(|| cuentas.first().cloned())
            .or_else(|| Some(String::new()))
    }

    fn pintar_cuentas(&self, app: &App) {
        let actual = self.cuenta.borrow().clone();
        let fichas: Vec<FiltroCuenta> = app
            .cuentas_encendidas()
            .iter()
            .map(|c| FiltroCuenta { id: c.as_str().into(), texto: cuentas::nombre(c).into(), activo: *c == actual })
            .collect();
        self.ventana.set_cuentas(ModelRc::new(VecModel::from(fichas)));
    }

    /// Cambia lo que se busca. Se le pregunta al servicio pasado `retardo`.
    fn cambiar(self: &Rc<Self>, app: &Rc<App>, texto: &str, retardo: Duration) {
        let texto = texto.trim();
        *self.consulta.borrow_mut() = texto.to_string();
        self.turno.set(self.turno.get() + 1);
        self.encontrados.borrow_mut().clear();
        self.publicaciones.borrow_mut().clear();
        self.siguiente.borrow_mut().take();
        self.ventana.set_error(SharedString::new());
        self.espera.stop();
        if self.en_publicaciones() {
            return self.cambiar_publicaciones(app, texto, retardo);
        }
        let cuenta = self.cuenta.borrow().clone();
        // TODO(i18n): con Fluent (§9).
        let estado = if cuenta.is_empty() {
            "Para buscar hace falta una cuenta activa.".to_string()
        } else if !texto.is_empty() && texto.trim_start_matches('@').chars().count() < MINIMO {
            format!("Escribe al menos {MINIMO} letras.")
        } else {
            let turno = self.turno.get();
            let texto = enlaces::invitacion(texto).unwrap_or_else(|| texto.to_string());
            self.espera.start(TimerMode::SingleShot, retardo, move || {
                con(|app, d| {
                    if d.turno.get() == turno {
                        app.nucleo.buscar_publicos(&d.cuenta.borrow(), &texto, turno);
                    }
                });
            });
            "Buscando…".to_string()
        };
        self.ventana.set_estado(estado.into());
        self.pintar(app);
    }

    fn en_publicaciones(&self) -> bool {
        *self.tipo.borrow() == PUBLICACIONES
    }

    /// Con el tipo «Publicaciones»: las etiquetas se buscan al escribir; las palabras, que se
    /// gastan, al pulsar Intro o «Buscar».
    fn cambiar_publicaciones(self: &Rc<Self>, app: &Rc<App>, texto: &str, retardo: Duration) {
        // TODO(i18n): con Fluent (§9).
        let estado = if self.cuenta.borrow().is_empty() {
            "Para buscar hace falta una cuenta activa."
        } else if es_etiqueta(texto) {
            self.pedir_publicaciones(app, texto, retardo);
            return self.pintar(app);
        } else if texto.is_empty() {
            // Cuántas quedan.
            self.limites.set(None);
            app.nucleo.buscar_publicaciones(&self.cuenta.borrow(), "", "", self.turno.get());
            "Busca en lo que publican los canales: una #etiqueta o unas palabras."
        } else {
            "Pulsa Intro o «Buscar»."
        };
        self.ventana.set_estado(estado.into());
        self.pintar(app);
    }

    fn pedir_publicaciones(self: &Rc<Self>, app: &Rc<App>, texto: &str, retardo: Duration) {
        let (turno, texto) = (self.turno.get(), texto.to_string());
        self.espera.start(TimerMode::SingleShot, retardo, move || {
            con(|app, d| {
                if d.turno.get() == turno {
                    app.nucleo.buscar_publicaciones(&d.cuenta.borrow(), &texto, "", turno);
                }
            });
        });
        self.publicaciones.borrow_mut().clear();
        self.siguiente.borrow_mut().take();
        self.ventana.set_estado("Buscando…".into());
        self.pintar(app);
    }

    /// Ha contestado el servicio con publicaciones (la primera página, o la siguiente).
    pub fn publicaciones_recibidas(&self, app: &App, turno: u64, resultado: Result<FoundPosts, String>) {
        if turno != self.turno.get() || !self.en_publicaciones() {
            return;
        }
        // TODO(i18n): con Fluent (§9).
        let consulta = self.consulta.borrow().clone();
        let estado = match resultado {
            Err(e) => Some(format!("No se pudo buscar: {e}")),
            Ok(r) => {
                if r.limits.is_some() {
                    self.limites.set(r.limits);
                }
                self.publicaciones.borrow_mut().extend(r.posts);
                *self.siguiente.borrow_mut() = r.next_offset;
                let vacio = self.publicaciones.borrow().is_empty();
                if r.exceeded {
                    Some("Ya no quedan búsquedas por palabras hoy. Prueba con una #etiqueta.".into())
                } else if consulta.is_empty() {
                    None
                } else if vacio {
                    Some(format!("Ninguna publicación con «{consulta}»."))
                } else {
                    Some(String::new())
                }
            }
        };
        if let Some(e) = estado {
            self.ventana.set_estado(e.into());
        }
        self.pintar(app);
    }

    fn pintar_publicaciones(&self) {
        let consulta = self.consulta.borrow().clone();
        self.ventana.set_puede_buscar(!consulta.is_empty() && !es_etiqueta(&consulta));
        self.ventana.set_limites(self.limites.get().map(|l| limites(&l)).unwrap_or_default().into());
        self.ventana.set_hay_mas(self.siguiente.borrow().is_some());
        let publicaciones = self.publicaciones.borrow();
        let cuenta = self.cuenta.borrow();
        let filas: Vec<crate::PublicacionEncontrada> = publicaciones
            .iter()
            .map(|p| {
                let (fondo, tinta) = conversacion::colores_avatar(&p.chat.chat.title);
                let vistas = p.message.views.map(|n| format!("{} visualizaciones", compacto(n)));
                let partes = [
                    p.chat.username.as_ref().map(|u| format!("@{u}")),
                    Some(conversacion::fecha_corta(p.message.date)),
                    vistas,
                ];
                crate::PublicacionEncontrada {
                    canal: crate::texto::una_linea(&p.chat.chat.title).into(),
                    detalle: partes.into_iter().flatten().collect::<Vec<_>>().join(" · ").into(),
                    texto: crate::texto::vista_previa(&conversacion::descripcion(&p.message.content)).into(),
                    iniciales: conversacion::iniciales(&p.chat.chat.title).into(),
                    foto: crate::fotos::clave(&cuenta, p.chat.chat.photo.as_deref()),
                    fondo,
                    tinta,
                    verificado: p.chat.verified,
                    sospechoso: p.chat.suspicious,
                }
            })
            .collect();
        self.ventana.set_publicaciones(ModelRc::new(VecModel::from(filas)));
    }

    /// Abre el canal, sin seguirlo, por la publicación.
    fn ver_publicacion(&self, app: &Rc<App>, i: usize) {
        let Some(p) = self.publicaciones.borrow().get(i).cloned() else { return };
        let cuenta = self.cuenta.borrow().clone();
        if let Err(e) = app.nucleo.ver_publico(&cuenta, &p.chat.chat) {
            return self.fallo(&format!("No se pudo abrir: {e}"));
        }
        if let Some(c) = app.abrir_conversacion(&cuenta, &p.chat.chat.id) {
            c.ir_a_publicacion(app, &p.message.id);
        }
    }

    /// Ha contestado el servicio.
    pub fn recibidos(&self, app: &App, turno: u64, resultados: Result<Vec<FoundChat>, String>) {
        if turno != self.turno.get() {
            return;
        }
        // TODO(i18n): con Fluent (§9).
        let consulta = self.consulta.borrow().clone();
        let estado = match resultados {
            Ok(v) => {
                let vacio = v.is_empty();
                *self.encontrados.borrow_mut() = v;
                match (vacio, consulta.is_empty()) {
                    (false, _) => String::new(),
                    (true, true) => "Escribe un nombre, un @nombre o un enlace.".into(),
                    (true, false) => format!("No se ha encontrado nada con «{consulta}»."),
                }
            }
            Err(e) if enlaces::invitacion(&consulta).is_some() => format!("No se puede usar la invitación: {e}."),
            Err(e) => format!("No se pudo buscar: {e}"),
        };
        self.ventana.set_estado(estado.into());
        self.pintar(app);
    }

    /// Se ha entrado con un enlace: ya es un chat como los demás.
    pub fn unido(&self, app: &App, enlace: &str, chat: &ChatSummary) {
        for e in self.encontrados.borrow_mut().iter_mut().filter(|e| e.invite.as_deref() == Some(enlace)) {
            e.chat = chat.clone();
            e.invite = None;
        }
        self.pintar(app);
    }

    /// Falló algo pedido desde aquí (seguir un canal).
    pub fn fallo(&self, error: &str) {
        self.ventana.set_error(error.into());
    }

    /// Pinta la lista: primero los que ya tienes y se llaman así y
    /// después los encontrados. También cuando cambia la lista de chats, por si se ha seguido uno.
    pub fn pintar(&self, app: &App) {
        let cuenta = self.cuenta.borrow().clone();
        let consulta = lista::normalizar(self.consulta.borrow().as_str());
        let chats = app.nucleo.chats().unwrap_or_default();
        let tuyos: Vec<_> = chats.iter().filter(|(c, _)| *c == cuenta).map(|(_, ch)| ch).collect();
        let encontrados = self.encontrados.borrow();
        let tipo = self.tipo.borrow().clone();
        self.ventana.set_tipo(tipo.as_str().into());
        if self.en_publicaciones() {
            self.ventana.set_recomendados(false);
            self.ventana.set_sin_de_este_tipo(false);
            self.ventana.set_canales(ModelRc::default());
            return self.pintar_publicaciones();
        }
        self.ventana.set_publicaciones(ModelRc::default());
        let entra = |c: &ChatSummary| tipo.is_empty() || tipo == clave_tipo(c.kind);
        let cuenta = self.cuenta.borrow().clone();
        let fila = |c: &ChatSummary, detalle: String, dentro: bool| {
            let (fondo, tinta) = conversacion::colores_avatar(&c.title);
            crate::PublicoEncontrado {
                id: c.id.as_str().into(),
                titulo: crate::texto::una_linea(&c.title).into(),
                detalle: detalle.into(),
                iniciales: conversacion::iniciales(&c.title).into(),
                foto: crate::fotos::clave(&cuenta, c.photo.as_deref()),
                fondo,
                tinta,
                grupo: c.kind == ChatKind::Group,
                bot: c.kind == ChatKind::Bot,
                accion: accion(c.kind, dentro).into(),
                dentro,
                ..Default::default()
            }
        };
        let mut filas: Vec<crate::PublicoEncontrado> = tuyos
            .iter()
            .filter(|c| !consulta.is_empty() && entra(c) && lista::normalizar(&c.title).contains(&consulta))
            .filter(|c| !encontrados.iter().any(|e| e.chat.id == c.id))
            .take(TUYOS)
            .map(|c| fila(c, detalle(c.kind, None, c.members), true))
            .collect();
        filas.extend(encontrados.iter().filter(|e| entra(&e.chat)).map(|e| {
            let dentro = tuyos.iter().any(|c| c.id == e.chat.id);
            let cuantos = e.monthly_users.or(e.chat.members);
            let mut texto = detalle(e.chat.kind, e.username.as_deref(), cuantos);
            if e.invite.is_some() {
                // TODO(i18n): con Fluent (§9).
                texto = texto.replacen("Canal", "Canal privado", 1).replacen("Grupo", "Grupo privado", 1);
                if let Some(d) = &e.description {
                    texto = format!("{texto} · {}", crate::texto::una_linea(d));
                }
            }
            let mut f = fila(&e.chat, texto, dentro);
            if e.needs_approval && !dentro {
                f.accion = "Pedir entrar".into();
            }
            crate::PublicoEncontrado { verificado: e.verified, sospechoso: e.suspicious, ..f }
        }));
        // TODO(i18n): con Fluent (§9).
        let otros = filas.is_empty() && !encontrados.is_empty();
        self.ventana.set_sin_de_este_tipo(otros);
        self.ventana.set_recomendados(self.consulta.borrow().is_empty() && !filas.is_empty());
        self.ventana.set_canales(ModelRc::new(VecModel::from(filas)));
    }

    /// Abre un canal de la lista, sin seguirlo.
    fn ver(&self, app: &Rc<App>, id: &str) {
        let cuenta = self.cuenta.borrow().clone();
        let privado = self.encontrados.borrow().iter().any(|e| e.chat.id == id && e.invite.is_some());
        if privado {
            // TODO(i18n): con Fluent (§9).
            return self.fallo("Es privado: para ver los mensajes hay que entrar.");
        }
        let encontrado = self.encontrados.borrow().iter().find(|e| e.chat.id == id).map(|e| e.chat.clone());
        if let Some(chat) = encontrado
            && let Err(e) = app.nucleo.ver_publico(&cuenta, &chat)
        {
            return self.fallo(&format!("No se pudo abrir: {e}"));
        }
        app.abrir_conversacion(&cuenta, id);
    }

    /// Para las pruebas (`--descubrir`): pulsa el primero de la lista, o su «Seguir».
    pub fn probar(&self, seguir: bool) {
        use slint::Model;
        if self.en_publicaciones() {
            return self.ventana.invoke_ver_publicacion(0);
        }
        let Some(primero) = self.ventana.get_canales().row_data(0) else { return };
        if seguir {
            self.ventana.invoke_seguir(primero.id);
        } else {
            self.ventana.invoke_ver(primero.id);
        }
    }
}

/// Una sola `#etiqueta`, sin más palabras.
fn es_etiqueta(texto: &str) -> bool {
    texto
        .strip_prefix(['#', '$'])
        .is_some_and(|t| t.chars().count() > 1 && t.chars().all(|c| c.is_alphanumeric() || c == '_'))
}

/// «Te quedan 7 búsquedas por palabras hoy…».
fn limites(l: &PostSearchLimits) -> String {
    // TODO(i18n): con Fluent (§9).
    let quedan = match l.remaining {
        0 => "No te quedan búsquedas por palabras hoy".to_string(),
        1 => "Te queda 1 búsqueda por palabras hoy".to_string(),
        n => format!("Te quedan {n} búsquedas por palabras hoy"),
    };
    format!("{quedan}. Las #etiquetas no gastan.")
}

fn clave_tipo(tipo: ChatKind) -> &'static str {
    match tipo {
        ChatKind::Channel => "canales",
        ChatKind::Group => "grupos",
        ChatKind::Bot => "bots",
        ChatKind::Direct => "personas",
    }
}

/// Lo que pone a la derecha: el botón o, si ya está en la lista, que lo está.
fn accion(tipo: ChatKind, dentro: bool) -> &'static str {
    // TODO(i18n): con Fluent (§9).
    match (tipo, dentro) {
        (ChatKind::Channel, true) => "Siguiendo",
        (_, true) => "En tu lista",
        (ChatKind::Channel, false) => "Seguir",
        (ChatKind::Group, false) => "Unirse",
        (_, false) => "Abrir",
    }
}

/// «Canal · @rustaldia · 12,4 mil seguidores».
fn detalle(tipo: ChatKind, usuario: Option<&str>, cuantos: Option<u32>) -> String {
    // TODO(i18n): con Fluent (§9).
    let (nombre, uno, varios) = match tipo {
        ChatKind::Channel => ("Canal", "seguidor", "seguidores"),
        ChatKind::Group => ("Grupo", "participante", "participantes"),
        ChatKind::Bot => ("Bot", "usuario al mes", "usuarios al mes"),
        ChatKind::Direct => ("Persona", "", ""),
    };
    let cuantos = cuantos.filter(|_| tipo != ChatKind::Direct).map(|n| match n {
        1 => format!("1 {uno}"),
        1_000_000.. => format!("{} de {varios}", compacto(n)),
        _ => format!("{} {varios}", compacto(n)),
    });
    let partes = [Some(nombre.to_string()), usuario.map(|u| format!("@{u}")), cuantos];
    partes.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn etiquetas_y_limites() {
        assert!(es_etiqueta("#rust") && es_etiqueta("#año_2026"));
        assert!(!es_etiqueta("#r") && !es_etiqueta("rust") && !es_etiqueta("#rust nuevo"));
        let texto = |remaining| limites(&PostSearchLimits { daily: 10, remaining, next_in: 0 });
        assert_eq!(texto(7), "Te quedan 7 búsquedas por palabras hoy. Las #etiquetas no gastan.");
        assert!(texto(1).starts_with("Te queda 1 búsqueda ") && texto(0).starts_with("No te quedan"));
    }

    #[test]
    fn detalle_de_cada_tipo() {
        let casos = [
            (ChatKind::Channel, Some("rustaldia"), Some(12_430), "Canal · @rustaldia · 12,4 mil seguidores"),
            (ChatKind::Group, None, Some(1), "Grupo · 1 participante"),
            (ChatKind::Bot, Some("un_bot"), Some(3_000_000), "Bot · @un_bot · 3 M de usuarios al mes"),
            (ChatKind::Direct, Some("x"), None, "Persona · @x"),
        ];
        for (tipo, usuario, cuantos, texto) in casos {
            assert_eq!(detalle(tipo, usuario, cuantos), texto);
        }
    }
}
