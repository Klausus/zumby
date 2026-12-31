//! Módulo de Telegram (CLAUDE.md §4): TDLib con `tdlib-rs`, un proceso por cuenta.
//!
//! - Habla el protocolo de Zumby por stdio (una línea JSON por mensaje; los registros, por stderr).
//! - TDLib guarda su sesión y su caché en la carpeta de datos de la cuenta, cifradas con la clave
//!   que manda el core en el saludo (`database_encryption_key`).
//! - Vinculación con QR (§1): `login` pide el código, que llega como eventos `qr_code` (se renueva
//!   cada poco). Con verificación en dos pasos llega `password_needed` y se contesta con
//!   `check_password`. Al acabar, `logged_in`.
//! - `api_id` y `api_hash` (§17): de las variables `ZUMBY_TG_API_ID` y `ZUMBY_TG_API_HASH` al
//!   compilar o al ejecutar; al desarrollar, de `~/.config/zumby/dev.env`. Nunca se muestran.

mod convertir;
mod miniapps;

use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};
use tdlib_rs::{enums, functions, types};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{mpsc, oneshot};
use zumby_protocol::{
    self as proto, BotCommand, BotInfo, BotKeyboard, Capabilities, ChatActivity, ChatInfo, ChatKeyboardEvent, ChatKind,
    ChatMemberInfo, ChatStories, ChatSummary, CheckCodeParams, CheckPasswordParams, CodeNeededEvent, ContactCard,
    DownloadFileParams, DownloadFileResult, Encryption, GetChatInfoParams, GetHistoryParams, HelloParams, HelloResult,
    InlineQueryParams, InlineResults, LoggedInEvent, LoginParams, MarkReadParams, MediaKind, Message,
    MessageDeletedEvent, MessageEditedEvent, MessageStatus, Notification, PROTOCOL_VERSION, PasswordNeededEvent,
    PollAnonymity, PollLimits, PresenceEvent, PresenceStatus, PressButtonParams, PressButtonResult, QrCodeEvent,
    ReactStoryParams, ReceiptEvent, ReplyStoryParams, Response, RpcError, SendContactParams, SendInlineResultParams,
    SendMediaParams, SendPollParams, SendTextParams, SetStoryOpenParams, SetTypingParams, Story, StoryItem, StoryRef,
    TypingEvent, VoteParams, events, methods,
};
use zumby_protocol::{
    ChatRemovedEvent, CheckChatsParams, ForwardParams, FoundChat, FoundMessage, FoundMessages, FoundPost, FoundPosts,
    HideStoriesParams, JoinChatParams, JoinInviteParams, LeaveChatParams, MessageViews, MessageViewsEvent, OwnProfile,
    PostSearchLimits, PostStoryParams, SearchMessagesParams, SearchPostsParams, SearchPublicParams, SetAboutParams,
    SetChatOpenParams, SetMutedParams, SetOnlineParams, StoryAudience, StoryPermission, StoryViewer, StoryViewers,
    StoryViewersParams, ViewMessagesParams,
};
use zumby_protocol::{CloseWebAppParams, OpenWebAppParams, SendWebAppDataParams, WebAppRequestParams};
use zumby_protocol::{DeleteParams, EditParams, MessageActions, MessageReactionsEvent, MessageRef, ReactParams};

/// Chats que se cargan de la lista principal (los más recientes).
const MAX_CHATS: usize = 200;
/// Tiempo máximo para que el servidor confirme un mensaje enviado.
const ESPERA_ENVIO: Duration = Duration::from_secs(60);
/// Con un fichero: lo que puede tardar en subir (un vídeo grande, una conexión lenta).
const ESPERA_SUBIDA: Duration = Duration::from_secs(30 * 60);

#[derive(Clone)]
struct Salida(Arc<Mutex<io::Stdout>>);

impl Salida {
    fn escribir(&self, mensaje: &Message) {
        let linea = proto::encode(mensaje).expect("los mensajes propios siempre se serializan");
        let mut stdout = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if stdout.write_all(linea.as_bytes()).and_then(|()| stdout.flush()).is_err() {
            std::process::exit(0);
        }
    }

    fn evento(&self, metodo: &str, params: impl serde::Serialize) {
        let params = serde_json::to_value(params).unwrap_or(Value::Null);
        self.escribir(&Message::Notification(Notification::new(metodo, params)));
    }
}

/// Lo que se sabe de un chat (lo mantienen las actualizaciones de TDLib).
struct Chat {
    titulo: String,
    tipo: ChatKind,
    no_leidos: i32,
    /// Vista previa, fecha e id del último mensaje.
    ultimo: Option<(String, i64, i64)>,
    /// Posición en la lista principal (0: no está).
    orden: i64,
    /// Chat secreto: el único cifrado de extremo a extremo en Telegram.
    secreto: bool,
    /// Silenciado (`None`: lo que diga el ámbito: chats privados, grupos o canales).
    silencio: Option<bool>,
    /// El otro usuario de un chat privado o secreto (para su presencia).
    usuario: Option<i64>,
    /// Grupo básico o supergrupo (o canal) del chat: (es supergrupo, id).
    grupo: Option<(bool, i64)>,
    /// Participantes (de un grupo o canal), si se sabe.
    miembros: Option<u32>,
    /// Los permisos del chat dejan escribir a los miembros normales (grupos).
    permiso_basico: bool,
    /// Lo que dice tu estado en el grupo o canal (`None`: lo que digan los permisos del chat).
    puede_grupo: Option<bool>,
    /// Tus mensajes están leídos hasta este (los ids crecen dentro de cada chat).
    leido_salida: i64,
    /// Su foto, en pequeño.
    foto: Option<String>,
}

/// Los comentarios de una publicación. En Telegram son las respuestas a su copia en el grupo del
/// canal; para el core, un chat aparte con el id «grupo#hilo».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Hilo {
    grupo: i64,
    hilo: i64,
}

impl Hilo {
    fn de(chat_id: &str) -> Option<Self> {
        let (grupo, hilo) = chat_id.split_once('#')?;
        Some(Self { grupo: grupo.parse().ok()?, hilo: hilo.parse().ok()? })
    }

    fn id(self) -> String {
        format!("{}#{}", self.grupo, self.hilo)
    }

    /// Pasa un mensaje, un evento o una lista de mensajes del grupo al chat de los comentarios.
    /// Todo lo comentado responde a la publicación: esa cita no dice nada y se quita.
    fn poner_en(self, valor: &mut Value, raices: &[i64]) {
        match valor {
            Value::Array(lista) => lista.iter_mut().for_each(|v| self.poner_en(v, raices)),
            Value::Object(campos) if campos.contains_key("chat_id") => {
                campos.insert("chat_id".into(), json!(self.id()));
                let cita = campos.get("reply_to").and_then(Value::as_str).and_then(|r| r.parse::<i64>().ok());
                if cita.is_some_and(|r| r == self.hilo || raices.contains(&r)) {
                    campos.insert("reply_to".into(), Value::Null);
                }
            }
            _ => {}
        }
    }
}

/// A qué comentarios abiertos les toca un evento de su grupo.
#[derive(Clone, Copy)]
enum EnHilo {
    /// Los de este hilo (`None`: a ninguno).
    Solo(Option<i64>),
    /// No se sabe de cuál es el mensaje: a todos (el núcleo descarta los que no tiene).
    Cualquiera,
}

#[derive(Default)]
struct Estado {
    autorizacion: Option<enums::AuthorizationState>,
    /// Se ha pedido vincular, pero TDLib aún no estaba listo para dar el QR.
    quiere_qr: bool,
    pista_contrasena: Option<String>,
    /// Se ha pedido vincular con el número desde el QR: TDLib no deja cambiar, así que se cierra
    /// el cliente y, en el nuevo, se manda este número. Por el canal va la respuesta a `login`.
    telefono_pendiente: Option<(String, oneshot::Sender<Result<(), RpcError>>)>,
    yo: Option<i64>,
    perfil: OwnProfile,
    /// Silencio por defecto de los chats privados, los grupos y los canales.
    silencio_ambito: [bool; 3],
    usuarios: HashMap<i64, (String, bool)>,
    /// La foto de cada usuario que tiene.
    fotos: HashMap<i64, String>,
    /// Bots que buscan (`@bot texto`), por su nombre de usuario en minúsculas. `None`: ese nombre no
    /// es de ninguno (para no preguntarlo otra vez).
    buscadores: HashMap<String, Option<i64>>,
    /// Presencia de cada usuario (llega con `updateUser` y cambia con `updateUserStatus`).
    presencias: HashMap<i64, PresenceStatus>,
    chats: HashMap<i64, Chat>,
    /// Comentarios abiertos, por el grupo en el que están: lo que pasa en ese grupo se avisa
    /// también con el id de cada uno (ver `Hilo`).
    hilos: HashMap<i64, Vec<i64>>,
    /// La publicación (o las del álbum) de la que son los comentarios de cada hilo.
    raices: HashMap<Hilo, Vec<i64>>,
    /// Los estados (historias) sin caducar de cada chat.
    historias: HashMap<i64, types::ChatActiveStories>,
    /// Ya se ha contestado a `list_stories`: los cambios se avisan con `stories`.
    historias_pedidas: bool,
    /// Usuarios con algún estado (`User.active_story_state`): los de quien no es un contacto no
    /// vienen en las listas, y se piden al abrir su conversación.
    usuarios_con_historias: HashSet<i64>,
    /// Publicaciones de estados en marcha, por su id temporal (como `envios` y `confirmados`).
    publicando: HashMap<i32, oneshot::Sender<Result<(), String>>>,
    publicados: HashMap<i32, Result<(), String>>,
    /// Participantes de cada grupo básico o supergrupo: (es supergrupo, id) → número. Llegan con
    /// `updateBasicGroup`, `updateSupergroup` y `updateSupergroupFullInfo`, a veces antes que el chat.
    miembros: HashMap<(bool, i64), u32>,
    /// Si tu estado en cada grupo o canal te deja escribir (ver `puede_por_estado`).
    puede_grupo: HashMap<(bool, i64), Option<bool>>,
    /// Ya se ha contestado a `list_chats`: los cambios de chats se avisan con `chat_updated`.
    lista_cargada: bool,
    /// Envíos esperando la confirmación del servidor (por id temporal).
    envios: HashMap<i64, oneshot::Sender<Result<types::Message, String>>>,
    /// Confirmaciones que llegaron antes de que el envío las esperase.
    confirmados: HashMap<i64, Result<types::Message, String>>,
}

/// Lo que llega al bucle de actualizaciones.
enum Entrada {
    /// Actualización y cliente de TDLib que la manda.
    Update(Box<enums::Update>, i32),
    /// Avisa cuando se han procesado todas las actualizaciones anteriores.
    Barrera(oneshot::Sender<()>),
}

struct Modulo {
    /// Cliente de TDLib en uso (cambia si se pasa del QR al número, ver `telefono_pendiente`).
    cliente: AtomicI32,
    salida: Salida,
    estado: Mutex<Estado>,
    saludo: OnceLock<HelloParams>,
    entradas: mpsc::UnboundedSender<Entrada>,
}

impl Modulo {
    fn cliente(&self) -> i32 {
        self.cliente.load(Ordering::SeqCst)
    }

    fn estado(&self) -> MutexGuard<'_, Estado> {
        self.estado.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Un evento de un chat, y también de sus comentarios abiertos. Si el grupo no está en la lista
    /// (solo se miran los comentarios), del grupo no se avisa.
    fn evento_de_chat(&self, metodo: &str, chat: i64, en: EnHilo, params: impl serde::Serialize) {
        let (hilos, en_lista) = {
            let estado = self.estado();
            let hilos: Vec<(Hilo, Vec<i64>)> = estado
                .hilos
                .get(&chat)
                .into_iter()
                .flatten()
                .map(|hilo| Hilo { grupo: chat, hilo: *hilo })
                .map(|h| (h, estado.raices.get(&h).cloned().unwrap_or_default()))
                .collect();
            (hilos, estado.chats.get(&chat).is_some_and(|c| c.orden != 0))
        };
        if hilos.is_empty() {
            return self.salida.evento(metodo, params);
        }
        let valor = serde_json::to_value(params).unwrap_or(Value::Null);
        for (h, raices) in hilos {
            if matches!(en, EnHilo::Cualquiera) || matches!(en, EnHilo::Solo(Some(x)) if x == h.hilo) {
                let mut suyo = valor.clone();
                h.poner_en(&mut suyo, &raices);
                self.salida.evento(metodo, suyo);
            }
        }
        if en_lista {
            self.salida.evento(metodo, valor);
        }
    }

    /// Espera a que se hayan procesado las actualizaciones que TDLib ha mandado hasta ahora.
    async fn barrera(&self) {
        let (tx, rx) = oneshot::channel();
        if self.entradas.send(Entrada::Barrera(tx)).is_ok() {
            let _ = rx.await;
        }
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let m = Arc::new(Modulo {
        cliente: AtomicI32::new(tdlib_rs::create_client()),
        salida: Salida(Arc::new(Mutex::new(io::stdout()))),
        estado: Mutex::new(Estado::default()),
        saludo: OnceLock::new(),
        entradas: tx.clone(),
    });

    // TDLib entrega todo por `td_receive`, que bloquea: va en su propio hilo. Las respuestas a
    // peticiones las reparte `tdlib-rs`; las actualizaciones pasan al bucle de abajo.
    std::thread::Builder::new()
        .name("tdlib".into())
        .spawn(move || {
            loop {
                if let Some((update, cliente)) = tdlib_rs::receive()
                    && tx.send(Entrada::Update(Box::new(update), cliente)).is_err()
                {
                    break;
                }
            }
        })
        .expect("no se pudo crear el hilo de TDLib");

    let actualizaciones = m.clone();
    tokio::spawn(async move {
        while let Some(entrada) = rx.recv().await {
            match entrada {
                // Las del cliente anterior (tras pasar del QR al número) ya no cuentan.
                Entrada::Update(u, cliente) if cliente == actualizaciones.cliente() => {
                    atender_update(&actualizaciones, *u)
                }
                Entrada::Update(..) => {}
                Entrada::Barrera(listo) => {
                    let _ = listo.send(());
                }
            }
        }
    });

    let mut lineas = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(linea)) = lineas.next_line().await {
        let peticion = match proto::decode(&linea) {
            Ok(Message::Request(p)) => p,
            Ok(_) => continue,
            Err(e) => {
                eprintln!("[mod-telegram] línea no válida: {e}");
                continue;
            }
        };
        let m = m.clone();
        tokio::spawn(async move {
            let respuesta = match atender(&m, &peticion.method, peticion.params).await {
                Ok(r) => Response::ok(peticion.id, r),
                Err(e) => Response::err(peticion.id, e),
            };
            m.salida.escribir(&Message::Response(respuesta));
        });
    }

    // Sin stdin el core ya no está: se cierra TDLib con orden para no dejar la base a medias.
    if m.saludo.get().is_some() {
        let _ = tokio::time::timeout(Duration::from_secs(3), functions::close(m.cliente())).await;
    }
    std::process::exit(0);
}

// ───────────────────────────── Peticiones del core ─────────────────────────────

fn parametros<T: serde::de::DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    serde_json::from_value(params).map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e.to_string()))
}

fn error_td(e: types::Error) -> RpcError {
    RpcError::new(1000 + i64::from(e.code), format!("Telegram: {} ({})", e.message, e.code))
}

fn id_numerico(texto: &str) -> Result<i64, RpcError> {
    texto.parse().map_err(|_| RpcError::new(RpcError::INVALID_PARAMS, format!("id no válido: {texto}")))
}

async fn atender(m: &Arc<Modulo>, metodo: &str, mut params: Value) -> Result<Value, RpcError> {
    let Some(hilo) = params.get("chat_id").and_then(Value::as_str).and_then(Hilo::de) else {
        return atender_chat(m, metodo, params, None).await;
    };
    params["chat_id"] = json!(hilo.grupo.to_string());
    let mut resultado = atender_chat(m, metodo, params, Some(hilo)).await?;
    // Lo reenviado ya es de otro chat.
    if metodo == methods::FORWARD {
        return Ok(resultado);
    }
    let raices = m.estado().raices.get(&hilo).cloned().unwrap_or_default();
    hilo.poner_en(&mut resultado, &raices);
    Ok(resultado)
}

