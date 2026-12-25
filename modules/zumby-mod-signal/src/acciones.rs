//! Reaccionar, editar, borrar, reenviar y avisar de que escribes.
//!
//! En Signal todo esto son mensajes que apuntan a otro por su autor y su marca de tiempo; si está
//! editado, a la de su última versión. Al recibirlos pueden apuntar a cualquiera de ellas.

use presage::libsignal_service::groups_v2::Role;
use presage::proto::{EditMessage, TypingMessage, typing_message};
use zumby_protocol::{
    DeleteParams, EditParams, ForwardParams, MessageReactionsEvent, ReactParams, Reaction, SetTypingParams,
};

use super::*;

/// Signal deja editar y borrar para todos durante un día.
const PLAZO: u64 = 24 * 3600 * 1000;
const MAX_EDICIONES: usize = 10;
/// Con más participantes no se avisa de que escribes: va a cada uno por separado.
const MAX_AVISO: usize = 30;
/// Las seis de las apps de Signal y algunas más: se puede reaccionar con cualquier emoji.
pub(super) const REACCIONES: [&str; 12] = ["❤️", "👍", "👎", "😂", "😮", "😢", "🙏", "🔥", "🎉", "👏", "😍", "🤔"];

/// Un mensaje guardado y sus ediciones.
struct Versiones {
    autor: ServiceId,
    ts: u64,
    original: DataMessage,
    /// Las marcas de sus ediciones.
    ediciones: Vec<u64>,
    /// La marca de la última versión y lo que dice.
    ultima: (u64, DataMessage),
}

impl Modulo {
    /// El mensaje del que `ts` es una versión (él mismo o una edición), si lo escribió `autor`.
    pub(super) async fn original(
        &self,
        hilo: &Thread,
        ts: u64,
        autor: ServiceId,
    ) -> Result<Option<(u64, DataMessage)>, RpcError> {
        let (almacen, yo) = (self.almacen()?, self.yo()?);
        let mut ts = ts;
        for _ in 0..100 {
            let Some(c) = almacen.message(hilo, ts).await.map_err(error)? else { return Ok(None) };
            let Some(e) = convertir::escrito(&c, &yo).filter(|e| e.autor == autor) else { return Ok(None) };
            match e.edita {
                Some(anterior) => ts = anterior,
                None => return Ok(Some((ts, e.datos.clone()))),
            }
        }
        Ok(None)
    }

    /// Un mensaje de los que se ven, con sus ediciones.
    async fn versiones(&self, hilo: &Thread, ts: u64) -> Result<Versiones, RpcError> {
        // TODO(i18n): con Fluent (§9).
        let ya_no = || error("el mensaje ya no está");
        let yo = self.yo()?;
        let guardados: Vec<Content> = self.almacen()?.messages(hilo, ts..).await.map_err(error)?.flatten().collect();
        let e = guardados.iter().filter_map(|c| convertir::escrito(c, &yo)).find(|e| e.ts == ts).ok_or_else(ya_no)?;
        if e.edita.is_some() {
            return Err(ya_no());
        }
        let mut v = ediciones(&guardados, &yo);
        Ok(Versiones {
            autor: e.autor,
            ts,
            original: e.datos.clone(),
            ediciones: v.originales.iter().filter(|(_, de)| **de == ts).map(|(ts, _)| *ts).collect(),
            ultima: v.ultimas.remove(&ts).unwrap_or_else(|| (ts, e.datos.clone())),
        })
    }

    /// Un mensaje como está ahora (con varias fotos, el primero).
    async fn uno(&self, hilo: &Thread, ts: u64) -> Result<ChatMessage, RpcError> {
        let v = self.mensajes(hilo, Some(ts + 1), 1, None).await?;
        let id = convertir::id_mensaje(ts, 0);
        v.into_iter().find(|m| m.id == id).ok_or_else(|| error("el mensaje ya no está"))
    }

