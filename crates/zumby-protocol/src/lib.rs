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
    /// Que estás escribiendo o que lo has dejado (`SetTypingParams`).
    pub const SET_TYPING: &str = "set_typing";
    /// Los demás te ven en línea o no (`SetOnlineParams`; capacidad `own_presence`). Al arrancar,
    /// el módulo no lo está.
    pub const SET_ONLINE: &str = "set_online";
    /// Cambia tu mensaje personal en el servicio (`SetAboutParams`; capacidad `own_about`). Si es
    /// más largo de lo que admite, falla y no cambia nada.
    pub const SET_ABOUT: &str = "set_about";
    /// El usuario tiene abierto (o ha cerrado) el chat (`SetChatOpenParams`). Algunos servicios
    /// solo mandan todas las novedades de los chats abiertos (Telegram, en canales y grupos grandes).
    pub const SET_CHAT_OPEN: &str = "set_chat_open";
    /// Publicaciones de un canal que se están viendo (`ViewMessagesParams`): cuentan como vistas.
    /// Contesta con las visualizaciones que tiene cada una (`Vec<MessageViews>`).
    pub const VIEW_MESSAGES: &str = "view_messages";
    /// Abre los comentarios de una publicación de un canal (`MessageRef`). Contesta con el
    /// `ChatSummary` de un chat aparte, que solo tiene esos comentarios: sus mensajes se piden, se
    /// escriben y se avisan con ese id, como los de cualquier otro.
    pub const OPEN_COMMENTS: &str = "open_comments";
    /// Reenvía mensajes a otro chat (`ForwardParams`). Contesta con los `ChatMessage` nuevos.
    pub const FORWARD: &str = "forward";
    /// De unos chats guardados que no han venido en `list_chats` (`CheckChatsParams`), los ids de
    /// aquellos en los que ya no estás. Si no se sabe seguro, no van.
    pub const CHECK_CHATS: &str = "check_chats";
    /// Silencia o deja de silenciar un chat en el servicio (`SetMutedParams`).
    pub const SET_MUTED: &str = "set_muted";
    /// Deja de seguir un canal o sale de un grupo (`LeaveChatParams`).
    pub const LEAVE_CHAT: &str = "leave_chat";
    /// Busca canales, grupos, bots y personas, públicos y los que ya tienes
    /// (`SearchPublicParams`); sin texto, los que recomienda el servicio. Con un enlace de
    /// invitación, dice de qué chat es, sin entrar.
    /// Contesta con una lista de [`FoundChat`](crate::FoundChat).
    pub const SEARCH_PUBLIC: &str = "search_public";
    /// Busca en las publicaciones de los canales públicos (`SearchPostsParams`). Contesta con
    /// [`FoundPosts`](crate::FoundPosts). Con la consulta vacía, solo dice cuántas búsquedas quedan.
    pub const SEARCH_POSTS: &str = "search_posts";
    /// Busca en los mensajes de tus chats, en el servicio (`SearchMessagesParams`): también los que
    /// Zumby no tiene guardados. Contesta con [`FoundMessages`](crate::FoundMessages).
    pub const SEARCH_MESSAGES: &str = "search_messages";
    /// Sigue un canal o entra en un grupo (`JoinChatParams`). Contesta con su `ChatSummary` o, si
    /// falta que un administrador lo acepte, con `null`.
    pub const JOIN_CHAT: &str = "join_chat";
    /// Entra con un enlace de invitación (`JoinInviteParams`). Contesta como `join_chat`.
    pub const JOIN_INVITE: &str = "join_invite";
    /// Quién tiene estados (historias) sin caducar. Contesta con una lista de
    /// [`ChatStories`](crate::ChatStories); los cambios llegan con el evento `stories`.
    pub const LIST_STORIES: &str = "list_stories";
    /// Un estado entero (`StoryRef`), sin marcarlo como visto. Contesta con [`Story`](crate::Story).
    pub const GET_STORY: &str = "get_story";
    /// Se empieza o se deja de ver un estado (`SetStoryOpenParams`). Al abrirlo cuenta como visto, y
    /// quien lo publicó puede saberlo.
    pub const SET_STORY_OPEN: &str = "set_story_open";
    /// Pone o quita tu reacción a un estado (`ReactStoryParams`).
    pub const REACT_STORY: &str = "react_story";
    /// Contesta a un estado (`ReplyStoryParams`). Va al chat con quien lo publicó: contesta con el
    /// `ChatMessage` enviado.
    pub const REPLY_STORY: &str = "reply_story";
    /// Si se puede publicar un estado ahora. Contesta con
    /// [`StoryPermission`](crate::StoryPermission).
    pub const CAN_POST_STORY: &str = "can_post_story";
    /// Publica un estado (`PostStoryParams`). Contesta cuando el servicio lo tiene; el estado nuevo
    /// llega con el evento `stories`.
    pub const POST_STORY: &str = "post_story";
    /// Elimina un estado tuyo, para todos (`StoryRef`).
    pub const DELETE_STORY: &str = "delete_story";
    /// Quién ha visto un estado tuyo (`StoryViewersParams`). Contesta con
    /// [`StoryViewers`](crate::StoryViewers).
    pub const STORY_VIEWERS: &str = "story_viewers";
    /// Oculta los estados de alguien, o los vuelve a mostrar, en el servicio (`HideStoriesParams`).
    pub const HIDE_STORIES: &str = "hide_stories";
    /// Pone o quita una reacción tuya (`ReactParams`). Los cambios llegan con `message_reactions`.
    pub const REACT: &str = "react";
    /// Vota o quita un voto en una encuesta (`VoteParams`). El cambio llega con `message_edited`.
    pub const VOTE: &str = "vote";
    /// Cierra una encuesta tuya (`MessageRef`): ya no se puede votar. El cambio llega con
    /// `message_edited`.
    pub const CLOSE_POLL: &str = "close_poll";
    /// Envía una encuesta (`SendPollParams`). Contesta con el `ChatMessage` enviado.
    pub const SEND_POLL: &str = "send_poll";
    /// Envía los datos de una persona (`SendContactParams`). Contesta con el `ChatMessage` enviado.
    pub const SEND_CONTACT: &str = "send_contact";
    /// Los contactos de la cuenta, también los que no enseñan el teléfono: `Vec<ContactCard>`.
    pub const LIST_CONTACTS: &str = "list_contacts";
    /// Pulsa un botón de un bot (`PressButtonParams`). Contesta con `PressButtonResult` cuando
    /// contesta el bot.
    pub const PRESS_BUTTON: &str = "press_button";
    /// Pide la dirección de una mini app (`OpenWebAppParams`). Contesta con un `WebApp`, o `null` si
    /// lo que se ha pulsado no es una mini app.
    pub const OPEN_WEB_APP: &str = "open_web_app";
    /// Se ha cerrado una mini app (`CloseWebAppParams`).
    pub const CLOSE_WEB_APP: &str = "close_web_app";
    /// Manda al bot lo que le da su mini app al terminar (`SendWebAppDataParams`).
    pub const SEND_WEB_APP_DATA: &str = "send_web_app_data";
    /// Algo que pide una mini app a su bot: lo que guarda en su nube (`WebAppRequestParams`).
    /// Contesta con el resultado, un JSON en texto.
    pub const WEB_APP_REQUEST: &str = "web_app_request";
    /// Busca con un bot (`@bot texto`, `InlineQueryParams`). Contesta con `InlineResults`.
    pub const INLINE_QUERY: &str = "inline_query";
    /// Envía un resultado de esa búsqueda (`SendInlineResultParams`). Contesta con el
    /// `ChatMessage` enviado.
    pub const SEND_INLINE_RESULT: &str = "send_inline_result";
    /// Cambia el texto (o el pie) de un mensaje propio (`EditParams`). Contesta con el
    /// `ChatMessage` ya editado.
    pub const EDIT: &str = "edit";
    /// Borra mensajes (`DeleteParams`), para todos o solo en esta cuenta.
    pub const DELETE: &str = "delete";
    /// Qué se puede hacer con un mensaje (`MessageRef`). Contesta con `MessageActions`.
    pub const GET_MESSAGE_ACTIONS: &str = "get_message_actions";
    pub const GET_CAPABILITIES: &str = "get_capabilities";
    /// Datos de un chat que no van en la lista: participantes de un grupo, descripción.
    /// Contesta con `ChatInfo`.
    pub const GET_CHAT_INFO: &str = "get_chat_info";
    /// Descarga un fichero (`MediaFile::id` o `thumbnail_id`). Contesta con
    /// `DownloadFileResult` cuando está entero en disco.
    pub const DOWNLOAD_FILE: &str = "download_file";
    /// Contraseña de la verificación en dos pasos, tras `password_needed`.
    pub const CHECK_PASSWORD: &str = "check_password";
    /// Código recibido al vincular con el número de teléfono, tras `code_needed`.
    pub const CHECK_CODE: &str = "check_code";
}