/// Con `hilo`, la petición es para los comentarios de una publicación (y el chat, su grupo).
async fn atender_chat(m: &Arc<Modulo>, metodo: &str, params: Value, hilo: Option<Hilo>) -> Result<Value, RpcError> {
    match metodo {
        methods::HELLO => {
            let hola: HelloParams = parametros(params)?;
            eprintln!("[mod-telegram] hola, cuenta {} (protocolo v{})", hola.account_id, hola.protocol_version);
            if m.saludo.set(hola).is_ok() {
                // La primera petición crea el cliente de TDLib, que pide sus parámetros
                // (`authorizationStateWaitTdlibParameters`).
                let _ = functions::set_log_verbosity_level(1, m.cliente()).await;
            }
            Ok(json!(HelloResult {
                protocol_version: PROTOCOL_VERSION,
                module: "telegram".into(),
                module_version: env!("CARGO_PKG_VERSION").into(),
                capabilities: capacidades(),
            }))
        }
        methods::GET_CAPABILITIES => Ok(json!(capacidades())),
        methods::LOGIN => {
            let p: LoginParams = if params.is_null() { LoginParams::default() } else { parametros(params)? };
            if p.method.as_deref() == Some("phone") {
                let numero = p.phone_number.filter(|n| !n.trim().is_empty()).ok_or_else(|| {
                    RpcError::new(RpcError::INVALID_PARAMS, "falta el número de teléfono".to_string())
                })?;
                return vincular_con_numero(m, numero).await.map(|()| Value::Null);
            }
            let estado = m.estado().autorizacion.clone();
            match estado {
                Some(
                    enums::AuthorizationState::WaitPhoneNumber
                    | enums::AuthorizationState::WaitCode(_)
                    | enums::AuthorizationState::WaitPassword(_),
                ) => pedir_qr(m).await?,
                Some(enums::AuthorizationState::WaitOtherDeviceConfirmation(c)) => {
                    m.salida.evento(events::QR_CODE, QrCodeEvent { data: c.link });
                }
                Some(enums::AuthorizationState::Ready) => avisar_vinculada(m.clone()).await,
                _ => m.estado().quiere_qr = true,
            }
            Ok(Value::Null)
        }
        methods::CHECK_PASSWORD => {
            let p: CheckPasswordParams = parametros(params)?;
            if let Err(e) = functions::check_authentication_password(p.password, m.cliente()).await {
                let hint = m.estado().pista_contrasena.clone();
                m.salida.evento(events::PASSWORD_NEEDED, PasswordNeededEvent { hint, retry: true });
                return Err(error_td(e));
            }
            Ok(Value::Null)
        }
        methods::CHECK_CODE => {
            let p: CheckCodeParams = parametros(params)?;
            functions::check_authentication_code(p.code.trim().to_string(), m.cliente()).await.map_err(error_td)?;
            Ok(Value::Null)
        }
        methods::LOGOUT => {
            functions::log_out(m.cliente()).await.map_err(error_td)?;
            Ok(Value::Null)
        }
        methods::LIST_CHATS => Ok(json!(lista_chats(m).await?)),
        methods::GET_HISTORY => {
            let p: GetHistoryParams = parametros(params)?;
            Ok(json!(historial(m, &p, hilo).await?))
        }
        methods::SEND_TEXT => {
            let p: SendTextParams = parametros(params)?;
            Ok(json!(enviar_texto(m, &p, hilo).await?))
        }
        methods::SEND_MEDIA => {
            let p: SendMediaParams = parametros(params)?;
            Ok(json!(enviar_medio(m, &p, hilo).await?))
        }
        methods::GET_MESSAGE_ACTIONS => {
            let p: MessageRef = parametros(params)?;
            let (chat, id) = (id_numerico(&p.chat_id)?, id_numerico(&p.message_id)?);
            let enums::MessageProperties::MessageProperties(x) =
                functions::get_message_properties(chat, id, m.cliente()).await.map_err(error_td)?;
            Ok(json!(MessageActions {
                can_edit: x.can_be_edited,
                can_delete_for_me: x.can_be_deleted_only_for_self,
                can_delete_for_all: x.can_be_deleted_for_all_users,
                can_forward: x.can_be_forwarded,
                reactions: reacciones_posibles(m, chat, id).await,
            }))
        }
        methods::LIST_STORIES => Ok(json!(lista_historias(m).await)),
        methods::GET_STORY => {
            let p: StoryRef = parametros(params)?;
            Ok(json!(historia(m, &p).await?))
        }
        methods::SET_STORY_OPEN => {
            let p: SetStoryOpenParams = parametros(params)?;
            let (chat, id) = id_historia(&p.chat_id, &p.story_id)?;
            if p.open {
                functions::open_story(chat, id, m.cliente()).await
            } else {
                functions::close_story(chat, id, m.cliente()).await
            }
            .map_err(error_td)?;
            Ok(Value::Null)
        }
        methods::CAN_POST_STORY => Ok(json!(permiso_historia(m).await?)),
        methods::POST_STORY => {
            let p: PostStoryParams = parametros(params)?;
            publicar_historia(m, p).await?;
            Ok(Value::Null)
        }
        methods::DELETE_STORY => {
            let p: StoryRef = parametros(params)?;
            let (chat, id) = id_historia(&p.chat_id, &p.story_id)?;
            functions::delete_story(chat, id, m.cliente()).await.map_err(error_td)?;
            Ok(Value::Null)
        }
        methods::STORY_VIEWERS => {
            let p: StoryViewersParams = parametros(params)?;
            Ok(json!(espectadores(m, p).await?))
        }
        methods::HIDE_STORIES => {
            let p: HideStoriesParams = parametros(params)?;
            let lista = if p.hidden { enums::StoryList::Archive } else { enums::StoryList::Main };
            let chat = id_numerico(&p.chat_id)?;
            functions::set_chat_active_stories_list(chat, lista, m.cliente()).await.map_err(error_td)?;
            Ok(Value::Null)
        }
        methods::REACT_STORY => {
            let p: ReactStoryParams = parametros(params)?;
            let (chat, id) = id_historia(&p.chat_id, &p.story_id)?;
            let tipo = p.emoji.map(|emoji| enums::ReactionType::Emoji(types::ReactionTypeEmoji { emoji }));
            functions::set_story_reaction(chat, id, tipo, true, m.cliente()).await.map_err(error_td)?;
            Ok(Value::Null)
        }
        methods::REPLY_STORY => {
            let p: ReplyStoryParams = parametros(params)?;
            let (chat, story_id) = id_historia(&p.chat_id, &p.story_id)?;
            let contenido = enums::InputMessageContent::InputMessageText(types::InputMessageText {
                text: convertir::texto_tdlib(&p.text),
                link_preview_options: None,
                clear_draft: false,
            });
            let responde = enums::InputMessageReplyTo::Story(types::InputMessageReplyToStory {
                story_poster_chat_id: chat,
                story_id,
            });
            let enums::Message::Message(temporal) =
                functions::send_message(chat, None, Some(responde), None, contenido, m.cliente())
                    .await
                    .map_err(error_td)?;
            Ok(json!(esperar_envio(m, temporal.id, ESPERA_ENVIO).await?))
        }
        methods::REACT => {
            let p: ReactParams = parametros(params)?;
            let (chat, id) = (id_numerico(&p.chat_id)?, id_numerico(&p.message_id)?);
            let tipo = enums::ReactionType::Emoji(types::ReactionTypeEmoji { emoji: p.emoji });
            if p.add {
                functions::add_message_reaction(chat, id, tipo, false, true, m.cliente()).await
            } else {
                functions::remove_message_reaction(chat, id, tipo, m.cliente()).await
            }
            .map_err(error_td)?;
            Ok(json!({}))
        }
        methods::VOTE => {
            let p: VoteParams = parametros(params)?;
            let (chat, id) = (id_numerico(&p.chat_id)?, id_numerico(&p.message_id)?);
            let enums::Message::Message(mensaje) =
                functions::get_message(chat, id, m.cliente()).await.map_err(error_td)?;
            let enums::MessageContent::MessagePoll(e) = &mensaje.content else {
                return Err(RpcError::new(1000, "este mensaje no es una encuesta"));
            };
            let varias = matches!(&e.poll.r#type, enums::PollType::Regular(r) if r.allow_multiple_answers);
            let opcion = p.option as i32;
            // Lo que ya estaba votado (o votándose) sigue, si se pueden varias.
            let mut elegidas: Vec<i32> = (0..)
                .zip(&e.poll.options)
                .filter(|(i, o)| varias && *i != opcion && (o.is_chosen || o.is_being_chosen))
                .map(|(i, _)| i)
                .collect();
            if p.add {
                elegidas.push(opcion);
            }
            functions::set_poll_answer(chat, id, elegidas, m.cliente()).await.map_err(error_td)?;
            Ok(json!({}))
        }
        methods::INLINE_QUERY => {
            let p: InlineQueryParams = parametros(params)?;
            Ok(json!(buscar_con_bot(m, &p).await?))
        }
        methods::SEND_INLINE_RESULT => {
            let p: SendInlineResultParams = parametros(params)?;
            Ok(json!(enviar_encontrado(m, &p, hilo).await?))
        }
        methods::PRESS_BUTTON => {
            let p: PressButtonParams = parametros(params)?;
            Ok(json!(pulsar_boton(m, &p).await?))
        }
        methods::OPEN_WEB_APP => {
            let p: OpenWebAppParams = parametros(params)?;
            Ok(json!(miniapps::abrir(m, &p).await?))
        }
        methods::CLOSE_WEB_APP => {
            let p: CloseWebAppParams = parametros(params)?;
            functions::close_web_app(id_numerico(&p.launch_id)?, m.cliente()).await.map_err(error_td)?;
            Ok(Value::Null)
        }
        methods::SEND_WEB_APP_DATA => {
            let p: SendWebAppDataParams = parametros(params)?;
            functions::send_web_app_data(id_numerico(&p.bot_id)?, p.button, p.data, m.cliente())
                .await
                .map_err(error_td)?;
            Ok(Value::Null)
        }
        methods::WEB_APP_REQUEST => {
            let p: WebAppRequestParams = parametros(params)?;
            let bot = id_numerico(&p.bot_id)?;
            let enums::CustomRequestResult::CustomRequestResult(r) =
                functions::send_web_app_custom_request(bot, p.method, p.params, m.cliente()).await.map_err(error_td)?;
            Ok(json!(r.result))
        }
        methods::EDIT => {
            let p: EditParams = parametros(params)?;
            Ok(json!(editar(m, &p).await?))
        }
        methods::DELETE => {
            let p: DeleteParams = parametros(params)?;
            let chat = id_numerico(&p.chat_id)?;
            let ids = p.message_ids.iter().map(|id| id_numerico(id)).collect::<Result<Vec<_>, _>>()?;
            functions::delete_messages(chat, ids, p.for_all, m.cliente()).await.map_err(error_td)?;
            Ok(json!({}))
        }
        methods::MARK_READ => {
            let p: MarkReadParams = parametros(params)?;
            let chat = id_numerico(&p.chat_id)?;
            let id = match p.message_id {
                Some(id) => Some(id_numerico(&id)?),
                None if hilo.is_some() => None,
                None => m.estado().chats.get(&chat).and_then(|c| c.ultimo.as_ref().map(|u| u.2)),
            };
            if let Some(id) = id {
                let origen = hilo.map(|_| enums::MessageSource::MessageThreadHistory);
                functions::view_messages(chat, vec![id], origen, true, m.cliente()).await.map_err(error_td)?;
            }
            Ok(Value::Null)
        }
        methods::SET_ONLINE => {
            let p: SetOnlineParams = parametros(params)?;
            let valor = enums::OptionValue::Boolean(types::OptionValueBoolean { value: p.online });
            functions::set_option("online".into(), Some(valor), m.cliente()).await.map_err(error_td)?;
            Ok(Value::Null)
        }
        methods::SET_ABOUT => {
            let p: SetAboutParams = parametros(params)?;
            let bio = p.about.split_whitespace().collect::<Vec<_>>().join(" ");
            // TDLib la cortaría sin decir nada.
            let maximo = match functions::get_option("bio_length_max".into(), m.cliente()).await {
                Ok(enums::OptionValue::Integer(n)) => n.value as usize,
                _ => 70,
            };
            if bio.chars().count() > maximo {
                return Err(RpcError::new(1000, format!("Telegram solo admite {maximo} letras")));
            }
            functions::set_bio(bio.clone(), m.cliente()).await.map_err(error_td)?;
            cambio_perfil(m, |p| p.about = Some(bio));
            Ok(Value::Null)
        }
        methods::SET_TYPING => {
            let p: SetTypingParams = parametros(params)?;
            let accion = if p.typing { enums::ChatAction::Typing } else { enums::ChatAction::Cancel };
            functions::send_chat_action(id_numerico(&p.chat_id)?, tema(hilo), Some(accion), m.cliente())
                .await
                .map_err(error_td)?;
            Ok(Value::Null)
        }
        methods::SEND_POLL => {
            let p: SendPollParams = parametros(params)?;
            let texto = |t: String| types::FormattedText { text: t, entities: Vec::new() };
            let contenido = enums::InputMessageContent::InputMessagePoll(types::InputMessagePoll {
                question: texto(p.question),
                options: p.options.into_iter().map(texto).collect(),
                is_anonymous: p.anonymous,
                r#type: enums::PollType::Regular(types::PollTypeRegular { allow_multiple_answers: p.multiple }),
            });
            Ok(json!(enviar(m, &p.chat_id, p.reply_to.as_deref(), hilo, contenido, ESPERA_ENVIO).await?))
        }
        methods::CLOSE_POLL => {
            let p: MessageRef = parametros(params)?;
            functions::stop_poll(id_numerico(&p.chat_id)?, id_numerico(&p.message_id)?, m.cliente())
                .await
                .map_err(error_td)?;
            Ok(Value::Null)
        }
        methods::SEND_CONTACT => {
            let p: SendContactParams = parametros(params)?;
            let contenido = enums::InputMessageContent::InputMessageContact(types::InputMessageContact {
                contact: convertir::contacto_tdlib(&p.contact),
            });
            Ok(json!(enviar(m, &p.chat_id, p.reply_to.as_deref(), hilo, contenido, ESPERA_ENVIO).await?))
        }
        methods::LIST_CONTACTS => Ok(json!(agenda(m).await?)),
        methods::SET_CHAT_OPEN => {
            let p: SetChatOpenParams = parametros(params)?;
            let chat = id_numerico(&p.chat_id)?;
            if let Some(h) = hilo {
                let mut estado = m.estado();
                let abiertos = estado.hilos.entry(h.grupo).or_default();
                abiertos.retain(|x| *x != h.hilo);
                if p.open {
                    abiertos.push(h.hilo);
                } else if abiertos.is_empty() {
                    estado.hilos.remove(&h.grupo);
                }
            }
            if p.open {
                functions::open_chat(chat, m.cliente()).await.map_err(error_td)?;
                historias_del_chat(m, chat).await;
            } else {
                functions::close_chat(chat, m.cliente()).await.map_err(error_td)?;
            }
            Ok(Value::Null)
        }
        methods::FORWARD => {
            let p: ForwardParams = parametros(params)?;
            Ok(json!(reenviar(m, &p).await?))
        }
        methods::CHECK_CHATS => {
            let p: CheckChatsParams = parametros(params)?;
            let mut dejados = Vec::new();
            for id in p.chat_ids {
                if ya_no_esta(m, id_numerico(&id)?).await {
                    dejados.push(id);
                }
            }
            Ok(json!(dejados))
        }
        methods::OPEN_COMMENTS => {
            let p: MessageRef = parametros(params)?;
            Ok(json!(abrir_comentarios(m, id_numerico(&p.chat_id)?, id_numerico(&p.message_id)?).await?))
        }
        // Lo que es del grupo entero no se toca desde unos comentarios.
        methods::JOIN_CHAT | methods::LEAVE_CHAT | methods::SET_MUTED if hilo.is_some() => {
            Err(RpcError::new(RpcError::INVALID_PARAMS, "no se puede con unos comentarios"))
        }
        methods::GET_CHAT_INFO if hilo.is_some() => Ok(json!(ChatInfo::default())),
        methods::VIEW_MESSAGES => {
            let p: ViewMessagesParams = parametros(params)?;
            Ok(json!(ver_publicaciones(m, &p).await?))
        }
        methods::SET_MUTED => {
            let p: SetMutedParams = parametros(params)?;
            silenciar(m, id_numerico(&p.chat_id)?, p.muted, p.seconds).await?;
            Ok(Value::Null)
        }
        methods::SEARCH_PUBLIC => {
            let p: SearchPublicParams = parametros(params)?;
            Ok(json!(buscar_publicos(m, &p.query).await?))
        }
        methods::SEARCH_POSTS => {
            let p: SearchPostsParams = parametros(params)?;
            Ok(json!(buscar_publicaciones(m, p.query.trim(), p.offset).await?))
        }
        methods::SEARCH_MESSAGES => {
            let p: SearchMessagesParams = parametros(params)?;
            Ok(json!(buscar_mensajes(m, &p).await?))
        }
        methods::JOIN_CHAT => {
            let p: JoinChatParams = parametros(params)?;
            let chat = id_numerico(&p.chat_id)?;
            let entrada = functions::join_chat(chat, m.cliente()).await.map(|()| chat);
            chat_de_entrada(m, entrada).await
        }
        methods::JOIN_INVITE => {
            let p: JoinInviteParams = parametros(params)?;
            let entrada = functions::join_chat_by_invite_link(p.link, m.cliente()).await;
            chat_de_entrada(m, entrada.map(|enums::Chat::Chat(c)| c.id)).await
        }
        methods::LEAVE_CHAT => {
            let p: LeaveChatParams = parametros(params)?;
            let chat = id_numerico(&p.chat_id)?;
            functions::leave_chat(chat, m.cliente()).await.map_err(error_td)?;
            // Un grupo básico se queda en la lista con «has salido»: se quita también, solo para ti.
            let basico = matches!(m.estado().chats.get(&chat).and_then(|c| c.grupo), Some((false, _)));
            if basico && let Err(e) = functions::delete_chat_history(chat, true, false, m.cliente()).await {
                eprintln!("[mod-telegram] no se pudo quitar de la lista un grupo del que se ha salido: {}", e.message);
            }
            // Que los cambios de ese chat (ya fuera de la lista) salgan antes que la respuesta.
            m.barrera().await;
            Ok(Value::Null)
        }
        methods::GET_CHAT_INFO => {
            let p: GetChatInfoParams = parametros(params)?;
            Ok(json!(info_chat(m, id_numerico(&p.chat_id)?).await?))
        }
        methods::DOWNLOAD_FILE => {
            let p: DownloadFileParams = parametros(params)?;
            let id = match p.file_id.strip_prefix(convertir::REMOTO) {
                // El id remoto se convierte en el de esta TDLib.
                Some(remoto) => {
                    let enums::File::File(f) =
                        functions::get_remote_file(remoto.into(), None, m.cliente()).await.map_err(error_td)?;
                    f.id
                }
                None => {
                    p.file_id.parse().map_err(|_| RpcError::new(RpcError::INVALID_PARAMS, "id de fichero no válido"))?
                }
            };
            // Síncrona: TDLib contesta cuando el fichero está entero (o ya lo estaba).
            let enums::File::File(f) =
                functions::download_file(id, 16, 0, 0, true, m.cliente()).await.map_err(error_td)?;
            if !f.local.is_downloading_completed || f.local.path.is_empty() {
                return Err(RpcError::new(1000, "Telegram: la descarga no se ha completado"));
            }
            Ok(json!(DownloadFileResult { path: f.local.path }))
        }
        otro => Err(RpcError::method_not_found(otro)),
    }
}

fn capacidades() -> Capabilities {
    Capabilities {
        qr_login: true,
        phone_login: true,
        typing: true,
        presence: true,
        own_presence: true,
        own_about: true,
        message_search: true,
        edit: true,
        delete: true,
        receipts: true,
        reactions: true,
        stable_file_ids: true,
        // 1: las animaciones llevan `animation` (17/12/2026).
        // 2: los propios llevan su estado (✓ y ✓✓).
        // 3: los mensajes llevan sus reacciones.
        // 4: los mensajes de texto llevan la vista previa de su enlace.
        // 5: los mensajes de los bots llevan sus botones y los comandos se pueden pulsar.
        // 6: los botones de buscar con el bot ya no son «no soportados».
        // 7: las fotos enviadas juntas llevan su álbum.
        bots: true,
        channels: true,
        statuses: true,
        message_format: 8,
    }
}

async fn pedir_qr(m: &Modulo) -> Result<(), RpcError> {
    m.estado().quiere_qr = false;
    functions::request_qr_code_authentication(Vec::new(), m.cliente()).await.map_err(error_td)
}

/// Vincular con el número. Desde el QR, TDLib no deja: se cierra ese cliente (sin sesión no hay
/// nada que perder) y el número se manda en el siguiente, que empieza pidiéndolo.
async fn vincular_con_numero(m: &Arc<Modulo>, numero: String) -> Result<(), RpcError> {
    use enums::AuthorizationState as A;
    let estado = m.estado().autorizacion.clone();
    match estado {
        Some(A::WaitPhoneNumber | A::WaitCode(_) | A::WaitPassword(_)) => {
            functions::set_authentication_phone_number(numero, None, m.cliente()).await.map_err(error_td)
        }
        Some(A::Ready) => {
            tokio::spawn(avisar_vinculada(m.clone()));
            Ok(())
        }
        otro => {
            let (tx, rx) = oneshot::channel();
            m.estado().telefono_pendiente = Some((numero, tx));
            if matches!(otro, Some(A::WaitOtherDeviceConfirmation(_))) {
                functions::log_out(m.cliente()).await.map_err(error_td)?;
            }
            match tokio::time::timeout(Duration::from_secs(30), rx).await {
                Ok(Ok(resultado)) => resultado,
                _ => Err(RpcError::new(RpcError::INTERNAL_ERROR, "Telegram no ha contestado".to_string())),
            }
        }
    }
}

/// Carga la lista principal de chats y devuelve los más recientes.
async fn lista_chats(m: &Arc<Modulo>) -> Result<Vec<ChatSummary>, RpcError> {
    for _ in 0..10 {
        match functions::load_chats(Some(enums::ChatList::Main), 100, m.cliente()).await {
            Ok(()) => {
                m.barrera().await;
                if m.estado().chats.values().filter(|c| c.orden > 0).count() >= MAX_CHATS {
                    break;
                }
            }
            // 404: ya están todos.
            Err(e) if e.code == 404 => break,
            Err(e) => return Err(error_td(e)),
        }
    }
    m.barrera().await;
    let (lista, presencias, sin_miembros) = {
        let mut estado = m.estado();
        estado.lista_cargada = true;
        let ambitos = estado.silencio_ambito;
        let mut chats: Vec<(&i64, &Chat)> = estado.chats.iter().filter(|(_, c)| c.orden > 0).collect();
        chats.sort_by_key(|(_, c)| std::cmp::Reverse(c.orden));
        chats.truncate(MAX_CHATS);
        let lista: Vec<ChatSummary> = chats.iter().map(|(id, c)| resumen(**id, c, &ambitos)).collect();
        let ids: std::collections::HashSet<i64> = chats.iter().map(|(id, _)| **id).collect();
        let sin_miembros: Vec<i64> = chats
            .iter()
            .filter(|(_, c)| c.tipo == ChatKind::Group && c.miembros.is_none())
            .filter_map(|(_, c)| c.grupo.filter(|g| g.0).map(|g| g.1))
            .collect();
        (lista, presencias_de(&estado, |id, _| ids.contains(&id)), sin_miembros)
    };
    tokio::spawn(pedir_miembros(m.clone(), sin_miembros));
    // La presencia de los contactos de la lista; después, solo los cambios (`UserStatus`).
    for evento in presencias {
        m.salida.evento(events::PRESENCE, evento);
    }
    Ok(lista)
}

/// Lo que se busca si es un enlace (`https://t.me/rustaldia/12`) o un `@usuario`: el usuario. Sirve
/// también una palabra que podría serlo.
fn usuario_de(consulta: &str) -> Option<&str> {
    let sin_web = consulta.trim_start_matches("https://").trim_start_matches("http://");
    let enlace = ["t.me/", "telegram.me/"].iter().find_map(|w| sin_web.strip_prefix(w));
    let resto = enlace.map_or(consulta, |e| e.strip_prefix("s/").unwrap_or(e));
    let usuario = resto.trim_start_matches('@');
    let usuario = if enlace.is_some() { usuario.split(['/', '?']).next().unwrap_or_default() } else { usuario };
    let vale = usuario.len() >= 4 && usuario.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    vale.then_some(usuario)
}

/// La segunda búsqueda, para encontrar más bots. No hace falta con un `@usuario`, un enlace o si ya
/// se buscan bots.
fn con_bot(consulta: &str) -> Option<String> {
    let directo = consulta.starts_with('@') || consulta.contains(['/', '_']);
    (!directo && !consulta.to_lowercase().contains("bot")).then(|| format!("{consulta} bot"))
}

/// Canales, grupos, bots y personas que se llaman así o, sin texto, los canales que recomienda
/// Telegram. Primero el que se llama exactamente así, después los públicos y después los que ya
/// se tienen (Telegram los da aparte).
async fn buscar_publicos(m: &Arc<Modulo>, consulta: &str) -> Result<Vec<FoundChat>, RpcError> {
    let consulta = consulta.trim();
    if consulta.starts_with(INVITACION) {
        return Ok(vec![ver_invitacion(m, consulta).await?]);
    }
    let mut ids: Vec<i64> = Vec::new();
    if consulta.is_empty() {
        let enums::Chats::Chats(c) = functions::get_recommended_chats(m.cliente()).await.map_err(error_td)?;
        ids = c.chat_ids;
    } else {
        let usuario = usuario_de(consulta);
        if let Some(u) = usuario {
            match functions::search_public_chat(u.into(), m.cliente()).await {
                Ok(enums::Chat::Chat(c)) => ids.push(c.id),
                // Demasiadas búsquedas seguidas: que se sepa. Con otro error, es que nadie se llama así.
                Err(e) if e.code == 429 => return Err(error_td(e)),
                Err(_) => {}
            }
        }
        let texto = usuario.unwrap_or(consulta).to_string();
        let nuevos = functions::search_public_chats(texto.clone(), m.cliente()).await;
        // Es la misma petición: TDLib ya tiene la respuesta.
        let tuyos = functions::search_chats_on_server(texto, 20, m.cliente()).await;
        for resultado in [nuevos, tuyos] {
            match resultado {
                Ok(enums::Chats::Chats(c)) => ids.extend(c.chat_ids),
                Err(e) if ids.is_empty() => return Err(error_td(e)),
                Err(_) => {}
            }
        }
        // Con una palabra suelta Telegram da pocos resultados y casi ningún bot; con «bot» detrás salen
        // más. Si falla, se queda lo de antes.
        if let Some(q) = con_bot(consulta)
            && let Ok(enums::Chats::Chats(c)) = functions::search_public_chats(q, m.cliente()).await
        {
            ids.extend(c.chat_ids);
        }
        let mut vistos = std::collections::HashSet::new();
        ids.retain(|id| vistos.insert(*id));
    }
    // Los chats llegan como actualizaciones, antes que la respuesta: se espera a procesarlas.
    m.barrera().await;
    let mut encontrados = Vec::new();
    for id in ids {
        if let Some(e) = encontrado(m, id).await {
            encontrados.push(e);
        }
    }
    // Sin lo que se busca, que es cosa de cada uno.
    let cuantos = |tipo| encontrados.iter().filter(|e| e.chat.kind == tipo).count();
    eprintln!(
        "[mod-telegram] búsqueda: {} canales, {} grupos, {} bots y {} personas",
        cuantos(ChatKind::Channel),
        cuantos(ChatKind::Group),
        cuantos(ChatKind::Bot),
        cuantos(ChatKind::Direct)
    );
    Ok(encontrados)
}

/// Cómo llegan los enlaces de invitación (la app los deja siempre así).
const INVITACION: &str = "https://t.me/+";

/// De qué chat es un enlace de invitación. Solo mira: no entra.
async fn ver_invitacion(m: &Arc<Modulo>, enlace: &str) -> Result<FoundChat, RpcError> {
    let enums::ChatInviteLinkInfo::ChatInviteLinkInfo(i) =
        functions::check_chat_invite_link(enlace.into(), m.cliente()).await.map_err(error_invitacion)?;
    m.barrera().await;
    // Si ya se está dentro, o es público, es un chat como los demás.
    if i.chat_id != 0
        && let Some(e) = encontrado(m, i.chat_id).await
        && (!e.chat.not_joined || i.is_public)
    {
        return Ok(e);
    }
    if i.subscription_info.is_some() {
        return Err(RpcError::new(1000, "es de pago (con suscripción) y Zumby no puede entrar"));
    }
    let marcas = i.verification_status.as_ref();
    let kind = match i.r#type {
        enums::InviteLinkChatType::Channel => ChatKind::Channel,
        _ => ChatKind::Group,
    };
    Ok(FoundChat {
        chat: ChatSummary {
            members: u32::try_from(i.member_count).ok().filter(|n| *n > 0),
            not_joined: true,
            read_only: true,
            photo: foto_de_chat(i.photo.as_ref()),
            ..ChatSummary::new("", i.title, kind)
        },
        username: None,
        monthly_users: None,
        verified: marcas.is_some_and(|v| v.is_verified),
        suspicious: marcas.is_some_and(|v| v.is_scam || v.is_fake),
        invite: Some(enlace.into()),
        needs_approval: i.creates_join_request,
        description: Some(i.description).filter(|d| !d.is_empty()),
    })
}