    pub(super) async fn acciones(&self, chat: &str, id: &str) -> Result<MessageActions, RpcError> {
        let hilo = self.hilo(chat).await?;
        let (ts, parte) =
            convertir::marca_y_parte(id).ok_or_else(|| RpcError::new(RpcError::INVALID_PARAMS, "id no válido"))?;
        // Lo que no es un mensaje (una llamada) no se puede tocar.
        let Ok(v) = self.versiones(&hilo, ts).await else { return Ok(MessageActions::default()) };
        let contenidos = convertir::contenidos(&v.original, &Nombres::new(), "");
        let Some(contenido) = contenidos.get(parte) else { return Ok(MessageActions::default()) };
        use MessageContent as C;
        let propio = v.autor == self.yo()?;
        let notas = chat == self.yo()?.service_id_string();
        let reciente = ahora_ms().saturating_sub(ts) < PLAZO;
        // Un emoji que contesta a un estado no es un texto.
        let con_texto = v.original.reaction.is_none()
            && matches!(
                contenido,
                C::Text { .. } | C::Photo { .. } | C::Video { .. } | C::Audio { .. } | C::Document { .. }
            );
        Ok(MessageActions {
            // El texto de un álbum va en el primero.
            can_edit: propio && parte == 0 && con_texto && (notas || (reciente && v.ediciones.len() < MAX_EDICIONES)),
            can_delete_for_me: true,
            can_delete_for_all: propio && reciente && !notas,
            can_forward: con_texto || matches!(contenido, C::Voice { .. } | C::Sticker { .. } | C::Contact { .. }),
            reactions: REACCIONES.map(String::from).to_vec(),
        })
    }

    // ───────────────────────────── Reacciones ─────────────────────────────

    pub(super) async fn reaccionar(&self, p: ReactParams) -> Result<(), RpcError> {
        let hilo = self.hilo(&p.chat_id).await?;
        let v = self.versiones(&hilo, marca_de(&p.message_id)?).await?;
        let autor = v.autor.raw_uuid();
        let reaction = data_message::Reaction {
            emoji: Some(p.emoji),
            remove: Some(!p.add),
            target_author_aci: Some(autor.to_string()),
            target_author_aci_binary: Some(autor.as_bytes().to_vec()),
            target_sent_timestamp: Some(v.ultima.0),
        };
        self.enviar(&hilo, |ts| DataMessage {
            reaction: Some(reaction),
            required_protocol_version: Some(data_message::ProtocolVersion::Reactions as u32),
            timestamp: Some(ts),
            ..Default::default()
        })
        .await?;
        self.avisar_reacciones(&hilo, v.ts, v.autor).await
    }

    /// Han cambiado las reacciones a una versión de un mensaje.
    pub(super) async fn avisar_reacciones(&self, hilo: &Thread, ts: u64, autor: ServiceId) -> Result<(), RpcError> {
        let Some((ts, _)) = self.original(hilo, ts, autor).await? else { return Ok(()) };
        let yo = self.yo()?;
        let guardados: Vec<Content> = self.almacen()?.messages(hilo, ts..).await.map_err(error)?.flatten().collect();
        let reactions = Reacciones::leer(&guardados, &ediciones(&guardados, &yo), &yo).de(ts, autor, &yo);
        let (chat_id, message_id) = (id_chat(hilo), convertir::id_mensaje(ts, 0));
        self.salida.evento(events::MESSAGE_REACTIONS, MessageReactionsEvent { chat_id, message_id, reactions });
        Ok(())
    }

    // ───────────────────────────── Editar y borrar ─────────────────────────────

    pub(super) async fn editar(&self, p: EditParams) -> Result<ChatMessage, RpcError> {
        // TODO(i18n): con Fluent (§9).
        if !self.acciones(&p.chat_id, &p.message_id).await?.can_edit {
            return Err(error("este mensaje ya no se puede editar"));
        }
        let hilo = self.hilo(&p.chat_id).await?;
        let v = self.versiones(&hilo, marca_de(&p.message_id)?).await?;
        let (body, body_ranges) = convertir::a_signal(&p.text);
        if body.trim().is_empty() && v.original.attachments.is_empty() {
            return Err(error("el mensaje no puede quedarse vacío"));
        }
        // Va el mensaje entero, no solo lo que cambia.
        let datos = DataMessage {
            preview: v.ultima.1.preview.into_iter().filter(|p| body.contains(p.url())).collect(),
            body: Some(body),
            body_ranges,
            attachments: v.original.attachments,
            quote: v.original.quote,
            story_context: v.original.story_context,
            expire_timer: v.original.expire_timer,
            expire_timer_version: v.original.expire_timer_version,
            ..Default::default()
        };
        let edicion = EditMessage { target_sent_timestamp: Some(v.ultima.0), data_message: Some(datos) };
        self.enviar(&hilo, |_| edicion).await?;
        self.uno(&hilo, v.ts).await
    }