/// Eventos (módulo → core), enviados como notificaciones JSON-RPC.
pub mod events {
    pub const QR_CODE: &str = "qr_code";
    /// La cuenta no está vinculada (o se ha desvinculado): hay que llamar a `login`.
    pub const LOGGED_OUT: &str = "logged_out";
    /// La cuenta tiene verificación en dos pasos: hay que llamar a `check_password`.
    pub const PASSWORD_NEEDED: &str = "password_needed";
    /// Se ha mandado un código al vincular con el número: hay que llamar a `check_code`.
    pub const CODE_NEEDED: &str = "code_needed";
    pub const LOGGED_IN: &str = "logged_in";
    /// `OwnProfile`.
    pub const OWN_PROFILE: &str = "own_profile";
    pub const MESSAGE: &str = "message";
    pub const MESSAGE_EDITED: &str = "message_edited";
    pub const MESSAGE_DELETED: &str = "message_deleted";
    /// Cambian las visualizaciones de una publicación de un canal (`MessageViewsEvent`).
    pub const MESSAGE_VIEWS: &str = "message_views";
    /// Cambian las reacciones de un mensaje (`MessageReactionsEvent`).
    pub const MESSAGE_REACTIONS: &str = "message_reactions";
    /// El bot pone, cambia o quita su teclado (`ChatKeyboardEvent`).
    pub const CHAT_KEYBOARD: &str = "chat_keyboard";
    pub const RECEIPT: &str = "receipt";
    pub const TYPING: &str = "typing";
    /// Han cambiado los estados de alguien (`ChatStories`; sin ninguno, han caducado).
    pub const STORIES: &str = "stories";
    pub const PRESENCE: &str = "presence";
    /// Cómo va el historial que manda el móvil al vincular ([`HistorySyncEvent`](crate::HistorySyncEvent)).
    pub const HISTORY_SYNC: &str = "history_sync";
    pub const CHAT_UPDATED: &str = "chat_updated";
    /// Un chat ya no está en la lista (`ChatRemovedEvent`): has salido, lo has borrado o lo has
    /// archivado desde otro dispositivo. Si vuelve, llega con `chat_updated`.
    pub const CHAT_REMOVED: &str = "chat_removed";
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
    pub const INTERNAL_ERROR: i64 = -32603;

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
    /// Clave (256 bits en hexadecimal) para cifrar el almacén del módulo (TDLib:
    /// `database_encryption_key`). Va por stdin, nunca en argumentos ni en variables de entorno.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_key: Option<String>,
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
    pub own_presence: bool,
    pub own_about: bool,
    /// Sabe buscar en los mensajes que Zumby no tiene guardados (`search_messages`).
    pub message_search: bool,
    /// Los `MediaFile.id` siguen valiendo tras reiniciar el módulo (se pueden guardar). Si un
    /// módulo empieza a declararlo, el core vuelve a pedir los mensajes guardados con ids viejos.
    pub stable_file_ids: bool,
    /// Versión de cómo el módulo convierte los mensajes. Cuando sube, el core vuelve a pedir
    /// los mensajes guardados (para que tengan lo que se convierte de nuevo).
    pub message_format: u32,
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
    /// Cómo va cifrado el chat. `None`: el módulo no lo sabe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encryption: Option<Encryption>,
    /// Silenciado en el servicio: no se avisa de sus mensajes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// Participantes de un grupo o canal, si el módulo lo sabe (sirve, p. ej., para no contar
    /// los grupos grandes en el número de sin leer).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub members: Option<u32>,
    /// No puedes escribir: un canal en el que no eres administrador o un grupo que no deja
    /// escribir a los miembros. La interfaz quita el cuadro de escribir.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    /// Un chat público que se está viendo sin seguirlo (o un bot al que aún no se ha escrito): no
    /// sale en la lista de chats.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_joined: bool,
    /// Son los comentarios de una publicación (`open_comments`), no un grupo entero.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub comments: bool,
    /// Su foto, para `download_file` (si contesta con una ruta vacía, es que no tiene). Cambia de
    /// id si cambia la foto.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo: Option<String>,
}

