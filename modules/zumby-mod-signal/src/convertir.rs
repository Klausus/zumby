//! De los mensajes de Signal al modelo común y al revés. Sin red ni base: solo datos.
//!
//! Signal cuenta los desplazamientos del formato en unidades UTF-16, igual que el modelo común.

use std::collections::{HashMap, HashSet};

use presage::libsignal_service::content::{CallMessage, Content, ContentBody, DataMessage};
use presage::libsignal_service::prelude::{GroupMasterKey, GroupSecretParams, Uuid};
use presage::libsignal_service::protocol::{Aci, ServiceId};
use presage::libsignal_service::zkgroup::GroupMasterKeyBytes;
use presage::proto::body_range::{AssociatedValue, Style};
use presage::proto::{AttachmentPointer, BodyRange, attachment_pointer, call_message, data_message, sync_message};
use presage::store::{ContentExt, Thread};
use zumby_protocol::{
    ContactCard, EntityKind, FormattedText, LinkPreview, MediaFile, MessageContent, Poll, PollOption, TextEntity,
};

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

/// En Signal, un mensaje puede llevar varias fotos; en Zumby, cada una es un mensaje del mismo
/// álbum. El id es la marca de tiempo y dos cifras más: cuál de ellas es.
pub fn id_mensaje(ts: u64, parte: usize) -> String {
    format!("{ts}{parte:02}")
}

/// La marca de tiempo de un id y su parte.
pub fn marca_y_parte(id: &str) -> Option<(u64, usize)> {
    let n: u64 = id.parse().ok()?;
    Some((n / 100, (n % 100) as usize))
}

/// El principio de los ids de los ficheros de un mensaje.
pub fn origen(chat: &str, ts: u64) -> String {
    format!("{chat}/{ts}")
}

/// Los ids que puede tener un mensaje del que ya no se sabe cuántas partes tenía.
pub fn ids_posibles(ts: u64) -> impl Iterator<Item = String> {
    (0..MAX_ADJUNTOS).map(move |i| id_mensaje(ts, i))
}

/// Los que admite Signal en un mensaje.
pub const MAX_ADJUNTOS: usize = 32;

const TEXTO_LARGO: &str = "text/x-signal-plain";

/// Los adjuntos que se ven, con su sitio en el mensaje.
fn adjuntos(d: &DataMessage) -> impl Iterator<Item = (usize, &AttachmentPointer)> {
    d.attachments.iter().enumerate().filter(|(_, a)| a.content_type() != TEXTO_LARGO).take(MAX_ADJUNTOS)
}

/// El fichero de un mensaje, por la última parte de su id: `a0` (un adjunto), `s` (el sticker) o
/// `p` (la imagen de la vista previa).
pub fn puntero<'a>(d: &'a DataMessage, parte: &str) -> Option<&'a AttachmentPointer> {
    match parte.split_at_checked(1)? {
        ("a", n) => d.attachments.get(n.parse::<usize>().ok()?),
        ("s", _) => d.sticker.as_ref()?.data.as_ref(),
        ("p", _) => d.preview.first()?.image.as_ref(),
        _ => None,
    }
}

/// El sitio de un adjunto entre los que se ven (así los cuenta el móvil).
pub fn sitio(d: &DataMessage, parte: &str) -> Option<usize> {
    let n = parte.strip_prefix('a')?.parse::<usize>().ok()?;
    adjuntos(d).position(|(i, _)| i == n)
}

pub fn fichero(origen: &str, parte: &str, a: &AttachmentPointer) -> MediaFile {
    let dato = |t: &Option<String>| t.clone().filter(|t| !t.is_empty());
    // Del nombre, solo el nombre: lo escribe quien envía.
    let nombre = dato(&a.file_name).and_then(|n| n.rsplit(['/', '\\']).next().map(String::from));
    MediaFile {
        id: format!("{origen}/{parte}"),
        mime: dato(&a.content_type),
        size: a.size.map(u64::from),
        width: a.width.filter(|n| *n > 0),
        height: a.height.filter(|n| *n > 0),
        file_name: nombre,
        ..Default::default()
    }
}

