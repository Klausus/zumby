//! Los estados («historias»): verlos, reaccionar, contestar y publicar los tuyos. Ocultar los de
//! alguien, de momento, desde el móvil.
//!
//! presage los guarda aparte y los borra a las 24 horas. Los de un grupo salen juntos, como los
//! enseña Signal, así que el id de uno lleva quién lo publicó.
//!
//! Los tuyos van a «Mi historia», con la privacidad que tiene en el móvil: se lee de la cuenta cada
//! vez, y sin poder leerla no se publica.

use presage::manager::{StoryRecords, StorySent};
use presage::model::stories::Story as Guardada;
use presage::proto::{ContactRecord, StoryMessage, TextAttachment, story_message, text_attachment};
use presage::store::StoriesStore;
use zumby_protocol::{
    ChatStories, FormattedText, PostStoryParams, ReactStoryParams, ReplyStoryParams, SetStoryOpenParams, Story,
    StoryContent, StoryItem, StoryPermission, StoryRef, StoryText, StoryViewer, StoryViewers, StoryViewersParams,
};

use super::*;
use crate::estado::Publicado;

/// El principio de los ids de sus ficheros: `estado:quién/marca/f`.
pub(super) const ORIGEN: &str = "estado:";
const PARTE: &str = "f";
/// Cada cuánto se miran los que han caducado.
const REPASO: Duration = Duration::from_secs(300);
/// La lista «Mi historia», en todas las cuentas.
const MI_HISTORIA: Uuid = Uuid::nil();
const DURAN: u64 = 24 * 60 * 60 * 1000;
/// Lo que admiten las apps de Signal.
const VIDEO_MAXIMO: u32 = 30;
const PIE_MAXIMO: u32 = 1500;

fn id_de(s: &Guardada) -> String {
    format!("{}-{}", s.timestamp, Uuid::from(s.sender))
}

fn no_esta() -> RpcError {
    // TODO(i18n): con Fluent (§9).
    error("este estado ya no está")
}

fn puntero(m: &StoryMessage) -> Option<&AttachmentPointer> {
    match m.attachment.as_ref()? {
        story_message::Attachment::FileAttachment(a) => Some(a),
        story_message::Attachment::TextAttachment(_) => None,
    }
}

/// Quién verá lo que publiques.
#[derive(Debug, PartialEq)]
pub(super) struct Publico {
    pub(super) para: Vec<Aci>,
    pub(super) respuestas: bool,
    /// Para enseñarlo.
    pub(super) texto: String,
}