impl ChatSummary {
    /// Un chat del que solo se sabe esto.
    pub fn new(id: impl Into<String>, title: impl Into<String>, kind: ChatKind) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            kind,
            unread: 0,
            last_message: None,
            last_activity: None,
            encryption: None,
            muted: false,
            members: None,
            read_only: false,
            not_joined: false,
            comments: false,
            photo: None,
        }
    }
}

/// Cifrado de un chat (CLAUDE.md §5: se muestra en el pie de la conversación).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Encryption {
    /// Solo los participantes pueden leer los mensajes (WhatsApp, Signal, chats secretos de Telegram).
    EndToEnd,
    /// Cifrado entre tu dispositivo y el servidor: el servicio puede leer los mensajes
    /// (chats normales y grupos de Telegram).
    ClientServer,
}

// ───────────────────────────── Mensajes ─────────────────────────────

/// Un mensaje en el modelo común. Es el parámetro del evento `message` y lo que devuelve
/// `get_history`. El core lo guarda tal cual en su SQLite (CLAUDE.md §3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    /// Id del mensaje dentro del chat (Telegram: número; WhatsApp: cadena aleatoria).
    pub id: String,
    pub chat_id: String,
    pub sender_id: String,
    /// Nombre que se muestra (en grupos, el del participante).
    #[serde(default)]
    pub sender_name: Option<String>,
    /// Enviado desde esta cuenta (aquí o desde otro dispositivo).
    #[serde(default)]
    pub outgoing: bool,
    /// Segundos desde la época Unix.
    pub date: i64,
    /// Si se ha editado, cuándo (segundos desde la época Unix).
    #[serde(default)]
    pub edit_date: Option<i64>,
    /// Id del mensaje al que responde.
    #[serde(default)]
    pub reply_to: Option<String>,
    #[serde(default)]
    pub forwarded: bool,
    /// De quién es un mensaje reenviado, si se sabe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forwarded_from: Option<String>,
    /// Solo en los propios: enviado, entregado o leído (✓ y ✓✓). `None` si el servicio no lo
    /// dice (p. ej. lo publicado en un canal).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<MessageStatus>,
    /// Reacciones (cada emoji con cuántos lo han puesto), en el orden del servicio.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reactions: Vec<Reaction>,
    /// Fotos o vídeos enviados juntos: los mensajes de un mismo álbum llevan el mismo id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    /// Cuántas veces se ha visto una publicación de un canal. `None`: no se sabe o no es de un canal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub views: Option<u32>,
    /// Cuántos comentarios tiene una publicación de un canal. `None`: no se puede comentar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments: Option<u32>,
    /// Botones debajo del mensaje (bots), por filas.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Vec<BotButton>>,
    pub content: MessageContent,
}

/// Un botón de un bot debajo de un mensaje.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotButton {
    pub text: String,
    #[serde(flatten)]
    pub action: ButtonAction,
}

/// Qué hace un botón al pulsarlo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ButtonAction {
    /// Avisa al bot (`press_button`).
    Callback,
    /// Abre una web.
    Url { url: String },
    /// Copia un texto.
    Copy { value: String },
    /// Busca con el bot en este chat: `press_button` contesta con lo que hay que poner en el
    /// cuadro de escribir (`compose`).
    Inline,
    /// Lo mismo, en otro chat que elige el usuario.
    InlineOther,
    /// Abre una mini app (`open_web_app`).
    WebApp,
    /// Algo que solo hace la app oficial (pagos, juegos…).
    #[serde(other)]
    Unsupported,
}

/// Una reacción de un mensaje.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reaction {
    /// El emoji, en Unicode (las reacciones con emojis personalizados no se pasan).
    pub emoji: String,
    pub count: u32,
    /// La has puesto tú.
    #[serde(default)]
    pub chosen: bool,
}

/// Estado de un mensaje propio. Van en orden: un mensaje solo avanza.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageStatus {
    /// Aún no ha llegado al servidor.
    Sending,
    /// En el servidor (✓).
    Sent,
    /// En el dispositivo del destinatario (✓✓ gris). Telegram no lo distingue.
    Delivered,
    /// Leído (✓✓ azul). En los grupos de Telegram, por al menos uno.
    Read,
}

impl MessageStatus {
    /// Número para guardar (y comparar) en la base.
    pub fn numero(self) -> i64 {
        match self {
            Self::Sending => 1,
            Self::Sent => 2,
            Self::Delivered => 3,
            Self::Read => 4,
        }
    }

