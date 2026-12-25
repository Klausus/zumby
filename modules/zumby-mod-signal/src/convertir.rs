//! De los mensajes de Signal al modelo común y al revés. Sin red ni base: solo datos.
//!
//! Signal cuenta los desplazamientos del formato en unidades UTF-16, igual que el modelo común.

use std::collections::HashMap;

use presage::libsignal_service::content::{CallMessage, Content, ContentBody, DataMessage};
use presage::libsignal_service::prelude::{GroupMasterKey, GroupSecretParams, Uuid};
use presage::libsignal_service::protocol::{Aci, ServiceId};
use presage::libsignal_service::zkgroup::GroupMasterKeyBytes;
use presage::proto::body_range::{AssociatedValue, Style};
use presage::proto::{AttachmentPointer, BodyRange, attachment_pointer, call_message, data_message, sync_message};
use presage::store::{ContentExt, Thread};
use zumby_protocol::{EntityKind, FormattedText, LinkPreview, MessageContent, TextEntity};

/// Nombres conocidos, por identificador.
pub type Nombres = HashMap<String, String>;

/// Lo que ocupa una mención en el texto de Signal.
const HUECO_MENCION: u16 = 0xFFFC;

/// El id de un grupo en Zumby: su identificador público. La clave del grupo (que da acceso a él)
/// no sale del módulo.
pub fn id_grupo(clave: GroupMasterKeyBytes) -> String {
    hex::encode(GroupSecretParams::derive_from_master_key(GroupMasterKey::new(clave)).get_group_identifier())
}

pub fn id_chat(hilo: &Thread) -> String {
    match hilo {
        Thread::Contact(quien) => quien.service_id_string(),
        Thread::Group(clave) => id_grupo(*clave),
    }
}

/// Un mensaje de los que se escriben (no una confirmación, ni «escribiendo…»).
pub struct Escrito<'a> {
    pub autor: ServiceId,
    pub propio: bool,
    /// Su marca de tiempo (milisegundos): en Signal, el id del mensaje.
    pub ts: u64,
    pub datos: &'a DataMessage,
    /// Si es una edición, el mensaje al que cambia.
    pub edita: Option<u64>,
}