/// Con las reglas de Signal para Android: los contactos aceptados o guardados en la agenda, menos los
/// excluidos, o solo los elegidos. Nunca los bloqueados ni los ocultos. Si no se puede, por qué.
pub(super) fn publico(r: &StoryRecords, yo: &Aci) -> Result<Publico, &'static str> {
    // TODO(i18n): con Fluent (§9).
    const SIN_LEER: &str = "No se ha podido leer quién puede ver tus estados. Mira en el móvil si Signal funciona.";
    let cuenta = r.account.as_ref().ok_or(SIN_LEER)?;
    if cuenta.stories_disabled {
        return Err("Tienes las historias desactivadas en Signal. Se activan en el móvil: Ajustes › Historias.");
    }
    if !cuenta.has_set_my_stories_privacy {
        return Err("Elige antes en el móvil quién ve tus historias: Signal › Ajustes › Historias › Mi historia.");
    }
    let lista = r.lists.iter().find(|l| l.identifier == MI_HISTORIA.as_bytes()).ok_or(SIN_LEER)?;
    let en_binario = lista.recipient_service_ids_binary.iter().map(|b| ServiceId::parse_from_service_id_binary(b));
    let en_texto = lista.recipient_service_ids.iter().map(|t| ServiceId::parse_from_service_id_string(t));
    // Con uno que no se entienda, podría llegarle a quien no debe.
    let elegidos: HashSet<ServiceId> = en_binario.chain(en_texto).collect::<Option<_>>().ok_or(SIN_LEER)?;
    let esta_en_la_lista = |c: &ContactRecord, aci: Aci| {
        let pni = ServiceId::parse_from_service_id_binary(&[&[1], c.pni_binary.as_slice()].concat())
            .or_else(|| ServiceId::parse_from_service_id_string(&format!("PNI:{}", c.pni.trim_start_matches("PNI:"))));
        elegidos.contains(&aci.into()) || pni.is_some_and(|p| elegidos.contains(&p))
    };
    let mut para = Vec::new();
    for c in r.contacts.iter().filter(|c| !c.blocked && !c.hidden && c.unregistered_at_timestamp == 0) {
        let uuid = Uuid::from_slice(&c.aci_binary).ok().or_else(|| Uuid::parse_str(&c.aci).ok());
        let Some(aci) = uuid.map(Aci::from).filter(|a| a != yo && !para.contains(a)) else { continue };
        let conocido = c.whitelisted || !c.system_given_name.is_empty() || !c.system_family_name.is_empty();
        let elegido = esta_en_la_lista(c, aci);
        if if lista.is_block_list { conocido && !elegido } else { elegido } {
            para.push(aci);
        }
    }
    let n = para.len();
    if n == 0 {
        return Err("Con lo que tienes elegido en el móvil (Signal › Ajustes › Historias), no lo vería nadie.");
    }
    let texto = match (lista.is_block_list, elegidos.len(), n) {
        (true, 0, _) => format!("Todos tus contactos de Signal ({n})"),
        (true, fuera, _) => format!("Tus contactos de Signal, menos {fuera} ({n})"),
        (false, _, 1) => "Solo 1 persona".into(),
        (false, ..) => format!("Solo {n} personas"),
    };
    Ok(Publico { para, respuestas: lista.allows_replies, texto })
}

/// Con las letras en blanco y el mismo degradado que se dibuja en la app.
fn texto_de_estado(t: StoryText) -> TextAttachment {
    let opaco = |c: u32| 0xFF00_0000 | c;
    let (a, b) = t.colors;
    TextAttachment {
        text: Some(t.text),
        text_style: Some(text_attachment::Style::Default as i32),
        text_foreground_color: Some(0xFFFF_FFFF),
        background: Some(text_attachment::Background::Gradient(text_attachment::Gradient {
            // De arriba a la izquierda a abajo a la derecha.
            angle: Some(135),
            colors: vec![opaco(a), opaco(b)],
            positions: vec![0.0, 1.0],
            ..Default::default()
        })),
        ..Default::default()
    }
}

impl Modulo {
    fn carpeta_estados(&self) -> PathBuf {
        self.carpeta.borrow().join("estados")
    }

    async fn guardadas(&self) -> Result<Vec<Guardada>, RpcError> {
        self.cuenta()?.stories().await.map_err(error_signal)
    }

    async fn guardada(&self, id: &str) -> Result<Guardada, RpcError> {
        let (ts, quien) = id.split_once('-').ok_or_else(no_esta)?;
        let (Ok(ts), Ok(quien)) = (ts.parse(), Uuid::parse_str(quien)) else { return Err(no_esta()) };
        self.cuenta()?.story(&quien.into(), ts).await.map_err(error_signal)?.ok_or_else(no_esta)
    }

