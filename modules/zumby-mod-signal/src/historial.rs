//! El historial al vincular: el móvil sube una copia cifrada con una clave de un solo uso, que
//! llega con el vínculo, y aquí se baja, se lee con la librería de Signal y se guarda como si los
//! mensajes hubieran llegado (el resto del módulo no nota la diferencia).

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use futures::{AsyncRead, AsyncReadExt};
use libsignal_message_backup::frame::{FileReaderFactory, FramesReader};
use libsignal_message_backup::key::MessageBackupKey;
use libsignal_message_backup::parse::VarintDelimitedReader;
use libsignal_message_backup::proto::backup as pb;
use presage::libsignal_service::content::{Content, ContentBody, DataMessage, Metadata, ReceiptMessage, SyncMessage};
use presage::libsignal_service::libsignal_account_keys::BackupKey;
use presage::libsignal_service::prelude::{AttachmentIdentifier, Uuid};
use presage::libsignal_service::protocol::{Aci, DeviceId, ServiceId};
use presage::libsignal_service::push_service::PushService;
use presage::libsignal_service::zkgroup::GroupMasterKeyBytes;
use presage::manager::TransferArchive;
use presage::proto::{
    AttachmentPointer, BodyRange, EditMessage, GroupContextV2, Preview, attachment_pointer, body_range, data_message,
    receipt_message, sync_message,
};
use presage::store::Thread;
use protobuf::Message as _;
use tokio::io::AsyncWriteExt;
use zumby_protocol::HistorySyncEvent;

use super::Cuenta;
use super::estado::Encuesta;

/// Lo que se espera a que el móvil prepare y suba la copia.
const ESPERA: Duration = Duration::from_secs(3600);
const MAX_COPIA: u64 = 2 * 1024 * 1024 * 1024;
const MAX_REGISTRO: usize = 16 * 1024 * 1024;
const REINTENTOS: u32 = 5;

/// Lo que sale de un registro de la copia.
pub struct Importado {
    pub hilo: Thread,
    /// La marca de tiempo del mensaje.
    pub ts: u64,
    /// El mensaje y, si está editado, su edición.
    pub contenidos: Vec<Content>,
    /// Lo que han confirmado de un mensaje propio (de un chat individual).
    pub confirmado: Option<Content>,
    /// Recibido y ya leído.
    pub leido: bool,
    /// Temporal que ya está contando: cuándo desaparece.
    pub caduca: Option<u64>,
    /// Los votos, si es una encuesta.
    pub encuesta: Option<Encuesta>,
    /// Las reacciones, como si acabaran de llegar.
    pub reacciones: Vec<Content>,
}

/// Espera la copia y la baja a `destino`. `false`: el móvil sigue sin mandarla.
pub async fn bajar(cuenta: &Cuenta, destino: &Path, avisar: &dyn Fn(HistorySyncEvent)) -> Result<bool, String> {
    avisar(HistorySyncEvent::Waiting);
    let inicio = std::time::Instant::now();
    let mut fallos = 0;
    let puntero = loop {
        if inicio.elapsed() > ESPERA {
            return Err("el móvil no la ha subido a tiempo".into());
        }
        match cuenta.transfer_archive(Duration::from_secs(30)).await {
            Ok(None) => tokio::time::sleep(Duration::from_secs(1)).await,
            Ok(Some(TransferArchive::ContinueWithoutUpload)) => return Ok(false),
            Ok(Some(TransferArchive::RelinkRequested)) => return Err("el móvil pide vincular otra vez".into()),
            Ok(Some(TransferArchive::Uploaded { cdn, key })) => {
                if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)) {
                    return Err("dirección no válida".into());
                }
                break AttachmentPointer {
                    cdn_number: Some(cdn),
                    attachment_identifier: Some(AttachmentIdentifier::CdnKey(key)),
                    ..Default::default()
                };
            }
            Err(e) => esperar(&mut fallos, &e.to_string()).await?,
        }
    };
    // Sin las credenciales de la cuenta: no hacen falta para bajar un fichero.
    let mut servidor = PushService::new(cuenta.registration_data().signal_servers, None, "presage");
    loop {
        match guardar(&mut servidor, &puntero, destino, avisar).await {
            Ok(()) => return Ok(true),
            Err(e) => esperar(&mut fallos, &e).await?,
        }
    }
}