    pub(super) async fn borrar(&self, p: DeleteParams) -> Result<(), RpcError> {
        let hilo = self.hilo(&p.chat_id).await?;
        let yo = self.yo()?;
        let mut marcas = p.message_ids.iter().map(|id| marca_de(id)).collect::<Result<Vec<_>, _>>()?;
        marcas.sort_unstable();
        marcas.dedup();
        if p.for_all {
            for ts in marcas {
                // TODO(i18n): con Fluent (§9).
                if !self.acciones(&p.chat_id, &convertir::id_mensaje(ts, 0)).await?.can_delete_for_all {
                    return Err(error("este mensaje ya no se puede borrar para todos"));
                }
                let v = self.versiones(&hilo, ts).await?;
                self.enviar(&hilo, |ahora| DataMessage {
                    delete: Some(data_message::Delete { target_sent_timestamp: Some(v.ultima.0) }),
                    timestamp: Some(ahora),
                    ..Default::default()
                })
                .await?;
                self.quitar(&p.chat_id, &[ts]).await?;
            }
            return Ok(());
        }
        // Solo para ti: también en tus otros dispositivos. Se nombran todas las versiones, porque
        // no se sabe con cuál se queda cada uno.
        let mut messages = Vec::new();
        for ts in &marcas {
            let Ok(v) = self.versiones(&hilo, *ts).await else { continue };
            let autor = addressable_message::Author::AuthorServiceIdBinary(v.autor.service_id_binary());
            messages.extend(
                [Some(v.ts), Some(v.ultima.0).filter(|u| *u != v.ts)]
                    .into_iter()
                    .flatten()
                    .map(|ts| AddressableMessage { author: Some(autor.clone()), sent_timestamp: Some(ts) }),
            );
        }
        if !messages.is_empty() {
            let grupo = sync_message::delete_for_me::MessageDeletes {
                conversation: Some(ConversationIdentifier { identifier: Some(conversacion(&hilo)) }),
                messages,
            };
            let borrado = sync_message::DeleteForMe { message_deletes: vec![grupo], ..Default::default() };
            let content = Some(sync_message::Content::DeleteForMe(borrado));
            let aviso = SyncMessage { content, ..SyncMessage::with_padding(&mut rand::rng()) };
            self.enviar(&Thread::Contact(yo.into()), |_| aviso).await?;
        }
        self.quitar(&p.chat_id, &marcas).await
    }

    /// Alguien ha borrado un mensaje suyo para todos o, si administra el grupo, el de otro.
    pub(super) async fn borrado(&self, hilo: &Thread, quien: ServiceId, d: &DataMessage) -> Result<(), RpcError> {
        let (ts, autor) = match (&d.delete, &d.admin_delete) {
            (Some(b), _) => (b.target_sent_timestamp, quien),
            (None, Some(b)) => {
                let autor = b.target_author_aci_binary.as_deref().and_then(|a| Uuid::from_slice(a).ok());
                let (Some(autor), Thread::Group(clave)) = (autor, hilo) else { return Ok(()) };
                let grupo = self.almacen()?.group(*clave).await.map_err(error)?;
                let administra = |g: presage::model::groups::Group| {
                    g.members.iter().any(|m| quien == m.aci && m.role == Role::Administrator)
                };
                if !grupo.is_some_and(administra) {
                    return Ok(());
                }
                (b.target_sent_timestamp, Aci::from(autor).into())
            }
            _ => return Ok(()),
        };
        let Some((ts, datos)) = self.original(hilo, ts.unwrap_or_default(), autor).await? else { return Ok(()) };
        let chat_id = id_chat(hilo);
        let cuantos = convertir::contenidos(&datos, &Nombres::new(), "").len();
        self.quitar(&chat_id, &[ts]).await?;
        let message_ids = (0..cuantos).map(|i| convertir::id_mensaje(ts, i)).collect();
        self.salida.evento(events::MESSAGE_DELETED, MessageDeletedEvent { chat_id, message_ids, gone: false });
        Ok(())
    }