    /// Los de ahora, por el chat en el que salen: el de quien los publica o el del grupo.
    async fn estados(&self) -> Result<BTreeMap<String, ChatStories>, RpcError> {
        let yo = self.yo()?;
        let mut v: BTreeMap<String, ChatStories> = BTreeMap::new();
        for s in self.guardadas().await? {
            let is_self = s.sender == yo;
            let grupo = s.group_master_key().filter(|_| !is_self);
            let chat_id = grupo.map_or_else(|| s.sender.service_id_string(), id_grupo);
            if !v.contains_key(&chat_id) {
                // TODO(i18n): con Fluent (§9).
                let title = match grupo {
                    Some(clave) => match self.almacen()?.group(clave).await.map_err(error)? {
                        Some(g) => g.title,
                        None => continue,
                    },
                    None => self.nombre(s.sender.into(), None).await.unwrap_or_else(|| "Alguien".into()),
                };
                let de = ChatStories {
                    chat_id: chat_id.clone(),
                    title,
                    kind: if grupo.is_some() { ChatKind::Group } else { ChatKind::Direct },
                    is_self,
                    hidden: false,
                    unlisted: false,
                    stories: Vec::new(),
                };
                v.insert(chat_id.clone(), de);
            }
            if let Some(de) = v.get_mut(&chat_id) {
                let seen = s.viewed || is_self;
                de.stories.push(StoryItem { id: id_de(&s), date: (s.timestamp / 1000) as i64, seen });
            }
        }
        Ok(v)
    }

    pub(super) async fn lista_estados(&self) -> Result<Vec<ChatStories>, RpcError> {
        let ahora = self.estados().await?;
        self.estados_dichos.borrow_mut().clone_from(&ahora);
        self.limpiar_estados().await?;
        Ok(ahora.into_values().collect())
    }

    /// Dice al núcleo de quién han cambiado.
    pub(super) async fn repasar_estados(&self) -> Result<(), RpcError> {
        let ahora = self.estados().await?;
        let antes = self.estados_dichos.replace(ahora.clone());
        for de in ahora.values().filter(|de| antes.get(&de.chat_id) != Some(de)) {
            self.salida.evento(events::STORIES, de);
        }
        for (chat, de) in antes {
            if !ahora.contains_key(&chat) {
                self.salida.evento(events::STORIES, ChatStories { stories: Vec::new(), ..de });
            }
        }
        self.limpiar_estados().await
    }

    /// Borra los ficheros de los que ya no están y olvida a quién se enviaron los tuyos.
    async fn limpiar_estados(&self) -> Result<(), RpcError> {
        let desde = ahora_ms().saturating_sub(DURAN);
        if self.datos(|d| d.publicados.keys().next().is_some_and(|ts| *ts < desde)) {
            self.cambiar(|d| d.publicados.retain(|ts, _| *ts >= desde));
        }
        let Ok(ficheros) = std::fs::read_dir(self.carpeta_estados()) else { return Ok(()) };
        let siguen: HashSet<PathBuf> = self.guardadas().await?.iter().filter_map(|s| self.ruta_estado(s)).collect();
        for f in ficheros.flatten().map(|f| f.path()).filter(|f| !siguen.contains(f)) {
            let _ = std::fs::remove_file(f);
        }
        Ok(())
    }

    fn ruta_estado(&self, s: &Guardada) -> Option<PathBuf> {
        let chat = format!("{ORIGEN}{}", Uuid::from(s.sender));
        Some(ficheros::ruta(&self.carpeta_estados(), &chat, s.timestamp, PARTE, puntero(&s.message)?))
    }

