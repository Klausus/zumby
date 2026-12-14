//! Protocolo entre el core y los módulos (CLAUDE.md §3, "Contrato común de los módulos").
//!
//! - JSON-RPC 2.0, **un mensaje JSON por línea** en stdin/stdout.
//! - stdout es solo para el protocolo; los registros van por stderr.
//! - Nunca se pasan datos binarios: la multimedia viaja como rutas de fichero.
//!
//! Los nombres que viajan por el cable (métodos, eventos, campos) están en inglés,
//! tal y como los documenta CLAUDE.md.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Versión del protocolo. Se intercambia en `hello`; si no coincide, el core no usa el módulo.
pub const PROTOCOL_VERSION: u32 = 1;

const JSONRPC: &str = "2.0";

/// Comandos (core → módulo).
pub mod methods {
    pub const HELLO: &str = "hello";
    pub const LOGIN: &str = "login";
    pub const LOGOUT: &str = "logout";
    pub const LIST_CHATS: &str = "list_chats";
    pub const GET_HISTORY: &str = "get_history";
    pub const SEND_TEXT: &str = "send_text";
    pub const SEND_MEDIA: &str = "send_media";
    pub const MARK_READ: &str = "mark_read";
    pub const SET_TYPING: &str = "set_typing";
    pub const REACT: &str = "react";
    pub const EDIT: &str = "edit";
    pub const DELETE: &str = "delete";
    pub const GET_CAPABILITIES: &str = "get_capabilities";
}

/// Eventos (módulo → core), enviados como notificaciones JSON-RPC.
pub mod events {
    pub const QR_CODE: &str = "qr_code";
    pub const LOGGED_IN: &str = "logged_in";
    pub const MESSAGE: &str = "message";
    pub const MESSAGE_EDITED: &str = "message_edited";
    pub const MESSAGE_DELETED: &str = "message_deleted";
    pub const RECEIPT: &str = "receipt";
    pub const TYPING: &str = "typing";
    pub const PRESENCE: &str = "presence";
    pub const CHAT_UPDATED: &str = "chat_updated";
    pub const DISCONNECTED: &str = "disconnected";
}

// ───────────────────────────── Sobre JSON-RPC ─────────────────────────────