async fn guardar(
    servidor: &mut PushService,
    puntero: &AttachmentPointer,
    destino: &Path,
    avisar: &dyn Fn(HistorySyncEvent),
) -> Result<(), String> {
    let texto = |e: &dyn std::fmt::Display| e.to_string();
    let mut bajada = servidor.get_attachment(puntero).await.map_err(|e| texto(&e))?;
    let mut fichero = tokio::fs::File::create(destino).await.map_err(|e| texto(&e))?;
    let mut trozo = vec![0; 64 * 1024];
    let mut total = 0;
    let por_ciento = |n: u64| bajada.content_length.filter(|l| *l > 0).map(|l| (n * 100 / l).min(100) as u8);
    let mut dicho = por_ciento(0);
    avisar(HistorySyncEvent::Downloading { percent: dicho });
    loop {
        let n = bajada.stream.read(&mut trozo).await.map_err(|e| texto(&e))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_COPIA {
            return Err("la copia es demasiado grande".into());
        }
        fichero.write_all(&trozo[..n]).await.map_err(|e| texto(&e))?;
        if por_ciento(total) != dicho {
            dicho = por_ciento(total);
            avisar(HistorySyncEvent::Downloading { percent: dicho });
        }
    }
    if bajada.content_length.is_some_and(|l| l != total) {
        return Err("la descarga se ha cortado".into());
    }
    fichero.flush().await.map_err(|e| texto(&e))
}

async fn esperar(fallos: &mut u32, error: &str) -> Result<(), String> {
    *fallos += 1;
    if *fallos > REINTENTOS {
        return Err(error.into());
    }
    tokio::time::sleep(Duration::from_secs(1 << *fallos)).await;
    Ok(())
}

/// Abre la copia ya bajada: comprueba que es auténtica, la descifra y la descomprime al leerla.
pub async fn abrir(copia: &Path, clave: [u8; 32], yo: &Aci) -> Result<impl AsyncRead + Unpin + use<>, String> {
    let clave: BackupKey = BackupKey(clave);
    let clave = MessageBackupKey::derive(&clave, &clave.derive_backup_id(yo), None);
    FramesReader::new(&clave, FileReaderFactory { path: copia.to_owned() }).await.map_err(|e| e.to_string())
}

pub struct Lector<R> {
    registros: VarintDelimitedReader<R>,
    indice: Indice,
}

impl<R: AsyncRead + Unpin> Lector<R> {
    pub async fn nuevo(copia: R, yo: Aci) -> Result<Self, String> {
        let mut registros = VarintDelimitedReader::new(copia);
        let cabecera = registros.read_next_with_max_len(MAX_REGISTRO).await.map_err(|e| e.to_string())?;
        let info = pb::BackupInfo::parse_from_bytes(&cabecera.ok_or("está vacía")?).map_err(|e| e.to_string())?;
        if info.version != 1 {
            return Err(format!("versión {} desconocida", info.version));
        }
        Ok(Self { registros, indice: Indice { yo, quienes: HashMap::new(), chats: HashMap::new() } })
    }