    /// Quita unos mensajes de la base, con sus ediciones y sus ficheros.
    pub(super) async fn quitar(&self, chat: &str, marcas: &[u64]) -> Result<(), RpcError> {
        ficheros::borrar(&self.ficheros(), chat, marcas);
        self.cambiar(|d| {
            for ts in marcas {
                d.encuestas.remove(&convertir::origen(chat, *ts));
            }
            d.caducan.retain(|c| c.chat != chat || !marcas.contains(&c.mensaje));
        });
        let Some(primera) = marcas.iter().min() else { return Ok(()) };
        let hilo = self.hilo(chat).await?;
        let (mut almacen, yo) = (self.almacen()?, self.yo()?);
        let guardados: Vec<Content> = almacen.messages(&hilo, *primera..).await.map_err(error)?.flatten().collect();
        let de_edicion = ediciones(&guardados, &yo).originales;
        let ediciones = de_edicion.iter().filter(|(_, de)| marcas.contains(de)).map(|(ts, _)| *ts);
        for ts in marcas.iter().copied().chain(ediciones) {
            almacen.delete_message(&hilo, ts).await.map_err(error)?;
        }
        Ok(())
    }

    // ───────────────────────────── Reenviar y escribir ─────────────────────────────

    /// Signal no dice de quién es lo reenviado: sale como un mensaje tuyo.
    pub(super) async fn reenviar(&self, p: ForwardParams) -> Result<Vec<ChatMessage>, RpcError> {
        // TODO(i18n): con Fluent (§9).
        let de = self.hilo(&p.chat_id).await?;
        let a = self.hilo(&p.to_chat_id).await?;
        let yo = self.yo()?;
        let mut pedidos: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
        for id in &p.message_ids {
            let (ts, parte) =
                convertir::marca_y_parte(id).ok_or_else(|| RpcError::new(RpcError::INVALID_PARAMS, "id no válido"))?;
            pedidos.entry(ts).or_default().push(parte);
        }
        let mut enviados = Vec::new();
        for (ts, partes) in pedidos {
            if !self.acciones(&p.chat_id, &convertir::id_mensaje(ts, partes[0])).await?.can_forward {
                return Err(error("este mensaje no se puede reenviar"));
            }
            let v = self.versiones(&de, ts).await?;
            self.aprender(v.autor, &v.ultima.1).await;
            // Las menciones pasan a ser texto: en el otro chat puede no estar esa persona.
            let (body, body_ranges) = convertir::a_signal(&convertir::texto_de(&v.ultima.1, &self.nombres.borrow()));
            let mut datos = DataMessage {
                body: Some(body).filter(|b| !b.is_empty()),
                body_ranges,
                contact: v.original.contact.clone(),
                ..Default::default()
            };
            let mut bytes = Vec::new();
            for sitio in partes {
                let Some(i) = convertir::adjunto_en(&v.original, sitio) else { continue };
                let (puntero, contenido) = self.resubir(&p.chat_id, ts, &format!("a{i}"), &v.original).await?;
                datos.attachments.push(puntero);
                bytes.push(contenido);
            }
            if let Some(s) = &v.original.sticker {
                let (puntero, contenido) = self.resubir(&p.chat_id, ts, "s", &v.original).await?;
                datos.sticker = Some(data_message::Sticker { data: Some(puntero), ..s.clone() });
                bytes.push(contenido);
            }
            let enviado = self.enviar(&a, |ts| DataMessage { timestamp: Some(ts), ..datos }).await?;
            if let Some(e) = convertir::escrito(&enviado, &yo) {
                self.contar(&p.to_chat_id, [(e.ts, e.datos.expire_timer())], e.ts);
                // Ya están aquí: que no se bajen.
                for (i, b) in bytes.iter().enumerate() {
                    let parte = if e.datos.sticker.is_some() { "s".into() } else { format!("a{i}") };
                    let Some(puntero) = convertir::puntero(e.datos, &parte) else { continue };
                    let ruta = ficheros::ruta(&self.ficheros(), &p.to_chat_id, e.ts, &parte, puntero);
                    if let Err(e) = ficheros::guardar(&ruta, b) {
                        eprintln!("[mod-signal] no se pudo guardar lo reenviado: {e}");
                    }
                }
            }
            enviados.extend(self.convertir(&p.to_chat_id, &enviado, &yo).await);
        }
        Ok(enviados)
    }

