//! Módulo de pruebas: habla el protocolo de Zumby con datos falsos.
//!
//! Sirve para desarrollar la interfaz y el supervisor sin arriesgar cuentas reales (CLAUDE.md §3).
//! Termina cuando se cierra su stdin (es decir, cuando el core se cierra o lo suelta).
//!
//! Se comporta como un servicio:
//! - Historial por páginas (`get_history`), con texto con formato, enlaces y zumbidos.
//! - Al enviar (`send_text`) responde con el mensaje enviado; a los pocos segundos el contacto
//!   "escribe" y contesta. A un zumbido contesta con otro zumbido.
//!
//! Opciones:
//!   --mensajes-cada S     cada S segundos, un contacto manda un mensaje
//!   --caer-tras MS        termina con error a los MS milisegundos (simula una caída)
//!   --version-protocolo N responde al saludo con otra versión del protocolo
//!   --sin-vincular        (o ZUMBY_FAKE_SIN_VINCULAR=1) la cuenta empieza sin vincular, hasta
//!                         vincularla una vez (queda marcada en su carpeta de datos). El QR no se
//!                         puede escanear; con el número: código 12345 y, si el número acaba en 0,
//!                         contraseña «zumby».
//!   ZUMBY_FAKE_HISTORIAL_MOVIL=1  tras saludar, simula cómo llega el historial del móvil (con
//!                         «fallo», acaba mal).
//!   --historial-extra N   (o ZUMBY_FAKE_HISTORIAL_EXTRA) el chat con Ana tiene N mensajes más,
//!                         después de los suyos: como si hubieran llegado con la app cerrada
//!                         (para probar los huecos del historial).

mod bot;
mod comentarios;
mod datos;
mod fotos;
mod historias;

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use zumby_protocol::{
    self as proto, Capabilities, ChatMessage, CheckCodeParams, CheckPasswordParams, CodeNeededEvent,
    DownloadFileParams, DownloadFileResult, FormattedText, GetHistoryParams, HelloParams, HelloResult, LoginParams,
    Message, MessageContent, MessageStatus, Notification, PROTOCOL_VERSION, PresenceEvent, PresenceStatus,
    ReceiptEvent, Response, RpcError, SendTextParams, TypingEvent, events, methods,
};
use zumby_protocol::{ChatKind, DeleteParams, EditParams, MessageActions, MessageDeletedEvent, MessageRef};
use zumby_protocol::{
    ChatRemovedEvent, CheckChatsParams, ForwardParams, HideStoriesParams, JoinChatParams, JoinInviteParams,
    LeaveChatParams, MessageViews, MessageViewsEvent, PostStoryParams, SearchMessagesParams, SearchPostsParams,
    SearchPublicParams, SetMutedParams, StoryViewersParams, ViewMessagesParams,
};
use zumby_protocol::{EntityKind, MessageEditedEvent, MessageReactionsEvent, ReactParams, Reaction, TextEntity};
use zumby_protocol::{ReactStoryParams, ReplyStoryParams, SetStoryOpenParams, StoryRef};

/// La salida es compartida: responden el bucle principal y los hilos que simulan al contacto.
#[derive(Clone)]
struct Salida(Arc<Mutex<io::Stdout>>);

impl Salida {
    fn escribir(&self, mensaje: &Message) {
        let linea = proto::encode(mensaje).expect("los mensajes propios siempre se serializan");
        let mut stdout = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // Si el core ha cerrado la tubería no hay nada más que hacer.
        if stdout.write_all(linea.as_bytes()).and_then(|()| stdout.flush()).is_err() {
            std::process::exit(0);
        }
    }

    fn evento(&self, metodo: &str, params: Value) {
        self.escribir(&Message::Notification(Notification::new(metodo, params)));
    }
}

/// Ids de los mensajes nuevos (los del historial van del 1 al N de cada chat).
/// Ids de los mensajes nuevos. Empiezan en la hora de arranque (en milisegundos) para no repetir
/// los de otra sesión: un id ya guardado no cuenta como mensaje nuevo (sin aviso ni no leído).
static SIGUIENTE_ID: AtomicU64 = AtomicU64::new(0);

/// Mensajes nuevos (enviados o recibidos en esta sesión) y los editados, por (chat, id): los del
/// historial se generan, pero estos hay que recordarlos para editarlos.
static NUEVOS: Mutex<Option<HashMap<(String, String), ChatMessage>>> = Mutex::new(None);

fn recordar(m: &ChatMessage) {
    let mut nuevos = NUEVOS.lock().unwrap_or_else(|e| e.into_inner());
    nuevos.get_or_insert_default().insert((m.chat_id.clone(), m.id.clone()), m.clone());
}

fn buscar_mensaje(chat: &str, id: &str) -> Result<ChatMessage, RpcError> {
    let nuevos = NUEVOS.lock().unwrap_or_else(|e| e.into_inner());
    nuevos
        .as_ref()
        .and_then(|n| n.get(&(chat.to_string(), id.to_string())).cloned())
        .or_else(|| datos::del_historial(chat, id))
        .ok_or_else(|| RpcError::new(1000, format!("no existe el mensaje {id}")))
}

/// Carpeta de datos de la cuenta (llega en el saludo).
static CARPETA: OnceLock<PathBuf> = OnceLock::new();