    pub(super) async fn estado_entero(&self, p: StoryRef) -> Result<Story, RpcError> {
        let s = self.guardada(&p.story_id).await?;
        let suyo = s.sender != self.yo()? && s.group_master_key().is_none();
        let can_reply = suyo && s.message.allows_replies();
        let nombres = self.nombres.borrow().clone();
        let mut caption = FormattedText::default();
        let content = match &s.message.attachment {
            Some(story_message::Attachment::FileAttachment(a)) => {
                let file = convertir::fichero(&format!("{ORIGEN}{}/{}", Uuid::from(s.sender), s.timestamp), PARTE, a);
                caption = convertir::texto(a.caption(), &s.message.body_ranges, &nombres);
                match a.content_type().split('/').next() {
                    Some("image") => StoryContent::Photo { file },
                    Some("video") => StoryContent::Video { file, duration: 0 },
                    _ => StoryContent::Unsupported,
                }
            }
            Some(story_message::Attachment::TextAttachment(t)) => {
                let enlace = t.preview.as_ref().and_then(|p| p.url.clone()).filter(|u| !t.text().contains(u));
                let text = [t.text.clone(), enlace].into_iter().flatten().collect::<Vec<_>>().join("\n");
                let color = match &t.background {
                    Some(text_attachment::Background::Color(c)) => Some(*c),
                    // Un degradado se queda en su primer color.
                    Some(text_attachment::Background::Gradient(g)) => g.colors.first().copied(),
                    None => None,
                };
                // Llega con la transparencia delante.
                StoryContent::Text { text, background: color.map(|c| c & 0x00FF_FFFF) }
            }
            None => StoryContent::Unsupported,
        };
        let chosen_reaction = match can_reply {
            true => self.reaccion(&Thread::Contact(s.sender.into()), s.timestamp, true).await?,
            false => None,
        };
        // Quién lo ve solo se sabe si lo tienes activado en Signal.
        let se_sabe = s.sender == self.yo()? && self.cuenta()?.settings().story_view_receipts();
        let views = self.datos(|d| d.publicados.get(&s.timestamp).map(|p| p.vistos.len() as u32)).filter(|_| se_sabe);
        Ok(Story {
            id: p.story_id,
            date: (s.timestamp / 1000) as i64,
            content,
            caption,
            can_reply,
            reactions: if can_reply { acciones::REACCIONES.map(String::from).to_vec() } else { Vec::new() },
            chosen_reaction,
            views,
            can_see_viewers: views.is_some(),
        })
    }

    /// La última reacción a un estado que hay en un chat: tuya, o de la otra persona.
    async fn reaccion(&self, hilo: &Thread, estado: u64, mia: bool) -> Result<Option<String>, RpcError> {
        let yo = self.yo()?;
        let guardados = self.almacen()?.messages(hilo, estado..).await.map_err(error)?;
        let todas = guardados.flatten().filter_map(|c| {
            let e = convertir::escrito(&c, &yo).filter(|e| e.propio == mia)?;
            let de_este = e.datos.story_context.as_ref()?.sent_timestamp == Some(estado);
            e.datos.reaction.as_ref().filter(|_| de_este)?.emoji.clone().map(|emoji| (e.ts, emoji))
        });
        Ok(todas.max_by_key(|(ts, _)| *ts).map(|(_, emoji)| emoji))
    }

    /// Baja el fichero de un estado. `id`: `quién/marca/f`.
    pub(super) async fn bajar_estado(&self, id: &str) -> Result<PathBuf, RpcError> {
        let mut trozos = id.split('/');
        let (Some(quien), Some(ts)) = (trozos.next(), trozos.next()) else { return Err(no_esta()) };
        let s = self.guardada(&format!("{ts}-{quien}")).await?;
        let (Some(p), Some(ruta)) = (puntero(&s.message), self.ruta_estado(&s)) else { return Err(no_esta()) };
        if ruta.exists() {
            return Ok(ruta);
        }
        let _turno = self.descargas.turno.acquire().await.map_err(error)?;
        match ficheros::bajar(SignalServers::Production, p).await {
            Ok(b) => ficheros::guardar(&ruta, &b).map_err(error)?,
            Err(ficheros::Fallo::NoEsta) => return Err(no_esta()),
            Err(ficheros::Fallo::Otro(e)) => return Err(error(e)),
        }
        Ok(ruta)
    }

    /// Al abrirlo cuenta como visto: lo saben tus otros dispositivos y, si lo tienes activado en
    /// Signal, quien lo publicó.
    pub(super) async fn ver_estado(&self, p: SetStoryOpenParams) -> Result<(), RpcError> {
        if !p.open {
            return Ok(());
        }
        let s = self.guardada(&p.story_id).await?;
        if s.viewed || s.sender == self.yo()? {
            return Ok(());
        }
        let mut cuenta = self.cuenta()?;
        Box::pin(cuenta.mark_story_viewed(s.sender, s.timestamp)).await.map_err(error_signal)?;
        self.repasar_estados().await
    }