/// Lo que se ve de un mensaje; con varios adjuntos, uno por cada uno, y el texto en el primero.
/// Vacío: nada (una reacción, un cambio del grupo, un borrado…). `origen` (`chat/marca`) es el
/// principio de los ids de sus ficheros.
pub fn contenidos(d: &DataMessage, nombres: &Nombres, origen: &str) -> Vec<MessageContent> {
    let aviso = |description: String| vec![MessageContent::Unsupported { description }];
    // Una reacción a un estado tuyo sale en el chat, como en las apps de Signal.
    if let (Some(r), Some(_), None) = (&d.reaction, &d.story_context, &d.group_v2)
        && !r.remove()
        && !r.emoji().is_empty()
    {
        return vec![MessageContent::Text { text: FormattedText::plain(r.emoji()), preview: None }];
    }
    if d.reaction.is_some()
        || d.delete.is_some()
        || d.admin_delete.is_some()
        || d.poll_vote.is_some()
        || d.poll_terminate.is_some()
        || d.pin_message.is_some()
        || d.unpin_message.is_some()
        || (d.story_context.is_some() && d.group_v2.is_some())
    {
        return Vec::new();
    }
    if d.flags() & data_message::Flags::ExpirationTimerUpdate as u32 != 0 {
        return aviso(match d.expire_timer() {
            0 => "los mensajes de este chat ya no desaparecen".into(),
            s => format!("los mensajes nuevos desaparecen {e} después de leerlos", e = duracion(s)),
        });
    }
    if d.is_view_once() {
        return aviso("foto o vídeo de una sola visualización; ábrelo en el móvil".into());
    }
    let mut texto = texto(d.body(), &d.body_ranges, nombres);
    if let Some(s) = &d.sticker {
        let Some(datos) = s.data.as_ref().filter(|a| a.attachment_identifier.is_some() || s.pack_id.is_some()) else {
            return aviso(format!("sticker {}", s.emoji()).trim_end().into());
        };
        let emoji = s.emoji.clone().filter(|e| !e.is_empty());
        return vec![MessageContent::Sticker { file: fichero(origen, "s", datos), emoji }];
    }
    let v: Vec<_> = adjuntos(d)
        .map(|(i, a)| adjunto(fichero(origen, &format!("a{i}"), a), a, std::mem::take(&mut texto)))
        .collect();
    if !v.is_empty() {
        return v;
    }
    if let Some(p) = &d.poll_create {
        if p.options.is_empty() {
            return aviso(format!("encuesta: {}", p.question()));
        }
        let opcion = |t: &String| PollOption { text: t.clone(), votes: Some(0), ..Default::default() };
        return vec![MessageContent::Poll(Poll {
            question: p.question().into(),
            options: p.options.iter().map(opcion).collect(),
            multiple: p.allow_multiple(),
            can_vote: true,
            ..Default::default()
        })];
    }
    if !d.contact.is_empty() {
        let v: Vec<_> = d.contact.iter().take(MAX_ADJUNTOS).filter_map(contacto).collect();
        return if v.is_empty() { aviso("tarjeta de contacto".into()) } else { v };
    }
    if d.payment.is_some() {
        return aviso("pago de Signal".into());
    }
    if d.gift_badge.is_some() {
        return aviso("insignia de regalo".into());
    }
    if texto.text.is_empty() {
        return Vec::new();
    }
    let preview = d.preview.first().and_then(|p| {
        let url = p.url.clone().filter(|u| es_web(u))?;
        let limpio = |t: &Option<String>| t.clone().filter(|t| !t.trim().is_empty());
        let (title, description) = (limpio(&p.title), limpio(&p.description));
        let image = p.image.as_ref().map(|a| fichero(origen, "p", a));
        // Como las apps de Signal: en grande si es apaisada y no muy pequeña.
        let large = p.image.as_ref().is_some_and(|a| a.width() >= 400 && a.width() > a.height());
        (title.is_some() || description.is_some()).then(|| {
            let site_name = url.split("://").nth(1).and_then(|r| r.split('/').next()).map(String::from);
            Box::new(LinkPreview { url, site_name, title, description, image, large, ..Default::default() })
        })
    });
    vec![MessageContent::Text { text: texto, preview }]
}