fn error_invitacion(e: tdlib_rs::types::Error) -> RpcError {
    if e.message.contains("INVITE_HASH") {
        return RpcError::new(1000, "el enlace ha caducado o no existe");
    }
    error_td(e)
}

/// Lo que se contesta al entrar en un chat: su resumen o, si falta que lo acepten, `null`.
async fn chat_de_entrada(m: &Arc<Modulo>, entrada: Result<i64, tdlib_rs::types::Error>) -> Result<Value, RpcError> {
    let chat = match entrada {
        Ok(chat) => chat,
        Err(e) if e.message.contains("INVITE_REQUEST_SENT") => return Ok(Value::Null),
        Err(e) => return Err(error_invitacion(e)),
    };
    m.barrera().await;
    let estado = m.estado();
    let c = estado.chats.get(&chat).ok_or_else(|| RpcError::new(1000, "Telegram no ha dado el chat"))?;
    Ok(json!(resumen(chat, c, &estado.silencio_ambito)))
}

/// Los datos de un chat encontrado (de lo que ya sabe TDLib, sin preguntar a Telegram).
/// Busca en las publicaciones de los canales públicos. Por palabras, Telegram da unas pocas
/// búsquedas gratis al día y cobra las demás en estrellas: **aquí nunca se paga** (`star_count` es
/// siempre 0, y sin gratis no se busca). Por `#etiqueta` no hay límite.
async fn buscar_publicaciones(m: &Arc<Modulo>, consulta: &str, desde: String) -> Result<FoundPosts, RpcError> {
    const PAGINA: i32 = 30;
    let limites = async |consulta: &str| {
        let r = functions::get_public_post_search_limits(consulta.into(), m.cliente()).await;
        r.map(|enums::PublicPostSearchLimits::PublicPostSearchLimits(l)| l).map_err(error_td)
    };
    let (mensajes, siguiente, quedan) = if es_etiqueta(consulta) {
        let r = functions::search_public_messages_by_tag(consulta.into(), desde, PAGINA, m.cliente()).await;
        let enums::FoundMessages::FoundMessages(f) = r.map_err(error_td)?;
        (f.messages, f.next_offset, None)
    } else {
        let antes = limites(consulta).await?;
        let agotadas = antes.remaining_free_query_count <= 0 && !antes.is_current_query_free;
        if consulta.is_empty() || agotadas {
            let exceeded = agotadas && !consulta.is_empty();
            return Ok(FoundPosts { limits: Some(limites_de(&antes)), exceeded, ..FoundPosts::default() });
        }
        let r = functions::search_public_posts(consulta.into(), desde, PAGINA, 0, m.cliente()).await;
        let enums::FoundPublicPosts::FoundPublicPosts(f) = r.map_err(error_td)?;
        let quedan = f.search_limits.as_ref().unwrap_or(&antes);
        if f.are_limits_exceeded {
            return Ok(FoundPosts { limits: Some(limites_de(quedan)), exceeded: true, ..FoundPosts::default() });
        }
        (f.messages, f.next_offset, Some(limites_de(quedan)))
    };
    // Los canales llegan como actualizaciones, antes que la respuesta.
    m.barrera().await;
    let mut canales: HashMap<i64, Option<FoundChat>> = HashMap::new();
    let mut albumes = std::collections::HashSet::new();
    let mut posts = Vec::new();
    for x in mensajes {
        // De un álbum, solo una.
        if x.media_album_id != 0 && !albumes.insert((x.chat_id, x.media_album_id)) {
            continue;
        }
        if let std::collections::hash_map::Entry::Vacant(hueco) = canales.entry(x.chat_id) {
            hueco.insert(encontrado(m, x.chat_id).await);
        }
        if let Some(Some(chat)) = canales.get(&x.chat_id) {
            posts.push(FoundPost { chat: chat.clone(), message: convertido(&m.estado(), &x) });
        }
    }
    let next_offset = Some(siguiente).filter(|s| !s.is_empty());
    Ok(FoundPosts { posts, next_offset, limits: quedan, exceeded: false })
}