    pub fn de_numero(n: i64) -> Option<Self> {
        match n {
            1 => Some(Self::Sending),
            2 => Some(Self::Sent),
            3 => Some(Self::Delivered),
            4 => Some(Self::Read),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MessageContent {
    Text {
        text: FormattedText,
        /// Vista previa de un enlace del texto. La hace quien envía o el servicio: Zumby no
        /// visita la web.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preview: Option<Box<LinkPreview>>,
    },
    Photo {
        file: MediaFile,
        #[serde(default)]
        caption: FormattedText,
    },
    Video {
        file: MediaFile,
        #[serde(default)]
        caption: FormattedText,
        #[serde(default)]
        duration: u32,
        /// Videomensaje circular.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        round: bool,
        /// Animación (un GIF convertido a vídeo, sin sonido): se reproduce sola en la
        /// conversación, como un sticker animado.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        animation: bool,
    },
    /// Nota de voz (OGG Opus).
    Voice {
        file: MediaFile,
        #[serde(default)]
        duration: u32,
    },
    Audio {
        file: MediaFile,
        #[serde(default)]
        duration: u32,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        caption: FormattedText,
    },
    Document {
        file: MediaFile,
        #[serde(default)]
        caption: FormattedText,
    },
    Sticker {
        file: MediaFile,
        #[serde(default)]
        emoji: Option<String>,
    },
    Poll(Poll),
    /// Los datos de una persona.
    Contact {
        name: String,
        #[serde(default)]
        organization: Option<String>,
        #[serde(default)]
        phones: Vec<String>,
        #[serde(default)]
        emails: Vec<String>,
    },
    /// Algo que el módulo no sabe convertir. `description` es un texto para mostrar.
    Unsupported {
        description: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Poll {
    pub question: String,
    pub options: Vec<PollOption>,
    /// Se puede elegir más de una opción.
    pub multiple: bool,
    pub closed: bool,
    /// Se puede votar o cambiar el voto.
    pub can_vote: bool,
    /// Cuántas personas han votado.
    pub voters: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PollOption {
    pub text: String,
    /// `None`: no se sabe (Telegram no lo dice hasta que votas).
    pub votes: Option<u32>,
    /// La has votado tú.
    pub chosen: bool,
    /// La respuesta correcta de un cuestionario, cuando ya se puede saber.
    pub correct: bool,
}

impl FormattedText {
    /// Texto sin formato.
    pub fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), entities: Vec::new() }
    }
}

/// Vista previa de un enlace: la tarjeta de debajo del texto.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinkPreview {
    pub url: String,
    /// "YouTube", "GitHub"… (puede faltar).
    pub site_name: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub image: Option<MediaFile>,
    /// La imagen va en grande, encima del texto; si no, pequeña a un lado.
    pub large: bool,
    /// El enlace es un vídeo (`duration`, en segundos; 0 si no se sabe).
    pub video: bool,
    pub duration: u32,
}

impl MessageContent {
    /// Un mensaje de texto sin vista previa.
    pub fn plain_text(text: FormattedText) -> Self {
        Self::Text { text, preview: None }
    }

    /// El texto con formato: el del mensaje o el pie de la multimedia.
    pub fn formatted(&self) -> Option<&FormattedText> {
        match self {
            Self::Text { text, .. } => Some(text),
            Self::Photo { caption, .. }
            | Self::Video { caption, .. }
            | Self::Document { caption, .. }
            | Self::Audio { caption, .. } => Some(caption),
            Self::Voice { .. }
            | Self::Sticker { .. }
            | Self::Poll(_)
            | Self::Contact { .. }
            | Self::Unsupported { .. } => None,
        }
    }

    /// El texto del mensaje o el pie de la multimedia (lo que se busca y se previsualiza).
    pub fn text(&self) -> &str {
        match self {
            Self::Text { text, .. } => &text.text,
            Self::Photo { caption, .. } | Self::Video { caption, .. } | Self::Document { caption, .. } => &caption.text,
            Self::Sticker { emoji, .. } => emoji.as_deref().unwrap_or(""),
            Self::Audio { title, caption, .. } => {
                if caption.text.is_empty() {
                    title.as_deref().unwrap_or("")
                } else {
                    &caption.text
                }
            }
            Self::Voice { .. } => "",
            Self::Poll(p) => &p.question,
            Self::Contact { name, .. } => name,
            Self::Unsupported { description } => description,
        }
    }
}

/// Un fichero multimedia. **Nunca se pasan los bytes por stdio** (CLAUDE.md §3): si ya está
/// descargado, `path` es su ruta dentro de la carpeta de datos de la cuenta.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaFile {
    /// Id con el que el módulo lo descarga más tarde.
    pub id: String,
    pub path: Option<String>,
    pub mime: Option<String>,
    pub size: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Miniatura ya descargada (WhatsApp y Telegram la mandan con el mensaje).
    pub thumbnail: Option<String>,
    /// Id de la miniatura si hay que descargarla (`download_file`), p. ej. la de un vídeo o la
    /// imagen fija de un sticker animado.
    pub thumbnail_id: Option<String>,
    pub file_name: Option<String>,
    /// Forma de onda de una nota de voz: valores de 0 a 31 (la manda Telegram).
    pub waveform: Option<Vec<u8>>,
}

/// Parámetros de `get_chat_info`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GetChatInfoParams {
    pub chat_id: String,
}

/// Respuesta de `get_chat_info`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatInfo {
    /// Participantes en total (en un grupo grande no vienen todos en `members`).
    #[serde(default)]
    pub member_count: Option<u32>,
    /// Algunos participantes (los más recientes o activos; como mucho unos 50).
    #[serde(default)]
    pub members: Vec<ChatMemberInfo>,
    /// Descripción del grupo o canal, o bio del contacto.
    #[serde(default)]
    pub description: Option<String>,
    /// Enlace público de un canal o grupo, para compartirlo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// El canal o el grupo es tuyo.
    #[serde(default)]
    pub is_owner: bool,
    /// Si es un bot: su nombre de usuario y sus comandos.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot: Option<BotInfo>,
    /// Los bots de un grupo que tienen comandos.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group_bots: Vec<BotInfo>,
    /// El teclado que ha puesto un bot en el chat, si hay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyboard: Option<BotKeyboard>,
    /// Se pueden enviar encuestas, y cómo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polls: Option<PollLimits>,
}

/// Cómo pueden ser las encuestas de un chat.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PollLimits {
    /// Cuántas opciones, como mucho.
    pub options: u32,
    /// Letras de la pregunta y de cada opción.
    pub question_length: u32,
    pub option_length: u32,
    pub anonymity: PollAnonymity,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PollAnonymity {
    /// Todos ven quién vota qué.
    #[default]
    Never,
    Always,
    /// Lo decide quien la hace.
    Optional,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotInfo {
    /// Sin la arroba.
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub commands: Vec<BotCommand>,
    /// Lo que pone en el botón que abre su mini app, si la tiene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_app: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotCommand {
    /// Sin la barra: `ayuda`.
    pub command: String,
    #[serde(default)]
    pub description: String,
}

/// Teclado de un bot: botones debajo del cuadro de escribir. Pulsar uno envía su texto.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotKeyboard {
    pub rows: Vec<Vec<String>>,
    /// Los textos de los botones que abren una mini app en lugar de enviarse.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub web_apps: Vec<String>,
    /// El mensaje del bot que lo trae (en los grupos hay que responderle).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// Lo que pone en el cuadro de escribir vacío.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
}

