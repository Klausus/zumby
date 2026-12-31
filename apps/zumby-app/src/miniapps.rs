//! Las mini apps de los bots: webs de un desconocido que se abren en `zumby-web miniapp`, un proceso
//! aparte, y hablan con él (CLAUDE.md §5).
//!
//! La dirección dice quién es el usuario: va por la entrada del proceso, nunca en la línea de
//! órdenes ni en el registro. Del proceso solo se aceptan tres cosas (`ParaZumby`): un texto para el
//! bot, un enlace de Telegram y lo que guarda en su nube.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::Rc;

use zumby_core::protocolo::{SendWebAppDataParams, WebApp, WebAppRequestParams, WebAppSource};
use zumby_web::miniapp::{Apertura, DeZumby, ParaZumby};

use crate::App;
use crate::conversacion::Conversacion;
use zumby_i18n::t;

/// Peticiones a la nube del bot sin contestar, como mucho, por mini app.
const PETICIONES: usize = 20;

struct Abierta {
    cuenta: String,
    chat: String,
    bot: String,
    /// El botón del teclado con el que se abrió: al terminar puede mandar un texto al bot.
    boton: Option<String>,
    apertura: Option<String>,
    /// Al soltarla, la mini app se cierra.
    entrada: ChildStdin,
    pendientes: usize,
}

#[derive(Default)]
pub struct MiniApps {
    ultima: Cell<u64>,
    abiertas: RefCell<HashMap<u64, Abierta>>,
}

fn clave(cuenta: &str, bot: &str) -> String {
    format!("{cuenta}/{bot}")
}

impl Conversacion {
    /// Pide una mini app; llega con `Aviso::MiniApp`.
    pub fn pedir_miniapp(&self, app: &App, origen: WebAppSource) {
        self.envio.avisar(self, t!("Abriendo la mini app…").into(), false);
        let de_la_cuenta = clave(&self.cuenta, "");
        let prefs = app.prefs.borrow();
        let confiados = prefs.miniapps.iter().filter_map(|c| c.strip_prefix(&de_la_cuenta)).map(String::from);
        app.nucleo.abrir_miniapp(&self.cuenta, &self.chat, origen, confiados.collect());
    }

    pub fn llega_miniapp(&self, app: &Rc<App>, origen: WebAppSource, r: Result<Option<WebApp>, String>) {
        self.avisar_un_rato(String::new());
        match r {
            Err(e) => self.envio.avisar(self, t!("No se pudo abrir la mini app: {e}"), true),
            // Un enlace que no era de una mini app, o un botón de otra cosa (un pago, un juego).
            Ok(None) => match origen {
                WebAppSource::Link { url } => crate::abrir_web(&self.cuenta, &url),
                _ => self.avisar_un_rato(t!("Zumby todavía no sabe hacer lo que pide este botón.").into()),
            },
            Ok(Some(WebApp { url: None, bot_id, bot_name, .. })) => self.preguntar_miniapp(origen, bot_id, &bot_name),
            Ok(Some(WebApp { url: Some(url), bot_id, bot_name, launch_id })) => {
                let boton = match origen {
                    WebAppSource::Key { text } => Some(text),
                    _ => None,
                };
                let que = Apertura { url, titulo: bot_name, puede_mandar: boton.is_some() };
                let abierta = abrir_proceso(app, &que, |entrada| Abierta {
                    cuenta: self.cuenta.clone(),
                    chat: self.chat.clone(),
                    bot: bot_id,
                    boton,
                    apertura: launch_id.clone(),
                    entrada,
                    pendientes: 0,
                });
                if let Err(e) = abierta {
                    self.envio.avisar(self, t!("No se pudo abrir la mini app: {e}"), true);
                    if let Some(l) = launch_id {
                        app.nucleo.miniapp_cerrada(&self.cuenta, &l);
                    }
                }
            }
        }
    }
}