/// Busca en los mensajes de tus chats (no en los secretos, que solo están en el dispositivo).
async fn buscar_mensajes(m: &Arc<Modulo>, p: &SearchMessagesParams) -> Result<FoundMessages, RpcError> {
    const PAGINA: i32 = 50;
    let consulta = p.query.trim();
    if consulta.is_empty() {
        return Ok(FoundMessages::default());
    }
    let (mensajes, siguiente) = if let Some(chat) = &p.chat_id {
        let desde = if p.offset.is_empty() { 0 } else { id_numerico(&p.offset)? };
        let chat = id_numerico(chat)?;
        let r = functions::search_chat_messages(chat, None, consulta.into(), None, desde, 0, PAGINA, None, m.cliente())
            .await;
        let enums::FoundChatMessages::FoundChatMessages(f) = r.map_err(error_td)?;
        (f.messages, (f.next_from_message_id != 0).then(|| f.next_from_message_id.to_string()))
    } else {
        let desde = p.offset.clone();
        let r = functions::search_messages(None, consulta.into(), desde, PAGINA, None, None, 0, 0, m.cliente()).await;
        let enums::FoundMessages::FoundMessages(f) = r.map_err(error_td)?;
        (f.messages, Some(f.next_offset).filter(|s| !s.is_empty()))
    };
    m.barrera().await;
    let mut chats: HashMap<i64, Option<ChatSummary>> = HashMap::new();
    let mut messages = Vec::new();
    for x in mensajes {
        if let std::collections::hash_map::Entry::Vacant(hueco) = chats.entry(x.chat_id) {
            hueco.insert(encontrado(m, x.chat_id).await.map(|e| e.chat));
        }
        if let Some(Some(chat)) = chats.get(&x.chat_id) {
            messages.push(FoundMessage { chat: chat.clone(), message: convertido(&m.estado(), &x) });
        }
    }
    Ok(FoundMessages { messages, next_offset: siguiente })
}

/// Una sola `#etiqueta` (o `$ETIQUETA`), sin más palabras.
fn es_etiqueta(consulta: &str) -> bool {
    consulta
        .strip_prefix(['#', '$'])
        .is_some_and(|t| !t.is_empty() && t.chars().all(|c| c.is_alphanumeric() || c == '_'))
}

fn limites_de(l: &types::PublicPostSearchLimits) -> PostSearchLimits {
    let n = |x: i32| u32::try_from(x).unwrap_or(0);
    PostSearchLimits {
        daily: n(l.daily_free_query_count),
        remaining: n(l.remaining_free_query_count),
        next_in: n(l.next_free_query_in),
    }
}

async fn encontrado(m: &Arc<Modulo>, id: i64) -> Option<FoundChat> {
    let (mut chat, grupo, usuario, en_lista) = {
        let estado = m.estado();
        let c = estado.chats.get(&id).filter(|c| !c.secreto)?;
        (resumen(id, c, &estado.silencio_ambito), c.grupo, c.usuario, c.orden > 0)
    };
    chat.not_joined = !en_lista;
    let mut mensuales = None;
    let (nombres, marcas) = match (grupo, usuario) {
        (Some((true, g)), _) => {
            let enums::Supergroup::Supergroup(s) = functions::get_supergroup(g, m.cliente()).await.ok()?;
            chat.members = chat.members.or(u32::try_from(s.member_count).ok().filter(|n| *n > 0));
            chat.not_joined = matches!(s.status, enums::ChatMemberStatus::Left | enums::ChatMemberStatus::Banned(_));
            (s.usernames, s.verification_status)
        }
        (_, Some(u)) => {
            let enums::User::User(u) = functions::get_user(u, m.cliente()).await.ok()?;
            if let enums::UserType::Bot(b) = &u.r#type {
                mensuales = u32::try_from(b.active_user_count).ok().filter(|n| *n > 0);
            }
            (u.usernames, u.verification_status)
        }
        _ => (None, None),
    };
    let marcas = marcas.as_ref();
    Some(FoundChat {
        chat,
        username: nombres.and_then(|n| n.active_usernames.into_iter().next()),
        monthly_users: mensuales,
        verified: marcas.is_some_and(|v| v.is_verified),
        suspicious: marcas.is_some_and(|v| v.is_scam || v.is_fake),
        invite: None,
        needs_approval: false,
        description: None,
    })
}

/// Eventos de presencia de los chats individuales de la lista principal que cumplen `filtro`
/// (sin el propio: «Mensajes guardados»).
fn presencias_de(estado: &Estado, filtro: impl Fn(i64, &Chat) -> bool) -> Vec<PresenceEvent> {
    estado
        .chats
        .iter()
        .filter(|(id, c)| c.orden > 0 && matches!(c.tipo, ChatKind::Direct) && filtro(**id, c))
        .filter_map(|(id, c)| {
            let usuario = c.usuario.filter(|u| Some(*u) != estado.yo)?;
            let status = *estado.presencias.get(&usuario)?;
            Some(PresenceEvent { chat_id: id.to_string(), status })
        })
        .collect()
}

/// La presencia de Telegram en el modelo común.
fn presencia(estado: &enums::UserStatus) -> PresenceStatus {
    use enums::UserStatus as S;
    match estado {
        S::Online(o) => PresenceStatus::Online { expires: Some(i64::from(o.expires)) },
        S::Offline(o) => PresenceStatus::Offline { last_seen: Some(i64::from(o.was_online)) },
        S::Recently(_) => PresenceStatus::Recently,
        S::LastWeek(_) => PresenceStatus::LastWeek,
        S::LastMonth(_) => PresenceStatus::LastMonth,
        S::Empty => PresenceStatus::Unknown,
    }
}

/// Ámbito de los avisos de Telegram: 0 chats privados, 1 grupos, 2 canales.
fn ambito(tipo: ChatKind) -> usize {
    match tipo {
        ChatKind::Direct | ChatKind::Bot => 0,
        ChatKind::Group => 1,
        ChatKind::Channel => 2,
    }
}

fn silencio_de(ajustes: &types::ChatNotificationSettings) -> Option<bool> {
    (!ajustes.use_default_mute_for).then_some(ajustes.mute_for > 0)
}

fn resumen(id: i64, c: &Chat, ambitos: &[bool; 3]) -> ChatSummary {
    ChatSummary {
        id: id.to_string(),
        title: c.titulo.clone(),
        kind: c.tipo,
        unread: c.no_leidos.max(0) as u32,
        last_message: c.ultimo.as_ref().map(|u| u.0.clone()),
        last_activity: c.ultimo.as_ref().map(|u| u.1),
        // Telegram solo cifra de extremo a extremo los chats secretos; el resto (también los
        // grupos y canales) va cifrado hasta sus servidores.
        encryption: Some(if c.secreto { Encryption::EndToEnd } else { Encryption::ClientServer }),
        muted: c.silencio.unwrap_or(ambitos[ambito(c.tipo)]),
        members: c.miembros,
        // Canales en los que no eres administrador y grupos en los que no te dejan escribir.
        read_only: c.grupo.is_some() && !c.puede_grupo.unwrap_or(c.permiso_basico),
        not_joined: false,
        comments: false,
        photo: c.foto.clone(),
    }
}

/// Los `limit` mensajes anteriores a `before` (o los últimos), en orden cronológico.
async fn historial(
    m: &Arc<Modulo>,
    p: &GetHistoryParams,
    hilo: Option<Hilo>,
) -> Result<Vec<proto::ChatMessage>, RpcError> {
    let chat = id_numerico(&p.chat_id)?;
    let mut desde = match &p.before {
        Some(id) => id_numerico(id)?,
        None => 0,
    };
    let limite = p.limit.clamp(1, 100) as usize;
    if let Some(centro) = &p.around {
        return alrededor(m, chat, id_numerico(centro)?, limite as i32, hilo).await;
    }
    let mut mensajes: Vec<types::Message> = Vec::new();
    // TDLib devuelve lo que tiene a mano (a veces un solo mensaje): se repite hasta tener bastantes.
    for _ in 0..8 {
        if mensajes.len() >= limite {
            break;
        }
        let faltan = (limite - mensajes.len()) as i32;
        let pagina = match hilo {
            Some(h) => functions::get_message_thread_history(chat, h.hilo, desde, 0, faltan, m.cliente()).await,
            None => functions::get_chat_history(chat, desde, 0, faltan, false, m.cliente()).await,
        };
        let enums::Messages::Messages(pagina) = pagina.map_err(error_td)?;
        let nuevos: Vec<types::Message> = pagina.messages.into_iter().flatten().collect();
        let Some(ultimo) = nuevos.last() else { break };
        desde = ultimo.id;
        mensajes.extend(nuevos);
    }
    // Antes del primer comentario, la publicación.
    if let Some(h) = hilo
        && mensajes.len() < limite
        && let Ok(enums::MessageThreadInfo::MessageThreadInfo(t)) =
            functions::get_message_thread(chat, h.hilo, m.cliente()).await
    {
        let mut raices = t.messages;
        raices.sort_by_key(|x| std::cmp::Reverse(x.id));
        raices.retain(|x| (desde == 0 || x.id < desde) && mensajes.iter().all(|y| y.id != x.id));
        mensajes.extend(raices);
    }
    mensajes.reverse();
    let estado = m.estado();
    Ok(mensajes.iter().map(|msg| convertido(&estado, msg)).collect())
}

/// Los mensajes de alrededor de `centro`: la mitad de delante y la mitad de detrás.
async fn alrededor(
    m: &Arc<Modulo>,
    chat: i64,
    centro: i64,
    limite: i32,
    hilo: Option<Hilo>,
) -> Result<Vec<proto::ChatMessage>, RpcError> {
    let mut mensajes: Vec<types::Message> = Vec::new();
    // TDLib contesta primero con lo que tiene a mano: se repite mientras vaya trayendo más.
    for _ in 0..4 {
        let pagina = match hilo {
            Some(h) => {
                functions::get_message_thread_history(chat, h.hilo, centro, -limite / 2, limite, m.cliente()).await
            }
            None => functions::get_chat_history(chat, centro, -limite / 2, limite, false, m.cliente()).await,
        };
        let enums::Messages::Messages(pagina) = pagina.map_err(error_td)?;
        let nuevos: Vec<types::Message> = pagina.messages.into_iter().flatten().collect();
        let mejora = nuevos.len() > mensajes.len();
        if mejora {
            mensajes = nuevos;
        }
        if !mejora || mensajes.len() >= limite as usize {
            break;
        }
    }
    mensajes.reverse();
    let estado = m.estado();
    Ok(mensajes.iter().map(|msg| convertido(&estado, msg)).collect())
}

async fn enviar_texto(m: &Arc<Modulo>, p: &SendTextParams, hilo: Option<Hilo>) -> Result<proto::ChatMessage, RpcError> {
    let contenido = enums::InputMessageContent::InputMessageText(types::InputMessageText {
        text: convertir::texto_tdlib(&p.text),
        link_preview_options: None,
        clear_draft: true,
    });
    let enviado = enviar(m, &p.chat_id, p.reply_to.as_deref(), hilo, contenido, ESPERA_ENVIO).await?;
    quitar_teclado_de_un_uso(m, id_numerico(&p.chat_id)?).await;
    Ok(enviado)
}

/// Los teclados de un solo uso se van al contestar: lo tiene que pedir la app.
async fn quitar_teclado_de_un_uso(m: &Modulo, chat: i64) {
    let Ok(enums::Chat::Chat(c)) = functions::get_chat(chat, m.cliente()).await else { return };
    if c.reply_markup_message_id == 0 {
        return;
    }
    let mensaje = functions::get_message(chat, c.reply_markup_message_id, m.cliente()).await;
    let Ok(enums::Message::Message(x)) = mensaje else { return };
    let de_un_uso = match x.reply_markup {
        Some(enums::ReplyMarkup::ShowKeyboard(k)) => k.one_time,
        Some(enums::ReplyMarkup::ForceReply(_)) => true,
        _ => false,
    };
    if de_un_uso {
        let _ = functions::delete_chat_reply_markup(chat, x.id, m.cliente()).await;
    }
}

/// Foto, documento, nota de voz… desde un fichero local (TDLib lo sube). Se espera más que con
/// un texto: la subida de un fichero grande tarda.
async fn enviar_medio(
    m: &Arc<Modulo>,
    p: &SendMediaParams,
    hilo: Option<Hilo>,
) -> Result<proto::ChatMessage, RpcError> {
    let fichero = enums::InputFile::Local(types::InputFileLocal { path: p.path.clone() });
    let pie = (!p.caption.text.is_empty()).then(|| convertir::texto_tdlib(&p.caption));
    let lado = |n: Option<u32>| n.unwrap_or(0).min(i32::MAX as u32) as i32;
    let duracion = p.duration.min(i32::MAX as u32) as i32;
    // TDLib acepta 0 × 0 en las medidas de la miniatura («si no se saben»).
    let miniatura = p.thumbnail.as_ref().map(|r| types::InputThumbnail {
        thumbnail: enums::InputFile::Local(types::InputFileLocal { path: r.clone() }),
        width: 0,
        height: 0,
    });
    let contenido = match p.kind {
        MediaKind::Photo => enums::InputMessageContent::InputMessagePhoto(types::InputMessagePhoto {
            photo: fichero,
            thumbnail: None,
            added_sticker_file_ids: Vec::new(),
            width: lado(p.width),
            height: lado(p.height),
            caption: pie,
            show_caption_above_media: false,
            self_destruct_type: None,
            has_spoiler: false,
        }),
        MediaKind::Voice => enums::InputMessageContent::InputMessageVoiceNote(types::InputMessageVoiceNote {
            voice_note: fichero,
            duration: duracion,
            waveform: p.waveform.as_deref().map(convertir::onda_tdlib).unwrap_or_default(),
            caption: pie,
            self_destruct_type: None,
        }),
        MediaKind::Video => enums::InputMessageContent::InputMessageVideo(types::InputMessageVideo {
            video: fichero,
            thumbnail: miniatura,
            cover: None,
            start_timestamp: 0,
            added_sticker_file_ids: Vec::new(),
            duration: duracion,
            width: lado(p.width),
            height: lado(p.height),
            supports_streaming: true,
            caption: pie,
            show_caption_above_media: false,
            self_destruct_type: None,
            has_spoiler: false,
        }),
        MediaKind::Audio => enums::InputMessageContent::InputMessageAudio(types::InputMessageAudio {
            audio: fichero,
            album_cover_thumbnail: None,
            duration: duracion,
            title: String::new(),
            performer: String::new(),
            caption: pie,
        }),
        MediaKind::Document => enums::InputMessageContent::InputMessageDocument(types::InputMessageDocument {
            document: fichero,
            thumbnail: None,
            disable_content_type_detection: false,
            caption: pie,
        }),
        MediaKind::Animation => enums::InputMessageContent::InputMessageAnimation(types::InputMessageAnimation {
            animation: fichero,
            thumbnail: miniatura,
            added_sticker_file_ids: Vec::new(),
            duration: duracion,
            width: lado(p.width),
            height: lado(p.height),
            caption: pie,
            show_caption_above_media: false,
            has_spoiler: false,
        }),
    };
    enviar(m, &p.chat_id, p.reply_to.as_deref(), hilo, contenido, ESPERA_SUBIDA).await
}

/// Las reacciones que se pueden poner a un mensaje: las de arriba del todo y las populares, sin
/// las que piden Premium ni las de emojis personalizados. Como mucho 12.
async fn reacciones_posibles(m: &Modulo, chat: i64, id: i64) -> Vec<String> {
    let Ok(enums::AvailableReactions::AvailableReactions(r)) =
        functions::get_message_available_reactions(chat, id, 8, m.cliente()).await
    else {
        return Vec::new();
    };
    emojis_de(&r)
}

