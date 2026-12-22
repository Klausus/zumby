//! Chats con bots (CLAUDE.md §11): los botones debajo de sus mensajes, los comandos con «/», el
//! teclado que ponen debajo del cuadro de escribir y «Reiniciar bot».

use std::cell::RefCell;
use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use zumby_core::protocolo::{
    BotButton, BotCommand, BotInfo, BotKeyboard, ButtonAction, FormattedText, PressButtonResult,
};

use crate::conversacion::Conversacion;
use crate::{App, BotonBot, Comando, FilaBotones, FilaTeclas, TipoBoton};

/// Los comandos dentro de un texto (`/ayuda`) son enlaces de este tipo. Solo los crea la app: un
/// enlace que llegue en un mensaje con esta forma no se admite (ver `markdown`).
pub const ENLACE_COMANDO: &str = "zumby-comando:";

/// Lo que se sabe del bot de una conversación.
#[derive(Default)]
pub struct Bot {
    comandos: RefCell<Vec<BotCommand>>,
    teclado: RefCell<Option<BotKeyboard>>,
    /// La web que se está preguntando si abrir.
    web: RefCell<Option<String>>,
}

/// Los botones de un mensaje, para dibujarlos.
pub fn filas(botones: &[Vec<BotButton>]) -> ModelRc<FilaBotones> {
    let boton = |b: &BotButton| BotonBot {
        texto: crate::texto::una_linea(&b.text).into(),
        tipo: match b.action {
            ButtonAction::Callback => TipoBoton::Avisar,
            ButtonAction::Url { .. } => TipoBoton::Web,
            ButtonAction::Copy { .. } => TipoBoton::Copiar,
            ButtonAction::Unsupported => TipoBoton::NoSoportado,
        },
    };
    let filas = botones
        .iter()
        .map(|f| FilaBotones { botones: ModelRc::new(VecModel::from(f.iter().map(boton).collect::<Vec<_>>())) });
    ModelRc::new(VecModel::from(filas.collect::<Vec<_>>()))
}

/// Los comandos que encajan con lo escrito: todos con «/», y por el principio de su nombre después.
/// Con un espacio ya se están escribiendo los datos del comando, y no sale ninguno.
fn que_encajan<'a>(comandos: &'a [BotCommand], escrito: &str) -> Vec<&'a BotCommand> {
    let Some(principio) = escrito.strip_prefix('/') else { return Vec::new() };
    let principio = principio.to_lowercase();
    comandos.iter().filter(|c| c.command.to_lowercase().starts_with(&principio)).collect()
}

fn subtitulo(bot: &BotInfo, descripcion: Option<&str>) -> String {
    let usuario = bot.username.as_ref().map(|u| format!("@{u}"));
    let descripcion = descripcion.map(crate::texto::una_linea);
    let partes: Vec<String> = usuario.into_iter().chain(descripcion).filter(|p| !p.is_empty()).collect();
    if partes.is_empty() { "Bot".into() } else { partes.join(" · ") }
}

impl Conversacion {
    /// Llegan los datos del bot: su nombre de usuario y sus comandos.
    pub fn poner_bot(&self, bot: &BotInfo, descripcion: Option<&str>) {
        self.ventana.set_subtitulo(subtitulo(bot, descripcion).into());
        self.bot.comandos.replace(bot.commands.clone());
        self.ventana.set_con_comandos(!bot.commands.is_empty());
        self.filtrar_comandos();
    }

    /// El bot pone, cambia o quita su teclado.
    pub fn poner_teclado(&self, teclado: Option<BotKeyboard>) {
        if *self.bot.teclado.borrow() == teclado {
            return;
        }
        let filas: Vec<FilaTeclas> = teclado
            .iter()
            .flat_map(|t| &t.rows)
            .map(|f| FilaTeclas {
                teclas: ModelRc::new(VecModel::from(f.iter().map(SharedString::from).collect::<Vec<_>>())),
            })
            .collect();
        let v = &self.ventana;
        v.set_teclado(ModelRc::new(VecModel::from(filas)));
        v.set_ver_teclado(true);
        v.set_sugerencia_bot(teclado.as_ref().and_then(|t| t.placeholder.clone()).unwrap_or_default().into());
        self.bot.teclado.replace(teclado);
    }