/// Marca el primer enlace del texto como enlace (Telegram también lo hace) y, si ya no es el de la
/// vista previa que tenía (se ha editado), la quita.
fn enlazar(m: &mut ChatMessage) {
    let MessageContent::Text { text, preview } = &mut m.content else { return };
    let enlace = zumby_previas::primer_enlace(&text.text);
    if preview.as_ref().map(|p| &p.url) != enlace.as_ref().map(|(_, url)| url) {
        *preview = None;
    }
    let Some((rango, url)) = enlace else { return };
    if text.entities.iter().any(|e| matches!(e.kind, EntityKind::TextUrl { .. })) {
        return;
    }
    let utf16 = |t: &str| t.encode_utf16().count() as u32;
    text.entities.push(TextEntity {
        offset: utf16(&text.text[..rango.start]),
        length: utf16(&text.text[rango]),
        kind: EntityKind::TextUrl { url },
    });
}

/// La vista previa de verdad del primer enlace de un mensaje propio: se lee la web (como hará
/// WhatsApp, donde la prepara quien envía) y, como en Telegram, llega un poco después.
fn previa_despues(salida: &Salida, m: &ChatMessage) {
    let MessageContent::Text { text, preview: None } = &m.content else { return };
    let (Some((_, url)), Some(carpeta)) = (zumby_previas::primer_enlace(&text.text), CARPETA.get()) else { return };
    let opciones = zumby_previas::Opciones {
        carpeta: carpeta.join("previas"),
        // Solo en los tests, que usan un servidor local.
        red_local: std::env::args().any(|a| a == "--previas-locales"),
    };
    let (salida, text, mut m) = (salida.clone(), text.clone(), m.clone());
    std::thread::spawn(move || {
        let previa = match zumby_previas::generar(&url, &opciones) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("[mod-fake] enlace sin vista previa: {e}");
                return;
            }
        };
        // El núcleo tiene que haber guardado antes el mensaje enviado.
        std::thread::sleep(Duration::from_millis(200));
        m.content = MessageContent::Text { text, preview: Some(Box::new(previa)) };
        recordar(&m);
        let evento = MessageEditedEvent {
            chat_id: m.chat_id,
            message_id: m.id,
            content: Some(m.content),
            edit_date: None,
            buttons: None,
        };
        salida.evento(events::MESSAGE_EDITED, json!(evento));
    });
}

/// En qué punto de la vinculación está la cuenta.
#[derive(Debug, Clone, PartialEq)]
enum Fase {
    Vinculada,
    SinVincular,
    Codigo(String),
    Contrasena,
}

struct Login {
    fase: Fase,
    /// La cuenta empieza sin vincular (`--sin-vincular`).
    pedir: bool,
    /// Fichero que marca la cuenta como ya vinculada.
    marca: Option<PathBuf>,
    qr: u32,
}

static LOGIN: Mutex<Login> = Mutex::new(Login { fase: Fase::Vinculada, pedir: false, marca: None, qr: 0 });

fn login() -> MutexGuard<'static, Login> {
    LOGIN.lock().unwrap_or_else(|e| e.into_inner())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let opcion = |nombre: &str| -> Option<u64> {
        let i = args.iter().position(|a| a == nombre)?;
        args.get(i + 1)?.parse().ok()
    };
    if let Some(ms) = opcion("--caer-tras") {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(ms));
            eprintln!("[mod-fake] caída simulada");
            std::process::exit(1);
        });
    }
    let extra =
        opcion("--chats-extra").or_else(|| std::env::var("ZUMBY_FAKE_CHATS_EXTRA").ok().and_then(|n| n.parse().ok()));
    if let Some(n) = extra {
        datos::crear_chats_extra(n as u32);
    }
    let historial_extra = opcion("--historial-extra")
        .or_else(|| std::env::var("ZUMBY_FAKE_HISTORIAL_EXTRA").ok().and_then(|n| n.parse().ok()));
    if let Some(n) = historial_extra {
        let _ = datos::HISTORIAL_EXTRA.set(n as u32);
    }
    // Multimedia de prueba: `--medios CARPETA` o la variable ZUMBY_FAKE_MEDIOS (la app la pasa
    // tal cual a sus módulos).
    let medios = args.iter().position(|a| a == "--medios").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    if let Some(carpeta) = medios.or_else(|| std::env::var_os("ZUMBY_FAKE_MEDIOS").map(PathBuf::from)) {
        let _ = datos::MEDIOS.set(carpeta);
    }
    let inicio = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    SIGUIENTE_ID.store(inicio, Ordering::Relaxed);
    login().pedir = args.iter().any(|a| a == "--sin-vincular")
        || std::env::var("ZUMBY_FAKE_SIN_VINCULAR").is_ok_and(|v| !v.is_empty() && v != "0");
    let version = opcion("--version-protocolo").map_or(PROTOCOL_VERSION, |v| v as u32);
    let salida = Salida(Arc::new(Mutex::new(io::stdout())));
    if let Some(segundos) = opcion("--mensajes-cada").filter(|s| *s > 0) {
        let s = salida.clone();
        std::thread::spawn(move || mensajes_espontaneos(&s, Duration::from_secs(segundos)));
    }

    if let Ok(como) = std::env::var("ZUMBY_FAKE_HISTORIAL_MOVIL") {
        let s = salida.clone();
        std::thread::spawn(move || historial_del_movil(&s, como == "fallo"));
    }

    for linea in io::stdin().lock().lines() {
        let Ok(linea) = linea else { break };
        let peticion = match proto::decode(&linea) {
            Ok(Message::Request(peticion)) => peticion,
            Ok(_) => continue,
            Err(e) => {
                eprintln!("[mod-fake] línea no válida: {e}");
                continue;
            }
        };

        // Los eventos de la vinculación van después de la respuesta.
        let mut despues = Vec::new();
        let respuesta = match atender(&peticion.method, peticion.params, version, &salida, &mut despues) {
            Ok(resultado) => Response::ok(peticion.id, resultado),
            Err(error) => Response::err(peticion.id, error),
        };
        salida.escribir(&Message::Response(respuesta));
        for (metodo, params) in despues {
            salida.evento(metodo, params);
        }
    }
}

