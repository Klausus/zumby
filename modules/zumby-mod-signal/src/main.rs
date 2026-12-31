//! Módulo de Signal (CLAUDE.md §4 y §13, fase 8): presage, un proceso por cuenta.
//!
//! - Habla el protocolo de Zumby por stdio (una línea JSON por mensaje; los registros, por stderr).
//! - Se vincula como dispositivo secundario con un QR; el historial lo manda el móvil.
//! - presage guarda la sesión, los contactos y los mensajes en `signal.sqlite`, cifrada con la
//!   clave que manda el núcleo en el saludo.
//! - El almacén de presage no es `Send`: todo va en un hilo (`LocalSet`).
//!
//! En Signal un mensaje no tiene id: se conoce por quién lo envió y su marca de tiempo en
//! milisegundos; el id en Zumby es esa marca y cuál de sus fotos es (`convertir::id_mensaje`).
//!
//! Los ficheros se bajan a `ficheros/` al pedirlos. El servidor los borra a las pocas semanas:
//! los más antiguos se le piden al móvil, que los vuelve a subir.

mod acciones;
mod convertir;
mod estado;
mod ficheros;
mod historial;
mod historias;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use acciones::Reacciones;
use convertir::{Nombres, Votos, id_chat, id_grupo};
use estado::{Caduca, Estado};
use futures::channel::oneshot;
use futures::{StreamExt, future};
use presage::Manager;
use presage::libsignal_service::ServiceIdExt;
use presage::libsignal_service::configuration::SignalServers;
use presage::libsignal_service::content::{Content, ContentBody, DataMessage, ReceiptMessage, SyncMessage};
use presage::libsignal_service::prelude::{ProfileKey, Uuid, phonenumber};
use presage::libsignal_service::protocol::{Aci, ServiceId};
use presage::libsignal_service::sender::AttachmentSpec;
use presage::libsignal_service::zkgroup::GroupMasterKeyBytes;
use presage::manager::Registered;
use presage::model::identity::OnNewIdentity;
use presage::model::messages::Received;
use presage::proto::{
    AddressableMessage, AttachmentPointer, ConversationIdentifier, GroupContextV2, addressable_message,
    conversation_identifier, data_message, receipt_message, sync_message,
};
use presage::store::{ContentsStore, MessageIterationOrder, MessagesQueryParams, StateStore, Store, Thread};
use presage_store_sqlite::SqliteStore;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{Notify, Semaphore};
use tokio::task::spawn_local;
use zumby_protocol::HistorySyncEvent;
use zumby_protocol::{
    self as proto, Capabilities, ChatActivity, ChatInfo, ChatKind, ChatMemberInfo, ChatMessage, ChatRemovedEvent,
    ChatStories, ChatSummary, CheckChatsParams, ContactCard, DownloadFileParams, DownloadFileResult, Encryption,
    GetChatInfoParams, GetHistoryParams, HelloParams, HelloResult, LoggedInEvent, LoginParams, MarkReadParams,
    MediaKind, Message, MessageActions, MessageContent, MessageDeletedEvent, MessageEditedEvent, MessageRef,
    MessageStatus, Notification, OwnProfile, PROTOCOL_VERSION, PollAnonymity, PollLimits, QrCodeEvent, ReceiptEvent,
    Response, RpcError, SendContactParams, SendMediaParams, SendPollParams, SendTextParams, SetMutedParams,
    TypingEvent, VoteParams, events, methods,
};

type Cuenta = Manager<SqliteStore, Registered>;
type Fallo = presage::Error<<SqliteStore as Store>::Error>;

const PILA: usize = 16 * 1024 * 1024;
/// Los códigos QR que se enseñan antes de dejarlo (cada uno dura un minuto, más o menos).
const MAX_CODIGOS: usize = 20;
/// Lo que se espera por el nombre de alguien antes de enseñar su mensaje sin él.
const ESPERA_NOMBRE: Duration = Duration::from_secs(3);
/// Con más participantes no se piden los nombres (como en Telegram, §13).
const MAX_PARTICIPANTES: usize = 50;
/// Mensajes recientes en los que se busca el último que se ve.
const RECIENTES: u64 = 40;
/// Las marcas que deja `parches/signal/presage.patch` en los contactos: 1, en la lista del móvil;
/// 2, oculto; 0, el resto. Con ellas se leen los chats silenciados. Al cambiar lo que se saca,
/// subirla: se vuelven a leer.
const MARCAS_CONTACTOS: u32 = 3;
/// Los que se leen cada vez para llenar una página.
const BLOQUE: u64 = 100;
/// Descargas a la vez.
const DESCARGAS: usize = 4;
/// Lo que se espera a que el móvil vuelva a subir un fichero.
const ESPERA_MOVIL: Duration = Duration::from_secs(40);
/// Si el móvil no contesta, no se le pide nada más en este rato.
const DESCANSO_MOVIL: Duration = Duration::from_secs(120);

/// Lo que dice el móvil de un adjunto que ya no estaba en el servidor.
#[derive(Clone)]
enum Resubido {
    Subiendo,
    Perdido,
    Listo(Box<AttachmentPointer>),
}

#[derive(Default)]
struct Salida {
    /// En los tests, lo que se habría escrito.
    #[cfg(test)]
    escrito: RefCell<Vec<Message>>,
}

impl Salida {
    #[cfg(test)]
    fn escribir(&self, mensaje: &Message) {
        self.escrito.borrow_mut().push(mensaje.clone());
    }

    #[cfg(not(test))]
    fn escribir(&self, mensaje: &Message) {
        use std::io::Write;
        let linea = proto::encode(mensaje).expect("los mensajes propios siempre se serializan");
        let mut stdout = io::stdout().lock();
        if stdout.write_all(linea.as_bytes()).and_then(|()| stdout.flush()).is_err() {
            std::process::exit(0);
        }
    }

    fn evento(&self, metodo: &str, params: impl serde::Serialize) {
        let params = serde_json::to_value(params).unwrap_or(Value::Null);
        self.escribir(&Message::Notification(Notification::new(metodo, params)));
    }
}

#[derive(Default)]
struct Modulo {
    salida: Salida,
    almacen: RefCell<Option<SqliteStore>>,
    estado: RefCell<Option<Estado>>,
    carpeta: RefCell<PathBuf>,
    cuenta: RefCell<Option<Cuenta>>,
    vinculando: Cell<bool>,
    /// El QR que se está enseñando.
    qr: RefCell<Option<String>>,
    nombres: RefCell<Nombres>,
    /// Los grupos conocidos, por su id en Zumby.
    grupos: RefCell<HashMap<String, GroupMasterKeyBytes>>,
    /// Lo último que se ha dicho de cada chat al núcleo.
    dichos: RefCell<HashMap<String, ChatSummary>>,
    /// Los envíos, de uno en uno y en orden. Dentro, la última marca de tiempo usada: no puede
    /// haber dos mensajes propios con la misma.
    envio: tokio::sync::Mutex<u64>,
    /// Hay un mensaje temporal nuevo contando.
    caducidad: Notify,
    /// Turno para silenciar (`silenciar`).
    silencios: futures::lock::Mutex<()>,
    descargas: Descargas,
    /// Los estados de cada chat, como los sabe el núcleo.
    estados_dichos: RefCell<BTreeMap<String, ChatStories>>,
    /// Los votos, de uno en uno: cada uno cuenta con el anterior.
    voto: tokio::sync::Mutex<()>,
}

struct Descargas {
    turno: Semaphore,
    /// Los mensajes cuyos ficheros se han pedido al móvil, por su marca. `None`: aún no contesta.
    pedidos: RefCell<HashMap<u64, Option<Vec<Resubido>>>>,
    contestado: Notify,
    /// Desde cuándo no contesta el móvil.
    callado: Cell<Option<Instant>>,
}

impl Default for Descargas {
    fn default() -> Self {
        Self {
            turno: Semaphore::new(DESCARGAS),
            pedidos: RefCell::default(),
            contestado: Notify::new(),
            callado: Cell::default(),
        }
    }
}

fn main() {
    // Los futuros de presage son grandes, y el hilo principal de Windows solo tiene 1 MB de pila.
    let hilo = std::thread::Builder::new().stack_size(PILA).spawn(modulo).expect("no se pudo crear el hilo");
    let _ = hilo.join();
}

#[tokio::main(flavor = "current_thread")]
async fn modulo() {
    // Los registros de presage pueden llevar identificadores: solo los errores.
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "error".into()))
        .with_writer(io::stderr)
        .init();
    let m = Rc::new(Modulo::default());
    tokio::task::LocalSet::new().run_until(escuchar(m)).await;
    std::process::exit(0);
}

async fn escuchar(m: Rc<Modulo>) {
    let mut lineas = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(linea)) = lineas.next_line().await {
        let peticion = match proto::decode(&linea) {
            Ok(Message::Request(p)) => p,
            Ok(_) => continue,
            Err(e) => {
                eprintln!("[mod-signal] línea no válida: {e}");
                continue;
            }
        };
        let m = m.clone();
        spawn_local(async move {
            let respuesta = match atender(&m, &peticion.method, peticion.params).await {
                Ok(r) => Response::ok(peticion.id, r),
                Err(e) => Response::err(peticion.id, e),
            };
            m.salida.escribir(&Message::Response(respuesta));
            if peticion.method == methods::HELLO {
                empezar(m).await;
            }
        });
    }
    // Sin cerrar la base, el hilo de SQLite sigue vivo al terminar el proceso y se cae.
    let almacen = m.almacen.borrow().clone();
    if let Some(a) = almacen {
        let _ = tokio::time::timeout(Duration::from_secs(3), a.close()).await;
    }
}

/// La marca de tiempo del siguiente envío (`Modulo::envio`).
fn siguiente(ultima: &mut u64) -> u64 {
    *ultima = ahora_ms().max(*ultima + 1);
    *ultima
}

fn ahora_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

// ───────────────────────────── Peticiones del núcleo ─────────────────────────────

fn parametros<T: serde::de::DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    serde_json::from_value(params).map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e.to_string()))
}

fn error(texto: impl std::fmt::Display) -> RpcError {
    RpcError::new(1000, format!("Signal: {texto}"))
}

fn error_signal(e: Fallo) -> RpcError {
    // TODO(i18n): con Fluent (§9).
    let texto = format!("{e:?}");
    if texto.contains("ProofRequired") {
        return error("pide comprobar que no eres un robot; envía un mensaje desde el móvil y vuelve a probar");
    }
    if texto.contains("RateLimitExceeded") {
        return error("demasiados envíos seguidos; espera un poco");
    }
    if texto.contains("NotFound {") {
        return error("esta persona ya no usa Signal");
    }
    if ["WsError", "WsClosing", "Timeout", "SendError", "IO(", "Connect"].iter().any(|t| texto.contains(t)) {
        return error("no hay conexión");
    }
    error(e)
}

fn capacidades() -> Capabilities {
    Capabilities {
        qr_login: true,
        reactions: true,
        edit: true,
        delete: true,
        typing: true,
        receipts: true,
        statuses: true,
        stable_file_ids: true,
        // 1: la multimedia, y los ids con la parte. 2: encuestas y contactos. 3: reacciones.
        message_format: 3,
        ..Default::default()
    }
}