pub fn escrito<'a>(c: &'a Content, yo: &Aci) -> Option<Escrito<'a>> {
    use sync_message::Content as Sinc;
    let autor = c.metadata.sender;
    let propio = autor == *yo;
    let ts = c.metadata.client_timestamp.timestamp_millis() as u64;
    match &c.body {
        ContentBody::DataMessage(datos) => Some(Escrito { autor, propio, ts, datos, edita: None }),
        ContentBody::EditMessage(e) => {
            Some(Escrito { autor, propio, ts, datos: e.data_message.as_ref()?, edita: Some(e.target_sent_timestamp?) })
        }
        // Lo enviado desde otro dispositivo de la cuenta.
        ContentBody::SynchronizeMessage(s) => {
            let Some(Sinc::Sent(e)) = &s.content else { return None };
            let nuevo = |datos, edita| Escrito { autor, propio: true, ts: e.timestamp.unwrap_or(ts), datos, edita };
            match (&e.message, &e.edit_message) {
                (Some(d), _) => Some(nuevo(d, None)),
                (None, Some(ed)) => Some(nuevo(ed.data_message.as_ref()?, Some(ed.target_sent_timestamp?))),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Una llamada entrante: `Some(true)` si es de vídeo.
pub fn llamada(c: &Content) -> Option<bool> {
    let ContentBody::CallMessage(CallMessage { offer: Some(o), .. }) = &c.body else { return None };
    Some(o.r#type() == call_message::offer::Type::OfferVideoCall)
}

/// La marca de tiempo con la que presage guarda el mensaje.
pub fn marca(c: &Content) -> u64 {
    match &c.body {
        ContentBody::DataMessage(_) | ContentBody::SynchronizeMessage(_) => c.timestamp(),
        _ => c.metadata.client_timestamp.timestamp_millis() as u64,
    }
}

/// Lo que se ve de un mensaje. `None`: nada (una reacción, un cambio del grupo, un borrado…).
pub fn contenido(d: &DataMessage, nombres: &Nombres) -> Option<MessageContent> {
    let aviso = |description: String| Some(MessageContent::Unsupported { description });
    if d.reaction.is_some()
        || d.delete.is_some()
        || d.admin_delete.is_some()
        || d.poll_vote.is_some()
        || d.poll_terminate.is_some()
        || d.pin_message.is_some()
        || d.unpin_message.is_some()
        || (d.story_context.is_some() && d.group_v2.is_some())
    {
        return None;
    }
    // TODO(i18n): con Fluent (§9).
    if d.flags() & data_message::Flags::ExpirationTimerUpdate as u32 != 0 {
        return aviso(match d.expire_timer() {
            0 => "los mensajes de este chat ya no desaparecen".into(),
            s => format!("los mensajes nuevos desaparecen {} después de leerlos", duracion(s)),
        });
    }
    if d.is_view_once() {
        return aviso("foto o vídeo de una sola visualización; ábrelo en el móvil".into());
    }
    let texto = texto(d.body(), &d.body_ranges, nombres);
    if let Some(s) = &d.sticker {
        return aviso(format!("sticker {}", s.emoji()).trim_end().into());
    }
    let adjuntos: Vec<String> =
        d.attachments.iter().filter(|a| a.content_type() != "text/x-signal-plain").map(adjunto).collect();
    if !adjuntos.is_empty() {
        let pie = if texto.text.is_empty() { String::new() } else { format!(" · {}", texto.text) };
        return aviso(format!("{}{pie}", adjuntos.join(", ")));
    }
    if let Some(p) = &d.poll_create {
        return aviso(format!("encuesta: {}", p.question()));
    }
    if !d.contact.is_empty() {
        return aviso("tarjeta de contacto".into());
    }
    if d.payment.is_some() {
        return aviso("pago".into());
    }
    if d.gift_badge.is_some() {
        return aviso("insignia de regalo".into());
    }
    if texto.text.is_empty() {
        return None;
    }
    let preview = d.preview.first().and_then(|p| {
        let url = p.url.clone().filter(|u| es_web(u))?;
        let limpio = |t: &Option<String>| t.clone().filter(|t| !t.trim().is_empty());
        let (title, description) = (limpio(&p.title), limpio(&p.description));
        (title.is_some() || description.is_some()).then(|| {
            let site_name = url.split("://").nth(1).and_then(|r| r.split('/').next()).map(String::from);
            Box::new(LinkPreview { url, site_name, title, description, ..Default::default() })
        })
    });
    Some(MessageContent::Text { text: texto, preview })
}

fn adjunto(a: &AttachmentPointer) -> String {
    let voz = a.flags() & attachment_pointer::Flags::VoiceMessage as u32 != 0;
    match a.content_type().split('/').next().unwrap_or_default() {
        "image" => "foto".into(),
        "video" => "vídeo".into(),
        "audio" if voz => "nota de voz".into(),
        "audio" => "audio".into(),
        _ => match a.file_name() {
            "" => "documento".into(),
            nombre => format!("documento «{nombre}»"),
        },
    }
}

fn duracion(segundos: u32) -> String {
    let (n, uno, varios) = match segundos {
        s if s % 604_800 == 0 => (s / 604_800, "semana", "semanas"),
        s if s % 86_400 == 0 => (s / 86_400, "día", "días"),
        s if s % 3600 == 0 => (s / 3600, "hora", "horas"),
        s if s % 60 == 0 => (s / 60, "minuto", "minutos"),
        s => (s, "segundo", "segundos"),
    };
    format!("{n} {}", if n == 1 { uno } else { varios })
}

pub fn aci_mencion(r: &BodyRange) -> Option<Uuid> {
    match r.associated_value.as_ref()? {
        AssociatedValue::MentionAci(t) => Uuid::parse_str(t).ok(),
        AssociatedValue::MentionAciBinary(b) => Uuid::from_slice(b).ok(),
        AssociatedValue::Style(_) => None,
    }
}

/// El texto con su formato. Las menciones llegan como un hueco: se cambian por `@Nombre`, y lo que
/// va detrás se corre.
fn texto(cuerpo: &str, rangos: &[BodyRange], nombres: &Nombres) -> FormattedText {
    let original: Vec<u16> = cuerpo.encode_utf16().collect();
    let total = original.len();
    let mut menciones: Vec<(usize, Vec<u16>)> = rangos
        .iter()
        .filter_map(|r| {
            let inicio = r.start() as usize;
            let quien = aci_mencion(r)?;
            (original.get(inicio) == Some(&HUECO_MENCION)).then(|| {
                let nombre = nombres.get(&quien.to_string()).map_or("alguien", String::as_str);
                (inicio, format!("@{nombre}").encode_utf16().collect())
            })
        })
        .collect();
    menciones.sort_by_key(|m| m.0);
    menciones.dedup_by_key(|m| m.0);

    let mut nuevo = Vec::with_capacity(total);
    // Dónde queda cada unidad del original.
    let mut sitio = Vec::with_capacity(total + 1);
    let mut entities = Vec::new();
    let mut pendientes = menciones.into_iter().peekable();
    for (i, u) in original.iter().enumerate() {
        sitio.push(nuevo.len());
        match pendientes.next_if(|m| m.0 == i) {
            Some((_, nombre)) => {
                entities.push(entidad(nuevo.len(), nuevo.len() + nombre.len(), EntityKind::Mention));
                nuevo.extend(nombre);
            }
            None => nuevo.push(*u),
        }
    }
    sitio.push(nuevo.len());

    for r in rangos {
        let Some(AssociatedValue::Style(estilo)) = r.associated_value else { continue };
        let kind = match Style::try_from(estilo) {
            Ok(Style::Bold) => EntityKind::Bold,
            Ok(Style::Italic) => EntityKind::Italic,
            Ok(Style::Spoiler) => EntityKind::Spoiler,
            Ok(Style::Strikethrough) => EntityKind::Strikethrough,
            Ok(Style::Monospace) => EntityKind::Code,
            Ok(Style::None) | Err(_) => continue,
        };
        // Lo escribe quien envía: puede venir cualquier cosa.
        let inicio = (r.start() as usize).min(total);
        let fin = inicio.saturating_add(r.length() as usize).min(total);
        if inicio < fin {
            entities.push(entidad(sitio[inicio], sitio[fin], kind));
        }
    }
    let text = String::from_utf16_lossy(&nuevo);
    entities.extend(enlaces(&text));
    entities.sort_by_key(|e| e.offset);
    FormattedText { text, entities }
}

fn entidad(inicio: usize, fin: usize, kind: EntityKind) -> TextEntity {
    TextEntity { offset: inicio as u32, length: (fin - inicio) as u32, kind }
}

fn es_web(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    ["http://", "https://"].iter().any(|p| t.strip_prefix(p).is_some_and(|r| r.len() > 2))
}

/// Las direcciones web escritas en el texto (Signal no las marca).
fn enlaces(texto: &str) -> Vec<TextEntity> {
    let mut v = Vec::new();
    let mut pos = 0;
    for palabra in texto.split_inclusive(char::is_whitespace) {
        let inicio = pos;
        pos += palabra.encode_utf16().count();
        let abre = palabra.trim_start_matches(['(', '[', '<', '«', '"', '\'']);
        let antes = palabra[..palabra.len() - abre.len()].encode_utf16().count();
        let mut url = abre.trim_end().trim_end_matches(['.', ',', ';', ':', '!', '?', ']', '>', '»', '"', '\'']);
        // Un paréntesis del final, solo si se abrió dentro (Wikipedia).
        if url.ends_with(')') && !url.contains('(') {
            url = url.trim_end_matches(')');
        }
        let destino = match url {
            u if es_web(u) => u.to_string(),
            u if u.to_ascii_lowercase().starts_with("www.") && u[4..].contains('.') => format!("https://{u}"),
            _ => continue,
        };
        let a = inicio + antes;
        v.push(entidad(a, a + url.encode_utf16().count(), EntityKind::TextUrl { url: destino }));
    }
    v
}

/// El texto de un mensaje para enviarlo. Signal no tiene subrayado, citas ni enlaces con otro
/// texto: los dos primeros se quedan sin formato y al enlace se le añade la dirección.
pub fn a_signal(t: &FormattedText) -> (String, Vec<BodyRange>) {
    let mut unidades: Vec<u16> = t.text.encode_utf16().collect();
    let mut rangos: Vec<(usize, usize, Style)> = Vec::new();
    let mut enlaces: Vec<(usize, String)> = Vec::new();
    for e in &t.entities {
        let inicio = (e.offset as usize).min(unidades.len());
        let fin = inicio.saturating_add(e.length as usize).min(unidades.len());
        let estilo = match &e.kind {
            EntityKind::Bold => Style::Bold,
            EntityKind::Italic => Style::Italic,
            EntityKind::Strikethrough => Style::Strikethrough,
            EntityKind::Spoiler => Style::Spoiler,
            EntityKind::Code | EntityKind::Pre { .. } => Style::Monospace,
            EntityKind::TextUrl { url } => {
                if String::from_utf16_lossy(&unidades[inicio..fin]) != *url {
                    enlaces.push((fin, format!(" ({url})")));
                }
                continue;
            }
            EntityKind::Underline | EntityKind::Mention | EntityKind::BotCommand | EntityKind::Quote => continue,
        };
        if inicio < fin {
            rangos.push((inicio, fin, estilo));
        }
    }
    // De atrás adelante, para que los sitios anteriores no cambien.
    enlaces.sort_by_key(|e| std::cmp::Reverse(e.0));
    for (sitio, texto) in enlaces {
        let nuevas: Vec<u16> = texto.encode_utf16().collect();
        for (inicio, fin, _) in &mut rangos {
            if *inicio >= sitio {
                *inicio += nuevas.len();
            }
            if *fin > sitio {
                *fin += nuevas.len();
            }
        }
        unidades.splice(sitio..sitio, nuevas);
    }
    let rangos = rangos
        .into_iter()
        .map(|(inicio, fin, estilo)| BodyRange {
            start: Some(inicio as u32),
            length: Some((fin - inicio) as u32),
            associated_value: Some(AssociatedValue::Style(estilo as i32)),
        })
        .collect();
    (String::from_utf16_lossy(&unidades), rangos)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn estilo(start: u32, length: u32, s: Style) -> BodyRange {
        BodyRange { start: Some(start), length: Some(length), associated_value: Some(AssociatedValue::Style(s as i32)) }
    }

    fn con_texto(t: &str) -> DataMessage {
        DataMessage { body: Some(t.into()), ..Default::default() }
    }

    #[test]
    fn menciones_y_formato_corridos() {
        let ana = Uuid::from_u128(7);
        let nombres = Nombres::from([(ana.to_string(), "Ana 😛".to_string())]);
        let mut d = con_texto("😛 \u{FFFC} hola");
        d.body_ranges = vec![
            estilo(5, 4, Style::Bold),
            BodyRange {
                start: Some(3),
                length: Some(1),
                associated_value: Some(AssociatedValue::MentionAciBinary(ana.as_bytes().to_vec())),
            },
            // Fuera del texto: se recorta o se ignora.
            estilo(90, u32::MAX, Style::Italic),
        ];
        let Some(MessageContent::Text { text, .. }) = contenido(&d, &nombres) else { panic!() };
        assert_eq!(text.text, "😛 @Ana 😛 hola");
        assert_eq!(text.entities.len(), 2);
        let trozo = |e: &TextEntity| {
            let u: Vec<u16> = text.text.encode_utf16().collect();
            String::from_utf16_lossy(&u[e.offset as usize..(e.offset + e.length) as usize])
        };
        assert_eq!((trozo(&text.entities[0]).as_str(), &text.entities[0].kind), ("@Ana 😛", &EntityKind::Mention));
        assert_eq!((trozo(&text.entities[1]).as_str(), &text.entities[1].kind), ("hola", &EntityKind::Bold));
    }

    #[test]
    fn enlaces_del_texto() {
        let v = enlaces("Mira (https://a.es/x), www.b.es. y https://es.wikipedia.org/wiki/A_(b) http:// www.");
        let urls: Vec<&str> = v
            .iter()
            .map(|e| match &e.kind {
                EntityKind::TextUrl { url } => url.as_str(),
                _ => panic!(),
            })
            .collect();
        assert_eq!(urls, ["https://a.es/x", "https://www.b.es", "https://es.wikipedia.org/wiki/A_(b)"]);
        assert_eq!((v[0].offset, v[0].length), (6, 14));
    }

    #[test]
    fn texto_para_enviar() {
        let t = FormattedText {
            text: "ver web y adiós".into(),
            entities: vec![
                TextEntity { offset: 4, length: 3, kind: EntityKind::TextUrl { url: "https://a.es".into() } },
                TextEntity { offset: 4, length: 3, kind: EntityKind::Bold },
                TextEntity { offset: 10, length: 5, kind: EntityKind::Spoiler },
            ],
        };
        let (texto, rangos) = a_signal(&t);
        assert_eq!(texto, "ver web (https://a.es) y adiós");
        assert_eq!((rangos[0].start(), rangos[0].length()), (4, 3));
        assert_eq!((rangos[1].start(), rangos[1].length()), (25, 5));
        // Y de vuelta, igual.
        let d = DataMessage { body: Some(texto), body_ranges: rangos, ..Default::default() };
        let Some(MessageContent::Text { text, .. }) = contenido(&d, &Nombres::new()) else { panic!() };
        assert!(text.entities.iter().any(|e| e.offset == 25 && e.length == 5 && e.kind == EntityKind::Spoiler));
        // Una dirección sin más no se repite.
        let url = "https://a.es".to_string();
        let sola = FormattedText {
            text: url.clone(),
            entities: vec![TextEntity { offset: 0, length: 12, kind: EntityKind::TextUrl { url } }],
        };
        assert_eq!(a_signal(&sola).0, "https://a.es");
    }

    #[test]
    fn lo_que_no_es_texto() {
        let nombres = Nombres::new();
        let descripcion = |d: &DataMessage| match contenido(d, &nombres) {
            Some(MessageContent::Unsupported { description }) => description,
            otro => panic!("{otro:?}"),
        };
        let foto = AttachmentPointer { content_type: Some("image/jpeg".into()), ..Default::default() };
        let mut d = con_texto("la playa");
        d.attachments = vec![foto];
        assert_eq!(descripcion(&d), "foto · la playa");
        // El zumbido llega como texto y lo detecta el núcleo.
        let Some(MessageContent::Text { text, .. }) = contenido(&con_texto("📳"), &nombres) else { panic!() };
        assert_eq!(text.text, "📳");
        // Avisos del grupo y reacciones: nada.
        assert!(contenido(&DataMessage::default(), &nombres).is_none());
        let reaccion = DataMessage { reaction: Some(Default::default()), ..Default::default() };
        assert!(contenido(&reaccion, &nombres).is_none());
        let temporales = DataMessage {
            flags: Some(data_message::Flags::ExpirationTimerUpdate as u32),
            expire_timer: Some(604_800),
            ..Default::default()
        };
        assert!(descripcion(&temporales).contains("1 semana después"));
    }
}