/// Evento `chat_keyboard`. Sin `keyboard`, el bot lo ha quitado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatKeyboardEvent {
    pub chat_id: String,
    #[serde(default)]
    pub keyboard: Option<BotKeyboard>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMemberInfo {
    pub id: String,
    pub name: String,
    /// Eres tú (la columna de imágenes no te repite).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_self: bool,
    /// Como `ChatSummary::photo`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo: Option<String>,
}

/// Parámetros de `download_file`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadFileParams {
    pub file_id: String,
}

/// Respuesta de `download_file`: la ruta del fichero ya descargado.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadFileResult {
    pub path: String,
}

/// Parámetros de `get_history`: los `limit` mensajes anteriores a `before` (o los últimos) o, con
/// `around`, los de alrededor de ese (con él y sin saltarse ninguno).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GetHistoryParams {
    pub chat_id: String,
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub around: Option<String>,
    pub limit: u32,
}

/// Parámetros de `send_text`. La respuesta es el `ChatMessage` enviado.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SendTextParams {
    pub chat_id: String,
    pub text: FormattedText,
    #[serde(default)]
    pub reply_to: Option<String>,
}

/// Qué se envía con `send_media`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Photo,
    Video,
    /// Nota de voz (OGG Opus).
    Voice,
    Audio,
    Document,
    /// GIF (o vídeo sin sonido) que se anima solo en la conversación, sin abrir un reproductor.
    Animation,
}

/// Parámetros de `send_media`. La respuesta es el `ChatMessage` enviado. **El fichero va por
/// ruta, nunca por stdio** (CLAUDE.md §3): `path` está dentro de la carpeta de datos de la cuenta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SendMediaParams {
    pub chat_id: String,
    pub kind: MediaKind,
    pub path: String,
    #[serde(default)]
    pub caption: FormattedText,
    /// Miniatura de un vídeo (JPEG de 320 px como mucho), también por ruta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
    /// Segundos (notas de voz, audio y vídeo).
    #[serde(default)]
    pub duration: u32,
    /// Forma de onda de la nota de voz: valores de 0 a 31.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waveform: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// Nombre con el que lo verá el otro (el fichero copiado puede llevar otro).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
}

/// Un mensaje de un chat (parámetros de `get_message_actions`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MessageRef {
    pub chat_id: String,
    pub message_id: String,
}

/// Lo que el servicio deja hacer con un mensaje (lo que no se sabe, `false`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageActions {
    #[serde(default)]
    pub can_edit: bool,
    /// Borrarlo solo de esta cuenta (los demás lo siguen viendo).
    #[serde(default)]
    pub can_delete_for_me: bool,
    /// Borrarlo para todos los del chat.
    #[serde(default)]
    pub can_delete_for_all: bool,
    /// Reenviarlo a otro chat (hay chats que no lo dejan).
    #[serde(default)]
    pub can_forward: bool,
    /// Las reacciones que se le pueden poner (vacío: ninguna).
    #[serde(default)]
    pub reactions: Vec<String>,
}

/// Parámetros de `forward`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardParams {
    /// De dónde son los mensajes.
    pub chat_id: String,
    pub message_ids: Vec<String>,
    pub to_chat_id: String,
}

/// Parámetros de `check_chats`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckChatsParams {
    pub chat_ids: Vec<String>,
}

/// Parámetros del evento `chat_removed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatRemovedEvent {
    pub chat_id: String,
}

/// Parámetros de `react`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReactParams {
    pub chat_id: String,
    pub message_id: String,
    pub emoji: String,
    /// Ponerla; si no, quitarla.
    pub add: bool,
}

/// Parámetros de `vote`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoteParams {
    pub chat_id: String,
    pub message_id: String,
    /// El sitio de la opción en la encuesta.
    pub option: u32,
    /// Votarla (si solo se puede una, en lugar de la que hubiera); si no, quitar el voto.
    pub add: bool,
}

/// Parámetros de `send_poll`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SendPollParams {
    pub chat_id: String,
    pub question: String,
    pub options: Vec<String>,
    /// Se puede elegir más de una.
    pub multiple: bool,
    pub anonymous: bool,
    pub reply_to: Option<String>,
}

/// Los datos de una persona.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContactCard {
    /// El chat individual con esa persona (solo en `list_contacts`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub organization: Option<String>,
    pub phones: Vec<String>,
    pub emails: Vec<String>,
}

/// Parámetros de `send_contact`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SendContactParams {
    pub chat_id: String,
    pub contact: ContactCard,
    pub reply_to: Option<String>,
}

/// Parámetros de `set_online`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetOnlineParams {
    pub online: bool,
}

/// Parámetros de `set_about`. Vacío: se quita.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetAboutParams {
    pub about: String,
}

/// Parámetros de `set_typing`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetTypingParams {
    pub chat_id: String,
    pub typing: bool,
}

/// Parámetros de `press_button`: el botón, por su sitio en `ChatMessage::buttons`, y su texto. Si
/// en ese sitio hay ya otro botón (el bot ha cambiado el mensaje), no se pulsa.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PressButtonParams {
    pub chat_id: String,
    pub message_id: String,
    pub row: u32,
    pub column: u32,
    pub text: String,
}

/// Lo que contesta el bot al pulsar un botón. Todo vacío: nada que enseñar.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PressButtonResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// El texto pide una ventana con «Aceptar», no un aviso que se va solo.
    #[serde(default)]
    pub alert: bool,
    /// Una web que quiere abrir el bot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Un texto que va al cuadro de escribir, sin enviarlo (`@bot `, para buscar con él).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compose: Option<String>,
}