    /// Va al chat con quien lo publicó, como en las apps de Signal.
    pub(super) async fn reaccionar_estado(&self, p: ReactStoryParams) -> Result<(), RpcError> {
        // TODO(i18n): con Fluent (§9).
        let Some(emoji) = p.emoji else { return Err(error("una reacción a un estado no se puede quitar")) };
        let s = self.guardada(&p.story_id).await?;
        let autor = Uuid::from(s.sender);
        let reaction = data_message::Reaction {
            emoji: Some(emoji),
            remove: Some(false),
            target_author_aci: Some(autor.to_string()),
            target_author_aci_binary: Some(autor.as_bytes().to_vec()),
            target_sent_timestamp: Some(s.timestamp),
        };
        let m = self.contestar(&s, DataMessage { reaction: Some(reaction), ..Default::default() }).await?;
        self.avisar_chat(&Thread::Contact(s.sender.into()), 0).await?;
        self.salida.evento(events::MESSAGE, m);
        Ok(())
    }

    pub(super) async fn responder_estado(&self, p: ReplyStoryParams) -> Result<ChatMessage, RpcError> {
        let s = self.guardada(&p.story_id).await?;
        let (body, body_ranges) = convertir::a_signal(&p.text);
        let m = self.contestar(&s, DataMessage { body: Some(body), body_ranges, ..Default::default() }).await?;
        self.avisar_chat(&Thread::Contact(s.sender.into()), 0).await?;
        Ok(m)
    }

    async fn contestar(&self, s: &Guardada, d: DataMessage) -> Result<ChatMessage, RpcError> {
        if s.sender == self.yo()? || s.group_master_key().is_some() || !s.message.allows_replies() {
            // TODO(i18n): con Fluent (§9).
            return Err(error("a este estado no se puede contestar"));
        }
        let autor = Uuid::from(s.sender);
        let contexto = data_message::StoryContext {
            author_aci: Some(autor.to_string()),
            author_aci_binary: Some(autor.as_bytes().to_vec()),
            sent_timestamp: Some(s.timestamp),
        };
        self.enviar_datos(&s.sender.service_id_string(), None, DataMessage { story_context: Some(contexto), ..d }).await
    }

    // ───────────────────────────── Los tuyos ─────────────────────────────