    /// Los comandos que encajan con lo que hay en el cuadro.
    pub fn filtrar_comandos(&self) {
        let v = &self.ventana;
        // Al editar un mensaje no se envían comandos.
        let escrito = if v.get_editando() { SharedString::new() } else { v.get_borrador() };
        let comandos = self.bot.comandos.borrow();
        let filas: Vec<Comando> = que_encajan(&comandos, &escrito).into_iter().map(comando).collect();
        v.set_comando_elegido(0);
        v.set_comandos(ModelRc::new(VecModel::from(filas)));
    }

    /// El botón «Menú»: enseña todos los comandos, o los quita.
    fn menu(&self) {
        if self.ventana.get_comandos().row_count() > 0 {
            self.ventana.set_comandos(ModelRc::default());
            return;
        }
        let filas: Vec<Comando> = self.bot.comandos.borrow().iter().map(comando).collect();
        self.ventana.set_comando_elegido(0);
        self.ventana.set_comandos(ModelRc::new(VecModel::from(filas)));
    }

    /// Envía un comando de la lista: lo que se estaba escribiendo era su principio.
    fn enviar_comando(&self, app: &App, orden: &str) {
        if self.ventana.get_borrador().starts_with('/') {
            self.ventana.set_borrador(SharedString::new());
        }
        self.ventana.set_comandos(ModelRc::default());
        self.enviar_al_bot(app, orden, None);
    }

    /// Envía un texto tal cual, sin tocar lo que haya en el cuadro.
    fn enviar_al_bot(&self, app: &App, texto: &str, respuesta: Option<String>) {
        if !self.solo_lectura() {
            app.nucleo.enviar_texto(&self.cuenta, &self.chat, FormattedText::plain(texto), respuesta);
        }
    }

    /// Pulsa un botón del teclado del bot: se envía su texto. En un grupo, como respuesta al
    /// mensaje del bot (si no, muchos bots no lo ven).
    fn pulsar_tecla(&self, app: &App, texto: &str) {
        let respuesta = self.bot.teclado.borrow().as_ref().and_then(|t| t.message_id.clone());
        self.enviar_al_bot(app, texto, respuesta.filter(|_| self.ventana.get_grupo()));
    }

    /// Un enlace de un mensaje: una web o un comando.
    pub fn abrir_enlace(&self, app: &App, url: &str) {
        match url.strip_prefix(ENLACE_COMANDO) {
            Some(orden) => self.enviar_al_bot(app, orden, None),
            None => crate::abrir_enlace(url),
        }
    }

    pub fn pulsar_boton(&self, app: &App, id: &str, fila: i32, columna: i32) {
        let Ok(Some(g)) = app.nucleo.mensaje(&self.cuenta, &self.chat, id) else { return };
        let (Ok(f), Ok(c)) = (u32::try_from(fila), u32::try_from(columna)) else { return };
        let Some(boton) = g.mensaje.buttons.get(f as usize).and_then(|x| x.get(c as usize)) else { return };
        // TODO(i18n): con Fluent (§9).
        match &boton.action {
            ButtonAction::Callback => {
                let texto = format!("Has pulsado «{}»…", crate::texto::una_linea(&boton.text));
                self.envio.avisar(self, texto, false);
                app.nucleo.pulsar_boton(&self.cuenta, &self.chat, id, f, c, &boton.text);
            }
            ButtonAction::Url { url } => self.preguntar_web(url),
            ButtonAction::Copy { value } => {
                self.ventana.invoke_copiar_texto(value.into());
                self.avisar_un_rato("Copiado.".into());
            }
            ButtonAction::Unsupported => {
                self.avisar_un_rato("Este botón solo funciona en la app oficial.".into());
            }
        }
    }

    /// Lo que contesta el bot a un botón.
    pub fn respuesta_boton(&self, respuesta: Result<PressButtonResult, String>) {
        match respuesta {
            Err(e) => self.envio.avisar(self, format!("El botón no ha funcionado: {e}"), true),
            Ok(PressButtonResult { url: Some(url), .. }) => {
                self.avisar_un_rato(String::new());
                self.preguntar_web(&url);
            }
            Ok(PressButtonResult { text: Some(texto), alert: true, .. }) => {
                self.avisar_un_rato(String::new());
                self.bot.web.replace(None);
                self.dialogo(&self.ventana.get_titulo(), &texto, false);
            }
            Ok(r) => self.avisar_un_rato(r.text.map(|t| crate::texto::una_linea(&t)).unwrap_or_default()),
        }
    }