    /// Baja un fichero de un mensaje y lo vuelve a subir: el servidor los borra a las semanas.
    async fn resubir(
        &self,
        chat: &str,
        ts: u64,
        parte: &str,
        d: &DataMessage,
    ) -> Result<(AttachmentPointer, Vec<u8>), RpcError> {
        let p = convertir::puntero(d, parte).ok_or_else(|| error("el mensaje ya no está"))?;
        let ruta = self.descargar(&format!("{}/{parte}", convertir::origen(chat, ts))).await?;
        let bytes = tokio::fs::read(ruta).await.map_err(error)?;
        let spec = AttachmentSpec {
            content_type: p.content_type().into(),
            length: bytes.len(),
            file_name: p.file_name.clone(),
            width: p.width,
            height: p.height,
            blur_hash: p.blur_hash.clone(),
            ..Default::default()
        };
        let cuenta = self.cuenta()?;
        let subido = Box::pin(cuenta.upload_attachment(spec, bytes.clone())).await.map_err(error_signal)?;
        let mut subido = subido.map_err(|e| {
            eprintln!("[mod-signal] no se pudo subir un fichero: {e}");
            // TODO(i18n): con Fluent (§9).
            error("no se pudo subir el fichero")
        })?;
        // Si es una nota de voz, un GIF…
        subido.flags = p.flags;
        Ok((subido, bytes))
    }

    pub(super) async fn escribiendo(&self, p: SetTypingParams) -> Result<(), RpcError> {
        let hilo = self.hilo(&p.chat_id).await?;
        let mut cuenta = self.cuenta()?;
        // Manda el ajuste del móvil. En «Notas personales» no hay nadie.
        if !cuenta.settings().typing_indicators || p.chat_id == self.yo()?.service_id_string() {
            return Ok(());
        }
        let accion = if p.typing { typing_message::Action::Started } else { typing_message::Action::Stopped };
        let ts = ahora_ms();
        let aviso = |group_id| TypingMessage { timestamp: Some(ts), action: Some(accion as i32), group_id };
        // Sin esperar turno con los mensajes: no los retrasa.
        match hilo {
            Thread::Contact(quien) => Box::pin(cuenta.send_message(quien, aviso(None), ts)).await,
            Thread::Group(clave) => {
                let grupo = self.almacen()?.group(clave).await.map_err(error)?;
                if grupo.is_none_or(|g| g.members.len() > MAX_AVISO) {
                    return Ok(());
                }
                let id = hex::decode(&p.chat_id).map_err(error)?;
                Box::pin(cuenta.send_message_to_group(&clave, aviso(Some(id)), ts)).await
            }
        }
        .map(|_| ())
        .map_err(error_signal)
    }
}

/// Las reacciones de unos mensajes: de cada persona vale la última, también si la quita.
#[derive(Default)]
pub(super) struct Reacciones(HashMap<(u64, Uuid), HashMap<Uuid, Puesta>>);

/// Cuándo se puso y cuál (`None`, quitada).
type Puesta = (u64, Option<String>);

impl Reacciones {
    pub(super) fn leer(guardados: &[Content], ediciones: &Ediciones, yo: &Aci) -> Self {
        let mut v = Self::default();
        for e in guardados.iter().filter_map(|c| convertir::escrito(c, yo)) {
            let Some((ts, autor)) = e.datos.reaction.as_ref().and_then(convertir::reaccionado) else { continue };
            let ts = ediciones.originales.get(&ts).copied().unwrap_or(ts);
            let emoji = e.datos.reaction.as_ref().filter(|r| !r.remove()).and_then(|r| r.emoji.clone());
            let de = v.0.entry((ts, autor)).or_default().entry(e.autor.raw_uuid()).or_default();
            if e.ts >= de.0 {
                *de = (e.ts, emoji.filter(|e| !e.is_empty()));
            }
        }
        v
    }

    /// Las de un mensaje: primero las que más se repiten y, a igual número, la más antigua.
    pub(super) fn de(&self, ts: u64, autor: ServiceId, yo: &Aci) -> Vec<Reaction> {
        let mut v: Vec<(u64, Reaction)> = Vec::new();
        for (quien, (cuando, emoji)) in self.0.get(&(ts, autor.raw_uuid())).into_iter().flatten() {
            let Some(emoji) = emoji else { continue };
            let chosen = Aci::from(*quien) == *yo;
            match v.iter_mut().find(|(_, r)| r.emoji == *emoji) {
                Some((primera, r)) => {
                    *primera = (*primera).min(*cuando);
                    r.count += 1;
                    r.chosen |= chosen;
                }
                None => v.push((*cuando, Reaction { emoji: emoji.clone(), count: 1, chosen })),
            }
        }
        v.sort_by_key(|(primera, r)| (std::cmp::Reverse(r.count), *primera));
        v.into_iter().map(|(_, r)| r).collect()
    }
}