async fn atender(m: &Rc<Modulo>, metodo: &str, params: Value) -> Result<Value, RpcError> {
    match metodo {
        methods::HELLO => {
            let hola: HelloParams = parametros(params)?;
            eprintln!("[mod-signal] hola, cuenta {} (protocolo v{})", hola.account_id, hola.protocol_version);
            let clave = hola.data_key.ok_or_else(|| error("falta la clave de cifrado"))?;
            m.abrir(Path::new(&hola.data_dir), &clave).await?;
            Ok(json!(HelloResult {
                protocol_version: PROTOCOL_VERSION,
                module: "signal".into(),
                module_version: env!("CARGO_PKG_VERSION").into(),
                capabilities: capacidades(),
            }))
        }
        methods::GET_CAPABILITIES => Ok(json!(capacidades())),
        methods::LOGIN => {
            let p: LoginParams = if params.is_null() { LoginParams::default() } else { parametros(params)? };
            if p.method.as_deref() == Some("phone") {
                return Err(error("solo se puede vincular con el código QR"));
            }
            if m.cuenta.borrow().is_some() {
                m.avisar_vinculada();
            } else if m.vinculando.get() {
                if let Some(data) = m.qr.borrow().clone() {
                    m.salida.evento(events::QR_CODE, QrCodeEvent { data });
                }
            } else {
                spawn_local(vincular(m.clone()));
            }
            Ok(Value::Null)
        }
        methods::LOGOUT => {
            // El dispositivo desaparece también de la lista del móvil.
            m.cuenta()?.unlink_self().await.map_err(error_signal)?;
            Ok(Value::Null)
        }
        methods::LIST_CHATS => {
            let chats = m.chats().await?;
            *m.dichos.borrow_mut() = chats.iter().map(|c| (c.id.clone(), c.clone())).collect();
            Ok(json!(chats))
        }
        methods::CHECK_CHATS => {
            let p: CheckChatsParams = parametros(params)?;
            Ok(json!(m.dejados(p.chat_ids).await?))
        }
        methods::GET_HISTORY => {
            let p: GetHistoryParams = parametros(params)?;
            let mut antes = p.before.as_deref().map(marca_de).transpose()?;
            let hilo = m.hilo(&p.chat_id).await?;
            if let Some(centro) = p.around.as_deref().map(marca_de).transpose()? {
                antes = m.marca_detras(&hilo, centro, u64::from(p.limit / 2)).await?;
            }
            Ok(json!(m.mensajes(&hilo, antes, p.limit as usize, None).await?))
        }
        methods::GET_CHAT_INFO => {
            let p: GetChatInfoParams = parametros(params)?;
            Ok(json!(m.info(&p.chat_id).await?))
        }
        methods::SEND_TEXT => {
            let p: SendTextParams = parametros(params)?;
            Ok(json!(m.enviar_texto(p).await?))
        }
        methods::SEND_MEDIA => {
            let p: SendMediaParams = parametros(params)?;
            Ok(json!(m.enviar_medio(p).await?))
        }
        methods::DOWNLOAD_FILE => {
            let p: DownloadFileParams = parametros(params)?;
            if p.file_id.starts_with(FOTO) || p.file_id.starts_with(FOTO_GRUPO) {
                let ruta = m.bajar_foto(&p.file_id).await?.unwrap_or_default();
                return Ok(json!(DownloadFileResult { path: ruta.display().to_string() }));
            }
            Ok(json!(DownloadFileResult { path: m.descargar(&p.file_id).await?.display().to_string() }))
        }
        methods::VOTE => {
            let p: VoteParams = parametros(params)?;
            m.votar(p).await?;
            Ok(Value::Null)
        }
        methods::CLOSE_POLL => {
            let p: MessageRef = parametros(params)?;
            m.cerrar_encuesta(&p.chat_id, marca_de(&p.message_id)?).await?;
            Ok(Value::Null)
        }
        methods::SEND_POLL => {
            let p: SendPollParams = parametros(params)?;
            let encuesta = data_message::PollCreate {
                question: Some(p.question),
                allow_multiple: Some(p.multiple),
                options: p.options,
            };
            let d = DataMessage {
                poll_create: Some(encuesta),
                required_protocol_version: Some(data_message::ProtocolVersion::Polls as u32),
                ..Default::default()
            };
            Ok(json!(m.enviar_datos(&p.chat_id, p.reply_to.as_deref(), d).await?))
        }
        methods::SEND_CONTACT => {
            let p: SendContactParams = parametros(params)?;
            let d = DataMessage { contact: vec![convertir::contacto_signal(&p.contact)], ..Default::default() };
            Ok(json!(m.enviar_datos(&p.chat_id, p.reply_to.as_deref(), d).await?))
        }
        methods::LIST_CONTACTS => Ok(json!(m.agenda().await?)),
        methods::MARK_READ => {
            let p: MarkReadParams = parametros(params)?;
            m.marcar_leido(&p.chat_id).await?;
            Ok(Value::Null)
        }
        methods::GET_MESSAGE_ACTIONS => {
            let p: MessageRef = parametros(params)?;
            Ok(json!(m.acciones(&p.chat_id, &p.message_id).await?))
        }
        methods::REACT => {
            m.reaccionar(parametros(params)?).await?;
            Ok(Value::Null)
        }
        methods::EDIT => Ok(json!(m.editar(parametros(params)?).await?)),
        methods::DELETE => {
            m.borrar(parametros(params)?).await?;
            Ok(Value::Null)
        }
        methods::FORWARD => Ok(json!(m.reenviar(parametros(params)?).await?)),
        methods::SET_TYPING => {
            m.escribiendo(parametros(params)?).await?;
            Ok(Value::Null)
        }
        methods::LIST_STORIES => Ok(json!(m.lista_estados().await?)),
        methods::GET_STORY => Ok(json!(m.estado_entero(parametros(params)?).await?)),
        methods::SET_STORY_OPEN => {
            m.ver_estado(parametros(params)?).await?;
            Ok(Value::Null)
        }
        methods::REACT_STORY => {
            m.reaccionar_estado(parametros(params)?).await?;
            Ok(Value::Null)
        }
        methods::REPLY_STORY => Ok(json!(m.responder_estado(parametros(params)?).await?)),
        methods::CAN_POST_STORY => Ok(json!(m.permiso_estado().await?)),
        methods::POST_STORY => {
            m.publicar_estado(parametros(params)?).await?;
            Ok(Value::Null)
        }
        methods::DELETE_STORY => {
            m.eliminar_estado(parametros(params)?).await?;
            Ok(Value::Null)
        }
        methods::STORY_VIEWERS => Ok(json!(m.espectadores(parametros(params)?).await?)),
        // TODO(i18n): con Fluent (§9).
        methods::HIDE_STORIES => Err(error("los estados de alguien se ocultan desde el móvil")),
        methods::SET_CHAT_OPEN => Ok(Value::Null),
        methods::SET_MUTED => {
            let p: SetMutedParams = parametros(params)?;
            m.silenciar(&p.chat_id, p.muted).await?;
            Ok(Value::Null)
        }
        otro => Err(RpcError::method_not_found(otro)),
    }
}

fn marca_de(id: &str) -> Result<u64, RpcError> {
    let (ts, _) = convertir::marca_y_parte(id)
        .ok_or_else(|| RpcError::new(RpcError::INVALID_PARAMS, format!("id no válido: {id}")))?;
    Ok(ts)
}

// ───────────────────────────── Vincular y conectar ─────────────────────────────

/// Tras el saludo: si la cuenta ya está vinculada, se conecta; si no, se avisa.
async fn empezar(m: Rc<Modulo>) {
    let Some(almacen) = m.almacen.borrow().clone() else { return };
    match Manager::load_registered(almacen).await {
        Ok(cuenta) => conectar(m, cuenta).await,
        Err(presage::Error::NotYetRegisteredError) => m.salida.evento(events::LOGGED_OUT, json!({})),
        Err(e) => {
            // La base está mal: que lo intente el supervisor y, si no, que pause la cuenta.
            eprintln!("[mod-signal] no se pudo leer la sesión: {e}");
            std::process::exit(1);
        }
    }
}

async fn vincular(m: Rc<Modulo>) {
    let Some(almacen) = m.almacen.borrow().clone() else { return };
    m.vinculando.set(true);
    let mut espera = Duration::from_secs(1);
    for _ in 0..MAX_CODIGOS {
        let (tx, rx) = oneshot::channel();
        let inicio = Instant::now();
        let vinculo =
            Manager::link_secondary_device(almacen.clone(), SignalServers::Production, "Zumby".to_string(), tx);
        let (resultado, ()) = future::join(Box::pin(vinculo), async {
            if let Ok(url) = rx.await {
                // Sin esto, el móvil no ofrece pasar el historial.
                let data = format!("{url}&capabilities=backup5");
                *m.qr.borrow_mut() = Some(data.clone());
                m.salida.evento(events::QR_CODE, QrCodeEvent { data });
            }
        })
        .await;
        *m.qr.borrow_mut() = None;
        match resultado {
            Ok(cuenta) => {
                m.vinculando.set(false);
                let clave = cuenta.registration_data().ephemeral_backup_key();
                eprintln!("[mod-signal] vinculada {} historial", if clave.is_some() { "con" } else { "sin" });
                m.cambiar(|d| d.historial = clave);
                return conectar(m, cuenta).await;
            }
            // El código ha caducado sin usarse (lo normal) o ha fallado algo: otro.
            Err(e) => eprintln!("[mod-signal] código sin usar: {e}"),
        }
        if inicio.elapsed() > Duration::from_secs(10) {
            espera = Duration::from_secs(1);
        } else {
            espera = (espera * 2).min(Duration::from_secs(60));
        }
        tokio::time::sleep(espera).await;
    }
    m.vinculando.set(false);
}

async fn conectar(m: Rc<Modulo>, cuenta: Cuenta) {
    *m.cuenta.borrow_mut() = Some(cuenta);
    if m.datos(|d| d.nombre.is_none()) {
        m.mirar_nombre_propio().await;
    }
    m.avisar_vinculada();
    spawn_local(caducar(m.clone()));
    spawn_local(historias::caducar_estados(m.clone()));
    if m.datos(|d| d.marcas_contactos) != MARCAS_CONTACTOS {
        spawn_local(leer_agenda(m.clone()));
    }
    if let Some(clave) = m.datos(|d| d.historial) {
        spawn_local(traer_historial(m.clone(), clave));
    }
    spawn_local(recibir(m));
}

/// Vuelve a leer los contactos, una vez: los vinculados con una versión anterior no dicen cuáles
/// son los del móvil.
async fn leer_agenda(m: Rc<Modulo>) {
    let Ok(cuenta) = m.cuenta() else { return };
    match Box::pin(cuenta.sync_from_storage_service()).await {
        Ok(()) => {
            m.cambiar(|d| d.marcas_contactos = MARCAS_CONTACTOS);
            if let Err(e) = m.repasar_chats().await {
                eprintln!("[mod-signal] al repasar los chats: {}", e.message);
            }
        }
        Err(e) => eprintln!("[mod-signal] no se pudieron leer los contactos: {e}"),
    }
}

/// Cada cuántos mensajes se dice por dónde va.
const PASO_HISTORIAL: u32 = 100;