fn abrir_proceso(app: &Rc<App>, que: &Apertura, con: impl FnOnce(ChildStdin) -> Abierta) -> Result<(), String> {
    let visor = crate::carpeta_binarios().join(if cfg!(windows) { "zumby-web.exe" } else { "zumby-web" });
    let mut proceso = Command::new(visor)
        .arg("miniapp")
        .env(zumby_i18n::VARIABLE, zumby_i18n::actual().codigo())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| t!("falta el visor ({e})"))?;
    let (Some(mut entrada), Some(salida)) = (proceso.stdin.take(), proceso.stdout.take()) else {
        return Err(t!("el visor no contesta").into());
    };
    let linea = serde_json::to_string(que).map_err(|e| e.to_string())?;
    writeln!(entrada, "{linea}").map_err(|e| e.to_string())?;

    let m = &app.miniapps;
    let n = m.ultima.get() + 1;
    m.ultima.set(n);
    let nueva = con(entrada);
    // Una por bot: abrirla otra vez cierra la de antes.
    let antes = |a: &Abierta| a.cuenta == nueva.cuenta && a.bot == nueva.bot;
    let vieja = m.abiertas.borrow().iter().find(|(_, a)| antes(a)).map(|(k, _)| *k);
    if let Some(k) = vieja {
        app.cerrar_miniapp(k);
    }
    m.abiertas.borrow_mut().insert(n, nueva);
    std::thread::spawn(move || escuchar(n, proceso, BufReader::new(salida)));
    Ok(())
}

/// Lee lo que dice la mini app hasta que se cierra.
fn escuchar(n: u64, mut proceso: Child, salida: impl BufRead) {
    for linea in salida.lines().map_while(Result::ok) {
        match serde_json::from_str(&linea) {
            Ok(d) => en_la_app(move |app| app.de_miniapp(n, d)),
            // Sin la línea: puede llevar datos del usuario.
            Err(e) => eprintln!("[zumby] la mini app ha dicho algo que no se entiende: {e}"),
        }
    }
    let _ = proceso.wait();
    en_la_app(move |app| app.cerrar_miniapp(n));
}

fn en_la_app(f: impl FnOnce(&Rc<App>) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(app) = crate::APP.with(|a| a.borrow().clone()) {
            f(&app);
        }
    });
}

impl App {
    /// El usuario ha dicho que sí a las mini apps de ese bot.
    pub fn confiar_en_miniapp(&self, cuenta: &str, bot: &str) {
        self.prefs.borrow_mut().miniapps.insert(clave(cuenta, bot));
        self.guardar_preferencias();
    }

    fn de_miniapp(self: &Rc<Self>, n: u64, d: ParaZumby) {
        let mut abiertas = self.miniapps.abiertas.borrow_mut();
        let Some(a) = abiertas.get_mut(&n) else { return };
        match d {
            ParaZumby::Datos { datos } => {
                // Una sola vez.
                let Some(boton) = a.boton.take() else { return };
                let p = SendWebAppDataParams { bot_id: a.bot.clone(), button: boton, data: datos };
                self.nucleo.datos_de_miniapp(&a.cuenta, p);
            }
            ParaZumby::Enlace { url } => {
                let (cuenta, chat) = (a.cuenta.clone(), a.chat.clone());
                drop(abiertas);
                let abierta = self.conversaciones.borrow().get(&(cuenta.clone(), chat)).cloned();
                match abierta {
                    Some(c) => c.abrir_web(self, &url),
                    None => crate::abrir_web(&cuenta, &url),
                }
            }
            ParaZumby::Peticion { id, metodo, parametros } => {
                if a.pendientes >= PETICIONES {
                    return contestar(a, id, Err("TOO_MANY_REQUESTS".into()));
                }
                a.pendientes += 1;
                let p = WebAppRequestParams { bot_id: a.bot.clone(), method: metodo, params: parametros };
                self.nucleo.peticion_miniapp(&a.cuenta, n, id, p);
            }
        }
    }

    pub fn respuesta_a_miniapp(&self, n: u64, id: String, resultado: Result<String, String>) {
        if let Some(a) = self.miniapps.abiertas.borrow_mut().get_mut(&n) {
            a.pendientes = a.pendientes.saturating_sub(1);
            contestar(a, id, resultado);
        }
    }

    /// Se ha cerrado (o se cierra al soltar su entrada).
    fn cerrar_miniapp(&self, n: u64) {
        let Some(a) = self.miniapps.abiertas.borrow_mut().remove(&n) else { return };
        if let Some(l) = a.apertura {
            self.nucleo.miniapp_cerrada(&a.cuenta, &l);
        }
    }
}

fn contestar(a: &mut Abierta, id: String, resultado: Result<String, String>) {
    if let Ok(linea) = serde_json::to_string(&DeZumby::Respuesta { id, resultado }) {
        let _ = writeln!(a.entrada, "{linea}");
    }
}