/// Las reacciones con emoji que no piden Premium, sin repetir.
fn emojis_de(r: &types::AvailableReactions) -> Vec<String> {
    let mut emojis: Vec<String> = Vec::new();
    for x in r.top_reactions.iter().chain(&r.popular_reactions).chain(&r.recent_reactions) {
        if let (false, enums::ReactionType::Emoji(e)) = (x.needs_premium, &x.r#type)
            && !emojis.contains(&e.emoji)
        {
            emojis.push(e.emoji.clone());
        }
    }
    emojis.truncate(12);
    emojis
}

fn id_historia(chat: &str, id: &str) -> Result<(i64, i32), RpcError> {
    let id = i32::try_from(id_numerico(id)?).map_err(|_| RpcError::new(RpcError::INVALID_PARAMS, "id no válido"))?;
    Ok((id_numerico(chat)?, id))
}

/// Pide las listas de estados (la principal y la de los ocultos) y contesta con todos.
async fn lista_historias(m: &Arc<Modulo>) -> Vec<ChatStories> {
    for lista in [enums::StoryList::Main, enums::StoryList::Archive] {
        // Cada petición trae más; con un 404 ya están todos.
        for _ in 0..10 {
            if let Err(e) = functions::load_active_stories(lista.clone(), m.cliente()).await {
                if e.code != 404 {
                    eprintln!("[mod-telegram] no se pudieron pedir los estados: {}", e.message);
                }
                break;
            }
        }
    }
    m.barrera().await;
    let mut estado = m.estado();
    estado.historias_pedidas = true;
    let todas: Vec<ChatStories> = estado.historias.values().filter_map(|h| de_historias(&estado, h)).collect();
    let sin_lista = estado.historias.values().filter(|h| h.list.is_none()).count();
    let sin_chat = estado.historias.keys().filter(|c| !estado.chats.contains_key(c)).count();
    eprintln!(
        "[mod-telegram] estados: {} personas o canales, de {} recibidos ({sin_lista} fuera de las listas, {sin_chat} sin chat)",
        todas.len(),
        estado.historias.len()
    );
    todas
}

/// Los estados de un chat (`None`, si aún no se conoce). Los directos no se pueden ver en Zumby.
fn de_historias(estado: &Estado, h: &types::ChatActiveStories) -> Option<ChatStories> {
    let is_self = estado.yo == Some(h.chat_id);
    let chat = estado.chats.get(&h.chat_id)?;
    let stories = h.stories.iter().filter(|s| !s.is_live).map(|s| StoryItem {
        id: s.story_id.to_string(),
        date: i64::from(s.date),
        seen: s.story_id <= h.max_read_story_id,
    });
    Some(ChatStories {
        chat_id: h.chat_id.to_string(),
        title: chat.titulo.clone(),
        kind: chat.tipo,
        is_self,
        hidden: matches!(h.list, Some(enums::StoryList::Archive)),
        unlisted: h.list.is_none() && !is_self,
        stories: stories.collect(),
    })
}

async fn historia(m: &Arc<Modulo>, p: &StoryRef) -> Result<Story, RpcError> {
    let (chat, id) = id_historia(&p.chat_id, &p.story_id)?;
    let enums::Story::Story(h) = functions::get_story(chat, id, false, m.cliente()).await.map_err(error_td)?;
    let propia = m.estado().yo == Some(chat);
    let reactions = if propia {
        Vec::new()
    } else {
        match functions::get_story_available_reactions(8, m.cliente()).await {
            Ok(enums::AvailableReactions::AvailableReactions(r)) => emojis_de(&r),
            Err(_) => Vec::new(),
        }
    };
    Ok(convertir::historia(&h, reactions))
}

/// Al abrir la conversación de alguien que tiene estados y no está en las listas (no es un contacto).
async fn historias_del_chat(m: &Arc<Modulo>, chat: i64) {
    let faltan = {
        let estado = m.estado();
        let usuario = estado.chats.get(&chat).and_then(|c| c.usuario);
        usuario.is_some_and(|u| estado.usuarios_con_historias.contains(&u)) && !estado.historias.contains_key(&chat)
    };
    if !faltan {
        return;
    }
    match functions::get_chat_active_stories(chat, m.cliente()).await {
        Ok(enums::ChatActiveStories::ChatActiveStories(h)) => cambio_historias(m, h),
        Err(e) => eprintln!("[mod-telegram] no se pudieron pedir los estados de un chat: {}", e.message),
    }
}

/// Los estados propios se publican en el chat con uno mismo («Mensajes guardados»).
async fn chat_propio(m: &Arc<Modulo>) -> Result<i64, RpcError> {
    let yo = m.estado().yo.ok_or_else(|| RpcError::new(1000, "la cuenta no está vinculada"))?;
    let enums::Chat::Chat(c) = functions::create_private_chat(yo, false, m.cliente()).await.map_err(error_td)?;
    Ok(c.id)
}

async fn permiso_historia(m: &Arc<Modulo>) -> Result<StoryPermission, RpcError> {
    use enums::CanPostStoryResult as R;
    let chat = chat_propio(m).await?;
    let espera = |segundos: i32| match segundos / 3600 {
        h if h >= 48 => format!("Podrás publicar otro dentro de {} días.", h / 24),
        h => format!("Podrás publicar otro dentro de {} h.", h.max(1)),
    };
    let reason = match functions::can_post_story(chat, m.cliente()).await.map_err(error_td)? {
        R::Ok(_) => None,
        R::PremiumNeeded => Some("Telegram solo te deja publicar estados con Telegram Premium.".into()),
        R::BoostNeeded => Some("A este chat le faltan mejoras para publicar estados.".into()),
        R::ActiveStoryLimitExceeded => {
            Some("Ya tienes todos los estados que deja Telegram: elimina uno o espera a que caduque.".into())
        }
        R::WeeklyLimitExceeded(l) => {
            Some(format!("Has llegado al límite semanal de Telegram. {e}", e = espera(l.retry_after)))
        }
        R::MonthlyLimitExceeded(l) => {
            Some(format!("Has llegado al límite mensual de Telegram. {e}", e = espera(l.retry_after)))
        }
        R::LiveStoryIsActive(_) => Some("Tienes un directo en marcha.".into()),
    };
    let caption_max = match functions::get_option("story_caption_length_max".into(), m.cliente()).await {
        Ok(enums::OptionValue::Integer(n)) => n.value.try_into().ok(),
        _ => None,
    };
    Ok(StoryPermission { allowed: reason.is_none(), reason, caption_max, ..Default::default() })
}

/// Publica un estado de 24 horas y espera a que Telegram lo tenga.
/// Quién no puede ver el estado, o los únicos que pueden. TDLib se salta en silencio a quien no
/// conoce, y entonces lo vería alguien a quien se había quitado: antes se comprueban todos.
async fn personas(m: &Modulo, p: &PostStoryParams) -> Result<Vec<i64>, RpcError> {
    if p.audience == StoryAudience::Selected && p.people.is_empty() {
        return Err(RpcError::new(1000, "no has elegido quién puede verlo"));
    }
    if p.people.is_empty() || p.audience == StoryAudience::CloseFriends {
        return Ok(Vec::new());
    }
    // Para que TDLib los tenga a todos.
    functions::get_contacts(m.cliente()).await.map_err(error_td)?;
    let mut ids = Vec::new();
    for persona in &p.people {
        let id = id_numerico(persona)?;
        match functions::get_user(id, m.cliente()).await {
            Ok(enums::User::User(u)) if u.have_access => ids.push(id),
            _ => {
                return Err(RpcError::new(
                    1000,
                    "no se encuentra a alguien de los que has elegido; vuelve a elegir quién puede verlo",
                ));
            }
        }
    }
    Ok(ids)
}

async fn publicar_historia(m: &Arc<Modulo>, p: PostStoryParams) -> Result<(), RpcError> {
    let chat = chat_propio(m).await?;
    let personas = personas(m, &p).await?;
    let fichero = enums::InputFile::Local(types::InputFileLocal { path: p.path });
    let contenido = if p.video {
        enums::InputStoryContent::Video(types::InputStoryContentVideo {
            video: fichero,
            added_sticker_file_ids: Vec::new(),
            duration: f64::from(p.duration_ms) / 1000.0,
            cover_frame_timestamp: 0.0,
            is_animation: false,
        })
    } else {
        enums::InputStoryContent::Photo(types::InputStoryContentPhoto {
            photo: fichero,
            added_sticker_file_ids: Vec::new(),
        })
    };
    let quien = match p.audience {
        StoryAudience::Everyone => {
            enums::StoryPrivacySettings::Everyone(types::StoryPrivacySettingsEveryone { except_user_ids: personas })
        }
        StoryAudience::Contacts => {
            enums::StoryPrivacySettings::Contacts(types::StoryPrivacySettingsContacts { except_user_ids: personas })
        }
        StoryAudience::CloseFriends => enums::StoryPrivacySettings::CloseFriends,
        StoryAudience::Selected => {
            enums::StoryPrivacySettings::SelectedUsers(types::StoryPrivacySettingsSelectedUsers { user_ids: personas })
        }
    };
    let pie = (!p.caption.text.is_empty()).then(|| convertir::texto_tdlib(&p.caption));
    let enums::Story::Story(temporal) =
        functions::post_story(chat, contenido, None, pie, quien, Vec::new(), 86_400, None, false, false, m.cliente())
            .await
            .map_err(error_td)?;
    // Como en `esperar_envio`: la confirmación puede haber llegado ya.
    let rx = {
        let mut estado = m.estado();
        match estado.publicados.remove(&temporal.id) {
            Some(r) => Err(r),
            None => {
                let (tx, rx) = oneshot::channel();
                estado.publicando.insert(temporal.id, tx);
                Ok(rx)
            }
        }
    };
    let resultado = match rx {
        Err(ya) => ya,
        Ok(rx) => match tokio::time::timeout(ESPERA_SUBIDA, rx).await {
            Ok(Ok(r)) => r,
            _ => {
                m.estado().publicando.remove(&temporal.id);
                Err("el servidor no ha confirmado el estado".into())
            }
        },
    };
    resultado.map_err(|e| RpcError::new(1000, format!("Telegram: {e}")))
}

async fn espectadores(m: &Arc<Modulo>, p: StoryViewersParams) -> Result<StoryViewers, RpcError> {
    let id = i32::try_from(id_numerico(&p.story_id)?)
        .map_err(|_| RpcError::new(RpcError::INVALID_PARAMS, "id no válido"))?;
    let enums::StoryInteractions::StoryInteractions(pagina) =
        functions::get_story_interactions(id, String::new(), false, false, true, p.offset, 50, m.cliente())
            .await
            .map_err(error_td)?;
    let estado = m.estado();
    let viewers = pagina.interactions.into_iter().filter_map(|i| {
        // Quien lo ha reenviado sale otra vez; aquí, solo las visualizaciones.
        let enums::StoryInteractionType::View(v) = i.r#type else { return None };
        let name = match i.actor_id {
            enums::MessageSender::User(u) => estado.usuarios.get(&u.user_id).map(|(nombre, _)| nombre.clone()),
            enums::MessageSender::Chat(c) => estado.chats.get(&c.chat_id).map(|c| c.titulo.clone()),
        };
        let reaction = match v.chosen_reaction_type {
            Some(enums::ReactionType::Emoji(e)) => Some(e.emoji),
            _ => None,
        };
        Some(StoryViewer { name: name.unwrap_or_default(), date: i64::from(i.interaction_date), reaction })
    });
    Ok(StoryViewers {
        total: pagina.total_count.max(0) as u32,
        viewers: viewers.collect(),
        next_offset: pagina.next_offset,
    })
}

/// Cambia el texto de un mensaje propio o, si lleva multimedia, su pie.
async fn editar(m: &Arc<Modulo>, p: &EditParams) -> Result<proto::ChatMessage, RpcError> {
    let (chat, id) = (id_numerico(&p.chat_id)?, id_numerico(&p.message_id)?);
    let enums::Message::Message(actual) = functions::get_message(chat, id, m.cliente()).await.map_err(error_td)?;
    let texto = convertir::texto_tdlib(&p.text);
    let enums::Message::Message(editado) = match actual.content {
        enums::MessageContent::MessageText(_) => {
            let contenido = enums::InputMessageContent::InputMessageText(types::InputMessageText {
                text: texto,
                link_preview_options: None,
                clear_draft: false,
            });
            functions::edit_message_text(chat, id, contenido, m.cliente()).await
        }
        _ => functions::edit_message_caption(chat, id, Some(texto), false, m.cliente()).await,
    }
    .map_err(error_td)?;
    let estado = m.estado();
    Ok(convertido(&estado, &editado))
}

/// Manda el mensaje (con `respuesta`, como respuesta a ese) y espera a que el servidor lo
/// confirme.
async fn enviar(
    m: &Arc<Modulo>,
    chat_id: &str,
    respuesta: Option<&str>,
    hilo: Option<Hilo>,
    contenido: enums::InputMessageContent,
    espera: Duration,
) -> Result<proto::ChatMessage, RpcError> {
    let chat = id_numerico(chat_id)?;
    let responde = respuesta_a(respuesta)?;
    let enums::Message::Message(temporal) =
        functions::send_message(chat, tema(hilo), responde, None, contenido, m.cliente()).await.map_err(error_td)?;
    esperar_envio(m, temporal.id, espera).await
}

/// De quién es un mensaje reenviado.
fn origen(estado: &Estado, o: &enums::MessageOrigin) -> Option<String> {
    use enums::MessageOrigin as O;
    let de = |chat_id: i64| estado.chats.get(&chat_id).map(|c| c.titulo.clone());
    match o {
        O::User(u) => estado.usuarios.get(&u.sender_user_id).map(|(nombre, _)| nombre.clone()),
        O::HiddenUser(u) => Some(u.sender_name.clone()).filter(|n| !n.is_empty()),
        O::Chat(c) => de(c.sender_chat_id),
        O::Channel(c) => de(c.chat_id),
    }
}

/// Reenvía mensajes a otro chat y espera a que lleguen. Falla si no se puede ninguno.
async fn reenviar(m: &Arc<Modulo>, p: &ForwardParams) -> Result<Vec<proto::ChatMessage>, RpcError> {
    let (de, a) = (id_numerico(&p.chat_id)?, id_numerico(&p.to_chat_id)?);
    let mut ids = p.message_ids.iter().map(|id| id_numerico(id)).collect::<Result<Vec<_>, _>>()?;
    // TDLib los quiere en orden.
    ids.sort_unstable();
    ids.dedup();
    let enums::Messages::Messages(r) =
        functions::forward_messages(a, None, de, ids, None, false, false, m.cliente()).await.map_err(error_td)?;
    let (mut enviados, mut error) = (Vec::new(), RpcError::new(1000, "este mensaje no se puede reenviar"));
    for x in r.messages.into_iter().flatten() {
        match esperar_envio(m, x.id, ESPERA_ENVIO).await {
            Ok(x) => enviados.push(x),
            Err(e) => error = e,
        }
    }
    if enviados.is_empty() { Err(error) } else { Ok(enviados) }
}

/// ¿Has salido (o te han echado) de este grupo o canal? De los demás chats, o si no se sabe, no.
async fn ya_no_esta(m: &Modulo, chat: i64) -> bool {
    use enums::ChatMemberStatus::{Banned, Left};
    let Ok(enums::Chat::Chat(c)) = functions::get_chat(chat, m.cliente()).await else { return false };
    let estado = match c.r#type {
        enums::ChatType::Supergroup(g) => functions::get_supergroup(g.supergroup_id, m.cliente())
            .await
            .map(|enums::Supergroup::Supergroup(s)| s.status),
        enums::ChatType::BasicGroup(g) => functions::get_basic_group(g.basic_group_id, m.cliente())
            .await
            .map(|enums::BasicGroup::BasicGroup(b)| b.status),
        _ => return false,
    };
    matches!(estado, Ok(Left | Banned(_)))
}

fn tema(hilo: Option<Hilo>) -> Option<enums::MessageTopic> {
    hilo.map(|h| enums::MessageTopic::Thread(types::MessageTopicThread { message_thread_id: h.hilo }))
}

/// De qué comentarios es algo del grupo.
fn hilo_de(tema: Option<&enums::MessageTopic>) -> EnHilo {
    EnHilo::Solo(match tema {
        Some(enums::MessageTopic::Thread(t)) => Some(t.message_thread_id),
        _ => None,
    })
}