async fn traer_historial(m: Rc<Modulo>, clave: [u8; 32]) {
    let copia = m.carpeta.borrow().join("historial.tmp");
    let resultado = async {
        let cuenta = m.cuenta().map_err(|e| e.message)?;
        if !historial::bajar(&cuenta, &copia, &|e| m.salida.evento(events::HISTORY_SYNC, e)).await? {
            return Ok(None);
        }
        let yo = m.yo().map_err(|e| e.message)?;
        m.importar(historial::abrir(&copia, clave, &yo).await?).await.map(Some)
    };
    let resultado: Result<Option<usize>, String> = resultado.await;
    let _ = std::fs::remove_file(&copia);
    m.cambiar(|d| d.historial = None);
    let como = match &resultado {
        Ok(Some(n)) => HistorySyncEvent::Done { messages: *n as u32 },
        Ok(None) => HistorySyncEvent::Declined,
        Err(e) => HistorySyncEvent::Failed { reason: e.clone() },
    };
    m.salida.evento(events::HISTORY_SYNC, como);
    match resultado {
        Ok(Some(n)) => {
            eprintln!("[mod-signal] historial: {n} mensajes");
            // El núcleo vuelve a pedir los chats y sus mensajes.
            m.avisar_vinculada();
        }
        Ok(None) => eprintln!("[mod-signal] el móvil no manda el historial"),
        Err(e) => eprintln!("[mod-signal] no se pudo traer el historial: {e}"),
    }
}

/// Recibe mientras viva el proceso; si se corta la conexión, vuelve a conectar cada vez más
/// despacio (§3: nada de reconexiones en bucle).
async fn recibir(m: Rc<Modulo>) {
    let mut espera = Duration::from_secs(1);
    loop {
        let Ok(mut cuenta) = m.cuenta() else { return };
        let inicio = Instant::now();
        match cuenta.receive_messages().await {
            Ok(mensajes) => {
                let mut mensajes = Box::pin(mensajes);
                while let Some(recibido) = mensajes.next().await {
                    if let Err(e) = m.tratar(recibido).await {
                        eprintln!("[mod-signal] al tratar lo recibido: {}", e.message);
                    }
                }
                eprintln!("[mod-signal] conexión cortada");
            }
            Err(e) if sin_permiso(&e) => {
                eprintln!("[mod-signal] el dispositivo ya no está vinculado");
                m.desvinculada().await;
                return;
            }
            Err(e) => eprintln!("[mod-signal] no se pudo conectar: {e}"),
        }
        if inicio.elapsed() > Duration::from_secs(60) {
            espera = Duration::from_secs(1);
        }
        tokio::time::sleep(espera).await;
        espera = (espera * 2).min(Duration::from_secs(60));
    }
}

/// El servidor rechaza al dispositivo: lo han quitado desde el móvil.
fn sin_permiso(e: &Fallo) -> bool {
    let texto = format!("{e:?}");
    texto.contains("Unauthorized") || texto.contains("UnexpectedStatusCode(403)") || texto.contains("StatusCode(401)")
}

/// Quita los mensajes temporales cuando les llega la hora y avisa de los chats que dejan de estar
/// silenciados.
async fn caducar(m: Rc<Modulo>) {
    let mut antes = ahora_ms();
    loop {
        let ahora = ahora_ms();
        let (vencidos, siguiente) = m.cambiar(|d| {
            let (vencidos, quedan): (Vec<_>, Vec<_>) =
                std::mem::take(&mut d.caducan).into_iter().partition(|c| c.cuando <= ahora);
            d.caducan = quedan;
            (vencidos, d.caducan.iter().map(|c| c.cuando).min())
        });
        let mut por_chat: BTreeMap<String, Vec<u64>> = BTreeMap::new();
        for c in vencidos {
            por_chat.entry(c.chat).or_default().push(c.mensaje);
        }
        for (chat, marcas) in por_chat {
            m.olvidar(&chat, &marcas).await;
        }
        let silencios = m.cuenta().map(|c| c.settings().muted).unwrap_or_default();
        if silencios.values().any(|s| (antes..=ahora).contains(s))
            && let Err(e) = m.repasar_chats().await
        {
            eprintln!("[mod-signal] al repasar los chats: {}", e.message);
        }
        antes = ahora;
        let siguiente = siguiente.into_iter().chain(silencios.into_values().filter(|s| *s > ahora)).min();
        let hasta = siguiente.map_or(Duration::from_secs(3600), |s| Duration::from_millis(s.saturating_sub(ahora)));
        // Como mucho una hora: si el ordenador duerme, el reloj de tokio no cuenta.
        let _ = tokio::time::timeout(hasta.min(Duration::from_secs(3600)), m.caducidad.notified()).await;
    }
}

impl Modulo {
    async fn abrir(&self, carpeta: &Path, clave: &str) -> Result<(), RpcError> {
        std::fs::create_dir_all(carpeta).map_err(error)?;
        let fichero: PathBuf = carpeta.join("signal.sqlite");
        let url = format!("sqlite://{}", fichero.display());
        let almacen =
            SqliteStore::open_with_passphrase(&url, Some(clave), OnNewIdentity::Trust).await.map_err(error)?;
        *self.almacen.borrow_mut() = Some(almacen);
        *self.carpeta.borrow_mut() = carpeta.to_owned();
        *self.estado.borrow_mut() = Some(Estado::abrir(carpeta, clave));
        Ok(())
    }

    fn cuenta(&self) -> Result<Cuenta, RpcError> {
        self.cuenta.borrow().clone().ok_or_else(|| error("la cuenta no está vinculada"))
    }

    fn almacen(&self) -> Result<SqliteStore, RpcError> {
        self.almacen.borrow().clone().ok_or_else(|| error("falta el saludo"))
    }

    fn yo(&self) -> Result<Aci, RpcError> {
        Ok(self.cuenta()?.registration_data().service_ids.aci())
    }

    fn datos<T>(&self, leer: impl FnOnce(&estado::Datos) -> T) -> T {
        match self.estado.borrow().as_ref() {
            Some(e) => leer(&e.datos),
            None => leer(&estado::Datos::default()),
        }
    }

    /// Cambia el estado y, si ha cambiado de verdad, lo guarda.
    fn cambiar<T>(&self, cambio: impl FnOnce(&mut estado::Datos) -> T) -> T {
        let mut e = self.estado.borrow_mut();
        let Some(e) = e.as_mut() else { return cambio(&mut estado::Datos::default()) };
        let antes = e.datos.clone();
        let r = cambio(&mut e.datos);
        if e.datos != antes {
            e.guardar();
        }
        r
    }

    fn avisar_vinculada(&self) {
        let display_name = self.datos(|d| d.nombre.clone()).unwrap_or_else(|| "Yo".into());
        self.salida.evento(events::LOGGED_IN, LoggedInEvent { display_name });
        let photo = self.yo().ok().map(|yo| foto_de(yo.into()));
        self.salida.evento(events::OWN_PROFILE, OwnProfile { about: None, photo });
    }

    /// La foto de una persona o de un grupo. `None`: no tiene.
    async fn bajar_foto(&self, id: &str) -> Result<Option<PathBuf>, RpcError> {
        let no_valido = || RpcError::new(RpcError::INVALID_PARAMS, "foto no válida");
        let _turno = self.descargas.turno.acquire().await.map_err(error)?;
        let almacen = self.almacen()?;
        let mut cuenta = self.cuenta()?;
        // presage guarda la última de cada uno: si no ha cambiado, no la vuelve a bajar.
        let bytes = if let Some(resto) = id.strip_prefix(FOTO_GRUPO) {
            let grupo = resto.split('/').next().unwrap_or_default();
            let Thread::Group(clave) = self.hilo(grupo).await? else { return Err(no_valido()) };
            let g = almacen.group(clave).await.map_err(error)?.ok_or_else(no_valido)?;
            let contexto =
                GroupContextV2 { master_key: Some(clave.to_vec()), revision: Some(g.revision), ..Default::default() };
            Box::pin(cuenta.retrieve_group_avatar(contexto)).await.map_err(error_signal)?
        } else {
            let quien = id.strip_prefix(FOTO).and_then(|q| Uuid::parse_str(q).ok()).ok_or_else(no_valido)?;
            let aci = Aci::from(quien);
            let clave = if aci == self.yo()? {
                Some(cuenta.profile_key())
            } else {
                almacen.profile_key(&aci.into()).await.ok().flatten()
            };
            match clave {
                // Quien ha dejado Signal no tiene perfil.
                Some(c) => match Box::pin(cuenta.retrieve_profile_avatar_by_uuid(quien, c)).await {
                    Err(e) if format!("{e:?}").contains("NotFound {") => None,
                    otro => otro.map_err(error_signal)?,
                },
                None => None,
            }
        };
        let Some(bytes) = bytes.filter(|b| !b.is_empty()) else { return Ok(None) };
        let ruta = self.ficheros().join(format!("foto-{}", hex::encode(&Sha256::digest(id)[..16])));
        ficheros::guardar(&ruta, &bytes).map_err(error)?;
        Ok(Some(ruta))
    }

    async fn desvinculada(&self) {
        *self.cuenta.borrow_mut() = None;
        if let Ok(mut almacen) = self.almacen()
            && let Err(e) = almacen.clear_registration().await
        {
            eprintln!("[mod-signal] no se pudo olvidar la sesión: {e}");
        }
        self.salida.evento(events::LOGGED_OUT, json!({}));
    }

    // ───────────────────────────── Nombres ─────────────────────────────

    async fn mirar_nombre_propio(&self) {
        let Ok(mut cuenta) = self.cuenta() else { return };
        let perfil = tokio::time::timeout(Duration::from_secs(10), cuenta.retrieve_profile()).await;
        if let Ok(Ok(p)) = perfil
            && let Some(nombre) = p.name.map(|n| n.to_string()).filter(|n| !n.trim().is_empty())
        {
            self.cambiar(|d| d.nombre = Some(nombre));
        }
    }

    fn nombre_sabido(&self, quien: &str) -> Option<String> {
        self.nombres.borrow().get(quien).cloned()
    }

    /// El nombre de alguien: el de tus contactos o, si no está, el de su perfil. `clave`, la de su
    /// perfil, si se tiene a mano.
    async fn nombre(&self, quien: Uuid, clave: Option<ProfileKey>) -> Option<String> {
        let id = quien.to_string();
        if let Some(n) = self.nombre_sabido(&id) {
            return Some(n);
        }
        let almacen = self.almacen().ok()?;
        let aci = Aci::from(quien);
        let contacto = almacen.contact_by_id(&aci.into()).await.ok().flatten();
        let mut nombre = contacto.map(|c| c.name).filter(|n| !n.trim().is_empty());
        if nombre.is_none() {
            let clave = match clave {
                Some(c) => Some(c),
                None => almacen.profile_key(&aci.into()).await.ok().flatten(),
            };
            if let (Some(clave), Ok(mut cuenta)) = (clave, self.cuenta()) {
                let perfil = tokio::time::timeout(ESPERA_NOMBRE, cuenta.retrieve_profile_by_uuid(aci, clave)).await;
                nombre = perfil.ok()?.ok()?.name.map(|n| n.to_string()).filter(|n| !n.trim().is_empty());
            }
        }
        let nombre = nombre?.trim().to_string();
        self.nombres.borrow_mut().insert(id, nombre.clone());
        Some(nombre)
    }

    /// Aprende los nombres que hacen falta para enseñar un mensaje: quién lo escribe y a quién
    /// menciona.
    async fn aprender(&self, autor: ServiceId, d: &DataMessage) {
        let clave = d.profile_key.as_deref().and_then(|c| c.try_into().ok()).map(ProfileKey::create);
        self.nombre(autor.raw_uuid(), clave).await;
        for quien in d.body_ranges.iter().filter_map(convertir::aci_mencion) {
            self.nombre(quien, None).await;
        }
    }

    // ───────────────────────────── Chats ─────────────────────────────

    async fn hilo(&self, chat: &str) -> Result<Thread, RpcError> {
        if let Some(quien) = ServiceId::parse_from_service_id_string(chat) {
            return Ok(Thread::Contact(quien));
        }
        if !self.grupos.borrow().contains_key(chat) {
            let grupos = self.almacen()?.groups().await.map_err(error)?;
            *self.grupos.borrow_mut() = grupos.flatten().map(|(clave, _)| (id_grupo(clave), clave)).collect();
        }
        let clave = self.grupos.borrow().get(chat).copied();
        clave.map(Thread::Group).ok_or_else(|| error("no se conoce este chat"))
    }