/// Desde dónde se abre una mini app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "from", rename_all = "snake_case")]
pub enum WebAppSource {
    /// Un botón debajo de un mensaje (como en `press_button`).
    Button { message_id: String, row: u32, column: u32, text: String },
    /// El botón del bot, al lado del cuadro de escribir.
    Menu,
    /// Un botón de su teclado.
    Key { text: String },
    /// Un enlace (`https://t.me/bot/app`).
    Link { url: String },
}

/// Parámetros de `open_web_app`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenWebAppParams {
    pub chat_id: String,
    pub source: WebAppSource,
    /// Los bots a los que el usuario ya ha dicho que sí. La dirección dice quién es: de los demás se
    /// contesta sin ella.
    #[serde(default)]
    pub trusted: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebApp {
    pub bot_id: String,
    pub bot_name: String,
    /// Falta si el bot no está en `trusted`. **No se apunta en ningún registro**: identifica al
    /// usuario.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Para `close_web_app`, si el servicio quiere saber cuándo se cierra.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch_id: Option<String>,
}

/// Parámetros de `close_web_app`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseWebAppParams {
    pub launch_id: String,
}

/// Parámetros de `send_web_app_data`. Solo para las abiertas desde el teclado del bot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendWebAppDataParams {
    pub bot_id: String,
    /// El texto del botón con el que se abrió.
    pub button: String,
    pub data: String,
}

/// Parámetros de `web_app_request`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebAppRequestParams {
    pub bot_id: String,
    pub method: String,
    /// Un JSON en texto.
    pub params: String,
}

/// Parámetros de `inline_query`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineQueryParams {
    pub chat_id: String,
    /// Nombre de usuario del bot, sin la arroba.
    pub bot: String,
    pub query: String,
    /// Página: el `next_offset` de la anterior (vacío, la primera).
    #[serde(default)]
    pub offset: String,
}

/// Lo que encuentra un bot. Vacío también si no es un bot o no busca.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineResults {
    /// Cada página tiene el suyo: es el que se manda al enviar uno de sus resultados.
    #[serde(default)]
    pub query_id: String,
    #[serde(default)]
    pub results: Vec<InlineResult>,
    /// Para pedir la página siguiente (vacío: no hay más).
    #[serde(default)]
    pub next_offset: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineResult {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// Fichero de la miniatura, para `download_file`. Solo vale mientras dura el módulo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail_id: Option<String>,
}

/// Parámetros de `send_inline_result`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendInlineResultParams {
    pub chat_id: String,
    pub query_id: String,
    pub result_id: String,
    #[serde(default)]
    pub reply_to: Option<String>,
}

/// Evento `message_reactions`: las reacciones de un mensaje, todas (las que tenía se sustituyen).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MessageReactionsEvent {
    pub chat_id: String,
    pub message_id: String,
    #[serde(default)]
    pub reactions: Vec<Reaction>,
}

/// Parámetros de `set_chat_open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetChatOpenParams {
    pub chat_id: String,
    pub open: bool,
}

/// Parámetros de `view_messages`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewMessagesParams {
    pub chat_id: String,
    pub message_ids: Vec<String>,
}

/// Visualizaciones de una publicación.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageViews {
    pub message_id: String,
    pub views: u32,
    /// Cuántos comentarios tiene. `None`: no se puede comentar (o no se sabe).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments: Option<u32>,
}

/// Evento `message_views`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageViewsEvent {
    pub chat_id: String,
    pub message_id: String,
    pub views: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comments: Option<u32>,
}

/// Parámetros de `set_muted`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetMutedParams {
    pub chat_id: String,
    pub muted: bool,
    /// Cuánto tiempo; sin él, para siempre. Al acabarse, el módulo avisa con `chat_updated`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
}

/// Parámetros de `search_public`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchPublicParams {
    /// Un nombre, un `@usuario`, el enlace del canal o uno de invitación. Vacío: los recomendados.
    #[serde(default)]
    pub query: String,
}

/// Un chat encontrado con `search_public`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FoundChat {
    /// `not_joined`, si no está en tu lista.
    pub chat: ChatSummary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Usuarios al mes de un bot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_users: Option<u32>,
    /// El servicio ha comprobado que es quien dice ser.
    #[serde(default)]
    pub verified: bool,
    /// El servicio lo marca como estafa o imitación.
    #[serde(default)]
    pub suspicious: bool,
    /// Es privado y se entra con este enlace (`join_invite`). `chat` no tiene id todavía.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite: Option<String>,
    /// Un administrador tiene que aceptar a quien pide entrar.
    #[serde(default)]
    pub needs_approval: bool,
    /// La descripción, de un chat privado (de los demás se pide al abrirlos).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Parámetros de `search_posts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchPostsParams {
    /// Una `#etiqueta` o unas palabras.
    pub query: String,
    /// `FoundPosts.next_offset` de la página anterior; vacío, la primera.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub offset: String,
}

/// Respuesta de `search_posts`: de la más reciente a la más antigua.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FoundPosts {
    pub posts: Vec<FoundPost>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<String>,
    /// Cuántas búsquedas quedan, si el servicio las limita.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<PostSearchLimits>,
    /// No se ha buscado: se han gastado las de hoy.
    #[serde(default)]
    pub exceeded: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FoundPost {
    pub chat: FoundChat,
    pub message: ChatMessage,
}

/// Parámetros de `search_messages`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchMessagesParams {
    pub query: String,
    /// Solo en este chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    /// `FoundMessages.next_offset` de la página anterior; vacío, la primera.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub offset: String,
}

/// Respuesta de `search_messages`: del más reciente al más antiguo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FoundMessages {
    pub messages: Vec<FoundMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FoundMessage {
    pub chat: ChatSummary,
    pub message: ChatMessage,
}

/// Búsquedas gratis por palabras. Las `#etiquetas` no cuentan.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostSearchLimits {
    pub daily: u32,
    pub remaining: u32,
    /// Segundos hasta la siguiente gratis (0: ya).
    pub next_in: u32,
}

/// Parámetros de `join_chat`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinChatParams {
    pub chat_id: String,
}

/// Parámetros de `join_invite`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinInviteParams {
    pub link: String,
}