/// Cualquier mensaje que puede viajar por una línea.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Message {
    Request(Request),
    Response(Response),
    Notification(Notification),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub jsonrpc: String,
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl Request {
    pub fn new(id: u64, method: impl Into<String>, params: Value) -> Self {
        Self { jsonrpc: JSONRPC.into(), id, method: method.into(), params }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub jsonrpc: String,
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl Response {
    pub fn ok(id: u64, result: Value) -> Self {
        Self { jsonrpc: JSONRPC.into(), id, result: Some(result), error: None }
    }

    pub fn err(id: u64, error: RpcError) -> Self {
        Self { jsonrpc: JSONRPC.into(), id, result: None, error: Some(error) }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    pub jsonrpc: String,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl Notification {
    pub fn new(method: impl Into<String>, params: Value) -> Self {
        Self { jsonrpc: JSONRPC.into(), method: method.into(), params }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub const INVALID_PARAMS: i64 = -32602;
    pub const METHOD_NOT_FOUND: i64 = -32601;

    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), data: None }
    }

    pub fn method_not_found(method: &str) -> Self {
        Self::new(Self::METHOD_NOT_FOUND, format!("método desconocido: {method}"))
    }
}

/// Serializa un mensaje como una línea (termina en `\n` y no contiene otros saltos de línea).
pub fn encode(message: &Message) -> serde_json::Result<String> {
    let mut line = serde_json::to_string(message)?;
    line.push('\n');
    Ok(line)
}

/// Interpreta una línea recibida.
pub fn decode(line: &str) -> serde_json::Result<Message> {
    serde_json::from_str(line.trim_end())
}

// ───────────────────────────── Tipos de los métodos ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloParams {
    pub protocol_version: u32,
    /// Identificador de la cuenta dentro de Zumby (p. ej. `tg-1`).
    pub account_id: String,
    /// Carpeta de datos propia de esta cuenta. El módulo guarda aquí su sesión y caché.
    pub data_dir: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloResult {
    pub protocol_version: u32,
    /// Nombre del módulo (p. ej. `telegram`).
    pub module: String,
    pub module_version: String,
    pub capabilities: Capabilities,
}

/// Qué soporta cada módulo. La UI oculta lo que no aplica.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    pub qr_login: bool,
    pub phone_login: bool,
    pub reactions: bool,
    pub edit: bool,
    pub delete: bool,
    pub presence: bool,
    pub typing: bool,
    pub receipts: bool,
    pub statuses: bool,
    pub channels: bool,
    pub bots: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatKind {
    Direct,
    Group,
    Channel,
    Bot,
}

/// Una entrada de `list_chats`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatSummary {
    pub id: String,
    pub title: String,
    pub kind: ChatKind,
    #[serde(default)]
    pub unread: u32,
    #[serde(default)]
    pub last_message: Option<String>,
    /// Segundos desde la época Unix.
    #[serde(default)]
    pub last_activity: Option<i64>,
}

// ───────────────────────────── Texto con entidades ─────────────────────────────

/// Modelo común de texto con entidades (como el de Telegram).
///
/// **`offset` y `length` se cuentan en unidades UTF-16**, igual que Telegram.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FormattedText {
    pub text: String,
    #[serde(default)]
    pub entities: Vec<TextEntity>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextEntity {
    pub offset: u32,
    pub length: u32,
    #[serde(flatten)]
    pub kind: EntityKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EntityKind {
    Bold,
    Italic,
    Underline,
    Strikethrough,
    Spoiler,
    Code,
    Pre {
        #[serde(default)]
        language: Option<String>,
    },
    TextUrl {
        url: String,
    },
    Mention,
    Quote,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn distingue_peticion_respuesta_y_notificacion() {
        let peticion = decode(r#"{"jsonrpc":"2.0","id":1,"method":"hello","params":{}}"#).unwrap();
        assert!(matches!(peticion, Message::Request(r) if r.method == "hello"));

        let respuesta = decode(r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#).unwrap();
        assert!(matches!(respuesta, Message::Response(r) if r.id == 1 && r.error.is_none()));

        let error = decode(r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32601,"message":"no"}}"#).unwrap();
        assert!(matches!(error, Message::Response(r) if r.error.is_some()));

        let notificacion = decode(r#"{"jsonrpc":"2.0","method":"typing","params":{"chat":"x"}}"#).unwrap();
        assert!(matches!(notificacion, Message::Notification(n) if n.method == "typing"));
    }

    #[test]
    fn una_linea_por_mensaje() {
        let msg = Message::Request(Request::new(7, methods::SEND_TEXT, json!({"text": "hola\nadiós"})));
        let line = encode(&msg).unwrap();
        assert!(line.ends_with('\n'));
        assert_eq!(line.matches('\n').count(), 1, "el salto de línea del texto debe ir escapado");
        assert_eq!(decode(&line).unwrap(), msg);
    }

    #[test]
    fn entidades_con_tipo_en_el_mismo_objeto() {
        let texto = FormattedText {
            text: "mira esto".into(),
            entities: vec![TextEntity {
                offset: 5,
                length: 4,
                kind: EntityKind::TextUrl { url: "https://ejemplo.com".into() },
            }],
        };
        let valor = serde_json::to_value(&texto).unwrap();
        assert_eq!(
            valor["entities"][0],
            json!({"offset": 5, "length": 4, "type": "text_url", "url": "https://ejemplo.com"})
        );
        assert_eq!(serde_json::from_value::<FormattedText>(valor).unwrap(), texto);
    }
}