    /// La ficha de un chat, con los no leídos y la fecha del último mensaje. `None`: no debe salir
    /// en la lista.
    async fn resumen(&self, hilo: &Thread) -> Result<Option<ChatSummary>, RpcError> {
        let almacen = self.almacen()?;
        if almacen.is_blocked(hilo).await.map_err(error)? {
            return Ok(None);
        }
        let ultimo = self.mensajes(hilo, None, 1, Some(RECIENTES)).await?.pop();
        // TODO(i18n): con Fluent (§9).
        let mut c = match hilo {
            Thread::Group(clave) => {
                if almacen.is_group_left(*clave).await.map_err(error)? {
                    return Ok(None);
                }
                let Some(g) = almacen.group(*clave).await.map_err(error)? else { return Ok(None) };
                let titulo = Some(g.title.trim()).filter(|t| !t.is_empty()).unwrap_or("Grupo").to_string();
                let mut c = ChatSummary::new(id_chat(hilo), titulo, ChatKind::Group);
                c.members = Some(g.members.len() as u32);
                if !g.avatar.is_empty() {
                    let resumen = hex::encode(&Sha256::digest(&g.avatar)[..8]);
                    c.photo = Some(format!("{FOTO_GRUPO}{}/{resumen}", id_chat(hilo)));
                }
                c
            }
            Thread::Contact(quien) if *quien == self.yo()? => {
                ChatSummary::new(id_chat(hilo), "Notas personales", ChatKind::Direct)
            }
            Thread::Contact(quien) => {
                let contacto = almacen.contact_by_id(quien).await.map_err(error)?;
                let telefono = contacto.as_ref().and_then(|c| c.phone_number.as_ref()).map(|t| t.to_string());
                // Sin mensajes, ni los ocultos ni quien solo se conoce de un grupo (presage los
                // apunta a todos como contactos).
                if ultimo.is_none() {
                    let sale = match contacto.map(|c| c.inbox_position) {
                        Some(1) => true,
                        Some(0) => !self.en_algun_grupo(quien).await?,
                        _ => false,
                    };
                    if !sale {
                        return Ok(None);
                    }
                }
                let nombre = match self.nombre(quien.raw_uuid(), None).await {
                    Some(n) => n,
                    None => telefono.unwrap_or_else(|| "Contacto de Signal".into()),
                };
                ChatSummary::new(id_chat(hilo), nombre, ChatKind::Direct)
            }
        };
        if let Thread::Contact(quien) = hilo {
            c.photo = Some(foto_de(quien.raw_uuid()));
        }
        c.encryption = Some(Encryption::EndToEnd);
        c.unread = self.sin_leer(hilo).await?.iter().map(|m| m.3 as u32).sum();
        c.last_activity = ultimo.map(|m| m.date);
        c.muted = self.cuenta()?.settings().muted_until(hilo) > ahora_ms();
        Ok(Some(c))
    }

    async fn en_algun_grupo(&self, quien: &ServiceId) -> Result<bool, RpcError> {
        let grupos = self.almacen()?.groups().await.map_err(error)?;
        Ok(grupos.flatten().any(|(_, g)| g.members.iter().any(|p| *quien == p.aci)))
    }

    /// Todos los chats: tus contactos de Signal, los grupos y «Notas personales», del más reciente
    /// al más antiguo.
    async fn chats(&self) -> Result<Vec<ChatSummary>, RpcError> {
        let almacen = self.almacen()?;
        // Los nombres pueden haber cambiado en el móvil.
        self.nombres.borrow_mut().clear();
        let yo = Thread::Contact(self.yo()?.into());
        let mut hilos = vec![yo.clone()];
        for c in almacen.contacts().await.map_err(error)?.flatten() {
            let hilo = Thread::Contact(Aci::from(c.uuid).into());
            if hilo != yo {
                hilos.push(hilo);
            }
        }
        for (clave, _) in almacen.groups().await.map_err(error)?.flatten() {
            self.grupos.borrow_mut().insert(id_grupo(clave), clave);
            hilos.push(Thread::Group(clave));
        }
        let conocidos = hilos.len();
        let mut chats = Vec::new();
        for hilo in hilos {
            chats.extend(self.resumen(&hilo).await?);
        }
        chats.sort_by_key(|c| std::cmp::Reverse(c.last_activity));
        eprintln!("[mod-signal] {} chats de {conocidos} conocidos", chats.len());
        Ok(chats)
    }

    /// De unos chats que no están en la lista, los que seguro que ya no son tuyos.
    async fn dejados(&self, chats: Vec<String>) -> Result<Vec<String>, RpcError> {
        let almacen = self.almacen()?;
        let mut dejados = Vec::new();
        for chat in chats {
            let Ok(hilo) = self.hilo(&chat).await else { continue };
            let fuera = match &hilo {
                Thread::Group(clave) => almacen.is_group_left(*clave).await.map_err(error)?,
                Thread::Contact(_) => false,
            };
            if fuera || almacen.is_blocked(&hilo).await.map_err(error)? {
                dejados.push(chat);
            }
        }
        Ok(dejados)
    }

    /// Dice al núcleo lo que haya cambiado de un chat. `sumara`: los no leídos que va a contar él
    /// solo al recibir el mensaje que viene detrás.
    async fn avisar_chat(&self, hilo: &Thread, sumara: u32) -> Result<(), RpcError> {
        let id = id_chat(hilo);
        let Some(mut nuevo) = self.resumen(hilo).await? else {
            if self.dichos.borrow_mut().remove(&id).is_some() {
                self.salida.evento(events::CHAT_REMOVED, ChatRemovedEvent { chat_id: id });
            }
            return Ok(());
        };
        nuevo.unread = nuevo.unread.saturating_sub(sumara);
        let igual = self.dichos.borrow().get(&id).is_some_and(|v| misma_ficha(v, &nuevo));
        if !igual {
            self.salida.evento(events::CHAT_UPDATED, &nuevo);
            self.dichos.borrow_mut().insert(id, nuevo);
        }
        Ok(())
    }

    /// Han podido cambiar los contactos o los grupos (los manda el móvil).
    async fn repasar_chats(&self) -> Result<(), RpcError> {
        let chats = self.chats().await?;
        let ahora: HashSet<&str> = chats.iter().map(|c| c.id.as_str()).collect();
        let antes: Vec<String> = self.dichos.borrow().keys().cloned().collect();
        for id in antes.into_iter().filter(|id| !ahora.contains(id.as_str())) {
            self.dichos.borrow_mut().remove(&id);
            self.salida.evento(events::CHAT_REMOVED, ChatRemovedEvent { chat_id: id });
        }
        for c in chats {
            let igual = self.dichos.borrow().get(&c.id).is_some_and(|v| misma_ficha(v, &c));
            if !igual {
                self.salida.evento(events::CHAT_UPDATED, &c);
                self.dichos.borrow_mut().insert(c.id.clone(), c);
            }
        }
        Ok(())
    }