/// Los estados sin caducar de alguien.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatStories {
    /// El chat con quien los publica (puede no estar en la lista).
    pub chat_id: String,
    pub title: String,
    pub kind: ChatKind,
    /// Los tuyos.
    #[serde(default)]
    pub is_self: bool,
    /// El usuario los tiene ocultos o silenciados en el servicio.
    #[serde(default)]
    pub hidden: bool,
    /// De alguien que no sigues: se ofrecen en su conversación, pero no salen en la lista.
    #[serde(default)]
    pub unlisted: bool,
    /// Del más antiguo al más nuevo.
    pub stories: Vec<StoryItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryItem {
    pub id: String,
    /// Segundos desde la época Unix.
    pub date: i64,
    #[serde(default)]
    pub seen: bool,
}

/// Un estado entero (`get_story`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Story {
    pub id: String,
    pub date: i64,
    pub content: StoryContent,
    #[serde(default)]
    pub caption: FormattedText,
    #[serde(default)]
    pub can_reply: bool,
    /// Las reacciones que se pueden poner, las más habituales primero (vacío: ninguna).
    #[serde(default)]
    pub reactions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen_reaction: Option<String>,
    /// Cuántos lo han visto, si el servicio lo dice (sobre todo, en los tuyos).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub views: Option<u32>,
    /// Se puede pedir quién lo ha visto (`story_viewers`).
    #[serde(default)]
    pub can_see_viewers: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StoryContent {
    /// Solo texto, sobre un color (`0xRRGGBB`), como los de WhatsApp.
    Text {
        text: String,
        #[serde(default)]
        background: Option<u32>,
    },
    Photo {
        file: MediaFile,
    },
    Video {
        file: MediaFile,
        duration: u32,
    },
    /// Algo que el módulo no sabe convertir.
    Unsupported,
}

/// Parámetros de `get_story`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryRef {
    pub chat_id: String,
    pub story_id: String,
}

/// Parámetros de `set_story_open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetStoryOpenParams {
    pub chat_id: String,
    pub story_id: String,
    pub open: bool,
}

/// Parámetros de `react_story`. Sin `emoji`, se quita la tuya.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactStoryParams {
    pub chat_id: String,
    pub story_id: String,
    #[serde(default)]
    pub emoji: Option<String>,
}

/// Parámetros de `reply_story`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplyStoryParams {
    pub chat_id: String,
    pub story_id: String,
    pub text: FormattedText,
}

/// Respuesta de `can_post_story`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryPermission {
    pub allowed: bool,
    /// Por qué no se puede, para enseñarlo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Cuántas letras puede tener el pie, si el servicio tiene un máximo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption_max: Option<u32>,
    /// Quién lo verá, para enseñarlo, si no se elige al publicar (Signal: lo que hay en el móvil).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audience: Option<String>,
    /// Los vídeos, en H.264 (si no, en H.265).
    #[serde(default)]
    pub h264: bool,
    /// Segundos que puede durar un vídeo; sin él, 60.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_max: Option<u32>,
}

/// Quién puede ver un estado tuyo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoryAudience {
    Everyone,
    #[default]
    Contacts,
    CloseFriends,
    /// Solo las personas de `PostStoryParams.people`.
    Selected,
}

/// Un estado de solo texto: letras blancas sobre un degradado de arriba a la izquierda a abajo a la
/// derecha (0xRRGGBB).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryText {
    pub text: String,
    pub colors: (u32, u32),
}

/// Parámetros de `post_story`: una foto (JPEG de 1080 × 1920) o un vídeo (MP4 de 720 × 1280, como
/// lo pide `StoryPermission`), ya preparados.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PostStoryParams {
    pub path: String,
    #[serde(default)]
    pub video: bool,
    /// Lo que dura el vídeo, en milisegundos.
    #[serde(default)]
    pub duration_ms: u32,
    #[serde(default)]
    pub caption: FormattedText,
    #[serde(default)]
    pub audience: StoryAudience,
    /// Los que no lo verán (con `Everyone` y `Contacts`) o los únicos que lo verán (`Selected`): sus
    /// `ContactCard.id`. Si no se encuentra a alguno, no se publica.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub people: Vec<String>,
    /// Es de solo texto: la foto es un dibujo, para los servicios que no los tienen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<StoryText>,
}

/// Parámetros de `story_viewers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryViewersParams {
    pub story_id: String,
    /// De la página anterior (`next_offset`); vacío, la primera.
    #[serde(default)]
    pub offset: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryViewers {
    pub total: u32,
    pub viewers: Vec<StoryViewer>,
    /// Vacío: no hay más.
    #[serde(default)]
    pub next_offset: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryViewer {
    pub name: String,
    /// Cuándo, en segundos desde la época Unix.
    pub date: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaction: Option<String>,
}

/// Parámetros de `hide_stories`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HideStoriesParams {
    pub chat_id: String,
    pub hidden: bool,
}

/// Parámetros de `leave_chat`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaveChatParams {
    pub chat_id: String,
}

/// Parámetros de `edit`: el texto nuevo (en un mensaje con multimedia, el pie).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditParams {
    pub chat_id: String,
    pub message_id: String,
    pub text: FormattedText,
}

/// Parámetros de `delete`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeleteParams {
    pub chat_id: String,
    pub message_ids: Vec<String>,
    /// Para todos; si no, solo en esta cuenta.
    #[serde(default)]
    pub for_all: bool,
}

/// Parámetros de `mark_read`: todo lo recibido en el chat hasta `message_id` (o hasta el final).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarkReadParams {
    pub chat_id: String,
    #[serde(default)]
    pub message_id: Option<String>,
}

/// Presencia de un contacto: si está en línea o cuándo se le vio. Cada servicio da lo que puede
/// (Telegram, todo esto; WhatsApp, solo de quien no lo oculta; Signal, nada).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PresenceStatus {
    /// En línea; `expires` (segundos), hasta cuándo, si no llega otro aviso.
    Online {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expires: Option<i64>,
    },
    /// Desconectado; `last_seen` (segundos), cuándo se le vio, si lo deja ver.
    Offline {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_seen: Option<i64>,
    },
    /// Oculta la hora exacta: se le vio hace poco, esta semana o este mes.
    Recently,
    LastWeek,
    LastMonth,
    /// No se sabe (bots, cuentas borradas, servicios sin presencia).
    Unknown,
}

