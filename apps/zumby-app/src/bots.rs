//! Chats con bots (CLAUDE.md §11): los botones debajo de sus mensajes, los comandos con «/», el
//! teclado que ponen debajo del cuadro de escribir y «Reiniciar bot».

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use slint::{Image, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use zumby_core::protocolo::{
    BotButton, BotCommand, BotInfo, BotKeyboard, ButtonAction, FormattedText, InlineResult, InlineResults,
    PressButtonResult, SendInlineResultParams, WebAppSource,
};

use crate::conversacion::Conversacion;
use crate::medios::{Decodificada, Peticion};
use crate::{App, BotonBot, Comando, Encontrado, FilaBotones, FilaTeclas, TipoBoton};
use zumby_i18n::{marca, t};

/// Los comandos dentro de un texto (`/ayuda`) son enlaces de este tipo. Solo los crea la app: un
/// enlace que llegue en un mensaje con esta forma no se admite (ver `markdown`).
pub const ENLACE_COMANDO: &str = "zumby-comando:";

/// Lo que se sabe del bot de una conversación.
#[derive(Default)]
pub struct Bot {
    comandos: RefCell<Vec<BotCommand>>,
    teclado: RefCell<Option<BotKeyboard>>,
    /// El último botón pulsado pide elegir otro chat.
    en_otro_chat: Cell<bool>,
    /// Lo que se está preguntando si abrir.
    pregunta: RefCell<Option<Pregunta>>,
    /// La búsqueda en marcha o la que se está viendo (`@bot texto`).
    busqueda: RefCell<Busqueda>,
    espera: Timer,
}

enum Pregunta {
    Web(String),
    /// La mini app de un bot.
    MiniApp {
        origen: WebAppSource,
        bot: String,
    },
}

#[derive(Default)]
struct Busqueda {
    /// Cambia con cada búsqueda: lo que llegue de otra anterior no cuenta.
    turno: u64,
    /// Bot (en minúsculas) y texto.
    que: Option<(String, String)>,
    /// Cada uno, con la consulta de su página (es la que se manda al enviarlo).
    resultados: Vec<(String, InlineResult)>,
    /// La página siguiente (vacía: no hay más) y si ya se ha pedido.
    siguiente: String,
    pidiendo: bool,
    /// Nombres que se sabe que son de bots que buscan: solo con ellos sale «Buscando…».
    conocidos: HashSet<String>,
}

/// Id de las miniaturas de los resultados en el hilo que decodifica: `encontrado:<turno>:<n>`.
pub const MINIATURA: &str = "encontrado:";

/// Lo que se espera tras la última tecla antes de preguntar al bot.
const RETARDO_BUSQUEDA: Duration = Duration::from_millis(400);

/// La página siguiente se pide cuando se ve uno de los últimos resultados.
const ANTES_DEL_FINAL: usize = 5;

/// Con tantos resultados ya no se piden más: es mejor afinar la búsqueda.
const MAXIMO_RESULTADOS: usize = 500;

/// `@bot texto` al principio del cuadro: el bot y lo que se busca.
fn busqueda_en(escrito: &str) -> Option<(String, String)> {
    let (bot, texto) = escrito.strip_prefix('@')?.split_once(' ')?;
    let vale = bot.len() >= 3 && bot.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    vale.then(|| (bot.to_lowercase(), texto.trim_start().to_string()))
}

/// Los botones de un mensaje, para dibujarlos.
pub fn filas(botones: &[Vec<BotButton>]) -> ModelRc<FilaBotones> {
    let boton = |b: &BotButton| BotonBot {
        texto: crate::texto::una_linea(&b.text).into(),
        tipo: match b.action {
            ButtonAction::Callback => TipoBoton::Avisar,
            ButtonAction::Url { .. } => TipoBoton::Web,
            ButtonAction::Copy { .. } => TipoBoton::Copiar,
            ButtonAction::Inline => TipoBoton::Buscar,
            ButtonAction::InlineOther => TipoBoton::Compartir,
            ButtonAction::WebApp => TipoBoton::MiniApp,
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

/// `estado` del bot `despliegues_bot` es `/estado@despliegues_bot`: así solo contesta ese.
fn comandos_de_grupo(bots: &[BotInfo]) -> Vec<BotCommand> {
    let de = |b: &BotInfo| {
        let nombre = b.username.as_ref().map(|u| format!("@{u}")).unwrap_or_default();
        let comando = |c: &BotCommand| BotCommand { command: format!("{}{nombre}", c.command), ..c.clone() };
        b.commands.iter().map(comando).collect::<Vec<_>>()
    };
    bots.iter().flat_map(de).collect()
}

fn subtitulo(bot: &BotInfo, descripcion: Option<&str>) -> String {
    let usuario = bot.username.as_ref().map(|u| format!("@{u}"));
    let descripcion = descripcion.map(crate::texto::una_linea);
    let partes: Vec<String> = usuario.into_iter().chain(descripcion).filter(|p| !p.is_empty()).collect();
    if partes.is_empty() { t!("Bot").into() } else { partes.join(" · ") }
}

impl Conversacion {
    /// Llegan los datos del bot: su nombre de usuario y sus comandos.
    pub fn poner_bot(&self, bot: &BotInfo, descripcion: Option<&str>) {
        self.ventana.set_subtitulo(subtitulo(bot, descripcion).into());
        self.bot.comandos.replace(bot.commands.clone());
        self.ventana.set_con_comandos(!bot.commands.is_empty());
        let boton = bot.web_app.as_deref().map(crate::texto::titulo).unwrap_or_default();
        self.ventana.set_boton_app(boton.into());
        self.filtrar_comandos();
    }

    /// Los comandos de los bots de un grupo: salen al escribir «/», con el nombre de su bot.
    pub fn poner_bots_de_grupo(&self, bots: &[BotInfo]) {
        self.bot.comandos.replace(comandos_de_grupo(bots));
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

    /// Ha cambiado lo escrito: si es `@bot texto`, se busca un poco después de la última tecla.
    fn mirar_busqueda(&self, app: &Rc<App>) {
        let v = &self.ventana;
        let que = if v.get_editando() || self.solo_lectura() { None } else { busqueda_en(&v.get_borrador()) };
        let mut b = self.bot.busqueda.borrow_mut();
        if b.que == que {
            return;
        }
        b.turno += 1;
        b.que.clone_from(&que);
        b.siguiente.clear();
        b.pidiendo = false;
        let Some((bot, texto)) = que else {
            drop(b);
            self.bot.espera.stop();
            self.pintar_encontrado(Vec::new(), "");
            return;
        };
        // Lo de antes se queda a la vista mientras llega lo nuevo, pero ya no se puede enviar.
        let (turno, conocido) = (b.turno, b.conocidos.contains(&bot));
        drop(b);
        v.set_buscando_bot(conocido);
        if conocido && v.get_encontrado().row_count() == 0 {
            v.set_estado_busqueda(t!("Buscando…").into());
        }
        let (app, cuenta, chat) = (Rc::downgrade(app), self.cuenta.clone(), self.chat.clone());
        self.bot.espera.start(TimerMode::SingleShot, RETARDO_BUSQUEDA, move || {
            if let Some(app) = app.upgrade() {
                app.nucleo.buscar_con_bot(&cuenta, &chat, &bot, &texto, "", turno);
            }
        });
    }

    /// Llega lo que ha encontrado el bot.
    pub fn encontrado(&self, turno: u64, pagina: &str, resultados: Result<InlineResults, String>) {
        let mut b = self.bot.busqueda.borrow_mut();
        if b.turno != turno {
            return;
        }
        if !pagina.is_empty() {
            b.pidiendo = false;
            match resultados {
                Ok(r) => {
                    // Un bot que repite la página no la repite sin fin.
                    b.siguiente = if r.next_offset == pagina { String::new() } else { r.next_offset };
                    let filas: Vec<Encontrado> = r.results.iter().map(fila_encontrado).collect();
                    b.resultados.extend(r.results.into_iter().map(|x| (r.query_id.clone(), x)));
                    drop(b);
                    // Se añaden al final: ni la lista ni lo elegido se mueven.
                    let modelo = self.ventana.get_encontrado();
                    if let Some(m) = modelo.as_any().downcast_ref::<VecModel<Encontrado>>() {
                        m.extend(filas);
                    }
                }
                // Lo que ya había sigue valiendo; se vuelve a pedir al ver otra vez el final.
                Err(e) => eprintln!("[zumby] no han llegado más resultados del bot: {e}"),
            }
            return;
        }
        let (filas, estado) = match resultados {
            // No es un bot (o no busca): es un mensaje que empieza por una mención.
            Ok(r) if r.query_id.is_empty() => (Vec::new(), String::new()),
            Ok(r) => {
                if let Some((bot, _)) = b.que.clone() {
                    b.conocidos.insert(bot);
                }
                let filas: Vec<Encontrado> = r.results.iter().map(fila_encontrado).collect();
                b.siguiente = r.next_offset;
                b.resultados = r.results.into_iter().map(|x| (r.query_id.clone(), x)).collect();
                let estado = if filas.is_empty() { t!("Sin resultados") } else { "" };
                (filas, estado.to_string())
            }
            Err(e) => {
                eprintln!("[zumby] la búsqueda con el bot ha fallado: {e}");
                (Vec::new(), t!("El bot no ha contestado a la búsqueda.").into())
            }
        };
        drop(b);
        self.pintar_encontrado(filas, &estado);
    }

    fn pintar_encontrado(&self, filas: Vec<Encontrado>, estado: &str) {
        let v = &self.ventana;
        if filas.is_empty() {
            self.bot.busqueda.borrow_mut().resultados.clear();
        }
        v.set_buscando_bot(false);
        v.set_encontrado_elegido(0);
        v.set_encontrado(ModelRc::new(VecModel::from(filas)));
        v.set_estado_busqueda(estado.into());
    }

    /// Se ve la fila `n` de los resultados: su miniatura y, cerca del final, la página siguiente.
    fn ver_encontrado(&self, app: &App, n: i32) {
        self.pedir_miniatura(app, n);
        let mut b = self.bot.busqueda.borrow_mut();
        let cerca = n as usize + ANTES_DEL_FINAL >= b.resultados.len();
        if !cerca || b.pidiendo || b.siguiente.is_empty() || b.resultados.len() >= MAXIMO_RESULTADOS {
            return;
        }
        let Some((bot, texto)) = b.que.clone() else { return };
        b.pidiendo = true;
        app.nucleo.buscar_con_bot(&self.cuenta, &self.chat, &bot, &texto, &b.siguiente, b.turno);
    }

    fn pedir_miniatura(&self, app: &App, n: i32) {
        let b = self.bot.busqueda.borrow();
        let fichero =
            usize::try_from(n).ok().and_then(|n| b.resultados.get(n)).and_then(|(_, r)| r.thumbnail_id.clone());
        drop(b);
        if let Some(f) = fichero {
            app.nucleo.descargar(&self.cuenta, &f);
        }
    }

    /// Se ha bajado un fichero: si es la miniatura de algún resultado, se decodifica.
    pub fn miniatura_descargada(&self, app: &App, fichero: &str, ruta: &Result<PathBuf, String>) {
        let Ok(ruta) = ruta else { return };
        let b = self.bot.busqueda.borrow();
        let filas = self.ventana.get_encontrado();
        for (n, (_, r)) in b.resultados.iter().enumerate() {
            // Si varios comparten imagen, a los que ya la tienen no se les prepara otra vez.
            let falta = filas.row_data(n).is_some_and(|f| !f.con_miniatura);
            if !falta || r.thumbnail_id.as_deref() != Some(fichero) {
                continue;
            }
            let _ = app.imagenes.send(Peticion {
                cuenta: self.cuenta.clone(),
                chat: self.chat.clone(),
                id: format!("{MINIATURA}{}:{n}", b.turno),
                ruta: ruta.clone(),
                lado: 72,
            });
        }
    }

    /// La miniatura del resultado `<turno>:<n>` ya está decodificada.
    pub fn miniatura_encontrada(&self, cual: &str, imagen: Option<Decodificada>) {
        let Some((turno, n)) = cual.split_once(':') else { return };
        if turno.parse() != Ok(self.bot.busqueda.borrow().turno) {
            return;
        }
        let (Ok(n), Some(Decodificada::Fija(b))) = (n.parse::<usize>(), imagen) else { return };
        let filas = self.ventana.get_encontrado();
        if let Some(mut fila) = filas.row_data(n) {
            fila.miniatura = Image::from_rgba8(b);
            fila.con_miniatura = true;
            filas.set_row_data(n, fila);
        }
    }

    /// Envía el resultado `n`, y el cuadro se vacía.
    fn enviar_encontrado(&self, app: &App, n: i32) {
        let b = self.bot.busqueda.borrow();
        let Some((consulta, r)) = usize::try_from(n).ok().and_then(|n| b.resultados.get(n)) else { return };
        let params = SendInlineResultParams {
            chat_id: self.chat.clone(),
            query_id: consulta.clone(),
            result_id: r.id.clone(),
            reply_to: self.tomar_respuesta(),
        };
        drop(b);
        app.nucleo.enviar_encontrado(&self.cuenta, params);
        self.ventana.set_borrador(SharedString::new());
        self.ventana.set_seguir(true);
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
        if self.bot.teclado.borrow().as_ref().is_some_and(|t| t.web_apps.iter().any(|x| x == texto)) {
            return self.pedir_miniapp(app, WebAppSource::Key { text: texto.into() });
        }
        let respuesta = self.bot.teclado.borrow().as_ref().and_then(|t| t.message_id.clone());
        self.enviar_al_bot(app, texto, respuesta.filter(|_| self.ventana.get_grupo()));
    }

    /// Un enlace de un mensaje: una web o un comando.
    pub fn abrir_enlace(&self, app: &App, url: &str) {
        match url.strip_prefix(ENLACE_COMANDO) {
            Some(orden) => self.enviar_al_bot(app, orden, None),
            None => self.abrir_web(app, url),
        }
    }

    /// Un enlace: si parece de una mini app, se mira si lo es; lo demás, como siempre.
    pub fn abrir_web(&self, app: &App, url: &str) {
        if !self.cuenta.starts_with("wa") && crate::enlaces::de_miniapp(url) {
            self.pedir_miniapp(app, WebAppSource::Link { url: url.into() });
        } else {
            crate::abrir_web(&self.cuenta, url);
        }
    }

    pub fn pulsar_boton(&self, app: &App, id: &str, fila: i32, columna: i32) {
        let Ok(Some(g)) = app.nucleo.mensaje(&self.cuenta, &self.chat, id) else { return };
        let (Ok(f), Ok(c)) = (u32::try_from(fila), u32::try_from(columna)) else { return };
        let Some(boton) = g.mensaje.buttons.get(f as usize).and_then(|x| x.get(c as usize)) else { return };
        match &boton.action {
            ButtonAction::Callback | ButtonAction::Inline | ButtonAction::InlineOther => {
                self.bot.en_otro_chat.set(boton.action == ButtonAction::InlineOther);
                let texto = t!("Has pulsado «{}»…", crate::texto::una_linea(&boton.text));
                self.envio.avisar(self, texto, false);
                // Lo que conteste se tiene que ver, aunque se haya subido para leer el menú.
                self.ventana.set_seguir(true);
                app.nucleo.pulsar_boton(&self.cuenta, &self.chat, id, f, c, &boton.text);
            }
            ButtonAction::Url { url } => self.preguntar_web(app, url),
            ButtonAction::Copy { value } => {
                self.ventana.invoke_copiar_texto(value.into());
                self.avisar_un_rato(t!("Copiado.").into());
            }
            // Las mini apps guardadas por versiones anteriores están como «no soportado»: se pregunta.
            ButtonAction::WebApp | ButtonAction::Unsupported => {
                let (message_id, text) = (id.to_string(), boton.text.clone());
                self.pedir_miniapp(app, WebAppSource::Button { message_id, row: f, column: c, text });
            }
        }
    }

    /// Lo que contesta el bot a un botón.
    pub fn respuesta_boton(&self, app: &App, respuesta: Result<PressButtonResult, String>) {
        match respuesta {
            Err(e) => self.envio.avisar(self, t!("El botón no ha funcionado: {e}"), true),
            Ok(PressButtonResult { compose: Some(texto), .. }) if self.bot.en_otro_chat.get() => {
                self.avisar_un_rato(String::new());
                self.elegir_donde_escribir(app, texto);
            }
            Ok(PressButtonResult { compose: Some(texto), .. }) => {
                self.avisar_un_rato(String::new());
                if let Some((bot, _)) = busqueda_en(&texto) {
                    self.bot.busqueda.borrow_mut().conocidos.insert(bot);
                }
                self.escribir_en_el_cuadro(&texto);
            }
            Ok(PressButtonResult { url: Some(url), .. }) => {
                self.avisar_un_rato(String::new());
                self.preguntar_web(app, &url);
            }
            Ok(PressButtonResult { text: Some(texto), alert: true, .. }) => {
                self.avisar_un_rato(String::new());
                self.bot.pregunta.replace(None);
                self.dialogo(&self.ventana.get_titulo(), &texto, "", false);
            }
            Ok(r) => self.avisar_un_rato(r.text.map(|t| crate::texto::una_linea(&t)).unwrap_or_default()),
        }
    }

    /// La dirección de un botón no se ve: se enseña antes de abrirla.
    fn preguntar_web(&self, app: &App, url: &str) {
        if crate::enlaces::de_miniapp(url) {
            return self.abrir_web(app, url);
        }
        self.bot.pregunta.replace(Some(Pregunta::Web(url.to_string())));
        self.dialogo(t!("¿Abrir esta web en el navegador?"), url, t!("Abrir"), true);
    }

    /// La primera vez con cada bot.
    pub fn preguntar_miniapp(&self, origen: WebAppSource, bot: String, nombre: &str) {
        self.bot.pregunta.replace(Some(Pregunta::MiniApp { origen, bot }));
        let nombre = crate::texto::una_linea(nombre);
        let texto = t!(
            "Es una web de «{nombre}», no de Zumby ni de Telegram. Sabrá tu nombre, tu usuario y tu foto de Telegram, y verá tu dirección IP.\n\nSi aceptas, no se vuelve a preguntar con este bot."
        );
        self.dialogo(&t!("¿Abrir la mini app de {nombre}?"), &texto, t!("Abrir"), false);
    }

    /// `accion`: el botón que la hace; vacío, solo «Aceptar». `direccion`: se parte por cualquier letra.
    fn dialogo(&self, titulo: &str, texto: &str, accion: &str, direccion: bool) {
        let v = &self.ventana;
        v.set_dialogo_bot_titulo(titulo.into());
        v.set_dialogo_bot_texto(texto.into());
        v.set_dialogo_bot_accion(accion.into());
        v.set_dialogo_bot_web(direccion);
        v.set_dialogo_bot(true);
    }

    pub fn cerrar_dialogo_bot(&self, app: &App, abrir: bool) {
        self.ventana.set_dialogo_bot(false);
        match self.bot.pregunta.take().filter(|_| abrir) {
            Some(Pregunta::Web(url)) => crate::abrir_web(&self.cuenta, &url),
            Some(Pregunta::MiniApp { origen, bot }) => {
                app.confiar_en_miniapp(&self.cuenta, &bot);
                self.pedir_miniapp(app, origen);
            }
            None => {}
        }
    }

    /// Una línea debajo de los mensajes que se va sola.
    pub fn avisar_un_rato(&self, texto: String) {
        self.envio.avisar_un_rato(self, texto, Duration::from_secs(6));
    }

    /// Los callbacks de la ventana que son de los bots. `con` da la conversación y la app.
    pub fn conectar_bot(&self, con: impl Fn(&dyn Fn(&Conversacion, &Rc<App>)) + Clone + 'static) {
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
            move || {
                con(&|c, app| {
                    c.filtrar_comandos();
                    c.mirar_busqueda(app);
                })
            }
        });
        v.on_ver_encontrado({
            let con = con.clone();
            move |n| con(&|c, app| c.ver_encontrado(app, n))
        });
        v.on_enviar_encontrado({
            let con = con.clone();
            move |n| con(&|c, app| c.enviar_encontrado(app, n))
        });
        v.on_menu_bot({
            let con = con.clone();
            move || con(&|c, _| c.menu())
        });
        v.on_abrir_app({
            let con = con.clone();
            move || con(&|c, app| c.pedir_miniapp(app, WebAppSource::Menu))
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
        v.on_cerrar_dialogo_bot(move |abrir| con(&|c, app| c.cerrar_dialogo_bot(app, abrir)));
    }

    /// Al montar otra conversación en la misma ventana (modo lite): sin nada del bot anterior.
    pub fn limpiar_bot(v: &crate::VentanaConversacion) {
        v.set_con_comandos(false);
        v.set_boton_app(SharedString::new());
        v.set_comandos(ModelRc::default());
        v.set_teclado(ModelRc::default());
        v.set_sugerencia_bot(SharedString::new());
        v.set_dialogo_bot(false);
        v.set_encontrado(ModelRc::default());
        v.set_estado_busqueda(SharedString::new());
        v.set_buscando_bot(false);
        v.set_seguir(false);
        v.set_nuevos_abajo(0);
    }
}

fn fila_encontrado(r: &InlineResult) -> Encontrado {
    // Lo que pone el módulo si el resultado no tiene título.
    const TIPOS: [&str; 10] = [
        marca!("Artículo"),
        marca!("Audio"),
        marca!("Vídeo"),
        marca!("Foto"),
        marca!("Documento"),
        marca!("Nota de voz"),
        marca!("Contacto"),
        marca!("Lugar"),
        marca!("Ubicación"),
        marca!("Juego"),
    ];
    let titulo = TIPOS.iter().find(|t| **t == r.title).map_or(r.title.as_str(), |t| zumby_i18n::t(t));
    Encontrado {
        titulo: crate::texto::una_linea(titulo).into(),
        descripcion: crate::texto::una_linea(&r.description).into(),
        miniatura: Image::default(),
        con_miniatura: false,
    }
}

fn comando(c: &BotCommand) -> Comando {
    Comando { orden: format!("/{}", c.command).into(), descripcion: crate::texto::una_linea(&c.description).into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comandos_de_los_bots_de_un_grupo() {
        let c = |n: &str| BotCommand { command: n.into(), description: "d".into() };
        let bots = [
            BotInfo { username: Some("uno_bot".into()), commands: vec![c("estado"), c("ayuda")], web_app: None },
            BotInfo { username: None, commands: vec![c("ayuda")], web_app: None },
        ];
        let todos = comandos_de_grupo(&bots);
        let nombres: Vec<&str> = todos.iter().map(|c| c.command.as_str()).collect();
        assert_eq!(nombres, ["estado@uno_bot", "ayuda@uno_bot", "ayuda"]);
        assert_eq!(que_encajan(&todos, "/ay").len(), 2);
    }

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
    fn buscar_con_un_bot() {
        let b = |bot: &str, texto: &str| Some((bot.to_string(), texto.to_string()));
        assert_eq!(busqueda_en("@DeezBot la gata"), b("deezbot", "la gata"));
        assert_eq!(busqueda_en("@deezbot "), b("deezbot", ""));
        assert_eq!(busqueda_en("@deezbot"), None);
        assert_eq!(busqueda_en("hola @deezbot x"), None);
        assert_eq!(busqueda_en("@a.b hola"), None);
    }

    #[test]
    fn subtitulo_del_bot() {
        let b = BotInfo { username: Some("x_bot".into()), commands: vec![], web_app: None };
        assert_eq!(subtitulo(&b, Some("Hace\ncosas")), "@x_bot · Hace cosas");
        assert_eq!(subtitulo(&b, None), "@x_bot");
        assert_eq!(subtitulo(&BotInfo::default(), None), "Bot");
    }
}