    /// Silencia un chat para siempre, o deja de silenciarlo, en todos tus dispositivos.
    async fn silenciar(&self, chat: &str, silenciado: bool) -> Result<(), RpcError> {
        // TODO(i18n): con Fluent (§9).
        let hilo = self.hilo(chat).await?;
        // De uno en uno: cada cambio parte de lo que dejó el anterior.
        let _turno = self.silencios.lock().await;
        // Lo mismo que ponen sus apps.
        let hasta = if silenciado { i64::MAX as u64 } else { 0 };
        let mut cuenta = self.cuenta()?;
        if !Box::pin(cuenta.set_muted_until(&hilo, hasta)).await.map_err(error_signal)? {
            return Err(error("este chat solo se puede silenciar desde el móvil"));
        }
        // Ya está cambiado: si no se puede avisar ahora a los demás dispositivos, lo verán luego.
        let tipo = sync_message::fetch_latest::Type::StorageManifest as i32;
        let content = Some(sync_message::Content::FetchLatest(sync_message::FetchLatest { r#type: Some(tipo) }));
        let aviso = SyncMessage { content, ..SyncMessage::with_padding(&mut rand::rng()) };
        if let Err(e) = self.enviar(&Thread::Contact(self.yo()?.into()), |_| aviso).await {
            eprintln!("[mod-signal] no se pudo avisar al móvil de un silencio: {}", e.message);
        }
        self.repasar_chats().await?;
        self.caducidad.notify_one();
        Ok(())
    }

    async fn info(&self, chat: &str) -> Result<ChatInfo, RpcError> {
        let hilo = self.hilo(chat).await?;
        let almacen = self.almacen()?;
        let yo = self.yo()?;
        let Thread::Group(clave) = hilo else {
            let Thread::Contact(quien) = hilo else { return Ok(ChatInfo::default()) };
            if quien == yo {
                return Ok(ChatInfo::default());
            }
            // Lo que pone en «Acerca de».
            let clave = almacen.profile_key(&quien).await.ok().flatten();
            let (Some(clave), Some(aci)) = (clave, quien.aci()) else { return Ok(ChatInfo::default()) };
            // Puede haber dejado Signal: entonces no hay nada que enseñar.
            let perfil = self.cuenta()?.retrieve_profile_by_uuid(aci, clave).await.ok();
            let description = perfil.and_then(|p| p.about).filter(|a| !a.trim().is_empty());
            return Ok(ChatInfo { description, ..Default::default() });
        };
        let g = almacen.group(clave).await.map_err(error)?.ok_or_else(|| error("no se conoce este grupo"))?;
        let mut members = Vec::new();
        if g.members.len() <= MAX_PARTICIPANTES {
            let nombres = g.members.iter().map(|p| async move {
                let quien = p.aci.into();
                (quien, self.nombre(quien, Some(p.profile_key)).await)
            });
            let nombres: Vec<(Uuid, Option<String>)> = futures::stream::iter(nombres).buffered(8).collect().await;
            for (quien, nombre) in nombres {
                let is_self = Aci::from(quien) == yo;
                let propio = is_self.then(|| self.datos(|d| d.nombre.clone())).flatten();
                members.push(ChatMemberInfo {
                    id: quien.to_string(),
                    name: propio.or(nombre).unwrap_or_else(|| "Alguien".into()),
                    is_self,
                    photo: Some(foto_de(quien)),
                });
            }
        }
        Ok(ChatInfo {
            member_count: Some(g.members.len() as u32),
            members,
            description: g.description.filter(|d| !d.trim().is_empty()),
            // Las apps de Signal solo dejan hacerlas en los grupos.
            polls: Some(PollLimits {
                options: 10,
                question_length: 100,
                option_length: 100,
                anonymity: PollAnonymity::Never,
            }),
            ..Default::default()
        })
    }

    // ───────────────────────────── Mensajes guardados ─────────────────────────────

    /// La marca del mensaje que va `cuantos` por detrás de `centro` (`None`, si no hay tantos).
    async fn marca_detras(&self, hilo: &Thread, centro: u64, cuantos: u64) -> Result<Option<u64>, RpcError> {
        let detras = MessagesQueryParams {
            range: (Bound::Excluded(centro), Bound::Unbounded),
            limit: Some(cuantos + 1),
            order: MessageIterationOrder::TimestampAscending,
        };
        let marcas: Vec<u64> = self
            .almacen()?
            .messages(hilo, detras)
            .await
            .map_err(error)?
            .flatten()
            .map(|c| convertir::marca(&c))
            .collect();
        Ok(marcas.get(cuantos as usize).copied())
    }

    /// Los últimos `limite` mensajes que se ven de un chat anteriores a `antes` (alguno más si el
    /// primero lleva varias fotos: no se parte), del más antiguo al más nuevo y con sus ediciones
    /// aplicadas. `mirar`: solo entre los más recientes.
    async fn mensajes(
        &self,
        hilo: &Thread,
        antes: Option<u64>,
        limite: usize,
        mirar: Option<u64>,
    ) -> Result<Vec<ChatMessage>, RpcError> {
        let yo = self.yo()?;
        let almacen = self.almacen()?;
        let chat = id_chat(hilo);
        let mut v: Vec<ChatMessage> = Vec::new();
        // De atrás adelante, por bloques. Un bloque empieza en la marca en la que acabó el
        // anterior, por si hay varios con la misma.
        let bloque = mirar.unwrap_or(BLOQUE);
        let mut hasta = antes.map_or(Bound::Unbounded, Bound::Excluded);
        let mut vistos: HashSet<(u64, ServiceId)> = HashSet::new();
        let mut desde = 0;
        while v.len() < limite {
            let busqueda = MessagesQueryParams {
                range: (Bound::Unbounded, hasta),
                limit: Some(bloque),
                order: MessageIterationOrder::TimestampDescending,
            };
            let filas: Vec<_> = almacen.messages(hilo, busqueda).await.map_err(error)?.collect();
            let (cuantas, antes_vistos) = (filas.len() as u64, vistos.len());
            for c in filas.into_iter().flatten() {
                let ts = convertir::marca(&c);
                if v.len() >= limite || !vistos.insert((ts, c.metadata.sender)) {
                    continue;
                }
                desde = ts;
                v.extend(self.convertir(&chat, &c, &yo).await.into_iter().rev());
            }
            if cuantas < bloque || mirar.is_some() || vistos.len() == antes_vistos {
                break;
            }
            hasta = Bound::Included(desde);
        }
        // Lo posterior también cuenta: ediciones, reacciones y confirmaciones.
        let guardados: Vec<Content> = almacen
            .messages(hilo, desde..)
            .await
            .map_err(error)?
            .flatten()
            .filter(|c| antes.is_none_or(|a| convertir::marca(c) < a) || !convertir::se_ve(c, &yo))
            .collect();
        let ediciones = ediciones(&guardados, &yo);
        let reacciones = Reacciones::leer(&guardados, &ediciones, &yo);
        let recibido = confirmaciones(&guardados, &yo);
        for m in &mut v {
            let Some((ts, parte)) = convertir::marca_y_parte(&m.id) else { continue };
            let autor = ServiceId::parse_from_service_id_string(&m.sender_id);
            if let Some(autor) = autor.filter(|_| parte == 0) {
                m.reactions = reacciones.de(ts, autor, &yo);
            }
            if let (Some((fecha, d)), Some(autor)) = (ediciones.ultimas.get(&ts), autor) {
                let original = guardados
                    .iter()
                    .filter_map(|c| convertir::escrito(c, &yo))
                    .find(|e| e.ts == ts && e.autor == autor && e.edita.is_none());
                let Some(original) = original else { continue };
                self.aprender(autor, d).await;
                let nuevos = convertir::editados((ts, original.datos), (*fecha, d), &self.nombres.borrow(), &chat);
                if let Some(nuevo) = nuevos.into_iter().nth(parte) {
                    m.content = nuevo;
                    m.edit_date = Some((*fecha / 1000) as i64);
                }
            }
            if let (Some(estado), Some(r)) = (&mut m.status, recibido.get(&ts)) {
                *estado = (*estado).max(*r);
            }
        }
        let encuestas = v.iter().filter(|m| matches!(m.content, MessageContent::Poll(_)));
        if let Some(primera) = encuestas.filter_map(|m| Some(convertir::marca_y_parte(&m.id)?.0)).min() {
            // Se puede votar mucho después.
            let votos = self.votos(hilo, primera).await?;
            for m in &mut v {
                let (Some((ts, _)), Some(autor)) =
                    (convertir::marca_y_parte(&m.id), ServiceId::parse_from_service_id_string(&m.sender_id))
                else {
                    continue;
                };
                if let MessageContent::Poll(p) = &mut m.content {
                    votos.poner(p, (ts, autor.raw_uuid()), &yo.into());
                }
            }
        }
        v.reverse();
        Ok(v)
    }

    /// Guarda los mensajes de la copia del móvil. Devuelve cuántos.
    async fn importar(&self, copia: impl futures::AsyncRead + Unpin) -> Result<usize, String> {
        let almacen = self.almacen().map_err(|e| e.message)?;
        let yo = self.yo().map_err(|e| e.message)?;
        let mut lector = historial::Lector::nuevo(copia, yo).await?;
        let ahora = ahora_ms();
        let (mut cuantos, mut leidos, mut caducan) = (0, HashMap::<String, u64>::new(), Vec::new());
        let mut encuestas = Vec::new();
        let mut leidos_ya = 0;
        self.salida.evento(events::HISTORY_SYNC, HistorySyncEvent::Importing { messages: 0 });
        // Si se corta a medias, lo guardado se queda.
        let resultado = loop {
            let i = match lector.siguiente().await {
                Ok(Some(i)) => i,
                Ok(None) => break Ok(()),
                Err(e) => break Err(e),
            };
            leidos_ya += 1;
            if leidos_ya % PASO_HISTORIAL == 0 {
                self.salida.evento(events::HISTORY_SYNC, HistorySyncEvent::Importing { messages: leidos_ya });
            }
            if i.caduca.is_some_and(|c| c <= ahora) {
                continue;
            }
            let chat = id_chat(&i.hilo);
            // Lo que ya ha llegado por el camino normal no se toca.
            let ya = almacen.message(&i.hilo, i.ts).await.map_err(|e| e.to_string())?;
            let falta = ya.is_none_or(|c| {
                matches!(c.body, ContentBody::ReceiptMessage(_))
                    || convertir::escrito(&c, &yo).is_some_and(|e| convertir::incompleto(e.datos))
            });
            if falta {
                for c in i.contenidos.into_iter().chain(i.confirmado) {
                    almacen.save_message(&i.hilo, c).await.map_err(|e| e.to_string())?;
                }
                cuantos += 1;
                if let Some(e) = i.encuesta {
                    encuestas.push((convertir::origen(&chat, i.ts), e));
                }
            }
            // También las de lo que ya estaba: puede haberlo traído una versión que no las leía.
            for r in i.reacciones {
                if almacen.message(&i.hilo, convertir::marca(&r)).await.map_err(|e| e.to_string())?.is_none() {
                    almacen.save_message(&i.hilo, r).await.map_err(|e| e.to_string())?;
                }
            }
            if let Some(cuando) = i.caduca {
                caducan.push(Caduca { chat: chat.clone(), mensaje: i.ts, cuando });
            }
            if i.leido {
                let marca = leidos.entry(chat).or_default();
                *marca = (*marca).max(i.ts);
            }
        };
        self.cambiar(|d| {
            for (chat, ts) in leidos {
                let marca = d.leidos.entry(chat).or_default();
                *marca = (*marca).max(ts);
            }
            d.caducan.extend(caducan);
            d.encuestas.extend(encuestas);
        });
        self.caducidad.notify_one();
        resultado.map(|()| cuantos)
    }

    /// Un mensaje de Signal para el núcleo: con varias fotos, uno por cada una. Vacío: no se ve
    /// (una reacción, una edición…).
    async fn convertir(&self, chat: &str, c: &Content, yo: &Aci) -> Vec<ChatMessage> {
        let base = |autor: ServiceId, ts: u64, content| ChatMessage {
            id: convertir::id_mensaje(ts, 0),
            chat_id: chat.to_string(),
            sender_id: autor.service_id_string(),
            sender_name: self.nombre_sabido(&autor.raw_uuid().to_string()),
            outgoing: false,
            date: (ts / 1000) as i64,
            edit_date: None,
            reply_to: None,
            forwarded: false,
            forwarded_from: None,
            status: None,
            reactions: Vec::new(),
            album: None,
            views: None,
            comments: None,
            buttons: Vec::new(),
            content,
        };
        if let Some(video) = convertir::llamada(c) {
            self.nombre(c.metadata.sender.raw_uuid(), None).await;
            // TODO(i18n): con Fluent (§9).
            let description = format!("{}; se contesta en el móvil", if video { "videollamada" } else { "llamada" });
            return vec![base(c.metadata.sender, convertir::marca(c), MessageContent::Unsupported { description })];
        }
        let Some(e) = convertir::escrito(c, yo).filter(|e| e.edita.is_none()) else { return Vec::new() };
        self.aprender(e.autor, e.datos).await;
        let origen = convertir::origen(chat, e.ts);
        let partes = convertir::contenidos(e.datos, &self.nombres.borrow(), &origen);
        let album = (partes.len() > 1).then(|| e.ts.to_string());
        let partes = partes.into_iter().enumerate().map(|(i, content)| {
            let mut m = base(e.autor, e.ts, content);
            m.id = convertir::id_mensaje(e.ts, i);
            m.album.clone_from(&album);
            m.outgoing = e.propio;
            // En «Notas personales» no hay nadie que lo reciba.
            m.status = (e.propio && chat != yo.service_id_string()).then_some(MessageStatus::Sent);
            // La cita, solo en el primero.
            let cita = e.datos.quote.as_ref().and_then(|q| q.id).filter(|_| i == 0);
            m.reply_to = cita.map(|ts| convertir::id_mensaje(ts, 0));
            if e.propio {
                m.sender_name = self.datos(|d| d.nombre.clone());
            }
            m
        });
        partes.collect()
    }

    /// Los mensajes recibidos que no están leídos: quién lo envió, su marca, cuántos segundos dura
    /// si es temporal y cuántos son en Zumby (uno por foto).
    async fn sin_leer(&self, hilo: &Thread) -> Result<Vec<(ServiceId, u64, u32, usize)>, RpcError> {
        let yo = self.yo()?;
        let chat = id_chat(hilo);
        let leido = self.datos(|d| d.leidos.get(&chat).copied().unwrap_or(0));
        let nada = Nombres::new();
        let guardados = self.almacen()?.messages(hilo, leido.saturating_add(1)..).await.map_err(error)?;
        Ok(guardados
            .flatten()
            .filter_map(|c| {
                let e = convertir::escrito(&c, &yo)?;
                if e.propio || e.edita.is_some() {
                    return None;
                }
                let cuantos = convertir::contenidos(e.datos, &nada, "").len();
                (cuantos > 0).then(|| (e.autor, e.ts, e.datos.expire_timer(), cuantos))
            })
            .collect())
    }

    /// Los mensajes temporales empiezan a contar desde `desde` (milisegundos).
    fn contar(&self, chat: &str, mensajes: impl IntoIterator<Item = (u64, u32)>, desde: u64) {
        let nuevos: Vec<Caduca> = mensajes
            .into_iter()
            .filter(|(_, segundos)| *segundos > 0)
            .map(|(mensaje, s)| Caduca { chat: chat.into(), mensaje, cuando: desde + u64::from(s) * 1000 })
            .collect();
        if nuevos.is_empty() {
            return;
        }
        self.cambiar(|d| {
            for n in nuevos {
                if !d.caducan.iter().any(|c| c.chat == n.chat && c.mensaje == n.mensaje) {
                    d.caducan.push(n);
                }
            }
        });
        self.caducidad.notify_one();
    }

    /// Quita del todo unos mensajes (y sus ediciones): aquí y en el núcleo.
    async fn olvidar(&self, chat: &str, marcas: &[u64]) {
        if let Err(e) = self.quitar(chat, marcas).await {
            eprintln!("[mod-signal] no se pudieron quitar mensajes caducados: {}", e.message);
        }
        let message_ids = marcas.iter().flat_map(|ts| convertir::ids_posibles(*ts)).collect();
        self.salida
            .evento(events::MESSAGE_DELETED, MessageDeletedEvent { chat_id: chat.into(), message_ids, gone: true });
    }

    // ───────────────────────────── Enviar ─────────────────────────────

    /// Envía algo a un chat, detrás de lo que ya se esté enviando. `cuerpo` recibe la marca de tiempo.
    async fn enviar<C: Into<ContentBody>>(
        &self,
        hilo: &Thread,
        cuerpo: impl FnOnce(u64) -> C,
    ) -> Result<Content, RpcError> {
        let mut cuenta = self.cuenta()?;
        let mut ultima = self.envio.lock().await;
        let ts = siguiente(&mut ultima);
        let cuerpo = cuerpo(ts).into();
        match hilo {
            Thread::Contact(quien) => Box::pin(cuenta.send_message(*quien, cuerpo, ts)).await,
            Thread::Group(clave) => Box::pin(cuenta.send_message_to_group(clave, cuerpo, ts)).await,
        }
        .map_err(error_signal)
    }

    async fn enviar_texto(&self, p: SendTextParams) -> Result<ChatMessage, RpcError> {
        let (body, body_ranges) = convertir::a_signal(&p.text);
        let d = DataMessage { body: Some(body), body_ranges, ..Default::default() };
        self.enviar_datos(&p.chat_id, p.reply_to.as_deref(), d).await
    }

    /// Envía un mensaje de los que se ven, con su cita si responde a otro.
    async fn enviar_datos(&self, chat: &str, respuesta: Option<&str>, d: DataMessage) -> Result<ChatMessage, RpcError> {
        let hilo = self.hilo(chat).await?;
        let yo = self.yo()?;
        let quote = match respuesta {
            Some(id) => self.cita(&hilo, marca_de(id)?, &yo).await?,
            None => None,
        };
        let enviado = self.enviar(&hilo, |ts| DataMessage { quote, timestamp: Some(ts), ..d }).await?;
        if let Some(e) = convertir::escrito(&enviado, &yo) {
            self.contar(chat, [(e.ts, e.datos.expire_timer())], e.ts);
        }
        self.convertir(chat, &enviado, &yo).await.into_iter().next().ok_or_else(|| error("el mensaje está vacío"))
    }

    async fn enviar_medio(&self, p: SendMediaParams) -> Result<ChatMessage, RpcError> {
        let hilo = self.hilo(&p.chat_id).await?;
        let yo = self.yo()?;
        // TODO(i18n): con Fluent (§9).
        let origen = PathBuf::from(&p.path);
        if tokio::fs::metadata(&origen).await.map_err(error)?.len() > ficheros::MAX_FICHERO {
            return Err(error("no admite ficheros de más de 100 MB"));
        }
        let (kind, ruta) = (p.kind, origen.clone());
        let (bytes, tipo) = tokio::task::spawn_blocking(move || {
            let bytes = std::fs::read(&ruta).map_err(|e| e.to_string())?;
            Ok::<_, String>(match kind {
                MediaKind::Photo => {
                    let limpia = ficheros::sin_metadatos(&bytes)?;
                    let tipo = ficheros::tipo_foto(&limpia);
                    (limpia, Some(tipo))
                }
                MediaKind::Voice => (ficheros::a_mp3(&bytes)?, Some("audio/mpeg")),
                _ => (bytes, None),
            })
        })
        .await
        .map_err(error)?
        .map_err(error)?;

        let voz = kind == MediaKind::Voice;
        let spec = AttachmentSpec {
            content_type: tipo
                .map(String::from)
                .or(p.mime.clone())
                .unwrap_or_else(|| "application/octet-stream".into()),
            length: bytes.len(),
            file_name: p.file_name.clone().filter(|_| !voz),
            voice_note: Some(voz),
            width: p.width,
            height: p.height,
            ..Default::default()
        };
        let cuenta = self.cuenta()?;
        let adjunto =
            Box::pin(cuenta.upload_attachment(spec, bytes.clone())).await.map_err(error_signal)?.map_err(|e| {
                eprintln!("[mod-signal] no se pudo subir un fichero: {e}");
                error("no se pudo subir el fichero")
            })?;
        let quote = match &p.reply_to {
            Some(id) => self.cita(&hilo, marca_de(id)?, &yo).await?,
            None => None,
        };
        let (body, body_ranges) = convertir::a_signal(&p.caption);
        let enviado = self
            .enviar(&hilo, |ts| DataMessage {
                body: Some(body).filter(|b| !b.is_empty()),
                body_ranges,
                quote,
                attachments: vec![adjunto.clone()],
                timestamp: Some(ts),
                ..Default::default()
            })
            .await?;
        let mut m =
            self.convertir(&p.chat_id, &enviado, &yo).await.pop().ok_or_else(|| error("el mensaje está vacío"))?;
        if let Some(e) = convertir::escrito(&enviado, &yo) {
            // Ya está aquí: que no se baje. La copia que hizo el núcleo sobra.
            let ruta = ficheros::ruta(&self.ficheros(), &p.chat_id, e.ts, "a0", &adjunto);
            match ficheros::guardar(&ruta, &bytes) {
                Ok(()) => {
                    let _ = std::fs::remove_file(&origen);
                }
                Err(e) => eprintln!("[mod-signal] no se pudo guardar lo enviado: {e}"),
            }
            self.contar(&p.chat_id, [(e.ts, e.datos.expire_timer())], e.ts);
        }
        // Signal no guarda la duración ni la onda.
        match &mut m.content {
            MessageContent::Voice { file, duration } => {
                *duration = p.duration;
                file.waveform = p.waveform;
            }
            MessageContent::Audio { duration, .. } | MessageContent::Video { duration, .. } => *duration = p.duration,
            _ => {}
        }
        Ok(m)
    }

    // ───────────────────────────── Encuestas ─────────────────────────────

    /// Los votos de las encuestas de un chat desde `desde`.
    async fn votos(&self, hilo: &Thread, desde: u64) -> Result<Votos, RpcError> {
        let yo = self.yo()?;
        let guardados: Vec<Content> = self.almacen()?.messages(hilo, desde..).await.map_err(error)?.flatten().collect();
        let mut votos = Votos::leer(&guardados, &yo);
        // Los del historial.
        let chat = id_chat(hilo);
        for e in guardados.iter().filter_map(|c| convertir::escrito(c, &yo)) {
            if e.datos.poll_create.is_none() {
                continue;
            }
            let encuesta = (e.ts, e.autor.raw_uuid());
            let Some(antes) = self.datos(|d| d.encuestas.get(&convertir::origen(&chat, e.ts)).cloned()) else {
                continue;
            };
            if antes.cerrada {
                votos.cerrar(encuesta);
            }
            for (quien, vez, opciones) in antes.votos {
                // Los que han llegado después mandan.
                if votos.de(encuesta, &quien).0 < vez {
                    votos.apuntar(encuesta, quien, vez, opciones);
                }
            }
        }
        Ok(votos)
    }

    async fn votar(&self, p: VoteParams) -> Result<(), RpcError> {
        // TODO(i18n): con Fluent (§9).
        let _turno = self.voto.lock().await;
        let hilo = self.hilo(&p.chat_id).await?;
        let yo = self.yo()?;
        let ts = marca_de(&p.message_id)?;
        let c = self.almacen()?.message(&hilo, ts).await.map_err(error)?;
        let e = c.as_ref().and_then(|c| convertir::escrito(c, &yo)).ok_or_else(|| error("el mensaje ya no está"))?;
        let encuesta = e.datos.poll_create.as_ref().ok_or_else(|| error("este mensaje no es una encuesta"))?;
        if p.option as usize >= encuesta.options.len() {
            return Err(error("no existe esa opción"));
        }
        let autor = e.autor.raw_uuid();
        let votos = self.votos(&hilo, ts).await?;
        if votos.cerrada((ts, autor)) {
            return Err(error("la encuesta está cerrada"));
        }
        let (veces, mut option_indexes) = votos.de((ts, autor), &yo.into());
        option_indexes.retain(|o| encuesta.allow_multiple() && *o != p.option);
        if p.add {
            option_indexes.push(p.option);
            option_indexes.sort_unstable();
        }
        let poll_vote = data_message::PollVote {
            target_author_aci_binary: Some(autor.as_bytes().to_vec()),
            target_sent_timestamp: Some(ts),
            option_indexes,
            vote_count: Some(veces + 1),
        };
        self.enviar(&hilo, |ahora| DataMessage {
            poll_vote: Some(poll_vote),
            required_protocol_version: Some(data_message::ProtocolVersion::Polls as u32),
            timestamp: Some(ahora),
            ..Default::default()
        })
        .await?;
        self.avisar_encuesta(&hilo, ts).await
    }

    /// Solo la cierra quien la hizo.
    async fn cerrar_encuesta(&self, chat: &str, ts: u64) -> Result<(), RpcError> {
        let hilo = self.hilo(chat).await?;
        let yo = self.yo()?;
        let c = self.almacen()?.message(&hilo, ts).await.map_err(error)?;
        let es_mia = c
            .as_ref()
            .and_then(|c| convertir::escrito(c, &yo))
            .is_some_and(|e| e.propio && e.datos.poll_create.is_some());
        // TODO(i18n): con Fluent (§9).
        if !es_mia {
            return Err(error("no es una encuesta tuya"));
        }
        self.enviar(&hilo, |ahora| DataMessage {
            poll_terminate: Some(data_message::PollTerminate { target_sent_timestamp: Some(ts) }),
            required_protocol_version: Some(data_message::ProtocolVersion::Polls as u32),
            timestamp: Some(ahora),
            ..Default::default()
        })
        .await?;
        self.avisar_encuesta(&hilo, ts).await
    }

    /// Los contactos de los que se sabe el teléfono: Signal casi nunca lo da.
    async fn agenda(&self) -> Result<Vec<ContactCard>, RpcError> {
        let yo = self.yo()?;
        let contactos = self.almacen()?.contacts().await.map_err(error)?;
        let con_telefono = contactos.flatten().filter(|c| Aci::from(c.uuid) != yo).filter_map(|c| {
            let name = Some(c.name.trim().to_string()).filter(|n| !n.is_empty())?;
            let telefono = c.phone_number?.format().mode(phonenumber::Mode::International).to_string();
            Some(ContactCard { name, phones: vec![telefono], ..Default::default() })
        });
        Ok(con_telefono.collect())
    }

    /// Han cambiado los votos de una encuesta, o se ha cerrado.
    async fn avisar_encuesta(&self, hilo: &Thread, ts: u64) -> Result<(), RpcError> {
        let yo = self.yo()?;
        let Some(c) = self.almacen()?.message(hilo, ts).await.map_err(error)? else { return Ok(()) };
        let Some(e) = convertir::escrito(&c, &yo) else { return Ok(()) };
        let contenido = convertir::contenidos(e.datos, &Nombres::new(), "").into_iter().next();
        let Some(MessageContent::Poll(mut p)) = contenido else { return Ok(()) };
        self.votos(hilo, ts).await?.poner(&mut p, (ts, e.autor.raw_uuid()), &yo.into());
        // Sin fecha de edición: no sale como «editado».
        self.salida.evento(
            events::MESSAGE_EDITED,
            MessageEditedEvent {
                chat_id: id_chat(hilo),
                message_id: convertir::id_mensaje(ts, 0),
                content: Some(MessageContent::Poll(p)),
                edit_date: None,
                buttons: None,
            },
        );
        Ok(())
    }

    // ───────────────────────────── Ficheros ─────────────────────────────

    fn ficheros(&self) -> PathBuf {
        self.carpeta.borrow().join("ficheros")
    }

    /// Baja un fichero (`chat/marca/parte`), si no está ya, y dice dónde ha quedado.
    async fn descargar(&self, id: &str) -> Result<PathBuf, RpcError> {
        // TODO(i18n): con Fluent (§9).
        if let Some(id) = id.strip_prefix(historias::ORIGEN) {
            return self.bajar_estado(id).await;
        }
        let no_valido = || RpcError::new(RpcError::INVALID_PARAMS, "fichero no válido");
        let mut trozos = id.rsplitn(3, '/');
        let (Some(parte), Some(ts), Some(chat)) = (trozos.next(), trozos.next(), trozos.next()) else {
            return Err(no_valido());
        };
        let ts: u64 = ts.parse().map_err(|_| no_valido())?;
        let hilo = self.hilo(chat).await?;
        let yo = self.yo()?;
        let c = self.almacen()?.message(&hilo, ts).await.map_err(error)?;
        let e = c.as_ref().and_then(|c| convertir::escrito(c, &yo)).ok_or_else(|| error("el mensaje ya no está"))?;
        let p = convertir::puntero(e.datos, parte).ok_or_else(|| error("el mensaje ya no está"))?;
        let ruta = ficheros::ruta(&self.ficheros(), chat, ts, parte, p);
        if ruta.exists() {
            return Ok(ruta);
        }
        let no_esta = || error("el fichero ya no está en Signal");
        let bajado = {
            let _turno = self.descargas.turno.acquire().await.map_err(error)?;
            ficheros::bajar(SignalServers::Production, p).await
        };
        let bytes = match bajado {
            Ok(b) => b,
            Err(ficheros::Fallo::Otro(e)) => return Err(error(e)),
            Err(ficheros::Fallo::NoEsta) => match (&e.datos.sticker, convertir::sitio(e.datos, parte)) {
                // Los stickers siguen en su paquete.
                (Some(s), _) if parte == "s" => {
                    let _turno = self.descargas.turno.acquire().await.map_err(error)?;
                    let cuenta = self.cuenta()?;
                    Box::pin(cuenta.download_sticker(s.pack_id(), s.pack_key(), s.sticker_id()))
                        .await
                        .map_err(|_| no_esta())?
                }
                (_, Some(sitio)) => {
                    let nuevo = self.pedir_al_movil(&hilo, e.autor, ts, sitio).await.ok_or_else(no_esta)?;
                    let _turno = self.descargas.turno.acquire().await.map_err(error)?;
                    match ficheros::bajar(SignalServers::Production, &nuevo).await {
                        Ok(b) => b,
                        Err(ficheros::Fallo::Otro(e)) => return Err(error(e)),
                        Err(ficheros::Fallo::NoEsta) => return Err(no_esta()),
                    }
                }
                _ => return Err(no_esta()),
            },
        };
        // Puede haberse borrado o caducado mientras se bajaba.
        let sigue = self.almacen()?.message(&hilo, ts).await.map_err(error)?;
        if sigue.as_ref().and_then(|c| convertir::escrito(c, &yo)).is_none() {
            return Err(error("el mensaje ya no está"));
        }
        ficheros::guardar(&ruta, &bytes).map_err(error)?;
        Ok(ruta)
    }

    /// Pide al móvil que vuelva a subir los adjuntos de un mensaje y espera el de `sitio`. `None`:
    /// no lo tiene o no contesta.
    async fn pedir_al_movil(
        &self,
        hilo: &Thread,
        autor: ServiceId,
        ts: u64,
        sitio: usize,
    ) -> Option<AttachmentPointer> {
        let d = &self.descargas;
        if d.callado.get().is_some_and(|c| c.elapsed() < DESCANSO_MOVIL) {
            return None;
        }
        // Las fotos de un álbum van en la misma petición.
        let nuevo = !d.pedidos.borrow().contains_key(&ts);
        if nuevo {
            d.pedidos.borrow_mut().insert(ts, None);
            let peticion = sync_message::AttachmentBackfillRequest {
                target_message: Some(AddressableMessage {
                    author: Some(addressable_message::Author::AuthorServiceIdBinary(autor.service_id_binary())),
                    sent_timestamp: Some(ts),
                }),
                target_conversation: Some(ConversationIdentifier { identifier: Some(conversacion(hilo)) }),
            };
            let content = Some(sync_message::Content::AttachmentBackfillRequest(peticion));
            let aviso = SyncMessage { content, ..SyncMessage::with_padding(&mut rand::rng()) };
            let yo = Thread::Contact(self.yo().ok()?.into());
            if let Err(e) = self.enviar(&yo, |_| aviso).await {
                eprintln!("[mod-signal] no se pudo pedir un fichero al móvil: {}", e.message);
                d.pedidos.borrow_mut().remove(&ts);
                d.contestado.notify_waiters();
                return None;
            }
        }
        let espera = async {
            loop {
                let aviso = d.contestado.notified();
                match d.pedidos.borrow().get(&ts) {
                    None => return None,
                    Some(None) => {}
                    Some(Some(v)) => match v.get(sitio) {
                        Some(Resubido::Listo(p)) => return Some((**p).clone()),
                        Some(Resubido::Subiendo) => {}
                        Some(Resubido::Perdido) | None => return None,
                    },
                }
                aviso.await;
            }
        };
        match tokio::time::timeout(ESPERA_MOVIL, espera).await {
            Ok(p) => p,
            Err(_) => {
                // Si no ha dicho nada, estará apagado o sin conexión. Se podrá volver a pedir.
                if matches!(d.pedidos.borrow_mut().remove(&ts), Some(None)) {
                    d.callado.set(Some(Instant::now()));
                }
                None
            }
        }
    }

    /// El móvil contesta a [`Self::pedir_al_movil`].
    fn resubidos(&self, r: &sync_message::AttachmentBackfillResponse) {
        use sync_message::attachment_backfill_response::{Data, attachment_data};
        let Some(ts) = r.target_message.as_ref().and_then(|m| m.sent_timestamp) else { return };
        let d = &self.descargas;
        d.callado.set(None);
        let estados = match &r.data {
            Some(Data::Attachments(l)) => l
                .attachments
                .iter()
                .map(|a| match &a.data {
                    Some(attachment_data::Data::Attachment(p)) => Resubido::Listo(Box::new(p.clone())),
                    Some(attachment_data::Data::Status(s)) if *s == attachment_data::Status::Pending as i32 => {
                        Resubido::Subiendo
                    }
                    _ => Resubido::Perdido,
                })
                .collect(),
            // No tiene el mensaje.
            _ => Vec::new(),
        };
        if let Some(p) = d.pedidos.borrow_mut().get_mut(&ts) {
            *p = Some(estados);
        }
        d.contestado.notify_waiters();
    }

    /// Los ids en Zumby de un mensaje guardado.
    async fn ids(&self, hilo: &Thread, ts: u64) -> Vec<String> {
        let cuantos = async {
            let c = self.almacen().ok()?.message(hilo, ts).await.ok()??;
            let e = convertir::escrito(&c, &self.yo().ok()?)?;
            Some(convertir::contenidos(e.datos, &Nombres::new(), "").len())
        };
        (0..cuantos.await.unwrap_or(1).max(1)).map(|i| convertir::id_mensaje(ts, i)).collect()
    }

    /// La cita de un mensaje para responderle. Si ya no está guardado, se responde sin ella.
    async fn cita(&self, hilo: &Thread, ts: u64, yo: &Aci) -> Result<Option<data_message::Quote>, RpcError> {
        let Some(c) = self.almacen()?.message(hilo, ts).await.map_err(error)? else { return Ok(None) };
        let Some(e) = convertir::escrito(&c, yo) else { return Ok(None) };
        let autor = e.autor.raw_uuid();
        let encuesta = e.datos.poll_create.as_ref();
        let tipo = if encuesta.is_some() { data_message::quote::Type::Poll } else { data_message::quote::Type::Normal };
        Ok(Some(data_message::Quote {
            id: Some(ts),
            author_aci: Some(autor.to_string()),
            author_aci_binary: Some(autor.as_bytes().to_vec()),
            text: Some(encuesta.map_or(e.datos.body(), |p| p.question()).to_string()),
            body_ranges: e.datos.body_ranges.clone(),
            r#type: Some(tipo as i32),
            ..Default::default()
        }))
    }

    /// Leídos: lo saben tus otros dispositivos y, si lo tienes activado en Signal, quien los envió.
    async fn marcar_leido(&self, chat: &str) -> Result<(), RpcError> {
        let hilo = self.hilo(chat).await?;
        let sin_leer = self.sin_leer(&hilo).await?;
        let Some(ultimo) = sin_leer.iter().map(|m| m.1).max() else { return Ok(()) };
        self.leidos_hasta(chat, ultimo);
        self.contar(chat, sin_leer.iter().map(|m| (m.1, m.2)), ahora_ms());

        let read: Vec<sync_message::Read> = sin_leer
            .iter()
            .map(|(autor, ts, ..)| {
                let autor = autor.raw_uuid();
                sync_message::Read {
                    sender_aci: Some(autor.to_string()),
                    sender_aci_binary: Some(autor.as_bytes().to_vec()),
                    timestamp: Some(*ts),
                }
            })
            .collect();
        let yo = Thread::Contact(self.yo()?.into());
        let aviso = SyncMessage { read, ..SyncMessage::with_padding(&mut rand::rng()) };
        self.enviar(&yo, |_| aviso).await?;

        if !self.cuenta()?.settings().read_receipts {
            return Ok(());
        }
        let mut por_autor: HashMap<ServiceId, Vec<u64>> = HashMap::new();
        for (autor, ts, ..) in sin_leer {
            por_autor.entry(autor).or_default().push(ts);
        }
        for (autor, timestamp) in por_autor {
            let leido = ReceiptMessage { r#type: Some(receipt_message::Type::Read as i32), timestamp };
            self.enviar(&Thread::Contact(autor), |_| leido).await?;
        }
        Ok(())
    }

    fn leidos_hasta(&self, chat: &str, ts: u64) {
        self.cambiar(|d| {
            let marca = d.leidos.entry(chat.into()).or_default();
            *marca = (*marca).max(ts);
        });
    }

    // ───────────────────────────── Lo que llega ─────────────────────────────

    async fn tratar(&self, recibido: Received) -> Result<(), RpcError> {
        let c = match recibido {
            Received::Content(c) => c,
            // Ya está todo lo que esperaba en el servidor.
            Received::QueueEmpty => {
                self.repasar_chats().await?;
                return Ok(());
            }
            Received::DecryptionError(_) => {
                eprintln!("[mod-signal] un mensaje no se ha podido descifrar");
                return Ok(());
            }
        };
        let yo = self.yo()?;
        match &c.body {
            ContentBody::ReceiptMessage(r) => return self.confirmacion(&c, r, &yo).await,
            ContentBody::TypingMessage(t) => {
                let quien = c.metadata.sender;
                // `group_id` ya es el identificador público del grupo.
                let chat_id = t.group_id.as_deref().map_or_else(|| quien.service_id_string(), hex::encode);
                self.salida.evento(
                    events::TYPING,
                    TypingEvent {
                        chat_id,
                        sender_id: quien.service_id_string(),
                        sender_name: self.nombre(quien.raw_uuid(), None).await,
                        typing: t.action() == presage::proto::typing_message::Action::Started,
                        activity: ChatActivity::default(),
                    },
                );
                return Ok(());
            }
            ContentBody::StoryMessage(_) => return self.repasar_estados().await,
            ContentBody::SynchronizeMessage(s) => {
                self.sincronizacion(s).await?;
                if let Some(sync_message::Content::Sent(enviado)) = &s.content
                    && (enviado.story_message.is_some() || !enviado.story_message_recipients.is_empty())
                {
                    return self.publicado_en_otro(enviado).await;
                }
                if !s.viewed.is_empty() {
                    return self.repasar_estados().await;
                }
            }
            _ => {}
        }
        let Ok(hilo) = Thread::try_from(&*c) else { return Ok(()) };
        let chat = id_chat(&hilo);
        if let Some(e) = convertir::escrito(&c, &yo) {
            if let Some(ts) = e.edita {
                return self.edicion(&hilo, &e, ts).await;
            }
            let encuesta = e.datos.poll_vote.as_ref().and_then(convertir::votada).map(|v| v.0);
            if let Some(ts) = encuesta.or_else(|| convertir::cierra(e.datos)) {
                return self.avisar_encuesta(&hilo, ts).await;
            }
            if e.datos.delete.is_some() || e.datos.admin_delete.is_some() {
                // Puede ser de un estado.
                self.repasar_estados().await?;
                return self.borrado(&hilo, e.autor, e.datos).await;
            }
            if let Some(r) = e.datos.reaction.as_ref().filter(|_| e.datos.story_context.is_none()) {
                let Some((ts, autor)) = convertir::reaccionado(r) else { return Ok(()) };
                return self.avisar_reacciones(&hilo, ts, Aci::from(autor).into()).await;
            }
            if e.propio && matches!(c.body, ContentBody::SynchronizeMessage(_)) {
                let desde = match &c.body {
                    ContentBody::SynchronizeMessage(SyncMessage {
                        content: Some(sync_message::Content::Sent(s)),
                        ..
                    }) => s.expiration_start_timestamp.unwrap_or(e.ts),
                    _ => e.ts,
                };
                self.contar(&chat, [(e.ts, e.datos.expire_timer())], desde);
            }
        }
        let mensajes = self.convertir(&chat, &c, &yo).await;
        // Un grupo se crea o cambia con mensajes sin nada que ver.
        if !mensajes.is_empty() || matches!(hilo, Thread::Group(_)) {
            let sumara = mensajes.iter().filter(|m| !m.outgoing).count();
            self.avisar_chat(&hilo, sumara as u32).await?;
        }
        for m in mensajes {
            self.salida.evento(events::MESSAGE, m);
        }
        Ok(())
    }

    async fn edicion(&self, hilo: &Thread, e: &convertir::Escrito<'_>, ts: u64) -> Result<(), RpcError> {
        // Solo puede editarlo quien lo escribió.
        let Some((original, primero)) = self.original(hilo, ts, e.autor).await? else { return Ok(()) };
        self.aprender(e.autor, e.datos).await;
        let chat = id_chat(hilo);
        // El texto va en el primero de sus mensajes.
        let content = convertir::editados((original, &primero), (e.ts, e.datos), &self.nombres.borrow(), &chat)
            .into_iter()
            .next();
        self.salida.evento(
            events::MESSAGE_EDITED,
            MessageEditedEvent {
                chat_id: chat,
                message_id: convertir::id_mensaje(original, 0),
                content,
                edit_date: Some((e.ts / 1000) as i64),
                buttons: None,
            },
        );
        Ok(())
    }

    /// Alguien ha recibido o leído mensajes tuyos.
    async fn confirmacion(&self, c: &Content, r: &ReceiptMessage, yo: &Aci) -> Result<(), RpcError> {
        let status = match r.r#type() {
            receipt_message::Type::Delivery => MessageStatus::Delivered,
            receipt_message::Type::Read | receipt_message::Type::Viewed => MessageStatus::Read,
        };
        if c.metadata.sender == *yo {
            return Ok(());
        }
        if r.r#type() == receipt_message::Type::Viewed {
            self.estados_vistos(c.metadata.sender.raw_uuid(), &r.timestamp);
        }
        let almacen = self.almacen()?;
        for ts in &r.timestamp {
            // La confirmación no dice de qué chat es el mensaje.
            let hilo = almacen.thread_for_sender_and_timestamp(&(*yo).into(), *ts).await.map_err(error)?;
            let Some(hilo) = hilo else { continue };
            for message_id in self.ids(&hilo, *ts).await {
                let chat_id = id_chat(&hilo);
                self.salida.evento(events::RECEIPT, ReceiptEvent { chat_id, message_id, status, up_to: false });
            }
        }
        Ok(())
    }

    /// Lo que mandan tus otros dispositivos (menos los mensajes enviados).
    async fn sincronizacion(&self, s: &SyncMessage) -> Result<(), RpcError> {
        use sync_message::Content as Sinc;
        let almacen = self.almacen()?;
        // Leídos en el móvil.
        let mut chats: BTreeMap<String, (Thread, u64)> = BTreeMap::new();
        for l in &s.read {
            let (Some(autor), Some(ts)) = (l.parse_sender_aci(), l.timestamp) else { continue };
            let hilo = almacen.thread_for_sender_and_timestamp(&autor.into(), ts).await.map_err(error)?;
            if let Some(hilo) = hilo {
                let marca = &mut chats.entry(id_chat(&hilo)).or_insert((hilo, ts)).1;
                *marca = (*marca).max(ts);
            }
        }
        for (chat, (hilo, ts)) in chats {
            let leidos = self.sin_leer(&hilo).await?.into_iter().filter(|m| m.1 <= ts);
            self.contar(&chat, leidos.map(|m| (m.1, m.2)), ahora_ms());
            self.leidos_hasta(&chat, ts);
            if let Some(c) = self.resumen(&hilo).await? {
                self.salida.evento(events::CHAT_UPDATED, &c);
                self.dichos.borrow_mut().insert(chat, c);
            }
        }
        match &s.content {
            // Quitados «solo para mí» en el móvil: desaparecen.
            Some(Sinc::DeleteForMe(b)) => {
                for grupo in &b.message_deletes {
                    let Some(chat) = grupo.conversation.as_ref().and_then(chat_de) else { continue };
                    let hilo = self.hilo(&chat).await?;
                    let mut marcas = Vec::new();
                    for m in &grupo.messages {
                        let autor = match &m.author {
                            Some(addressable_message::Author::AuthorServiceId(a)) => {
                                ServiceId::parse_from_service_id_string(a)
                            }
                            Some(addressable_message::Author::AuthorServiceIdBinary(a)) => {
                                ServiceId::parse_from_service_id_binary(a)
                            }
                            _ => None,
                        };
                        let (Some(autor), Some(ts)) = (autor, m.sent_timestamp) else { continue };
                        if let Some((ts, _)) = self.original(&hilo, ts, autor).await? {
                            marcas.push(ts);
                        }
                    }
                    if marcas.is_empty() {
                        continue;
                    }
                    self.quitar(&chat, &marcas).await?;
                    let message_ids = marcas.into_iter().flat_map(convertir::ids_posibles).collect();
                    let evento = MessageDeletedEvent { chat_id: chat, message_ids, gone: true };
                    self.salida.evento(events::MESSAGE_DELETED, evento);
                }
            }
            Some(Sinc::AttachmentBackfillResponse(r)) => self.resubidos(r),
            Some(Sinc::Contacts(_) | Sinc::Blocked(_) | Sinc::FetchLatest(_)) => {
                self.repasar_chats().await?;
                // Puede haber chats recién silenciados.
                self.caducidad.notify_one();
            }
            _ => {}
        }
        Ok(())
    }
}

/// La fecha y los no leídos no cuentan: los lleva el núcleo con cada mensaje.
fn misma_ficha(a: &ChatSummary, b: &ChatSummary) -> bool {
    (&a.title, a.members, a.kind, a.muted, &a.photo) == (&b.title, b.members, b.kind, b.muted, &b.photo)
}

/// Prefijos de los ids de las fotos de perfil: de una persona (y su UUID; hasta pedir su perfil no
/// se sabe si tiene) y de un grupo (su id y un resumen de dónde está, que cambia con la foto).
const FOTO: &str = "foto/";
const FOTO_GRUPO: &str = "foto-grupo/";

fn foto_de(quien: Uuid) -> String {
    format!("{FOTO}{quien}")
}

fn conversacion(hilo: &Thread) -> conversation_identifier::Identifier {
    use conversation_identifier::Identifier;
    match hilo {
        Thread::Contact(quien) => Identifier::ThreadServiceIdBinary(quien.service_id_binary()),
        Thread::Group(clave) => Identifier::ThreadGroupId(hex::decode(id_grupo(*clave)).unwrap_or_default()),
    }
}

fn chat_de(c: &ConversationIdentifier) -> Option<String> {
    use conversation_identifier::Identifier;
    match c.identifier.as_ref()? {
        Identifier::ThreadServiceId(t) => Some(ServiceId::parse_from_service_id_string(t)?.service_id_string()),
        Identifier::ThreadServiceIdBinary(b) => Some(ServiceId::parse_from_service_id_binary(b)?.service_id_string()),
        Identifier::ThreadGroupId(g) => Some(hex::encode(g)),
        Identifier::ThreadE164(_) => None,
    }
}

/// Las ediciones de unos mensajes guardados. Una puede apuntar al original o a la anterior.
#[derive(Default)]
struct Ediciones {
    /// La última de cada mensaje: su fecha (milisegundos) y lo que dice ahora.
    ultimas: HashMap<u64, (u64, DataMessage)>,
    /// De cada edición, el mensaje original.
    originales: HashMap<u64, u64>,
}

fn ediciones(guardados: &[Content], yo: &Aci) -> Ediciones {
    let escritos: Vec<_> = guardados.iter().filter_map(|c| convertir::escrito(c, yo)).collect();
    let por_marca: HashMap<u64, (ServiceId, Option<u64>)> =
        escritos.iter().map(|e| (e.ts, (e.autor, e.edita))).collect();
    let mut v = Ediciones::default();
    for e in &escritos {
        let Some(mut original) = e.edita else { continue };
        let mut valida = false;
        for _ in 0..100 {
            match por_marca.get(&original) {
                Some((autor, anterior)) if *autor == e.autor => match anterior {
                    Some(a) => original = *a,
                    None => {
                        valida = true;
                        break;
                    }
                },
                _ => break,
            }
        }
        if !valida {
            continue;
        }
        v.originales.insert(e.ts, original);
        if v.ultimas.get(&original).is_none_or(|(ts, _)| *ts < e.ts) {
            v.ultimas.insert(original, (e.ts, e.datos.clone()));
        }
    }
    v
}

/// Lo que han confirmado los demás de cada mensaje propio (de un chat individual).
fn confirmaciones(guardados: &[Content], yo: &Aci) -> HashMap<u64, MessageStatus> {
    let mut v: HashMap<u64, MessageStatus> = HashMap::new();
    for c in guardados.iter().filter(|c| c.metadata.sender != *yo) {
        let ContentBody::ReceiptMessage(r) = &c.body else { continue };
        let estado = match r.r#type() {
            receipt_message::Type::Delivery => MessageStatus::Delivered,
            _ => MessageStatus::Read,
        };
        for ts in &r.timestamp {
            let e = v.entry(*ts).or_insert(estado);
            *e = (*e).max(estado);
        }
    }
    v
}

#[cfg(test)]
mod tests;