/// Evento `receipt`: un mensaje propio pasa a entregado o leído. Con `up_to`, también todos los
/// propios anteriores de ese chat (Telegram solo da «leído hasta este»).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReceiptEvent {
    pub chat_id: String,
    pub message_id: String,
    pub status: MessageStatus,
    #[serde(default)]
    pub up_to: bool,
}

/// Evento `presence`: cambia la presencia del contacto de un chat individual.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresenceEvent {
    pub chat_id: String,
    pub status: PresenceStatus,
}

/// Evento `typing`: alguien empieza o deja de escribir en un chat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TypingEvent {
    pub chat_id: String,
    pub sender_id: String,
    #[serde(default)]
    pub sender_name: Option<String>,
    pub typing: bool,
    /// Qué está haciendo (los bots avisan mientras preparan un vídeo, un audio…).
    #[serde(default)]
    pub activity: ChatActivity,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatActivity {
    RecordingVoice,
    RecordingVideo,
    SendingPhoto,
    SendingVideo,
    SendingVoice,
    SendingFile,
    ChoosingSticker,
    #[default]
    #[serde(other)]
    Typing,
}

/// Evento `message_edited`: lo que falte no cambia. Sin `edit_date` no es una edición: ha
/// cambiado el contenido por otra cosa (p. ej. ha llegado la vista previa de un enlace).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MessageEditedEvent {
    pub chat_id: String,
    pub message_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<MessageContent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_date: Option<i64>,
    /// Los botones de ahora (vacío: ya no tiene).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buttons: Option<Vec<Vec<BotButton>>>,
}

/// Evento `message_deleted`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MessageDeletedEvent {
    pub chat_id: String,
    pub message_ids: Vec<String>,
    /// Desaparecen sin dejar rastro (los temporales de Signal, los que quitas «solo para ti» en
    /// el móvil), en lugar de quedar como «Se eliminó este mensaje».
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
}

/// Parámetros de `login`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LoginParams {
    /// `qr` (por defecto) o `phone` (con `phone_number`).
    #[serde(default)]
    pub method: Option<String>,
    /// Número con el prefijo del país (`+34…`), para `phone`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone_number: Option<String>,
}

/// Evento `code_needed`: el servicio ha mandado un código para vincular con el número.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CodeNeededEvent {
    pub phone_number: String,
    /// Por dónde llega: `app` (a la app del servicio en otro dispositivo), `sms`, `call` u `other`.
    pub delivery: String,
    /// Cifras del código, si se sabe.
    #[serde(default)]
    pub length: Option<u32>,
    /// Si el código anterior era incorrecto.
    #[serde(default)]
    pub retry: bool,
}

/// Parámetros de `check_code`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckCodeParams {
    pub code: String,
}

/// Evento `qr_code`: el contenido del QR que hay que escanear con el móvil. Se renueva cada
/// poco; cada código nuevo llega como otro evento.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QrCodeEvent {
    pub data: String,
}

/// Evento `history_sync`: por dónde va el historial que manda el móvil al vincular.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum HistorySyncEvent {
    /// El móvil lo está preparando.
    Waiting,
    Downloading {
        /// De 0 a 100, si se sabe lo que ocupa.
        #[serde(default)]
        percent: Option<u8>,
    },
    /// Guardando los mensajes. No se sabe cuántos hay hasta el final.
    Importing {
        messages: u32,
    },
    Done {
        messages: u32,
    },
    /// Se eligió no mandarlo.
    Declined,
    Failed {
        reason: String,
    },
}

/// Evento `password_needed`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PasswordNeededEvent {
    #[serde(default)]
    pub hint: Option<String>,
    /// Si la contraseña anterior era incorrecta.
    #[serde(default)]
    pub retry: bool,
}

/// Parámetros de `check_password`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckPasswordParams {
    pub password: String,
}

/// Evento `logged_in`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoggedInEvent {
    /// Nombre de la cuenta propia (el que sale en "Joan dice:").
    pub display_name: String,
}

/// Evento `own_profile`: lo que ven de ti los demás en el servicio. Al vincularse y si cambia.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnProfile {
    /// Tu mensaje personal (la bio de Telegram). `None`: aún no se sabe.
    pub about: Option<String>,
    /// Tu foto, para `download_file`.
    pub photo: Option<String>,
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
    /// Un comando de un bot (`/ayuda`): pulsarlo lo envía.
    BotCommand,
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
    fn botones_de_los_bots() {
        let botones = [
            BotButton { text: "Ver".into(), action: ButtonAction::Callback },
            BotButton { text: "Web".into(), action: ButtonAction::Url { url: "https://x.es".into() } },
            // Su texto y lo que copia van en campos distintos.
            BotButton { text: "Copiar".into(), action: ButtonAction::Copy { value: "v2".into() } },
        ];
        let j = json!(botones);
        assert_eq!(j[1], json!({"text": "Web", "action": "url", "url": "https://x.es"}));
        assert_eq!(serde_json::from_value::<Vec<BotButton>>(j).unwrap(), botones);
        // Uno de una versión más nueva no estropea el mensaje.
        let nuevo: BotButton = serde_json::from_value(json!({"text": "?", "action": "teleport"})).unwrap();
        assert_eq!(nuevo.action, ButtonAction::Unsupported);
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
    fn mensaje_con_contenido_etiquetado() {
        let valor = json!({
            "id": "42", "chat_id": "1", "sender_id": "ana", "date": 1_765_800_000,
            "content": {"type": "voice", "file": {"id": "f1", "path": "media/nota.ogg"}, "duration": 7}
        });
        let mensaje: ChatMessage = serde_json::from_value(valor).unwrap();
        assert!(!mensaje.outgoing);
        assert!(matches!(&mensaje.content, MessageContent::Voice { file, duration: 7 }
            if file.path.as_deref() == Some("media/nota.ogg")));
        assert_eq!(serde_json::from_value::<ChatMessage>(serde_json::to_value(&mensaje).unwrap()).unwrap(), mensaje);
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