    async fn publico(&self) -> Result<Result<Publico, &'static str>, RpcError> {
        let registros = Box::pin(self.cuenta()?.story_records()).await.map_err(error_signal)?;
        Ok(publico(&registros, &self.yo()?))
    }

    pub(super) async fn permiso_estado(&self) -> Result<StoryPermission, RpcError> {
        let (reason, audience) = match self.publico().await? {
            Ok(p) => {
                eprintln!("[mod-signal] un estado lo verían {}", p.para.len());
                (None, Some(p.texto))
            }
            Err(e) => (Some(e.to_string()), None),
        };
        Ok(StoryPermission {
            allowed: reason.is_none(),
            reason,
            caption_max: Some(PIE_MAXIMO),
            audience,
            h264: true,
            video_max: Some(VIDEO_MAXIMO),
        })
    }

    pub(super) async fn publicar_estado(&self, p: PostStoryParams) -> Result<(), RpcError> {
        // La copia que hizo el núcleo.
        let copia = PathBuf::from(&p.path);
        let resultado = self.publicar(p).await;
        let _ = std::fs::remove_file(copia);
        resultado
    }

    async fn publicar(&self, p: PostStoryParams) -> Result<(), RpcError> {
        // Otra vez: puede haber cambiado desde que se abrió el panel.
        let publico = self.publico().await?.map_err(error)?;
        let mut cuenta = self.cuenta()?;
        let (body, body_ranges) = convertir::a_signal(&p.caption);
        let (attachment, bytes) = match p.text {
            Some(t) => (story_message::Attachment::TextAttachment(texto_de_estado(t)), None),
            None => {
                let mut bytes = tokio::fs::read(&p.path).await.map_err(error)?;
                if bytes.len() as u64 > ficheros::MAX_FICHERO {
                    // TODO(i18n): con Fluent (§9).
                    return Err(error("no admite ficheros de más de 100 MB"));
                }
                if !p.video {
                    bytes = ficheros::sin_metadatos(&bytes).map_err(error)?;
                }
                let tipo = if p.video { "video/mp4" } else { ficheros::tipo_foto(&bytes) };
                let (ancho, alto) = if p.video { (720, 1280) } else { (1080, 1920) };
                let spec = AttachmentSpec {
                    content_type: tipo.into(),
                    length: bytes.len(),
                    width: Some(ancho),
                    height: Some(alto),
                    caption: Some(body).filter(|b| !b.is_empty()),
                    ..Default::default()
                };
                let subido = Box::pin(cuenta.upload_attachment(spec, bytes.clone())).await.map_err(error_signal)?;
                let puntero = subido.map_err(|e| {
                    eprintln!("[mod-signal] no se pudo subir un estado: {e}");
                    error("no se pudo subir el fichero")
                })?;
                (story_message::Attachment::FileAttachment(puntero), Some(bytes))
            }
        };
        let estado = StoryMessage {
            attachment: Some(attachment),
            allows_replies: Some(publico.respuestas),
            body_ranges,
            ..Default::default()
        };
        let ts = siguiente(&mut *self.envio.lock().await);
        let envio = Box::pin(cuenta.send_story(&publico.para, MI_HISTORIA, estado.clone(), ts)).await;
        let StorySent { reached, failed } = envio.map_err(error_signal)?;
        eprintln!("[mod-signal] estado publicado: ha llegado a {}, y no a {}", reached.len(), failed.len());
        self.apuntar(ts, reached.into_iter().map(Uuid::from).collect());
        self.publicado(ts, &estado).await?;
        // Ya está aquí: que no se baje.
        if let Some(bytes) = bytes {
            let s = Guardada { sender: self.yo()?, timestamp: ts, message: estado, viewed: true };
            if let Some(Err(e)) = self.ruta_estado(&s).map(|r| ficheros::guardar(&r, &bytes)) {
                eprintln!("[mod-signal] no se pudo guardar el estado publicado: {e}");
            }
        }
        Ok(())
    }

    fn apuntar(&self, ts: u64, para: Vec<Uuid>) {
        self.cambiar(|d| d.publicados.entry(ts).or_default().para = para);
    }

    /// Lo elimina para todos a los que ha llegado, y en tus otros dispositivos.
    pub(super) async fn eliminar_estado(&self, p: StoryRef) -> Result<(), RpcError> {
        // TODO(i18n): con Fluent (§9).
        let s = self.guardada(&p.story_id).await?;
        if s.sender != self.yo()? {
            return Err(error("este estado no es tuyo"));
        }
        if s.group_master_key().is_some() {
            return Err(error("los estados de un grupo se eliminan desde el móvil"));
        }
        let Some(para) = self.datos(|d| d.publicados.get(&s.timestamp).map(|p| p.para.clone())) else {
            return Err(error("no se sabe a quién le llegó; elimínalo desde el móvil"));
        };
        let para: Vec<Aci> = para.into_iter().map(Aci::from).collect();
        let ahora = siguiente(&mut *self.envio.lock().await);
        let mut cuenta = self.cuenta()?;
        let hecho = Box::pin(cuenta.delete_own_story(&para, s.timestamp, ahora)).await.map_err(error_signal)?;
        if !hecho.failed.is_empty() {
            let faltan = hecho.failed.len();
            self.apuntar(s.timestamp, hecho.failed.into_iter().map(Uuid::from).collect());
            return Err(error(format!("no se ha podido eliminar para todos (faltan {faltan}); vuelve a probar")));
        }
        self.cambiar(|d| d.publicados.remove(&s.timestamp));
        self.repasar_estados().await
    }

    /// Los que lo han visto, del último al primero.
    pub(super) async fn espectadores(&self, p: StoryViewersParams) -> Result<StoryViewers, RpcError> {
        let s = self.guardada(&p.story_id).await?;
        let mut vistos = self.datos(|d| d.publicados.get(&s.timestamp).map(|p| p.vistos.clone())).unwrap_or_default();
        vistos.sort_by_key(|(_, cuando)| std::cmp::Reverse(*cuando));
        let mut viewers = Vec::new();
        for (quien, cuando) in &vistos {
            let quien = Aci::from(*quien);
            viewers.push(StoryViewer {
                name: self.nombre(quien.into(), None).await.unwrap_or_else(|| "Alguien".into()),
                date: (cuando / 1000) as i64,
                reaction: self.reaccion(&Thread::Contact(quien.into()), s.timestamp, false).await?,
            });
        }
        Ok(StoryViewers { total: viewers.len() as u32, viewers, next_offset: String::new() })
    }

    /// Alguien ha visto unos estados tuyos.
    pub(super) fn estados_vistos(&self, quien: Uuid, marcas: &[u64]) {
        let nuevo = |p: &Publicado| p.para.contains(&quien) && !p.vistos.iter().any(|(q, _)| *q == quien);
        let nuevos: Vec<u64> =
            self.datos(|d| marcas.iter().filter(|ts| d.publicados.get(ts).is_some_and(nuevo)).copied().collect());
        if !nuevos.is_empty() {
            let ahora = ahora_ms();
            self.cambiar(|d| {
                for ts in &nuevos {
                    d.publicados.entry(*ts).or_default().vistos.push((quien, ahora));
                }
            });
        }
    }

    /// Lo que han hecho tus otros dispositivos: publicar uno, o cambiar a quién le llega (al
    /// eliminarlo, a nadie).
    pub(super) async fn publicado_en_otro(&self, s: &sync_message::Sent) -> Result<(), RpcError> {
        let Some(ts) = s.timestamp else { return Ok(()) };
        let siguen = s.story_message_recipients.iter().filter(|r| !r.distribution_list_ids.is_empty());
        let de = |r: &sync_message::sent::StoryMessageRecipient| {
            Uuid::from_slice(r.destination_service_id_binary())
                .ok()
                .or_else(|| Uuid::parse_str(r.destination_service_id()).ok())
        };
        let para: Vec<Uuid> = siguen.filter_map(de).collect();
        let Some(estado) = &s.story_message else {
            if !para.is_empty() {
                self.apuntar(ts, para);
                return Ok(());
            }
            self.almacen()?.delete_story(&self.yo()?, ts).await.map_err(error)?;
            self.cambiar(|d| d.publicados.remove(&ts));
            return self.repasar_estados().await;
        };
        if estado.group.is_none() {
            self.apuntar(ts, para);
        }
        self.publicado(ts, estado).await
    }

    /// Guarda uno tuyo: presage no lo hace.
    async fn publicado(&self, ts: u64, message: &StoryMessage) -> Result<(), RpcError> {
        let mio = Guardada { sender: self.yo()?, timestamp: ts, message: message.clone(), viewed: true };
        self.almacen()?.save_story(&mio).await.map_err(error)?;
        self.repasar_estados().await
    }
}

/// Desaparecen a las 24 horas.
pub(super) async fn caducar_estados(m: Rc<Modulo>) {
    loop {
        tokio::time::sleep(REPASO).await;
        if !m.estados_dichos.borrow().is_empty()
            && let Err(e) = m.repasar_estados().await
        {
            eprintln!("[mod-signal] al repasar los estados: {}", e.message);
        }
    }
}