/// Busca los comentarios de una publicación de un canal y si se puede escribir en ellos.
async fn abrir_comentarios(m: &Arc<Modulo>, canal: i64, id: i64) -> Result<ChatSummary, RpcError> {
    let enums::MessageThreadInfo::MessageThreadInfo(t) =
        functions::get_message_thread(canal, id, m.cliente()).await.map_err(error_td)?;
    let hilo = Hilo { grupo: t.chat_id, hilo: t.message_thread_id };
    let enums::Chat::Chat(grupo) = functions::get_chat(t.chat_id, m.cliente()).await.map_err(error_td)?;
    let permiso = grupo.permissions.can_send_basic_messages;
    let mut puede = permiso;
    if let enums::ChatType::Supergroup(g) = grupo.r#type {
        let enums::Supergroup::Supergroup(s) =
            functions::get_supergroup(g.supergroup_id, m.cliente()).await.map_err(error_td)?;
        puede = match s.status {
            // Se puede comentar sin entrar en el grupo, salvo que lo pida.
            enums::ChatMemberStatus::Left => permiso && !s.join_to_send_messages,
            otro => puede_por_estado(&otro, false).unwrap_or(permiso),
        };
    }
    // Que estén los nombres del canal y del grupo.
    m.barrera().await;
    let mut estado = m.estado();
    estado.raices.insert(hilo, t.messages.iter().map(|x| x.id).collect());
    let (titulo, photo) = estado.chats.get(&canal).map_or((grupo.title, None), |c| (c.titulo.clone(), c.foto.clone()));
    Ok(ChatSummary {
        photo,
        encryption: Some(Encryption::ClientServer),
        read_only: !puede,
        ..ChatSummary::new(hilo.id(), titulo, ChatKind::Group)
    })
}

fn respuesta_a(id: Option<&str>) -> Result<Option<enums::InputMessageReplyTo>, RpcError> {
    let Some(id) = id else { return Ok(None) };
    Ok(Some(enums::InputMessageReplyTo::Message(types::InputMessageReplyToMessage {
        message_id: id_numerico(id)?,
        ..Default::default()
    })))
}

/// Espera a que el servidor confirme el mensaje `temporal`.
async fn esperar_envio(m: &Arc<Modulo>, temporal: i64, espera: Duration) -> Result<proto::ChatMessage, RpcError> {
    // El mensaje queda «enviándose» con un id temporal; el definitivo llega con
    // `updateMessageSendSucceeded`. Se espera para no guardar el mismo mensaje con dos ids.
    let rx = {
        let mut estado = m.estado();
        match estado.confirmados.remove(&temporal) {
            Some(r) => Err(r),
            None => {
                let (tx, rx) = oneshot::channel();
                estado.envios.insert(temporal, tx);
                Ok(rx)
            }
        }
    };
    let resultado = match rx {
        Err(ya) => ya,
        Ok(rx) => match tokio::time::timeout(espera, rx).await {
            Ok(Ok(r)) => r,
            _ => {
                m.estado().envios.remove(&temporal);
                Err("el servidor no ha confirmado el envío".into())
            }
        },
    };
    let enviado = resultado.map_err(|e| RpcError::new(1000, format!("Telegram: {e}")))?;
    let estado = m.estado();
    Ok(convertido(&estado, &enviado))
}

/// Participantes que se piden de un supergrupo.
const PARTICIPANTES: i32 = 50;

/// Lo que se espera a que conteste un bot al pulsar un botón (Telegram corta antes, normalmente).
const ESPERA_BOT: Duration = Duration::from_secs(30);

/// Pulsa un botón de un bot. Los datos del botón se leen del mensaje de ahora: si el bot lo ha
/// cambiado mientras tanto, en ese sitio puede haber otro, y entonces no se pulsa.
async fn pulsar_boton(m: &Arc<Modulo>, p: &PressButtonParams) -> Result<PressButtonResult, RpcError> {
    let (chat, id) = (id_numerico(&p.chat_id)?, id_numerico(&p.message_id)?);
    let enums::Message::Message(mensaje) = functions::get_message(chat, id, m.cliente()).await.map_err(error_td)?;
    let boton = match mensaje.reply_markup {
        Some(enums::ReplyMarkup::InlineKeyboard(k)) => {
            k.rows.into_iter().nth(p.row as usize).and_then(|f| f.into_iter().nth(p.column as usize))
        }
        _ => None,
    };
    let c = match boton.filter(|b| b.text == p.text).map(|b| b.r#type) {
        Some(enums::InlineKeyboardButtonType::Callback(c)) => c,
        // Buscar con el bot: lo que hay que escribir es «@bot » y lo que traiga el botón.
        Some(enums::InlineKeyboardButtonType::SwitchInline(s)) => {
            let bot = match &mensaje.sender_id {
                _ if mensaje.via_bot_user_id != 0 => mensaje.via_bot_user_id,
                enums::MessageSender::User(u) => u.user_id,
                enums::MessageSender::Chat(_) => 0,
            };
            let enums::User::User(u) = functions::get_user(bot, m.cliente()).await.map_err(error_td)?;
            let nombre = u.usernames.and_then(|n| n.active_usernames.into_iter().next());
            let nombre = nombre.ok_or_else(|| RpcError::new(1000, "el bot no tiene nombre de usuario"))?;
            return Ok(PressButtonResult { compose: Some(format!("@{nombre} {}", s.query)), ..Default::default() });
        }
        _ => return Err(RpcError::new(RpcError::INVALID_PARAMS, "ese botón ya no está")),
    };
    let datos = enums::CallbackQueryPayload::Data(types::CallbackQueryPayloadData { data: c.data });
    let respuesta = functions::get_callback_query_answer(chat, id, datos, m.cliente());
    match tokio::time::timeout(ESPERA_BOT, respuesta).await {
        Ok(Ok(enums::CallbackQueryAnswer::CallbackQueryAnswer(r))) => Ok(PressButtonResult {
            text: Some(r.text).filter(|t| !t.is_empty()),
            alert: r.show_alert,
            url: Some(r.url).filter(|u| !u.is_empty()),
            compose: None,
        }),
        // 502: el bot no contesta (muchos no lo hacen, pero hacen lo pedido).
        Ok(Err(e)) if e.code == 502 => Ok(PressButtonResult::default()),
        Ok(Err(e)) => Err(error_td(e)),
        Err(_) => Ok(PressButtonResult::default()),
    }
}

/// El bot que busca con ese nombre de usuario, si lo es.
async fn buscador(m: &Modulo, nombre: &str) -> Option<i64> {
    let nombre = nombre.to_lowercase();
    if let Some(b) = m.estado().buscadores.get(&nombre) {
        return *b;
    }
    match functions::search_public_chat(nombre.clone(), m.cliente()).await {
        // El usuario llega antes, con `updateUser`: se espera a procesarlo.
        Ok(_) => m.barrera().await,
        // 400: no existe. Con otro error (sin red…) se vuelve a preguntar la próxima vez.
        Err(e) if e.code != 400 => return None,
        Err(_) => {}
    }
    *m.estado().buscadores.entry(nombre).or_insert(None)
}

/// Busca con un bot (`@bot texto`).
async fn buscar_con_bot(m: &Modulo, p: &InlineQueryParams) -> Result<InlineResults, RpcError> {
    let chat = id_numerico(&p.chat_id)?;
    let Some(bot) = buscador(m, &p.bot).await else { return Ok(InlineResults::default()) };
    let enums::InlineQueryResults::InlineQueryResults(r) =
        functions::get_inline_query_results(bot, chat, None, p.query.clone(), p.offset.clone(), m.cliente())
            .await
            .map_err(error_td)?;
    Ok(InlineResults {
        query_id: r.inline_query_id.to_string(),
        results: r.results.iter().map(convertir::encontrado).collect(),
        next_offset: r.next_offset,
    })
}

async fn enviar_encontrado(
    m: &Arc<Modulo>,
    p: &SendInlineResultParams,
    hilo: Option<Hilo>,
) -> Result<proto::ChatMessage, RpcError> {
    let (chat, consulta) = (id_numerico(&p.chat_id)?, id_numerico(&p.query_id)?);
    let responde = respuesta_a(p.reply_to.as_deref())?;
    let resultado = p.result_id.clone();
    let enums::Message::Message(temporal) = functions::send_inline_query_result_message(
        chat,
        tema(hilo),
        responde,
        None,
        consulta,
        resultado,
        false,
        m.cliente(),
    )
    .await
    .map_err(error_td)?;
    esperar_envio(m, temporal.id, ESPERA_ENVIO).await
}

/// El teclado que hay en un chat: el del mensaje que dice TDLib (0, ninguno).
async fn teclado_de(m: &Modulo, chat: i64, mensaje: i64) -> Option<BotKeyboard> {
    if mensaje == 0 {
        return None;
    }
    let enums::Message::Message(x) = functions::get_message(chat, mensaje, m.cliente()).await.ok()?;
    let teclado = convertir::teclado(x.reply_markup.as_ref())?;
    Some(BotKeyboard { message_id: Some(mensaje.to_string()), ..teclado })
}

/// Participantes (y descripción) de un grupo; de un chat individual, la bio.
/// Marca publicaciones de un canal como vistas y devuelve las visualizaciones que tienen. Después,
/// con el chat abierto, TDLib avisa de los cambios (`updateMessageInteractionInfo`).
async fn ver_publicaciones(m: &Modulo, p: &ViewMessagesParams) -> Result<Vec<MessageViews>, RpcError> {
    let chat = id_numerico(&p.chat_id)?;
    let ids = p.message_ids.iter().map(|id| id_numerico(id)).collect::<Result<Vec<_>, _>>()?;
    let origen = Some(enums::MessageSource::ChatHistory);
    functions::view_messages(chat, ids.clone(), origen, false, m.cliente()).await.map_err(error_td)?;
    let enums::Messages::Messages(lista) = functions::get_messages(chat, ids, m.cliente()).await.map_err(error_td)?;
    Ok(lista
        .messages
        .iter()
        .flatten()
        .filter_map(|x| {
            Some(MessageViews {
                message_id: x.id.to_string(),
                views: convertir::vistas(x)?,
                comments: convertir::comentarios(x.interaction_info.as_ref()),
            })
        })
        .collect())
}

/// Silencia un chat (para siempre o los `segundos` que sean) o deja de silenciarlo; el resto de sus
/// ajustes no cambia. TDLib avisa cuando se acaba.
async fn silenciar(m: &Modulo, chat: i64, silenciado: bool, segundos: Option<u32>) -> Result<(), RpcError> {
    let enums::Chat::Chat(c) = functions::get_chat(chat, m.cliente()).await.map_err(error_td)?;
    let ajustes = types::ChatNotificationSettings {
        use_default_mute_for: false,
        mute_for: if silenciado { segundos.map_or(i32::MAX, |s| s.min(i32::MAX as u32) as i32) } else { 0 },
        ..c.notification_settings
    };
    functions::set_chat_notification_settings(chat, ajustes, m.cliente()).await.map_err(error_td)
}

/// Tus contactos de Telegram. El chat con cada uno tiene su mismo id.
async fn agenda(m: &Modulo) -> Result<Vec<ContactCard>, RpcError> {
    let enums::Users::Users(u) = functions::get_contacts(m.cliente()).await.map_err(error_td)?;
    let mut lista = Vec::new();
    for id in u.user_ids {
        // TDLib ya los tiene: no pregunta al servidor.
        let Ok(enums::User::User(u)) = functions::get_user(id, m.cliente()).await else { continue };
        let name = format!("{} {}", u.first_name, u.last_name).trim().to_string();
        if name.is_empty() {
            continue;
        }
        let phones = Some(&u.phone_number).filter(|t| !t.is_empty()).map(|t| convertir::telefono(t));
        lista.push(ContactCard {
            id: Some(id.to_string()),
            name,
            phones: phones.into_iter().collect(),
            ..Default::default()
        });
    }
    Ok(lista)
}

/// Si se pueden enviar encuestas a un chat, y cómo: en los grupos y canales, con permiso; entre
/// personas Telegram no las admite, solo con los bots y en «Mensajes guardados».
async fn encuestas_de(m: &Modulo, c: &types::Chat) -> Option<PollLimits> {
    use enums::ChatMemberStatus as S;
    let por_estado = |s: &S, canal: bool| match s {
        S::Restricted(r) => !canal && r.permissions.can_send_polls,
        S::Member(_) => !canal && c.permissions.can_send_polls,
        otro => puede_por_estado(otro, canal).unwrap_or(false),
    };
    let (puede, canal) = match &c.r#type {
        enums::ChatType::Private(u) => {
            let estado = m.estado();
            let bot = estado.usuarios.get(&u.user_id).is_some_and(|u| u.1);
            (bot || estado.yo == Some(u.user_id), false)
        }
        enums::ChatType::Secret(_) => (false, false),
        enums::ChatType::BasicGroup(g) => {
            let enums::BasicGroup::BasicGroup(b) =
                functions::get_basic_group(g.basic_group_id, m.cliente()).await.ok()?;
            (por_estado(&b.status, false), false)
        }
        enums::ChatType::Supergroup(g) => {
            let enums::Supergroup::Supergroup(s) =
                functions::get_supergroup(g.supergroup_id, m.cliente()).await.ok()?;
            (por_estado(&s.status, g.is_channel), g.is_channel)
        }
    };
    if !puede {
        return None;
    }
    let maximo = match functions::get_option("poll_answer_count_max".into(), m.cliente()).await {
        Ok(enums::OptionValue::Integer(n)) if n.value >= 2 => n.value as u32,
        _ => 10,
    };
    Some(PollLimits {
        options: maximo,
        question_length: 255,
        option_length: 100,
        anonymity: if canal { PollAnonymity::Always } else { PollAnonymity::Optional },
    })
}

async fn info_chat(m: &Arc<Modulo>, chat: i64) -> Result<ChatInfo, RpcError> {
    let enums::Chat::Chat(c) = functions::get_chat(chat, m.cliente()).await.map_err(error_td)?;
    let mut info = ChatInfo {
        keyboard: teclado_de(m, chat, c.reply_markup_message_id).await,
        polls: encuestas_de(m, &c).await,
        ..ChatInfo::default()
    };
    let miembros = match c.r#type {
        enums::ChatType::BasicGroup(g) => {
            let enums::BasicGroupFullInfo::BasicGroupFullInfo(i) =
                functions::get_basic_group_full_info(g.basic_group_id, m.cliente()).await.map_err(error_td)?;
            info.member_count = Some(i.members.len() as u32);
            if let Ok(enums::BasicGroup::BasicGroup(b)) =
                functions::get_basic_group(g.basic_group_id, m.cliente()).await
            {
                info.is_owner = matches!(b.status, enums::ChatMemberStatus::Creator(_));
            }
            info.description = Some(i.description).filter(|d| !d.is_empty());
            info.group_bots = bots_de_grupo(m, i.bot_commands).await;
            i.members
        }
        enums::ChatType::Supergroup(g) => {
            let enums::Supergroup::Supergroup(s) =
                functions::get_supergroup(g.supergroup_id, m.cliente()).await.map_err(error_td)?;
            info.member_count = u32::try_from(s.member_count).ok().filter(|n| *n > 0);
            let nombre = s.usernames.as_ref().and_then(|n| n.active_usernames.first());
            info.is_owner = matches!(s.status, enums::ChatMemberStatus::Creator(_));
            info.link = nombre.map(|n| format!("https://t.me/{n}"));
            if let Ok(enums::SupergroupFullInfo::SupergroupFullInfo(i)) =
                functions::get_supergroup_full_info(g.supergroup_id, m.cliente()).await
            {
                if !g.is_channel {
                    info.group_bots = bots_de_grupo(m, i.bot_commands).await;
                }
                info.description = Some(i.description).filter(|d| !d.is_empty());
                info.member_count = info.member_count.or(u32::try_from(i.member_count).ok().filter(|n| *n > 0));
            }
            // En los canales y en algunos grupos la lista no se puede ver: se deja vacía. En los
            // grandes no se pide: la app solo muestra el total.
            if g.is_channel || s.member_count > PARTICIPANTES {
                Vec::new()
            } else {
                match functions::get_supergroup_members(
                    g.supergroup_id,
                    Some(enums::SupergroupMembersFilter::Recent),
                    0,
                    PARTICIPANTES,
                    m.cliente(),
                )
                .await
                {
                    Ok(enums::ChatMembers::ChatMembers(lista)) => {
                        if info.member_count.is_none() {
                            info.member_count = u32::try_from(lista.total_count).ok();
                        }
                        lista.members
                    }
                    Err(_) => Vec::new(),
                }
            }
        }
        enums::ChatType::Private(u) => {
            // De un contacto, su bio (el "mensaje personal" del mockup, §5).
            if let Ok(enums::UserFullInfo::UserFullInfo(i)) =
                functions::get_user_full_info(u.user_id, m.cliente()).await
            {
                info.description = i.bio.map(|b| b.text).filter(|b| !b.is_empty());
                if let Some(b) = i.bot_info {
                    info.description = Some(b.short_description).filter(|d| !d.is_empty());
                    let enums::User::User(usuario) =
                        functions::get_user(u.user_id, m.cliente()).await.map_err(error_td)?;
                    info.bot = Some(BotInfo {
                        web_app: miniapps::boton(b.menu_button.as_ref(), &usuario.r#type),
                        username: usuario.usernames.and_then(|n| n.active_usernames.into_iter().next()),
                        commands: b.commands.into_iter().map(comando).collect(),
                    });
                }
            }
            Vec::new()
        }
        _ => Vec::new(),
    };
    // TDLib manda los usuarios (updateUser) antes que la respuesta: se espera a procesarlos.
    m.barrera().await;
    let estado = m.estado();
    let yo = estado.yo.map(|yo| yo.to_string());
    info.members = miembros
        .iter()
        .filter_map(|miembro| {
            let (id, nombre) = remitente(&estado, &miembro.member_id);
            let is_self = yo.as_deref() == Some(id.as_str());
            let photo = match &miembro.member_id {
                enums::MessageSender::User(u) => estado.fotos.get(&u.user_id).cloned(),
                enums::MessageSender::Chat(c) => estado.chats.get(&c.chat_id).and_then(|c| c.foto.clone()),
            };
            Some(ChatMemberInfo { id, name: nombre?, is_self, photo })
        })
        .collect();
    Ok(info)
}