    /// La dirección de un botón no se ve: se enseña antes de abrirla.
    fn preguntar_web(&self, url: &str) {
        self.bot.web.replace(Some(url.to_string()));
        self.dialogo("¿Abrir esta web en el navegador?", url, true);
    }

    fn dialogo(&self, titulo: &str, texto: &str, web: bool) {
        let v = &self.ventana;
        v.set_dialogo_bot_titulo(titulo.into());
        v.set_dialogo_bot_texto(texto.into());
        v.set_dialogo_bot_web(web);
        v.set_dialogo_bot(true);
    }

    pub fn cerrar_dialogo_bot(&self, abrir: bool) {
        self.ventana.set_dialogo_bot(false);
        if let Some(url) = self.bot.web.take().filter(|_| abrir) {
            crate::abrir_enlace(&url);
        }
    }

    /// Una línea debajo de los mensajes que se va sola.
    fn avisar_un_rato(&self, texto: String) {
        self.envio.avisar_un_rato(self, texto, Duration::from_secs(6));
    }

    /// Los callbacks de la ventana que son de los bots. `con` da la conversación y la app.
    pub fn conectar_bot(&self, con: impl Fn(&dyn Fn(&Conversacion, &App)) + Clone + 'static) {
        let v = &self.ventana;
        v.on_enlace({
            let con = con.clone();
            move |url| con(&|c, app| c.abrir_enlace(app, &url))
        });
        v.on_pulsar_boton({
            let con = con.clone();
            move |id, fila, columna| con(&|c, app| c.pulsar_boton(app, &id, fila, columna))
        });
        v.on_borrador_cambiado({
            let con = con.clone();
            move || con(&|c, _| c.filtrar_comandos())
        });
        v.on_menu_bot({
            let con = con.clone();
            move || con(&|c, _| c.menu())
        });
        v.on_enviar_comando({
            let con = con.clone();
            move |orden| con(&|c, app| c.enviar_comando(app, &orden))
        });
        v.on_pulsar_tecla({
            let con = con.clone();
            move |texto| con(&|c, app| c.pulsar_tecla(app, &texto))
        });
        v.on_reiniciar_bot({
            let con = con.clone();
            move || con(&|c, app| c.enviar_al_bot(app, "/start", None))
        });
        v.on_cerrar_dialogo_bot(move |abrir| con(&|c, _| c.cerrar_dialogo_bot(abrir)));
    }

    /// Al montar otra conversación en la misma ventana (modo lite): sin nada del bot anterior.
    pub fn limpiar_bot(v: &crate::VentanaConversacion) {
        v.set_con_comandos(false);
        v.set_comandos(ModelRc::default());
        v.set_teclado(ModelRc::default());
        v.set_sugerencia_bot(SharedString::new());
        v.set_dialogo_bot(false);
        v.window().request_redraw();
    }
}

fn comando(c: &BotCommand) -> Comando {
    Comando { orden: format!("/{}", c.command).into(), descripcion: crate::texto::una_linea(&c.description).into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comandos_por_el_principio() {
        let c = |n: &str| BotCommand { command: n.into(), description: String::new() };
        let todos = [c("estado"), c("desplegar"), c("detener")];
        let encajan = |t: &str| que_encajan(&todos, t).iter().map(|c| c.command.clone()).collect::<Vec<_>>();
        assert_eq!(encajan("/").len(), 3);
        assert_eq!(encajan("/DE"), ["desplegar", "detener"]);
        assert!(encajan("/estado pro").is_empty());
        assert!(encajan("hola").is_empty());
        assert!(encajan("").is_empty());
    }

    #[test]
    fn subtitulo_del_bot() {
        let b = BotInfo { username: Some("x_bot".into()), commands: vec![] };
        assert_eq!(subtitulo(&b, Some("Hace\ncosas")), "@x_bot · Hace cosas");
        assert_eq!(subtitulo(&b, None), "@x_bot");
        assert_eq!(subtitulo(&BotInfo::default(), None), "Bot");
    }
}
