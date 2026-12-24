//! Comentarios de prueba de las publicaciones de un canal. Son un chat aparte: «canal#publicación».

use zumby_protocol::{ChatKind, ChatMessage, ChatSummary, FormattedText, MessageContent};

use crate::datos;

const COMENTAN: &[(&str, &str)] = &[("laura", "Laura"), ("pedro", "Pedro Sanz"), ("nuria", "Núria")];
const TEXTOS: &[&str] = &[
    "Muy buena noticia 👏",
    "¿Alguien lo ha probado ya?",
    "Yo sí, y va bastante bien. Lo único que falta es que funcione sin conexión, pero han dicho que llegará en la próxima versión.",
    "Gracias por avisar",
    "A mí me da error al arrancar 😅",
];

/// Cuántos tiene una publicación; una de cada seis no los admite.
pub fn cuantos(chat: &str, id: &str) -> Option<u32> {
    let n: u32 = id.parse().ok().filter(|_| datos::tipo(chat) == Some(ChatKind::Channel))?;
    (n % 6 != 5).then_some(n * 5 % 9)
}

pub fn resumen(chat: &str, id: &str) -> Option<ChatSummary> {
    cuantos(chat, id)?;
    let canal = datos::titulo(chat)?;
    Some(ChatSummary::new(format!("{chat}#{id}"), canal, ChatKind::Group))
}

/// La publicación (mensaje 1) y sus comentarios. Vacío si `hilo` no es de unos comentarios.
pub fn mensajes(hilo: &str) -> Vec<ChatMessage> {
    let Some((chat, id)) = hilo.split_once('#') else { return Vec::new() };
    let (Some(n), Some(raiz)) = (cuantos(chat, id), datos::del_historial(chat, id)) else { return Vec::new() };
    let de = |i: u32| {
        let (sender_id, nombre) = COMENTAN[i as usize % COMENTAN.len()];
        ChatMessage {
            id: (i + 2).to_string(),
            sender_id: sender_id.into(),
            sender_name: Some(nombre.into()),
            date: raiz.date + 90 * i64::from(i + 1),
            // El tercero contesta al segundo.
            reply_to: (i == 2).then(|| "3".to_string()),
            reactions: Vec::new(),
            views: None,
            comments: None,
            content: MessageContent::plain_text(FormattedText::plain(TEXTOS[i as usize % TEXTOS.len()])),
            ..raiz.clone()
        }
    };
    let primero = ChatMessage { id: "1".into(), views: None, comments: None, reply_to: None, ..raiz.clone() };
    let mut todos: Vec<ChatMessage> = std::iter::once(primero).chain((0..n).map(de)).collect();
    todos.iter_mut().for_each(|m| m.chat_id = hilo.into());
    todos
}