fn historial_del_movil(salida: &Salida, falla: bool) {
    use proto::HistorySyncEvent as H;
    let di = |h: H| {
        salida.evento(events::HISTORY_SYNC, json!(h));
        std::thread::sleep(Duration::from_millis(700));
    };
    std::thread::sleep(Duration::from_secs(2));
    di(H::Waiting);
    (0..=100).step_by(20).for_each(|n| di(H::Downloading { percent: Some(n) }));
    (0..6).for_each(|n| di(H::Importing { messages: n * 400 }));
    di(if falla { H::Failed { reason: "la descarga se ha cortado".into() } } else { H::Done { messages: 2318 } });
}

fn perfil(about: Option<String>) -> (&'static str, Value) {
    (events::OWN_PROFILE, json!(zumby_protocol::OwnProfile { about, photo: fotos::de("yo") }))
}

fn vinculada() -> (&'static str, Value) {
    let mut l = login();
    l.fase = Fase::Vinculada;
    if let Some(marca) = &l.marca {
        let _ = std::fs::write(marca, b"");
    }
    (events::LOGGED_IN, json!({ "display_name": datos::NOMBRE_PROPIO }))
}

/// Errores con el texto de Telegram, para que la app los traduzca igual.
fn error_login(codigo: &str) -> RpcError {
    RpcError::new(1400, format!("Telegram: {codigo} (400)"))
}

/// `hello`, `login`, `check_code` y `check_password`.
fn atender_login(metodo: &str, params: Value, despues: &mut Vec<(&'static str, Value)>) -> Result<(), RpcError> {
    match metodo {
        methods::HELLO => {
            let hola: HelloParams = parametros(params.clone())?;
            let marca = PathBuf::from(&hola.data_dir).join("vinculada");
            let mut l = login();
            l.fase = if l.pedir && !marca.exists() { Fase::SinVincular } else { Fase::Vinculada };
            l.marca = Some(marca);
            let fase = l.fase.clone();
            drop(l);
            despues.push(if fase == Fase::Vinculada { vinculada() } else { (events::LOGGED_OUT, json!({})) });
            if fase == Fase::Vinculada {
                despues.push(perfil(None));
            }
        }
        methods::LOGIN => {
            let p: LoginParams = if params.is_null() { LoginParams::default() } else { parametros(params)? };
            if login().fase == Fase::Vinculada {
                despues.push(vinculada());
                despues.push(perfil(None));
            } else if p.method.as_deref() == Some("phone") {
                let numero: String =
                    p.phone_number.unwrap_or_default().chars().filter(|c| !c.is_whitespace()).collect();
                let cifras = numero.chars().skip(1).filter(char::is_ascii_digit).count();
                if !numero.starts_with('+') || cifras < 8 {
                    return Err(error_login("PHONE_NUMBER_INVALID"));
                }
                login().fase = Fase::Codigo(numero.clone());
                let evento =
                    CodeNeededEvent { phone_number: numero, delivery: "app".into(), length: Some(5), retry: false };
                despues.push((events::CODE_NEEDED, json!(evento)));
            } else {
                let mut l = login();
                l.fase = Fase::SinVincular;
                l.qr += 1;
                despues.push((events::QR_CODE, json!({ "data": format!("zumby-fake://login?token=prueba-{}", l.qr) })));
            }
        }
        methods::CHECK_CODE => {
            let p: CheckCodeParams = parametros(params)?;
            let Fase::Codigo(numero) = login().fase.clone() else { return Err(error_login("PHONE_CODE_EXPIRED")) };
            if p.code.trim() != "12345" {
                return Err(error_login("PHONE_CODE_INVALID"));
            }
            if numero.ends_with('0') {
                login().fase = Fase::Contrasena;
                despues.push((events::PASSWORD_NEEDED, json!({ "hint": "la de siempre", "retry": false })));
            } else {
                despues.push(vinculada());
                despues.push(perfil(None));
            }
        }
        methods::CHECK_PASSWORD => {
            let p: CheckPasswordParams = parametros(params)?;
            if login().fase != Fase::Contrasena {
                return Err(error_login("AUTH_UNEXPECTED"));
            }
            if p.password != "zumby" {
                despues.push((events::PASSWORD_NEEDED, json!({ "hint": "la de siempre", "retry": true })));
                return Err(error_login("PASSWORD_HASH_INVALID"));
            }
            despues.push(vinculada());
            despues.push(perfil(None));
        }
        _ => {}
    }
    Ok(())
}

fn parametros<T: serde::de::DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    serde_json::from_value(params).map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e.to_string()))
}