fn comando(c: types::BotCommand) -> BotCommand {
    BotCommand { command: c.command, description: c.description }
}

/// Los bots de un grupo que tienen comandos, con su nombre de usuario.
async fn bots_de_grupo(m: &Modulo, bots: Vec<types::BotCommands>) -> Vec<BotInfo> {
    let mut lista = Vec::new();
    for b in bots.into_iter().filter(|b| !b.commands.is_empty()).take(10) {
        let Ok(enums::User::User(u)) = functions::get_user(b.bot_user_id, m.cliente()).await else { continue };
        let username = u.usernames.and_then(|n| n.active_usernames.into_iter().next());
        lista.push(BotInfo { username, commands: b.commands.into_iter().map(comando).collect(), web_app: None });
    }
    lista
}

fn remitente(estado: &Estado, r: &enums::MessageSender) -> (String, Option<String>) {
    match r {
        enums::MessageSender::User(u) => {
            (u.user_id.to_string(), estado.usuarios.get(&u.user_id).map(|(nombre, _)| nombre.clone()))
        }
        enums::MessageSender::Chat(c) => {
            (c.chat_id.to_string(), estado.chats.get(&c.chat_id).map(|chat| chat.titulo.clone()))
        }
    }
}

// ───────────────────────────── Actualizaciones de TDLib ─────────────────────────────

fn atender_update(m: &Arc<Modulo>, update: enums::Update) {
    use enums::Update as U;
    match update {
        U::AuthorizationState(a) => cambio_autorizacion(m, a.authorization_state),
        U::User(u) => {
            let u = u.user;
            let nombre = format!("{} {}", u.first_name, u.last_name).trim().to_string();
            let nombre = if nombre.is_empty() { "Cuenta eliminada".to_string() } else { nombre };
            let bot = matches!(u.r#type, enums::UserType::Bot(_));
            let mut estado = m.estado();
            if let enums::UserType::Bot(b) = &u.r#type {
                for nombre in u.usernames.iter().flat_map(|n| &n.active_usernames) {
                    estado.buscadores.insert(nombre.to_lowercase(), b.is_inline.then_some(u.id));
                }
            }
            estado.usuarios.insert(u.id, (nombre, bot));
            if u.active_story_state.is_some() {
                estado.usuarios_con_historias.insert(u.id);
            } else {
                estado.usuarios_con_historias.remove(&u.id);
            }
            estado.presencias.insert(u.id, presencia(&u.status));
            let foto = foto_de_usuario(&u);
            match &foto {
                Some(f) => estado.fotos.insert(u.id, f.clone()),
                None => estado.fotos.remove(&u.id),
            };
            let soy_yo = estado.yo == Some(u.id);
            drop(estado);
            if soy_yo {
                cambio_perfil(m, |p| p.photo = foto);
            }
        }
        U::UserFullInfo(u) if m.estado().yo == Some(u.user_id) => {
            cambio_perfil(m, |p| p.about = Some(u.user_full_info.bio.map(|b| b.text).unwrap_or_default()));
        }
        U::ChatActiveStories(u) => cambio_historias(m, u.active_stories),
        U::StoryPostSucceeded(u) => confirmar_historia(m, u.old_story_id, Ok(())),
        U::StoryPostFailed(u) => confirmar_historia(m, u.story.id, Err(u.error.message)),
        U::UserStatus(u) => {
            let eventos = {
                let mut estado = m.estado();
                let nueva = presencia(&u.status);
                let antes = estado.presencias.insert(u.user_id, nueva);
                if !estado.lista_cargada || antes == Some(nueva) {
                    return;
                }
                presencias_de(&estado, |_, c| c.usuario == Some(u.user_id))
            };
            for evento in eventos {
                m.salida.evento(events::PRESENCE, evento);
            }
        }
        U::NewChat(n) => {
            let c = n.chat;
            let mut estado = m.estado();
            let tipo = match &c.r#type {
                enums::ChatType::Private(p) if estado.usuarios.get(&p.user_id).is_some_and(|u| u.1) => ChatKind::Bot,
                enums::ChatType::Private(_) | enums::ChatType::Secret(_) => ChatKind::Direct,
                enums::ChatType::BasicGroup(_) => ChatKind::Group,
                enums::ChatType::Supergroup(s) if s.is_channel => ChatKind::Channel,
                enums::ChatType::Supergroup(_) => ChatKind::Group,
            };
            let grupo = match &c.r#type {
                enums::ChatType::BasicGroup(g) => Some((false, g.basic_group_id)),
                enums::ChatType::Supergroup(g) => Some((true, g.supergroup_id)),
                _ => None,
            };
            let chat = Chat {
                miembros: grupo.and_then(|g| estado.miembros.get(&g).copied()),
                permiso_basico: c.permissions.can_send_basic_messages,
                puede_grupo: grupo.and_then(|g| estado.puede_grupo.get(&g).copied().flatten()),
                grupo,
                usuario: match &c.r#type {
                    enums::ChatType::Private(p) => Some(p.user_id),
                    enums::ChatType::Secret(s) => Some(s.user_id),
                    _ => None,
                },
                secreto: matches!(c.r#type, enums::ChatType::Secret(_)),
                silencio: silencio_de(&c.notification_settings),
                titulo: c.title,
                tipo,
                no_leidos: c.unread_count,
                ultimo: c.last_message.as_ref().map(ultimo_de),
                orden: orden_principal(&c.positions).unwrap_or(0),
                leido_salida: c.last_read_outbox_message_id,
                foto: foto_de_chat(c.photo.as_ref()),
            };
            estado.chats.insert(c.id, chat);
        }
        U::ChatPhoto(p) => cambio_chat(m, p.chat_id, |c| c.foto = foto_de_chat(p.photo.as_ref())),
        U::ChatTitle(t) => cambio_chat(m, t.chat_id, |c| c.titulo = t.title),
        U::BasicGroup(g) => {
            let clave = (false, g.basic_group.id);
            cambio_puede(m, clave, puede_por_estado(&g.basic_group.status, false));
            cambio_miembros(m, clave, g.basic_group.member_count);
        }
        U::Supergroup(g) => {
            let clave = (true, g.supergroup.id);
            cambio_puede(m, clave, puede_por_estado(&g.supergroup.status, g.supergroup.is_channel));
            cambio_miembros(m, clave, g.supergroup.member_count);
        }
        U::ChatPermissions(u) => {
            cambio_chat(m, u.chat_id, |c| c.permiso_basico = u.permissions.can_send_basic_messages);
        }
        U::SupergroupFullInfo(g) => cambio_miembros(m, (true, g.supergroup_id), g.supergroup_full_info.member_count),
        U::ChatNotificationSettings(u) => {
            cambio_chat(m, u.chat_id, |c| c.silencio = silencio_de(&u.notification_settings));
        }
        U::ScopeNotificationSettings(u) => {
            let i = match u.scope {
                enums::NotificationSettingsScope::PrivateChats => 0,
                enums::NotificationSettingsScope::GroupChats => 1,
                enums::NotificationSettingsScope::ChannelChats => 2,
            };
            m.estado().silencio_ambito[i] = u.notification_settings.mute_for > 0;
        }
        U::ChatLastMessage(u) => cambio_chat(m, u.chat_id, |c| {
            c.ultimo = u.last_message.as_ref().map(ultimo_de);
            if let Some(orden) = orden_principal(&u.positions) {
                c.orden = orden;
            }
        }),
        U::ChatPosition(p) => {
            if matches!(p.position.list, enums::ChatList::Main) {
                let antes = {
                    let mut estado = m.estado();
                    let cargada = estado.lista_cargada;
                    let Some(c) = estado.chats.get_mut(&p.chat_id) else { return };
                    let antes = std::mem::replace(&mut c.orden, p.position.order);
                    if !cargada {
                        return;
                    }
                    antes
                };
                match (antes > 0, p.position.order > 0) {
                    // Vuelve a la lista (o entra ahora).
                    (false, true) => cambio_chat(m, p.chat_id, |_| {}),
                    (true, false) if autorizado(m) => {
                        let evento = ChatRemovedEvent { chat_id: p.chat_id.to_string() };
                        m.salida.evento(events::CHAT_REMOVED, evento);
                    }
                    _ => {}
                }
            }
        }
        U::ChatReadInbox(r) => cambio_chat(m, r.chat_id, |c| c.no_leidos = r.unread_count),
        // Han leído tus mensajes hasta este (✓✓).
        U::ChatReadOutbox(r) => {
            if let Some(c) = m.estado().chats.get_mut(&r.chat_id) {
                c.leido_salida = c.leido_salida.max(r.last_read_outbox_message_id);
            }
            let evento = ReceiptEvent {
                chat_id: r.chat_id.to_string(),
                message_id: r.last_read_outbox_message_id.to_string(),
                status: MessageStatus::Read,
                up_to: true,
            };
            m.evento_de_chat(events::RECEIPT, r.chat_id, EnHilo::Cualquiera, evento);
        }
        U::NewMessage(n) => {
            // Los propios que se están enviando llegan al confirmarse (`MessageSendSucceeded`).
            if n.message.sending_state.is_some() || !autorizado(m) {
                return;
            }
            let mensaje = {
                let estado = m.estado();
                convertido(&estado, &n.message)
            };
            m.evento_de_chat(events::MESSAGE, n.message.chat_id, hilo_de(n.message.topic_id.as_ref()), mensaje);
        }
        U::MessageSendSucceeded(s) => confirmar_envio(m, s.old_message_id, Ok(s.message)),
        U::MessageSendFailed(f) => confirmar_envio(m, f.old_message_id, Err(f.error.message)),
        // Reacciones y, en los canales, visualizaciones; el núcleo descarta lo que no cambia.
        U::MessageInteractionInfo(u) => {
            let canal = m.estado().chats.get(&u.chat_id).is_some_and(|c| c.tipo == ChatKind::Channel);
            let vistas = u.interaction_info.as_ref().map_or(0, |i| i.view_count.max(0) as u32);
            if canal && vistas > 0 {
                let evento = MessageViewsEvent {
                    chat_id: u.chat_id.to_string(),
                    message_id: u.message_id.to_string(),
                    views: vistas,
                    comments: convertir::comentarios(u.interaction_info.as_ref()),
                };
                m.salida.evento(events::MESSAGE_VIEWS, evento);
            }
            let evento = MessageReactionsEvent {
                chat_id: u.chat_id.to_string(),
                message_id: u.message_id.to_string(),
                reactions: convertir::reacciones(u.interaction_info.as_ref()),
            };
            m.evento_de_chat(events::MESSAGE_REACTIONS, u.chat_id, EnHilo::Cualquiera, evento);
        }
        // Cambia el contenido: una edición, pero también la vista previa de un enlace, que llega
        // después de enviarlo. Que sea una edición lo dice `updateMessageEdited`.
        U::MessageContent(c) => {
            let evento = MessageEditedEvent {
                chat_id: c.chat_id.to_string(),
                message_id: c.message_id.to_string(),
                content: Some(convertir::contenido(&c.new_content)),
                edit_date: None,
                buttons: None,
            };
            m.evento_de_chat(events::MESSAGE_EDITED, c.chat_id, EnHilo::Cualquiera, evento);
        }
        // También cuando un bot cambia solo los botones (sin fecha de edición si no la cuenta).
        U::MessageEdited(e) => {
            let evento = MessageEditedEvent {
                chat_id: e.chat_id.to_string(),
                message_id: e.message_id.to_string(),
                content: None,
                edit_date: (e.edit_date > 0).then_some(i64::from(e.edit_date)),
                buttons: Some(convertir::botones(e.reply_markup.as_ref())),
            };
            m.evento_de_chat(events::MESSAGE_EDITED, e.chat_id, EnHilo::Cualquiera, evento);
        }
        // Un bot pone, cambia o quita su teclado.
        U::ChatReplyMarkup(u) => {
            let m = m.clone();
            tokio::spawn(async move {
                let keyboard = teclado_de(&m, u.chat_id, u.reply_markup_message_id).await;
                m.salida.evento(events::CHAT_KEYBOARD, ChatKeyboardEvent { chat_id: u.chat_id.to_string(), keyboard });
            });
        }
        U::DeleteMessages(d) if d.is_permanent && !d.from_cache => {
            let evento = MessageDeletedEvent {
                chat_id: d.chat_id.to_string(),
                message_ids: d.message_ids.iter().map(i64::to_string).collect(),
                gone: false,
            };
            m.evento_de_chat(events::MESSAGE_DELETED, d.chat_id, EnHilo::Cualquiera, evento);
        }
        U::ChatAction(a) => {
            use enums::ChatAction as A;
            let (typing, activity) = match a.action {
                A::Typing => (true, ChatActivity::Typing),
                A::RecordingVoiceNote => (true, ChatActivity::RecordingVoice),
                A::RecordingVideo | A::RecordingVideoNote => (true, ChatActivity::RecordingVideo),
                A::UploadingPhoto(_) => (true, ChatActivity::SendingPhoto),
                A::UploadingVideo(_) | A::UploadingVideoNote(_) => (true, ChatActivity::SendingVideo),
                A::UploadingVoiceNote(_) => (true, ChatActivity::SendingVoice),
                A::UploadingDocument(_) => (true, ChatActivity::SendingFile),
                A::ChoosingSticker => (true, ChatActivity::ChoosingSticker),
                A::Cancel => (false, ChatActivity::Typing),
                _ => return,
            };
            let (sender_id, sender_name) = remitente(&m.estado(), &a.sender_id);
            let evento = TypingEvent { chat_id: a.chat_id.to_string(), sender_id, sender_name, typing, activity };
            m.evento_de_chat(events::TYPING, a.chat_id, hilo_de(a.topic_id.as_ref()), evento);
        }
        _ => {}
    }
}

fn autorizado(m: &Modulo) -> bool {
    matches!(m.estado().autorizacion, Some(enums::AuthorizationState::Ready))
}

fn ultimo_de(msg: &types::Message) -> (String, i64, i64) {
    (convertir::vista_previa(&convertir::contenido(&msg.content)), i64::from(msg.date), msg.id)
}

fn orden_principal(posiciones: &[types::ChatPosition]) -> Option<i64> {
    posiciones.iter().find(|p| matches!(p.list, enums::ChatList::Main)).map(|p| p.order)
}