/// Lo que se ve de un mensaje editado (en `edicion`): solo cambia el texto, sus ficheros son los
/// del original.
pub fn editados(
    (ts, original): (u64, &DataMessage),
    (edicion, nuevo): (u64, &DataMessage),
    nombres: &Nombres,
    chat: &str,
) -> Vec<MessageContent> {
    let d = DataMessage {
        body: nuevo.body.clone(),
        body_ranges: nuevo.body_ranges.clone(),
        preview: nuevo.preview.clone(),
        ..original.clone()
    };
    let mut v = contenidos(&d, nombres, &origen(chat, ts));
    if let Some(MessageContent::Text { preview: Some(p), .. }) = v.first_mut()
        && let Some(i) = &mut p.image
    {
        i.id = format!("{}/p", origen(chat, edicion));
    }
    v
}

fn contacto(c: &data_message::Contact) -> Option<MessageContent> {
    let limpio = |t: &Option<String>| t.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(String::from);
    let phones: Vec<String> = c.number.iter().filter_map(|n| limpio(&n.value)).collect();
    let emails: Vec<String> = c.email.iter().filter_map(|e| limpio(&e.value)).collect();
    let organization = limpio(&c.organization);
    let nombre = c.name.as_ref().and_then(|n| {
        let partes = [&n.prefix, &n.given_name, &n.middle_name, &n.family_name, &n.suffix];
        let entero = partes.into_iter().filter_map(limpio).collect::<Vec<_>>().join(" ");
        if entero.is_empty() { limpio(&n.nickname) } else { Some(entero) }
    });
    let name = nombre.or_else(|| organization.clone()).or_else(|| phones.first().or(emails.first()).cloned())?;
    Some(MessageContent::Contact { name, organization, phones, emails })
}

/// El mensaje al que va una reacción.
pub fn reaccionado(r: &data_message::Reaction) -> Option<(u64, Uuid)> {
    let autor = match &r.target_author_aci_binary {
        Some(b) => Uuid::from_slice(b).ok()?,
        None => Uuid::parse_str(r.target_author_aci.as_deref()?).ok()?,
    };
    Some((r.target_sent_timestamp?, autor))
}

/// Un mensaje de los que salen en la conversación, no algo que cambia otro.
pub fn se_ve(c: &Content, yo: &Aci) -> bool {
    escrito(c, yo).is_some_and(|e| e.edita.is_none() && !contenidos(e.datos, &Nombres::new(), "").is_empty())
}

/// El texto o el pie de un mensaje.
pub fn texto_de(d: &DataMessage, nombres: &Nombres) -> FormattedText {
    texto(d.body(), &d.body_ranges, nombres)
}

/// El adjunto que se ve en ese sitio.
pub fn adjunto_en(d: &DataMessage, sitio: usize) -> Option<usize> {
    adjuntos(d).nth(sitio).map(|(i, _)| i)
}