fn atender(
    metodo: &str,
    params: Value,
    version: u32,
    salida: &Salida,
    despues: &mut Vec<(&'static str, Value)>,
) -> Result<Value, RpcError> {
    match metodo {
        methods::LOGIN | methods::CHECK_CODE | methods::CHECK_PASSWORD => {
            atender_login(metodo, params, despues)?;
            Ok(Value::Null)
        }
        methods::HELLO => {
            let hola: HelloParams = parametros(params.clone())?;
            let _ = CARPETA.set(PathBuf::from(&hola.data_dir));
            atender_login(metodo, params, despues)?;
            eprintln!("[mod-fake] hola, cuenta {} (protocolo v{})", hola.account_id, hola.protocol_version);
            Ok(json!(HelloResult {
                protocol_version: version,
                module: "fake".into(),
                module_version: env!("CARGO_PKG_VERSION").into(),
                capabilities: capacidades(),
            }))
        }
        methods::GET_CAPABILITIES => Ok(json!(capacidades())),
        // Como Telegram: los propios se editan y se borran para todos; los de los demás, solo
        // para ti salvo en los chats individuales; en los canales, nada.
        methods::GET_MESSAGE_ACTIONS => {
            let p: MessageRef = parametros(params)?;
            let m = buscar_mensaje(&p.chat_id, &p.message_id)?;
            let tipo = datos::tipo(&p.chat_id);
            let canal = tipo == Some(ChatKind::Channel);
            Ok(json!(MessageActions {
                can_edit: m.outgoing
                    && !matches!(m.content, MessageContent::Sticker { .. } | MessageContent::Voice { .. }),
                can_delete_for_me: !canal,
                // La sala no lo deja.
                can_forward: p.chat_id != "8",
                can_delete_for_all: !canal && (m.outgoing || tipo == Some(ChatKind::Direct)),
                reactions: ["👍", "❤️", "😂", "😮", "😢", "🙏", "🔥", "🎉"].map(String::from).to_vec(),
            }))
        }
        // Como Telegram sin Premium: una reacción por persona (poner otra quita la anterior).
        methods::REACT => {
            let p: ReactParams = parametros(params)?;
            let mut m = buscar_mensaje(&p.chat_id, &p.message_id)?;
            for r in m.reactions.iter_mut().filter(|r| r.chosen) {
                r.chosen = false;
                r.count = r.count.saturating_sub(1);
            }
            if p.add {
                match m.reactions.iter_mut().find(|r| r.emoji == p.emoji) {
                    Some(r) => {
                        r.chosen = true;
                        r.count += 1;
                    }
                    None => m.reactions.push(Reaction { emoji: p.emoji, count: 1, chosen: true }),
                }
            }
            m.reactions.retain(|r| r.count > 0);
            recordar(&m);
            let evento = MessageReactionsEvent { chat_id: m.chat_id, message_id: m.id, reactions: m.reactions };
            despues.push((events::MESSAGE_REACTIONS, json!(evento)));
            Ok(json!({}))
        }
        methods::SEND_POLL => {
            let p: zumby_protocol::SendPollParams = parametros(params)?;
            // Para probar un fallo.
            if p.question == "error" {
                return Err(RpcError::new(1000, "el servicio no la ha aceptado"));
            }
            let opcion = |text: String| zumby_protocol::PollOption { text, votes: Some(0), ..Default::default() };
            let encuesta = zumby_protocol::Poll {
                question: p.question,
                options: p.options.into_iter().map(opcion).collect(),
                multiple: p.multiple,
                can_vote: true,
                ..Default::default()
            };
            let mut m = mensaje_nuevo(&p.chat_id, None, MessageContent::Poll(encuesta));
            m.reply_to = p.reply_to;
            recordar(&m);
            Ok(json!(m))
        }
        methods::SEND_CONTACT => {
            let p: zumby_protocol::SendContactParams = parametros(params)?;
            let c = p.contact;
            let contenido = MessageContent::Contact {
                name: c.name,
                organization: c.organization,
                phones: c.phones,
                emails: c.emails,
            };
            let mut m = mensaje_nuevo(&p.chat_id, None, contenido);
            m.reply_to = p.reply_to;
            recordar(&m);
            Ok(json!(m))
        }
        methods::LIST_CONTACTS => Ok(json!(datos::agenda())),
        methods::CLOSE_POLL => {
            let p: MessageRef = parametros(params)?;
            let mut m = buscar_mensaje(&p.chat_id, &p.message_id)?;
            let MessageContent::Poll(e) = &mut m.content else {
                return Err(RpcError::new(1000, "no es una encuesta"));
            };
            (e.closed, e.can_vote) = (true, false);
            recordar(&m);
            let evento = MessageEditedEvent {
                chat_id: m.chat_id,
                message_id: m.id,
                content: Some(m.content),
                edit_date: None,
                buttons: None,
            };
            despues.push((events::MESSAGE_EDITED, json!(evento)));
            Ok(json!({}))
        }
        methods::VOTE => {
            let p: zumby_protocol::VoteParams = parametros(params)?;
            let mut m = buscar_mensaje(&p.chat_id, &p.message_id)?;
            let MessageContent::Poll(e) = &mut m.content else {
                return Err(RpcError::new(1000, "no es una encuesta"));
            };
            let votaba = e.options.iter().any(|o| o.chosen);
            for (i, o) in e.options.iter_mut().enumerate() {
                let esta = i == p.option as usize;
                let elegida = if esta { p.add } else { o.chosen && e.multiple };
                let votos = o.votes.unwrap_or(0) + u32::from(elegida);
                o.votes = Some(votos.saturating_sub(o.chosen.into()));
                o.chosen = elegida;
            }
            let vota = e.options.iter().any(|o| o.chosen);
            e.voters = (e.voters + u32::from(vota)).saturating_sub(votaba.into());
            recordar(&m);
            let evento = MessageEditedEvent {
                chat_id: m.chat_id,
                message_id: m.id,
                content: Some(m.content),
                edit_date: None,
                buttons: None,
            };
            despues.push((events::MESSAGE_EDITED, json!(evento)));
            Ok(json!({}))
        }
        methods::INLINE_QUERY => {
            let p: zumby_protocol::InlineQueryParams = parametros(params)?;
            std::thread::sleep(Duration::from_millis(200));
            Ok(json!(bot::buscar(&p)))
        }
        methods::SEND_INLINE_RESULT => {
            let p: zumby_protocol::SendInlineResultParams = parametros(params)?;
            if !bot::es_de(&p.query_id, &p.result_id) {
                return Err(RpcError::new(1000, "ese resultado no es de esa búsqueda"));
            }
            let texto = FormattedText::plain(format!("Versión {}", p.result_id));
            let mut enviado = mensaje_nuevo(&p.chat_id, None, MessageContent::plain_text(texto));
            enviado.reply_to = p.reply_to;
            Ok(json!(enviado))
        }
        methods::OPEN_WEB_APP => Ok(json!(bot::abrir_miniapp(&parametros(params)?))),
        methods::CLOSE_WEB_APP => Ok(Value::Null),
        methods::SEND_WEB_APP_DATA => {
            bot::datos(salida, &parametros(params)?);
            Ok(Value::Null)
        }
        methods::WEB_APP_REQUEST => Ok(json!(bot::nube(&parametros(params)?)?)),
        methods::PRESS_BUTTON => {
            let p: zumby_protocol::PressButtonParams = parametros(params)?;
            Ok(json!(bot::pulsar(salida, &p)?))
        }
        methods::EDIT => {
            let p: EditParams = parametros(params)?;
            let mut m = buscar_mensaje(&p.chat_id, &p.message_id)?;
            if !m.outgoing {
                return Err(RpcError::new(1000, "solo se editan los propios"));
            }
            match &mut m.content {
                MessageContent::Text { text, .. } => *text = p.text,
                MessageContent::Photo { caption, .. }
                | MessageContent::Video { caption, .. }
                | MessageContent::Document { caption, .. }
                | MessageContent::Audio { caption, .. } => *caption = p.text,
                _ => return Err(RpcError::new(1000, "este mensaje no se puede editar")),
            }
            m.edit_date = Some(ahora());
            enlazar(&mut m);
            recordar(&m);
            previa_despues(salida, &m);
            Ok(json!(m))
        }
        // Como Telegram, después llega `message_deleted` (también si es solo para ti).
        methods::DELETE => {
            let p: DeleteParams = parametros(params)?;
            let evento = MessageDeletedEvent { chat_id: p.chat_id, message_ids: p.message_ids, gone: false };
            despues.push((events::MESSAGE_DELETED, json!(evento)));
            Ok(json!({}))
        }
        methods::VIEW_MESSAGES => {
            let p: ViewMessagesParams = parametros(params)?;
            let vista = |id: &String| {
                datos::vistas(&p.chat_id, id).map(|v| MessageViews {
                    message_id: id.clone(),
                    views: v + 1,
                    comments: comentarios::cuantos(&p.chat_id, id),
                })
            };
            let vistas: Vec<MessageViews> = p.message_ids.iter().filter_map(vista).collect();
            // Y alguien más la ve justo después.
            if let Some(v) = vistas.last() {
                let e = MessageViewsEvent {
                    chat_id: p.chat_id.clone(),
                    message_id: v.message_id.clone(),
                    views: v.views + 5,
                    comments: v.comments,
                };
                despues.push((events::MESSAGE_VIEWS, json!(e)));
            }
            Ok(json!(vistas))
        }
        methods::FORWARD => {
            let p: ForwardParams = parametros(params)?;
            std::thread::sleep(Duration::from_millis(300));
            let mut enviados = Vec::new();
            for id in &p.message_ids {
                let original = buscar_mensaje(&p.chat_id, id)?;
                let mut m = mensaje_nuevo(&p.to_chat_id, None, original.content);
                m.forwarded = true;
                m.forwarded_from =
                    original.forwarded_from.or(original.sender_name).or(Some(datos::NOMBRE_PROPIO.into()));
                m.album = original.album.map(|a| format!("{a}-{}", p.to_chat_id));
                recordar(&m);
                enviados.push(m);
            }
            Ok(json!(enviados))
        }
        methods::CHECK_CHATS => {
            let p: CheckChatsParams = parametros(params)?;
            // El grupo del que «se ha salido desde el móvil» con la app cerrada.
            Ok(json!(p.chat_ids.into_iter().filter(|c| c == "de-antes").collect::<Vec<_>>()))
        }
        methods::OPEN_COMMENTS => {
            let p: MessageRef = parametros(params)?;
            let resumen = comentarios::resumen(&p.chat_id, &p.message_id);
            Ok(json!(resumen.ok_or_else(|| RpcError::new(1000, "esta publicación no admite comentarios"))?))
        }
        methods::SET_MUTED => {
            let p: SetMutedParams = parametros(params)?;
            eprintln!("[mod-fake] silenciar {}: {} {:?}", p.chat_id, p.muted, p.seconds);
            datos::SILENCIADOS.lock().unwrap().retain(|(c, _)| *c != p.chat_id);
            if p.muted {
                let dura = p.seconds.map(|s| Duration::from_secs(s.into()));
                let hasta = dura.map(|d| std::time::Instant::now() + d);
                datos::SILENCIADOS.lock().unwrap().push((p.chat_id.clone(), hasta));
                if let Some(dura) = dura {
                    let (salida, chat) = (salida.clone(), p.chat_id.clone());
                    std::thread::spawn(move || {
                        std::thread::sleep(dura);
                        let mut silenciados = datos::SILENCIADOS.lock().unwrap();
                        let antes = silenciados.len();
                        silenciados.retain(|s| *s != (chat.clone(), hasta));
                        let se_acaba = silenciados.len() < antes;
                        drop(silenciados);
                        if let Some(c) = datos::chats().into_iter().find(|c| c.id == chat && se_acaba) {
                            salida.evento(events::CHAT_UPDATED, json!(c));
                        }
                    });
                }
            }
            if let Some(c) = datos::chats().into_iter().find(|c| c.id == p.chat_id) {
                despues.push((events::CHAT_UPDATED, json!(c)));
            }
            Ok(Value::Null)
        }
        methods::LIST_STORIES => Ok(json!(historias::todas())),
        methods::GET_STORY => {
            let p: StoryRef = parametros(params)?;
            let una = historias::una(&p.chat_id, &p.story_id);
            Ok(json!(una.ok_or_else(|| RpcError::new(1000, "ese estado ya no está"))?))
        }
        methods::SET_STORY_OPEN => {
            let p: SetStoryOpenParams = parametros(params)?;
            if p.open {
                historias::ver(&p.chat_id, &p.story_id);
                despues.push((events::STORIES, json!(historias::de(&p.chat_id))));
            }
            Ok(Value::Null)
        }
        methods::REACT_STORY => {
            let p: ReactStoryParams = parametros(params)?;
            historias::reaccionar(&p.chat_id, &p.story_id, p.emoji.as_deref());
            Ok(Value::Null)
        }
        methods::REPLY_STORY => {
            let p: ReplyStoryParams = parametros(params)?;
            if !historias::una(&p.chat_id, &p.story_id).is_some_and(|h| h.can_reply) {
                return Err(RpcError::new(1000, "no se puede contestar a este estado"));
            }
            let enviado = mensaje_nuevo(&p.chat_id, None, MessageContent::plain_text(p.text.clone()));
            recordar(&enviado);
            contestar(salida.clone(), p.chat_id, enviado.id.clone(), p.text.text);
            Ok(json!(enviado))
        }
        methods::CAN_POST_STORY => Ok(json!(historias::permiso())),
        methods::POST_STORY => {
            let p: PostStoryParams = parametros(params)?;
            if !std::path::Path::new(&p.path).is_file() {
                return Err(RpcError::new(1000, "no existe el fichero"));
            }
            historias::publicar(p);
            despues.push((events::STORIES, json!(historias::de(historias::PROPIO))));
            Ok(Value::Null)
        }
        methods::DELETE_STORY => {
            let p: StoryRef = parametros(params)?;
            if !historias::eliminar(&p.chat_id, &p.story_id) {
                return Err(RpcError::new(1000, "ese estado no es tuyo"));
            }
            despues.push((events::STORIES, json!(historias::de(historias::PROPIO))));
            Ok(Value::Null)
        }
        methods::STORY_VIEWERS => {
            let p: StoryViewersParams = parametros(params)?;
            Ok(json!(historias::espectadores(&p.story_id, &p.offset)))
        }
        methods::HIDE_STORIES => {
            let p: HideStoriesParams = parametros(params)?;
            historias::ocultar(&p.chat_id, p.hidden);
            despues.push((events::STORIES, json!(historias::de(&p.chat_id))));
            Ok(Value::Null)
        }
        methods::SEARCH_POSTS => {
            let p: SearchPostsParams = parametros(params)?;
            Ok(json!(datos::buscar_publicaciones(&p.query, &p.offset)))
        }
        methods::SEARCH_MESSAGES => {
            let p: SearchMessagesParams = parametros(params)?;
            Ok(json!(datos::buscar_mensajes(&p.query, p.chat_id.as_deref(), &p.offset)))
        }
        methods::SEARCH_PUBLIC => {
            let p: SearchPublicParams = parametros(params)?;
            if p.query.starts_with("https://t.me/+") {
                let chat = datos::invitacion(&p.query);
                return Ok(json!([chat.ok_or_else(|| RpcError::new(1000, "el enlace ha caducado o no existe"))?]));
            }
            Ok(json!(datos::buscar_publicos(&p.query)))
        }
        methods::JOIN_INVITE => {
            let p: JoinInviteParams = parametros(params)?;
            if p.link == datos::INVITACION_CON_PERMISO {
                return Ok(Value::Null);
            }
            let chat = datos::entrar_con(&p.link);
            Ok(json!(chat.ok_or_else(|| RpcError::new(1000, "el enlace ha caducado o no existe"))?))
        }
        methods::JOIN_CHAT => {
            let p: JoinChatParams = parametros(params)?;
            if !matches!(datos::tipo(&p.chat_id), Some(ChatKind::Channel | ChatKind::Group)) {
                return Err(RpcError::new(1000, "no es un canal ni un grupo"));
            }
            let chat = datos::seguir(&p.chat_id).ok_or_else(|| RpcError::new(1000, "no existe"))?;
            Ok(json!(chat))
        }
        methods::LEAVE_CHAT => {
            let p: LeaveChatParams = parametros(params)?;
            if !matches!(datos::tipo(&p.chat_id), Some(ChatKind::Channel | ChatKind::Group)) {
                return Err(RpcError::new(1000, "solo se puede salir de un canal o de un grupo"));
            }
            datos::dejar(p.chat_id);
            Ok(Value::Null)
        }
        methods::SET_ONLINE => {
            let p: zumby_protocol::SetOnlineParams = parametros(params)?;
            eprintln!("[mod-fake] {}", if p.online { "en línea" } else { "sin conexión" });
            Ok(Value::Null)
        }
        methods::SET_ABOUT => {
            let p: zumby_protocol::SetAboutParams = parametros(params)?;
            if p.about.chars().count() > 70 {
                return Err(RpcError::new(1000, "Pruebas solo admite 70 letras"));
            }
            eprintln!("[mod-fake] mensaje personal: {}", p.about);
            despues.push(perfil(Some(p.about)));
            Ok(Value::Null)
        }
        methods::SET_TYPING => {
            let p: zumby_protocol::SetTypingParams = parametros(params)?;
            eprintln!("[mod-fake] en el chat {} {}", p.chat_id, if p.typing { "escribes" } else { "ya no escribes" });
            Ok(Value::Null)
        }
        methods::SET_CHAT_OPEN | methods::LOGOUT | methods::MARK_READ => Ok(Value::Null),
        methods::LIST_CHATS => {
            for p in datos::presencias() {
                despues.push((events::PRESENCE, json!(p)));
            }
            Ok(json!(datos::chats()))
        }
        methods::GET_HISTORY => {
            let p: GetHistoryParams = parametros(params)?;
            Ok(json!(datos::historial(&p.chat_id, p.before.as_deref(), p.around.as_deref(), p.limit)))
        }
        methods::SEND_TEXT => {
            let p: SendTextParams = parametros(params)?;
            // Al escribir por primera vez a un bot o a una persona, su chat pasa a la lista.
            if datos::es_nuevo(&p.chat_id) {
                despues.push((events::CHAT_UPDATED, json!(datos::seguir(&p.chat_id))));
            }
            // Para las pruebas: como si se saliera del chat desde el móvil.
            if p.text.text == "/salir-desde-el-movil" {
                despues.push((events::CHAT_REMOVED, json!(ChatRemovedEvent { chat_id: p.chat_id.clone() })));
            }
            let mut enviado = mensaje_nuevo(&p.chat_id, None, MessageContent::plain_text(p.text.clone()));
            enviado.reply_to = p.reply_to.clone();
            enlazar(&mut enviado);
            recordar(&enviado);
            previa_despues(salida, &enviado);
            if p.chat_id == bot::CHAT {
                bot::contestar(salida.clone(), p.text.text);
            } else {
                contestar(salida.clone(), p.chat_id, enviado.id.clone(), p.text.text);
            }
            Ok(json!(enviado))
        }
        methods::SEND_MEDIA => {
            let p: zumby_protocol::SendMediaParams = parametros(params)?;
            // Como si se subiera.
            std::thread::sleep(Duration::from_millis(500));
            let mut enviado = mensaje_nuevo(&p.chat_id, None, contenido_enviado(&p)?);
            enviado.reply_to = p.reply_to.clone();
            let texto = if p.caption.text.is_empty() { "(adjunto)".to_string() } else { p.caption.text.clone() };
            contestar(salida.clone(), p.chat_id, enviado.id.clone(), texto);
            Ok(json!(enviado))
        }
        methods::GET_CHAT_INFO => {
            let p: zumby_protocol::GetChatInfoParams = parametros(params)?;
            let mut info = datos::info(&p.chat_id);
            info.polls = datos::encuestas(&p.chat_id);
            Ok(json!(info))
        }
        methods::DOWNLOAD_FILE => {
            let p: DownloadFileParams = parametros(params)?;
            // Lo que se ha publicado en esta sesión.
            if let Some(path) = historias::publicado(&p.file_id) {
                return Ok(json!(DownloadFileResult { path }));
            }
            if let Some(foto) = CARPETA.get().and_then(|c| fotos::descargar(&p.file_id, c)) {
                let path = foto.map_err(|e| RpcError::new(1000, e.to_string()))?;
                return Ok(json!(DownloadFileResult { path }));
            }
            let carpeta = datos::MEDIOS.get().ok_or_else(|| RpcError::new(1000, "sin multimedia de prueba"))?;
            // Solo nombres de fichero, nada de rutas.
            if p.file_id.contains(['/', '\\']) || p.file_id.starts_with('.') {
                return Err(RpcError::new(RpcError::INVALID_PARAMS, "id no válido"));
            }
            let ruta = carpeta.join(&p.file_id);
            if !ruta.exists() {
                return Err(RpcError::new(1000, format!("no existe {}", ruta.display())));
            }
            // Como si bajara de la red.
            std::thread::sleep(Duration::from_millis(300));
            Ok(json!(DownloadFileResult { path: ruta.display().to_string() }))
        }
        otro => Err(RpcError::method_not_found(otro)),
    }
}

fn capacidades() -> Capabilities {
    Capabilities {
        statuses: true,
        qr_login: true,
        phone_login: true,
        reactions: true,
        edit: true,
        delete: true,
        presence: true,
        own_presence: true,
        own_about: true,
        typing: true,
        receipts: true,
        bots: true,
        message_search: true,
        ..Capabilities::default()
    }
}

fn ahora() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Un mensaje con la fecha de ahora. Sin `autor` es propio.
/// El contenido de un mensaje enviado con `send_media`: el fichero ya está en disco.
fn contenido_enviado(p: &zumby_protocol::SendMediaParams) -> Result<MessageContent, RpcError> {
    use zumby_protocol::{MediaFile, MediaKind};
    let ruta = std::path::Path::new(&p.path);
    let tam =
        std::fs::metadata(ruta).map_err(|e| RpcError::new(1000, format!("no se puede leer {}: {e}", p.path)))?.len();
    let file = MediaFile {
        id: ruta.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        path: Some(p.path.clone()),
        mime: p.mime.clone(),
        size: Some(tam),
        width: p.width,
        height: p.height,
        file_name: p.file_name.clone(),
        waveform: p.waveform.clone(),
        ..MediaFile::default()
    };
    let caption = p.caption.clone();
    Ok(match p.kind {
        MediaKind::Photo => MessageContent::Photo { file, caption },
        MediaKind::Video => {
            MessageContent::Video { file, caption, duration: p.duration, round: false, animation: false }
        }
        MediaKind::Voice => MessageContent::Voice { file, duration: p.duration },
        MediaKind::Audio => MessageContent::Audio { file, duration: p.duration, title: p.file_name.clone(), caption },
        MediaKind::Document => MessageContent::Document { file, caption },
        MediaKind::Animation => {
            MessageContent::Video { file, caption, duration: p.duration, round: false, animation: true }
        }
    })
}

fn mensaje_nuevo(chat: &str, autor: Option<(&str, &str)>, content: MessageContent) -> ChatMessage {
    let m = ChatMessage {
        id: SIGUIENTE_ID.fetch_add(1, Ordering::Relaxed).to_string(),
        chat_id: chat.into(),
        sender_id: autor.map_or("yo", |(id, _)| id).into(),
        sender_name: autor.map(|(_, nombre)| nombre.into()),
        outgoing: autor.is_none(),
        date: ahora(),
        edit_date: None,
        reply_to: None,
        forwarded: false,
        forwarded_from: None,
        status: autor.is_none().then_some(MessageStatus::Sent),
        reactions: Vec::new(),
        views: None,
        comments: None,
        album: None,
        buttons: Vec::new(),
        content,
    };
    recordar(&m);
    m
}

/// El contacto escribe y contesta. A un zumbido contesta con otro (para probar el temblor).
/// En un grupo escriben dos a la vez y contestan uno tras otro.
fn contestar(salida: Salida, chat: String, enviado: String, recibido: String) {
    for (i, (id, nombre)) in datos::quien_contesta(&chat).into_iter().enumerate() {
        let (salida, chat, enviado, recibido) = (salida.clone(), chat.clone(), enviado.clone(), recibido.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1200 + 400 * i as u64));
            // Lo lee (✓✓) antes de ponerse a escribir.
            if i == 0 {
                let leido = ReceiptEvent {
                    chat_id: chat.clone(),
                    message_id: enviado,
                    status: MessageStatus::Read,
                    up_to: true,
                };
                salida.evento(events::RECEIPT, json!(leido));
            }
            let escribiendo = |activo: bool| TypingEvent {
                chat_id: chat.clone(),
                sender_id: id.into(),
                sender_name: Some(nombre.into()),
                typing: activo,
                activity: Default::default(),
            };
            salida.evento(events::TYPING, json!(escribiendo(true)));
            std::thread::sleep(Duration::from_millis(2500 + 1500 * i as u64));
            salida.evento(events::TYPING, json!(escribiendo(false)));
            let texto = datos::respuesta(&recibido);
            let mensaje = mensaje_nuevo(&chat, Some((id, nombre)), MessageContent::plain_text(texto));
            salida.evento(events::MESSAGE, json!(mensaje));
        });
    }
}

