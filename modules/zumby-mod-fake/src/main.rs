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

mod datos;

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use zumby_protocol::{
    self as proto, Capabilities, ChatMessage, DownloadFileParams, DownloadFileResult, FormattedText, GetHistoryParams,
    HelloParams, HelloResult, Message, MessageContent, Notification, PROTOCOL_VERSION, Response, RpcError,
    SendTextParams, TypingEvent, events, methods,
};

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
    // Multimedia de prueba: `--medios CARPETA` o la variable ZUMBY_FAKE_MEDIOS (la app la pasa
    // tal cual a sus módulos).
    let medios = args.iter().position(|a| a == "--medios").and_then(|i| args.get(i + 1)).map(PathBuf::from);
    if let Some(carpeta) = medios.or_else(|| std::env::var_os("ZUMBY_FAKE_MEDIOS").map(PathBuf::from)) {
        let _ = datos::MEDIOS.set(carpeta);
    }
    let inicio = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    SIGUIENTE_ID.store(inicio, Ordering::Relaxed);
    let version = opcion("--version-protocolo").map_or(PROTOCOL_VERSION, |v| v as u32);
    let salida = Salida(Arc::new(Mutex::new(io::stdout())));
    if let Some(segundos) = opcion("--mensajes-cada").filter(|s| *s > 0) {
        let s = salida.clone();
        std::thread::spawn(move || mensajes_espontaneos(&s, Duration::from_secs(segundos)));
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

        let respuesta = match atender(&peticion.method, peticion.params, version, &salida) {
            Ok(resultado) => Response::ok(peticion.id, resultado),
            Err(error) => Response::err(peticion.id, error),
        };
        salida.escribir(&Message::Response(respuesta));

        // Tras el saludo (o un login) la sesión ya está abierta.
        if matches!(peticion.method.as_str(), methods::HELLO | methods::LOGIN) {
            salida.evento(events::LOGGED_IN, json!({ "display_name": datos::NOMBRE_PROPIO }));
        }
    }
}

fn parametros<T: serde::de::DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    serde_json::from_value(params).map_err(|e| RpcError::new(RpcError::INVALID_PARAMS, e.to_string()))
}

fn atender(metodo: &str, params: Value, version: u32, salida: &Salida) -> Result<Value, RpcError> {
    match metodo {
        methods::HELLO => {
            let hola: HelloParams = parametros(params)?;
            eprintln!("[mod-fake] hola, cuenta {} (protocolo v{})", hola.account_id, hola.protocol_version);
            Ok(json!(HelloResult {
                protocol_version: version,
                module: "fake".into(),
                module_version: env!("CARGO_PKG_VERSION").into(),
                capabilities: capacidades(),
            }))
        }
        methods::GET_CAPABILITIES => Ok(json!(capacidades())),
        methods::LOGIN | methods::LOGOUT | methods::MARK_READ | methods::SET_TYPING => Ok(Value::Null),
        methods::LIST_CHATS => Ok(json!(datos::chats())),
        methods::GET_HISTORY => {
            let p: GetHistoryParams = parametros(params)?;
            Ok(json!(datos::historial(&p.chat_id, p.before.as_deref(), p.limit)))
        }
        methods::SEND_TEXT => {
            let p: SendTextParams = parametros(params)?;
            let enviado = mensaje_nuevo(&p.chat_id, None, MessageContent::Text { text: p.text.clone() });
            contestar(salida.clone(), p.chat_id, p.text.text);
            Ok(json!(enviado))
        }
        methods::GET_CHAT_INFO => {
            let p: zumby_protocol::GetChatInfoParams = parametros(params)?;
            Ok(json!(datos::info(&p.chat_id)))
        }
        methods::DOWNLOAD_FILE => {
            let p: DownloadFileParams = parametros(params)?;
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
        qr_login: true,
        reactions: true,
        edit: true,
        delete: true,
        presence: true,
        typing: true,
        receipts: true,
        ..Capabilities::default()
    }
}

fn ahora() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Un mensaje con la fecha de ahora. Sin `autor` es propio.
fn mensaje_nuevo(chat: &str, autor: Option<(&str, &str)>, content: MessageContent) -> ChatMessage {
    ChatMessage {
        id: SIGUIENTE_ID.fetch_add(1, Ordering::Relaxed).to_string(),
        chat_id: chat.into(),
        sender_id: autor.map_or("yo", |(id, _)| id).into(),
        sender_name: autor.map(|(_, nombre)| nombre.into()),
        outgoing: autor.is_none(),
        date: ahora(),
        edit_date: None,
        reply_to: None,
        forwarded: false,
        content,
    }
}

/// El contacto escribe y contesta. A un zumbido contesta con otro (para probar el temblor).
/// En un grupo escriben dos a la vez y contestan uno tras otro.
fn contestar(salida: Salida, chat: String, recibido: String) {
    for (i, (id, nombre)) in datos::quien_contesta(&chat).into_iter().enumerate() {
        let (salida, chat, recibido) = (salida.clone(), chat.clone(), recibido.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1200 + 400 * i as u64));
            let escribiendo = |activo: bool| TypingEvent {
                chat_id: chat.clone(),
                sender_id: id.into(),
                sender_name: Some(nombre.into()),
                typing: activo,
            };
            salida.evento(events::TYPING, json!(escribiendo(true)));
            std::thread::sleep(Duration::from_millis(2500 + 1500 * i as u64));
            salida.evento(events::TYPING, json!(escribiendo(false)));
            let texto = datos::respuesta(&recibido);
            let mensaje = mensaje_nuevo(&chat, Some((id, nombre)), MessageContent::Text { text: texto });
            salida.evento(events::MESSAGE, json!(mensaje));
        });
    }
}

/// Cada `cada`, un contacto distinto manda un mensaje.
fn mensajes_espontaneos(salida: &Salida, cada: Duration) {
    let mut n = 0u64;
    loop {
        std::thread::sleep(cada);
        let (chat, id, nombre, texto) = datos::espontaneo(n);
        let mensaje =
            mensaje_nuevo(chat, Some((id, nombre)), MessageContent::Text { text: FormattedText::plain(texto) });
        salida.evento(events::MESSAGE, json!(mensaje));
        n += 1;
    }
}