pub fn contacto_signal(c: &ContactCard) -> data_message::Contact {
    use data_message::contact::{Email, Name, Phone, email, phone};
    let (nombre, apellidos) = c.name.trim().split_once(' ').unwrap_or((c.name.trim(), ""));
    let dato = |t: &str| Some(t.trim().to_string()).filter(|t| !t.is_empty());
    let movil = |t: &String| Phone { value: dato(t), r#type: Some(phone::Type::Mobile as i32), label: None };
    let correo = |t: &String| Email { value: dato(t), r#type: Some(email::Type::Home as i32), label: None };
    data_message::Contact {
        name: Some(Name { given_name: dato(nombre), family_name: dato(apellidos), ..Default::default() }),
        number: c.phones.iter().map(movil).collect(),
        email: c.emails.iter().map(correo).collect(),
        organization: c.organization.as_deref().and_then(dato),
        ..Default::default()
    }
}

/// Lo que importó una versión anterior sin todos sus datos: se puede volver a importar.
pub fn incompleto(d: &DataMessage) -> bool {
    d.poll_create.as_ref().is_some_and(|p| p.options.is_empty())
        || d.sticker.as_ref().is_some_and(|s| s.data.is_none() && s.pack_id.is_none())
        || (!d.contact.is_empty() && d.contact.iter().all(|c| contacto(c).is_none()))
}

/// Una encuesta se conoce por su marca de tiempo y quién la hizo.
type IdEncuesta = (u64, Uuid);

/// Los votos de unas encuestas. En Signal cada voto es un mensaje, y vale el último de cada uno.
#[derive(Default)]
pub struct Votos {
    /// Por encuesta y persona: cuántas veces ha votado y las opciones de la última.
    de: HashMap<IdEncuesta, HashMap<Uuid, (u32, Vec<u32>)>>,
    cerradas: HashSet<IdEncuesta>,
}

impl Votos {
    pub fn leer<'a>(guardados: impl IntoIterator<Item = &'a Content>, yo: &Aci) -> Self {
        let mut v = Self::default();
        for e in guardados.into_iter().filter_map(|c| escrito(c, yo)) {
            let quien = e.autor.raw_uuid();
            if let Some((encuesta, voto)) = e.datos.poll_vote.as_ref().and_then(|p| Some((votada(p)?, p))) {
                v.apuntar(encuesta, quien, voto.vote_count(), voto.option_indexes.clone());
            }
            // Solo la cierra quien la hizo.
            if let Some(ts) = cierra(e.datos) {
                v.cerradas.insert((ts, quien));
            }
        }
        v
    }

    pub fn apuntar(&mut self, encuesta: IdEncuesta, quien: Uuid, vez: u32, opciones: Vec<u32>) {
        let votos = self.de.entry(encuesta).or_default();
        if votos.get(&quien).is_none_or(|(antes, _)| *antes <= vez) {
            votos.insert(quien, (vez, opciones));
        }
    }

    pub fn cerrar(&mut self, encuesta: IdEncuesta) {
        self.cerradas.insert(encuesta);
    }

    pub fn cerrada(&self, encuesta: IdEncuesta) -> bool {
        self.cerradas.contains(&encuesta)
    }

    /// Lo último que ha votado alguien.
    pub fn de(&self, encuesta: IdEncuesta, quien: &Uuid) -> (u32, Vec<u32>) {
        self.de.get(&encuesta).and_then(|v| v.get(quien)).cloned().unwrap_or_default()
    }

    /// Pone en la encuesta los votos que tiene.
    pub fn poner(&self, p: &mut Poll, encuesta: IdEncuesta, yo: &Uuid) {
        p.closed = self.cerrada(encuesta);
        p.can_vote = !p.closed;
        p.voters = 0;
        for (quien, (_, opciones)) in self.de.get(&encuesta).into_iter().flatten() {
            let opciones: HashSet<usize> = opciones.iter().map(|o| *o as usize).collect();
            // Un voto que no puede ser no cuenta.
            if opciones.is_empty()
                || (opciones.len() > 1 && !p.multiple)
                || opciones.iter().any(|o| *o >= p.options.len())
            {
                continue;
            }
            p.voters += 1;
            for i in opciones {
                let o = &mut p.options[i];
                o.votes = Some(o.votes.unwrap_or(0) + 1);
                o.chosen |= quien == yo;
            }
        }
    }
}

/// La encuesta en la que se vota.
pub fn votada(p: &data_message::PollVote) -> Option<IdEncuesta> {
    Some((p.target_sent_timestamp?, Uuid::from_slice(p.target_author_aci_binary.as_deref()?).ok()?))
}

/// La encuesta que cierra este mensaje.
pub fn cierra(d: &DataMessage) -> Option<u64> {
    d.poll_terminate.as_ref()?.target_sent_timestamp
}

fn adjunto(file: MediaFile, a: &AttachmentPointer, caption: FormattedText) -> MessageContent {
    let con = |f: attachment_pointer::Flags| a.flags() & f as u32 != 0;
    match a.content_type().split('/').next().unwrap_or_default() {
        // Los GIF se animan, y eso lo hace la app con los documentos.
        "image" if a.content_type() != "image/gif" => MessageContent::Photo { file, caption },
        "video" => MessageContent::Video {
            file,
            caption,
            // Signal no la manda.
            duration: 0,
            round: false,
            animation: con(attachment_pointer::Flags::Gif),
        },
        "audio" if con(attachment_pointer::Flags::VoiceMessage) => MessageContent::Voice { file, duration: 0 },
        "audio" => MessageContent::Audio { file, duration: 0, title: None, caption },
        _ => MessageContent::Document { file, caption },
    }
}

fn duracion(segundos: u32) -> String {
    // Enteros, no por piezas: la app los busca así para traducirlos.
    match segundos {
        604_800 => "1 semana".into(),
        86_400 => "1 día".into(),
        3600 => "1 hora".into(),
        60 => "1 minuto".into(),
        1 => "1 segundo".into(),
        s if s % 604_800 == 0 => format!("{} semanas", s / 604_800),
        s if s % 86_400 == 0 => format!("{} días", s / 86_400),
        s if s % 3600 == 0 => format!("{} horas", s / 3600),
        s if s % 60 == 0 => format!("{} minutos", s / 60),
        s => format!("{s} segundos"),
    }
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
pub fn texto(cuerpo: &str, rangos: &[BodyRange], nombres: &Nombres) -> FormattedText {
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
        let [MessageContent::Text { text, .. }] = &contenidos(&d, &nombres, "")[..] else { panic!() };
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
        let [MessageContent::Text { text, .. }] = &contenidos(&d, &Nombres::new(), "")[..] else { panic!() };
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
        let descripcion = |d: &DataMessage| match &contenidos(d, &nombres, "")[..] {
            [MessageContent::Unsupported { description }] => description.clone(),
            otro => panic!("{otro:?}"),
        };
        let una_vez = DataMessage { is_view_once: Some(true), ..Default::default() };
        assert!(descripcion(&una_vez).contains("una sola"));
        // El zumbido llega como texto y lo detecta el núcleo.
        let [MessageContent::Text { text, .. }] = &contenidos(&con_texto("📳"), &nombres, "")[..] else { panic!() };
        assert_eq!(text.text, "📳");
        // Avisos del grupo y reacciones: nada.
        assert!(contenidos(&DataMessage::default(), &nombres, "").is_empty());
        let reaccion = DataMessage { reaction: Some(Default::default()), ..Default::default() };
        assert!(contenidos(&reaccion, &nombres, "").is_empty());
        let temporales = DataMessage {
            flags: Some(data_message::Flags::ExpirationTimerUpdate as u32),
            expire_timer: Some(604_800),
            ..Default::default()
        };
        assert!(descripcion(&temporales).contains("1 semana después"));
    }
    #[test]
    fn adjuntos_y_sus_ids() {
        let a = |tipo: &str, flags: u32| AttachmentPointer {
            content_type: Some(tipo.into()),
            flags: Some(flags),
            file_name: Some("../../a.pdf".into()),
            ..Default::default()
        };
        let mut d = con_texto("la playa");
        d.attachments =
            vec![a("image/jpeg", 0), a(TEXTO_LARGO, 0), a("video/mp4", 8), a("audio/aac", 1), a("application/pdf", 0)];
        let v = contenidos(&d, &Nombres::new(), "chat/7");
        let [
            MessageContent::Photo { file, caption },
            MessageContent::Video { animation: true, caption: vacio, .. },
            MessageContent::Voice { .. },
            MessageContent::Document { file: pdf, .. },
        ] = &v[..]
        else {
            panic!("{v:?}")
        };
        assert_eq!((file.id.as_str(), caption.text.as_str(), vacio.text.as_str()), ("chat/7/a0", "la playa", ""));
        assert_eq!((pdf.id.as_str(), pdf.file_name.as_deref()), ("chat/7/a4", Some("a.pdf")));
        assert_eq!(puntero(&d, "a4").unwrap().content_type(), "application/pdf");
        assert!(puntero(&d, "a9").is_none() && puntero(&d, "").is_none() && puntero(&d, "s").is_none());
        assert_eq!((id_mensaje(1234, 5).as_str(), marca_y_parte("123405")), ("123405", Some((1234, 5))));
        assert_eq!((sitio(&d, "a0"), sitio(&d, "a1"), sitio(&d, "a4")), (Some(0), None, Some(3)));
    }
}