/// Cada `cada`, un contacto distinto manda un mensaje.
fn mensajes_espontaneos(salida: &Salida, cada: Duration) {
    let mut n = 0u64;
    loop {
        std::thread::sleep(cada);
        if login().fase != Fase::Vinculada {
            continue;
        }
        let (chat, id, nombre, texto) = datos::espontaneo(n);
        // Quien escribe desde un chat individual está en línea; Marc se conecta y se desconecta.
        if matches!(chat, "1" | "2" | "3") {
            let estado = PresenceStatus::Online { expires: Some(ahora() + 300) };
            salida.evento(events::PRESENCE, json!(PresenceEvent { chat_id: chat.into(), status: estado }));
        }
        let mensaje = mensaje_nuevo(chat, Some((id, nombre)), MessageContent::plain_text(FormattedText::plain(texto)));
        salida.evento(events::MESSAGE, json!(mensaje));
        if n % 3 == 2 && chat != "2" {
            let estado = if n.is_multiple_of(2) {
                PresenceStatus::Offline { last_seen: Some(ahora()) }
            } else {
                PresenceStatus::Online { expires: Some(ahora() + 300) }
            };
            salida.evento(events::PRESENCE, json!(PresenceEvent { chat_id: "2".into(), status: estado }));
        }
        n += 1;
    }
}