    /// El siguiente mensaje. `None`: se acabó.
    pub async fn siguiente(&mut self) -> Result<Option<Importado>, String> {
        while let Some(r) = self.registros.read_next_with_max_len(MAX_REGISTRO).await.map_err(|e| e.to_string())? {
            let marco = pb::Frame::parse_from_bytes(&r).map_err(|e| e.to_string())?;
            if let Some(i) = self.indice.registro(marco) {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }
}

/// En la copia, cada mensaje apunta a su chat y a su autor por un número.
struct Indice {
    yo: Aci,
    quienes: HashMap<u64, Thread>,
    chats: HashMap<u64, Thread>,
}

impl Indice {
    fn registro(&mut self, marco: pb::Frame) -> Option<Importado> {
        use pb::frame::Item;
        use pb::recipient::Destination;
        match marco.item? {
            Item::Recipient(r) => {
                let hilo = match r.destination? {
                    Destination::Self_(_) => Thread::Contact(self.yo.into()),
                    Destination::Contact(c) => {
                        Thread::Contact(Aci::from(Uuid::from_slice(c.aci.as_deref()?).ok()?).into())
                    }
                    Destination::Group(g) => Thread::Group(GroupMasterKeyBytes::try_from(g.masterKey).ok()?),
                    _ => return None,
                };
                self.quienes.insert(r.id, hilo);
                None
            }
            Item::Chat(c) => {
                self.chats.insert(c.id, self.quienes.get(&c.recipientId)?.clone());
                None
            }
            Item::ChatItem(m) => self.mensaje(m),
            _ => None,
        }
    }

    fn quien(&self, id: u64) -> Option<ServiceId> {
        match self.quienes.get(&id)? {
            Thread::Contact(q) => Some(*q),
            Thread::Group(_) => None,
        }
    }

    fn mensaje(&self, mut m: pb::ChatItem) -> Option<Importado> {
        use pb::chat_item::DirectionalDetails;
        let hilo = self.chats.get(&m.chatId)?.clone();
        let autor = self.quien(m.authorId)?;
        let propio = autor == self.yo;
        // En un chat individual solo escribís los dos.
        if matches!(&hilo, Thread::Contact(otro) if !propio && autor != *otro) {
            return None;
        }
        let (leido, estados) = match m.directionalDetails.take()? {
            DirectionalDetails::Incoming(i) if !propio => (i.read, Vec::new()),
            DirectionalDetails::Outgoing(o) if propio => (false, o.sendStatus),
            _ => return None,
        };
        let segundos = m.expiresInMs.filter(|ms| *ms > 0).map(|ms| ms.div_ceil(1000) as u32);
        let empieza = m.expireStartDate.or(propio.then_some(m.dateSent));
        let caduca = m.expiresInMs.filter(|ms| *ms > 0).zip(empieza).map(|(dura, desde)| desde.saturating_add(dura));

        let encuesta = match &m.item {
            Some(pb::chat_item::Item::Poll(p)) => Some(self.votos(p)),
            _ => None,
        };
        let puestas = m.item.as_mut().map(reacciones_de).unwrap_or_default();
        let fecha = m.dateSent;
        let primera = std::mem::take(&mut m.revisions).into_iter().next();
        let con_todo = |d: DataMessage, ts| DataMessage {
            timestamp: Some(ts),
            expire_timer: segundos,
            group_v2: match &hilo {
                Thread::Group(clave) => Some(GroupContextV2 { master_key: Some(clave.to_vec()), ..Default::default() }),
                Thread::Contact(_) => None,
            },
            ..d
        };
        let ultima = con_todo(self.datos(m.item?)?, fecha);
        let (ts, contenidos) = match primera.and_then(|p| Some((p.dateSent, self.datos(p.item?)?))) {
            Some((ts, d)) if ts < fecha => {
                let edicion = EditMessage { target_sent_timestamp: Some(ts), data_message: Some(ultima) };
                (
                    ts,
                    vec![self.contenido(&hilo, autor, ts, con_todo(d, ts).into(), None), {
                        self.contenido(&hilo, autor, fecha, edicion.clone().into(), Some(edicion))
                    }],
                )
            }
            _ => (fecha, vec![self.contenido(&hilo, autor, fecha, ultima.into(), None)]),
        };
        let confirmado = match &hilo {
            Thread::Contact(otro) if propio && *otro != self.yo => self.confirmado(*otro, ts, &estados),
            _ => None,
        };
        let reacciones = puestas
            .into_iter()
            .filter_map(|r| {
                let reaccion = data_message::Reaction {
                    emoji: Some(r.emoji),
                    remove: Some(false),
                    target_author_aci_binary: Some(autor.raw_uuid().as_bytes().to_vec()),
                    target_sent_timestamp: Some(ts),
                    ..Default::default()
                };
                let d = DataMessage {
                    expire_timer: None,
                    ..con_todo(DataMessage { reaction: Some(reaccion), ..Default::default() }, r.sentTimestamp)
                };
                Some(self.contenido(&hilo, self.quien(r.authorId)?, r.sentTimestamp, d.into(), None))
            })
            .collect();
        Some(Importado { hilo, ts, contenidos, confirmado, leido, caduca, encuesta, reacciones })
    }

    /// Como lo habría guardado presage: lo propio, como lo manda el móvil.
    fn contenido(
        &self,
        hilo: &Thread,
        autor: ServiceId,
        ts: u64,
        cuerpo: ContentBody,
        edicion: Option<EditMessage>,
    ) -> Content {
        if autor != self.yo {
            return Content { metadata: sobre(autor, self.yo.into(), ts), body: cuerpo };
        }
        let message = match cuerpo {
            ContentBody::DataMessage(d) => Some(d),
            _ => None,
        };
        let destination_service_id = match hilo {
            Thread::Contact(q) => Some(q.service_id_string()),
            Thread::Group(_) => None,
        };
        let enviado = sync_message::Sent {
            destination_service_id,
            timestamp: Some(ts),
            message,
            edit_message: edicion,
            ..Default::default()
        };
        let s = SyncMessage { content: Some(sync_message::Content::Sent(enviado)), ..Default::default() };
        Content { metadata: sobre(autor, self.yo.into(), ts), body: s.into() }
    }

    fn confirmado(&self, otro: ServiceId, ts: u64, estados: &[pb::SendStatus]) -> Option<Content> {
        use pb::send_status::DeliveryStatus;
        let tipo = estados.iter().find_map(|e| match e.deliveryStatus.as_ref()? {
            DeliveryStatus::Read(_) | DeliveryStatus::Viewed(_) => Some(receipt_message::Type::Read),
            DeliveryStatus::Delivered(_) => Some(receipt_message::Type::Delivery),
            _ => None,
        })?;
        let r = ReceiptMessage { r#type: Some(tipo as i32), timestamp: vec![ts] };
        // Un milisegundo después, para no caer en el sitio del mensaje.
        Some(Content { metadata: sobre(otro, self.yo.into(), ts + 1), body: r.into() })
    }

    fn votos(&self, p: &pb::Poll) -> Encuesta {
        let mut votos: HashMap<Uuid, (u32, Vec<u32>)> = HashMap::new();
        for (i, o) in (0..).zip(&p.options) {
            for v in &o.votes {
                let Some(quien) = self.quien(v.voterId) else { continue };
                let (veces, opciones) = votos.entry(quien.raw_uuid()).or_default();
                *veces = (*veces).max(v.voteCount);
                opciones.push(i);
            }
        }
        Encuesta { cerrada: p.hasEnded, votos: votos.into_iter().map(|(q, (n, o))| (q, n, o)).collect() }
    }

    /// Lo que decía el mensaje. `None`: nada que enseñar (borrado, un aviso del grupo…).
    fn datos(&self, item: pb::chat_item::Item) -> Option<DataMessage> {
        use pb::chat_item::Item;
        let mut d = DataMessage::default();
        match item {
            Item::StandardMessage(s) => {
                (d.body, d.body_ranges) = texto(s.text.into_option());
                d.attachments = s.attachments.into_iter().filter_map(adjunto).collect();
                d.preview = s
                    .linkPreview
                    .into_iter()
                    .map(|p| Preview {
                        url: Some(p.url),
                        title: p.title,
                        description: p.description,
                        date: p.date,
                        image: p.image.into_option().map(fichero),
                    })
                    .collect();
                d.quote = s.quote.into_option().and_then(|q| self.cita(q));
            }
            Item::DirectStoryReplyMessage(r) => match r.reply? {
                pb::direct_story_reply_message::Reply::TextReply(t) => {
                    (d.body, d.body_ranges) = texto(t.text.into_option());
                }
                pb::direct_story_reply_message::Reply::Emoji(e) => d.body = Some(e),
                _ => return None,
            },
            Item::StickerMessage(s) => {
                let s = s.sticker.into_option().unwrap_or_default();
                d.sticker = Some(data_message::Sticker {
                    pack_id: Some(s.packId).filter(|p| !p.is_empty()),
                    pack_key: Some(s.packKey),
                    sticker_id: Some(s.stickerId),
                    emoji: s.emoji,
                    data: Some(s.data.into_option().map(fichero).unwrap_or_default()),
                });
            }
            Item::ViewOnceMessage(_) => d.is_view_once = Some(true),
            Item::ContactMessage(c) => d.contact = vec![contacto(c.contact.into_option().unwrap_or_default())],
            Item::Poll(p) => {
                d.poll_create = Some(data_message::PollCreate {
                    question: Some(p.question),
                    allow_multiple: Some(p.allowMultiple),
                    options: p.options.into_iter().map(|o| o.option).collect(),
                });
            }
            Item::PaymentNotification(_) => d.payment = Some(data_message::Payment::default()),
            Item::GiftBadge(_) => d.gift_badge = Some(data_message::GiftBadge::default()),
            _ => return None,
        }
        Some(d)
    }

    fn cita(&self, q: pb::Quote) -> Option<data_message::Quote> {
        let autor = self.quien(q.authorId)?.raw_uuid();
        let (text, body_ranges) = texto(q.text.into_option());
        Some(data_message::Quote {
            id: Some(q.targetSentTimestamp?),
            author_aci: Some(autor.to_string()),
            author_aci_binary: Some(autor.as_bytes().to_vec()),
            text,
            body_ranges,
            ..Default::default()
        })
    }
}

fn reacciones_de(item: &mut pb::chat_item::Item) -> Vec<pb::Reaction> {
    use pb::chat_item::Item;
    std::mem::take(match item {
        Item::StandardMessage(m) => &mut m.reactions,
        Item::ContactMessage(m) => &mut m.reactions,
        Item::StickerMessage(m) => &mut m.reactions,
        Item::ViewOnceMessage(m) => &mut m.reactions,
        Item::DirectStoryReplyMessage(m) => &mut m.reactions,
        Item::Poll(m) => &mut m.reactions,
        _ => return Vec::new(),
    })
}

fn sobre(sender: ServiceId, destination: ServiceId, ts: u64) -> Metadata {
    let fecha = chrono::DateTime::from_timestamp_millis(ts as i64).unwrap_or_default();
    Metadata {
        sender,
        destination,
        sender_device: DeviceId::new(1).expect("1 es un dispositivo válido"),
        pni_verified: None,
        client_timestamp: fecha,
        server_timestamp: fecha,
        needs_receipt: false,
        unidentified_sender: false,
        was_plaintext: false,
        server_guid: None,
    }
}

fn texto(t: Option<pb::Text>) -> (Option<String>, Vec<BodyRange>) {
    let Some(t) = t else { return (None, Vec::new()) };
    let rangos = t.bodyRanges.into_iter().filter_map(|r| {
        let valor = match r.associatedValue? {
            pb::body_range::AssociatedValue::MentionAci(a) => body_range::AssociatedValue::MentionAciBinary(a),
            // Los mismos números en los dos formatos.
            pb::body_range::AssociatedValue::Style(s) => body_range::AssociatedValue::Style(s.value()),
            _ => return None,
        };
        Some(BodyRange { start: Some(r.start), length: Some(r.length), associated_value: Some(valor) })
    });
    (Some(t.body), rangos.collect())
}

fn adjunto(a: pb::MessageAttachment) -> Option<AttachmentPointer> {
    use attachment_pointer::Flags;
    use pb::message_attachment::Flag;
    let flags = match a.flag.enum_value() {
        Ok(Flag::VOICE_MESSAGE) => Some(Flags::VoiceMessage as u32),
        Ok(Flag::BORDERLESS) => Some(Flags::Borderless as u32),
        Ok(Flag::GIF) => Some(Flags::Gif as u32),
        _ => None,
    };
    Some(AttachmentPointer { flags, ..fichero(a.pointer.into_option()?) })
}

fn contacto(c: pb::ContactAttachment) -> data_message::Contact {
    use data_message::contact::{Email, Name, Phone};
    let n = c.name.into_option().unwrap_or_default();
    data_message::Contact {
        name: Some(Name {
            given_name: Some(n.givenName),
            family_name: Some(n.familyName),
            prefix: Some(n.prefix),
            suffix: Some(n.suffix),
            middle_name: Some(n.middleName),
            nickname: Some(n.nickname),
        }),
        number: c.number.into_iter().map(|p| Phone { value: Some(p.value), ..Default::default() }).collect(),
        email: c.email.into_iter().map(|e| Email { value: Some(e.value), ..Default::default() }).collect(),
        organization: Some(c.organization),
        ..Default::default()
    }
}

fn fichero(p: pb::FilePointer) -> AttachmentPointer {
    let mut v = AttachmentPointer {
        content_type: p.contentType,
        file_name: p.fileName,
        width: p.width,
        height: p.height,
        caption: p.caption,
        blur_hash: p.blurHash,
        ..Default::default()
    };
    // Dónde está, por si todavía se puede bajar.
    if let Some(l) = p.locatorInfo.into_option() {
        v.cdn_number = l.transitCdnNumber;
        v.attachment_identifier = l.transitCdnKey.map(AttachmentIdentifier::CdnKey);
        v.size = Some(l.size);
        v.key = Some(l.key);
        if let Some(pb::file_pointer::locator_info::IntegrityCheck::EncryptedDigest(d)) = l.integrityCheck {
            v.digest = Some(d);
        }
    }
    v
}