/// Si tu estado en un grupo o canal te deja escribir: `None` si depende de los permisos del
/// chat (miembro normal de un grupo).
fn puede_por_estado(estado: &enums::ChatMemberStatus, canal: bool) -> Option<bool> {
    use enums::ChatMemberStatus as S;
    match estado {
        S::Creator(_) => Some(true),
        // En un canal, solo los administradores con permiso para publicar.
        S::Administrator(a) => Some(!canal || a.rights.can_post_messages),
        S::Member(_) if canal => Some(false),
        S::Member(_) => None,
        S::Restricted(r) => Some(!canal && r.permissions.can_send_basic_messages),
        S::Left | S::Banned(_) => Some(false),
    }
}

/// Cambia tu estado en un grupo o canal (te hacen administrador, te restringen, sales…).
fn cambio_puede(m: &Modulo, grupo: (bool, i64), puede: Option<bool>) {
    let chats: Vec<i64> = {
        let mut estado = m.estado();
        if estado.puede_grupo.insert(grupo, puede) == Some(puede) {
            return;
        }
        estado.chats.iter().filter(|(_, c)| c.grupo == Some(grupo)).map(|(id, _)| *id).collect()
    };
    for id in chats {
        cambio_chat(m, id, |c| c.puede_grupo = puede);
    }
}

/// Llega el número de participantes de un grupo (0: Telegram no lo sabe; se ignora).
fn cambio_miembros(m: &Modulo, grupo: (bool, i64), numero: i32) {
    let Ok(numero) = u32::try_from(numero) else { return };
    if numero == 0 {
        return;
    }
    let chats: Vec<i64> = {
        let mut estado = m.estado();
        if estado.miembros.insert(grupo, numero) == Some(numero) {
            return;
        }
        estado.chats.iter().filter(|(_, c)| c.grupo == Some(grupo)).map(|(id, _)| *id).collect()
    };
    for id in chats {
        cambio_chat(m, id, |c| c.miembros = Some(numero));
    }
}

/// De los supergrupos de la lista, Telegram no siempre da el número de participantes con el
/// grupo: se pide su información completa, de uno en uno (sirve para el contador del Dock,
/// que puede no contar los grupos grandes). Llega con `updateSupergroupFullInfo`.
async fn pedir_miembros(m: Arc<Modulo>, supergrupos: Vec<i64>) {
    for id in supergrupos {
        if let Err(e) = functions::get_supergroup_full_info(id, m.cliente()).await {
            eprintln!("[mod-telegram] sin el número de participantes de un supergrupo: {}", e.message);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Cambia un chat y, si la lista ya se ha mandado, avisa al core.
/// Un mensaje de TDLib en el modelo común, con el estado de los propios (✓ o ✓✓).
fn convertido(estado: &Estado, msg: &types::Message) -> proto::ChatMessage {
    let mut mensaje = convertir::mensaje(msg, |r| remitente(estado, r));
    mensaje.status = estado_envio(estado, msg);
    mensaje.forwarded_from = msg.forward_info.as_ref().and_then(|f| origen(estado, &f.origin));
    mensaje
}

/// Telegram no distingue «entregado»: un mensaje propio está enviado (✓) o leído (✓✓), según
/// hasta dónde ha leído el otro (en los grupos, al menos uno). En los canales no se dice.
fn estado_envio(estado: &Estado, msg: &types::Message) -> Option<MessageStatus> {
    if !msg.is_outgoing {
        return None;
    }
    let chat = estado.chats.get(&msg.chat_id);
    if chat.is_some_and(|c| c.tipo == ChatKind::Channel) {
        return None;
    }
    match msg.sending_state {
        Some(enums::MessageSendingState::Pending(_)) => return Some(MessageStatus::Sending),
        Some(enums::MessageSendingState::Failed(_)) => return None,
        None => {}
    }
    let leido = chat.map_or(0, |c| c.leido_salida);
    Some(if msg.id <= leido { MessageStatus::Read } else { MessageStatus::Sent })
}

fn cambio_chat(m: &Modulo, id: i64, cambio: impl FnOnce(&mut Chat)) {
    let aviso = {
        let mut estado = m.estado();
        let cargada = estado.lista_cargada;
        let Some(chat) = estado.chats.get_mut(&id) else { return };
        cambio(chat);
        let chat = &estado.chats[&id];
        (cargada && chat.orden > 0).then(|| resumen(id, chat, &estado.silencio_ambito))
    };
    if let Some(resumen) = aviso {
        m.salida.evento(events::CHAT_UPDATED, resumen);
    }
}

fn cambio_historias(m: &Modulo, h: types::ChatActiveStories) {
    let mut estado = m.estado();
    let evento = estado.historias_pedidas.then(|| de_historias(&estado, &h)).flatten();
    if h.stories.is_empty() {
        estado.historias.remove(&h.chat_id);
    } else {
        estado.historias.insert(h.chat_id, h);
    }
    drop(estado);
    if let Some(evento) = evento {
        m.salida.evento(events::STORIES, evento);
    }
}

fn confirmar_historia(m: &Modulo, temporal: i32, resultado: Result<(), String>) {
    let mut estado = m.estado();
    match estado.publicando.remove(&temporal) {
        Some(tx) => {
            let _ = tx.send(resultado);
        }
        None => {
            estado.publicados.insert(temporal, resultado);
        }
    }
}

fn confirmar_envio(m: &Modulo, temporal: i64, resultado: Result<types::Message, String>) {
    let mut estado = m.estado();
    match estado.envios.remove(&temporal) {
        Some(tx) => {
            let _ = tx.send(resultado);
        }
        None => {
            estado.confirmados.insert(temporal, resultado);
        }
    }
}

fn cambio_autorizacion(m: &Arc<Modulo>, a: enums::AuthorizationState) {
    use enums::AuthorizationState as A;
    m.estado().autorizacion = Some(a.clone());
    match a {
        A::WaitTdlibParameters => {
            let m = m.clone();
            tokio::spawn(async move {
                if let Err(e) = poner_parametros(&m).await {
                    eprintln!("[mod-telegram] {e}");
                    // Sin parámetros no hay nada que hacer: el supervisor lo verá caer.
                    std::process::exit(2);
                }
            });
        }
        A::WaitPhoneNumber => {
            let pendiente = m.estado().telefono_pendiente.take();
            if let Some((numero, respuesta)) = pendiente {
                let m = m.clone();
                tokio::spawn(async move {
                    let r = functions::set_authentication_phone_number(numero, None, m.cliente()).await;
                    let _ = respuesta.send(r.map_err(error_td));
                });
                return;
            }
            m.salida.evento(events::LOGGED_OUT, json!({}));
            if m.estado().quiere_qr {
                let m = m.clone();
                tokio::spawn(async move {
                    if let Err(e) = pedir_qr(&m).await {
                        eprintln!("[mod-telegram] no se pudo pedir el QR: {}", e.message);
                    }
                });
            }
        }
        A::WaitOtherDeviceConfirmation(c) => m.salida.evento(events::QR_CODE, QrCodeEvent { data: c.link }),
        A::WaitPassword(p) => {
            let hint = (!p.password_hint.is_empty()).then_some(p.password_hint);
            m.estado().pista_contrasena = hint.clone();
            m.salida.evento(events::PASSWORD_NEEDED, PasswordNeededEvent { hint, retry: false });
        }
        A::Ready => {
            tokio::spawn(avisar_vinculada(m.clone()));
        }
        A::WaitCode(c) => {
            let info = c.code_info;
            use enums::AuthenticationCodeType as T;
            let (delivery, length) = match &info.r#type {
                T::TelegramMessage(t) => ("app", Some(t.length)),
                T::Sms(t) => ("sms", Some(t.length)),
                T::SmsWord(_) | T::SmsPhrase(_) => ("sms", None),
                T::Call(t) => ("call", Some(t.length)),
                T::FlashCall(_) | T::MissedCall(_) => ("call", None),
                _ => ("other", None),
            };
            let evento = CodeNeededEvent {
                phone_number: info.phone_number,
                delivery: delivery.into(),
                length: length.and_then(|l| u32::try_from(l).ok()),
                retry: false,
            };
            m.salida.evento(events::CODE_NEEDED, evento);
        }
        A::WaitEmailAddress(_) | A::WaitEmailCode(_) | A::WaitRegistration(_) => {
            eprintln!("[mod-telegram] Telegram pide un paso que Zumby aún no soporta (correo o registro)");
        }
        A::Closed if m.estado().telefono_pendiente.is_some() => {
            // Se ha cerrado el cliente del QR para vincular con el número: se crea otro.
            eprintln!("[mod-telegram] cliente nuevo para vincular con el número");
            let nuevo = tdlib_rs::create_client();
            m.cliente.store(nuevo, Ordering::SeqCst);
            m.estado().autorizacion = None;
            tokio::spawn(async move {
                // La primera petición arranca el cliente, que pedirá sus parámetros.
                let _ = functions::set_log_verbosity_level(1, nuevo).await;
            });
        }
        A::Closed => {
            // Tras desvincular (o un cierre de TDLib) se termina: el supervisor arranca un
            // proceso nuevo, que empezará sin sesión.
            eprintln!("[mod-telegram] TDLib cerrado");
            std::process::exit(0);
        }
        _ => {}
    }
}

async fn avisar_vinculada(m: Arc<Modulo>) {
    match functions::get_me(m.cliente()).await {
        Ok(enums::User::User(yo)) => {
            m.estado().yo = Some(yo.id);
            let nombre = format!("{} {}", yo.first_name, yo.last_name).trim().to_string();
            m.salida.evento(events::LOGGED_IN, LoggedInEvent { display_name: nombre });
            let about = match functions::get_user_full_info(yo.id, m.cliente()).await {
                Ok(enums::UserFullInfo::UserFullInfo(i)) => Some(i.bio.map(|b| b.text).unwrap_or_default()),
                Err(_) => None,
            };
            cambio_perfil(&m, |p| *p = OwnProfile { about, photo: foto_de_usuario(&yo) });
        }
        Err(e) => eprintln!("[mod-telegram] getMe: {}", e.message),
    }
}

/// Lo que ven de ti los demás: se avisa solo si cambia.
fn cambio_perfil(m: &Modulo, cambio: impl FnOnce(&mut OwnProfile)) {
    let perfil = {
        let mut estado = m.estado();
        let antes = estado.perfil.clone();
        cambio(&mut estado.perfil);
        if estado.perfil == antes {
            return;
        }
        estado.perfil.clone()
    };
    m.salida.evento(events::OWN_PROFILE, perfil);
}

fn foto_de_chat(f: Option<&types::ChatPhotoInfo>) -> Option<String> {
    f.map(|f| convertir::id_fichero(&f.small))
}

/// La foto de un usuario, en pequeño (160 px).
fn foto_de_usuario(u: &types::User) -> Option<String> {
    u.profile_photo.as_ref().map(|f| convertir::id_fichero(&f.small))
}

async fn poner_parametros(m: &Modulo) -> Result<(), String> {
    let saludo = m.saludo.get().ok_or("TDLib pide parámetros antes del saludo")?;
    let (api_id, api_hash) = credenciales()?;
    let carpeta = std::path::Path::new(&saludo.data_dir);
    let clave = match &saludo.data_key {
        Some(hex) => base64(&hex_a_bytes(hex).ok_or("la clave de datos no es válida")?),
        None => String::new(),
    };
    functions::set_tdlib_parameters(
        false,
        carpeta.join("tdlib").to_string_lossy().into_owned(),
        carpeta.join("archivos").to_string_lossy().into_owned(),
        clave,
        true,
        true,
        true,
        false,
        api_id,
        api_hash,
        "es".into(),
        "Zumby".into(),
        std::env::consts::OS.into(),
        env!("CARGO_PKG_VERSION").into(),
        m.cliente(),
    )
    .await
    .map_err(|e| format!("setTdlibParameters: {}", e.message))
}

// ───────────────────────────── Utilidades ─────────────────────────────

/// `api_id` y `api_hash`: de la compilación, del entorno o del fichero de desarrollo.
fn credenciales() -> Result<(i32, String), String> {
    let mut id = option_env!("ZUMBY_TG_API_ID").map(String::from).or_else(|| std::env::var("ZUMBY_TG_API_ID").ok());
    let mut hash =
        option_env!("ZUMBY_TG_API_HASH").map(String::from).or_else(|| std::env::var("ZUMBY_TG_API_HASH").ok());
    if (id.is_none() || hash.is_none())
        && let Some(home) = std::env::var_os("HOME")
        && let Ok(texto) = std::fs::read_to_string(std::path::Path::new(&home).join(".config/zumby/dev.env"))
    {
        for linea in texto.lines() {
            let linea = linea.trim().trim_start_matches("export ").trim();
            let Some((clave, valor)) = linea.split_once('=') else { continue };
            let valor = valor.trim().trim_matches('"').trim_matches('\'').to_string();
            match clave.trim() {
                "ZUMBY_TG_API_ID" if id.is_none() => id = Some(valor),
                "ZUMBY_TG_API_HASH" if hash.is_none() => hash = Some(valor),
                _ => {}
            }
        }
    }
    let id = id.and_then(|i| i.trim().parse().ok()).ok_or("falta ZUMBY_TG_API_ID (o no es un número)")?;
    let hash = hash.filter(|h| !h.trim().is_empty()).ok_or("falta ZUMBY_TG_API_HASH")?;
    Ok((id, hash))
}

fn hex_a_bytes(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) || !hex.is_ascii() {
        return None;
    }
    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok()).collect()
}

/// Base64 estándar con relleno (así van los `bytes` en el JSON de TDLib).
fn base64(bytes: &[u8]) -> String {
    const ALFABETO: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut texto = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for trozo in bytes.chunks(3) {
        let n = (u32::from(trozo[0]) << 16)
            | (u32::from(*trozo.get(1).unwrap_or(&0)) << 8)
            | u32::from(*trozo.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= trozo.len() {
                texto.push(ALFABETO[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                texto.push('=');
            }
        }
    }
    texto
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segunda_busqueda_de_bots() {
        assert_eq!(super::con_bot("spotify").as_deref(), Some("spotify bot"));
        for t in ["@spotify", "https://t.me/spotify", "spotify_down", "Spotify Bot"] {
            assert_eq!(super::con_bot(t), None, "{t}");
        }
    }

    #[test]
    fn usuario_de_lo_que_se_busca() {
        for t in [
            "rustaldia",
            "@rustaldia",
            "https://t.me/rustaldia",
            "t.me/s/rustaldia/12?x=1",
            "http://telegram.me/rustaldia/",
        ] {
            assert_eq!(usuario_de(t), Some("rustaldia"), "{t}");
        }
        for t in ["rust al día", "abc", "https://t.me/+AbCdEf", "cocina fácil", "https://ejemplo.dev/rust"] {
            assert_eq!(usuario_de(t), None, "{t}");
        }
    }

    #[test]
    fn base64_y_hex() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(hex_a_bytes("00ff10"), Some(vec![0, 255, 16]));
        assert_eq!(hex_a_bytes("0"), None);
        assert_eq!(hex_a_bytes("zz"), None);
    }

    #[test]
    fn etiquetas() {
        for si in ["#rust", "#año_2026", "$BTC"] {
            assert!(es_etiqueta(si), "{si}");
        }
        for no in ["", "#", "rust", "#rust nuevo", "# rust", "#a-b"] {
            assert!(!es_etiqueta(no), "{no}");
        }
    }

    #[test]
    fn comentarios_como_chat() {
        let h = Hilo::de("-1001234#5678").unwrap();
        assert_eq!((h.grupo, h.hilo, h.id().as_str()), (-1001234, 5678, "-1001234#5678"));
        assert!(Hilo::de("-1001234").is_none() && Hilo::de("a#b").is_none());
        // Lo que responde a la publicación pierde la cita; lo que responde a otro comentario, no.
        let mut lista = json!([
            { "chat_id": "-1001234", "id": "9", "reply_to": "5678" },
            { "chat_id": "-1001234", "id": "10", "reply_to": "5677" },
            { "chat_id": "-1001234", "id": "11", "reply_to": "9" },
        ]);
        h.poner_en(&mut lista, &[5677, 5678]);
        assert!(lista.as_array().unwrap().iter().all(|m| m["chat_id"] == "-1001234#5678"));
        assert_eq!((&lista[0]["reply_to"], &lista[1]["reply_to"]), (&Value::Null, &Value::Null));
        assert_eq!(lista[2]["reply_to"], "9");
        // Lo que no lleva chat se queda igual.
        let mut otro = json!({ "can_edit": true });
        h.poner_en(&mut otro, &[]);
        assert_eq!(otro, json!({ "can_edit": true }));
    }
}
