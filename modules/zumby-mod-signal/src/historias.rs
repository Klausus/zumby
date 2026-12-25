//! Los estados («historias»): verlos, reaccionar y contestar. Publicarlos y ocultar los de alguien,
//! de momento, desde el móvil.
//!
//! presage los guarda aparte y los borra a las 24 horas. Los de un grupo salen juntos, como los
//! enseña Signal, así que el id de uno lleva quién lo publicó.

use presage::model::stories::Story as Guardada;
use presage::proto::{StoryMessage, story_message, text_attachment};
use presage::store::StoriesStore;
use zumby_protocol::{
    ChatStories, FormattedText, ReactStoryParams, ReplyStoryParams, SetStoryOpenParams, Story, StoryContent, StoryItem,
    StoryRef,
};

use super::*;

/// El principio de los ids de sus ficheros: `estado:quién/marca/f`.
pub(super) const ORIGEN: &str = "estado:";
const PARTE: &str = "f";
/// Cada cuánto se miran los que han caducado.
const REPASO: Duration = Duration::from_secs(300);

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

    /// Borra los ficheros de los que ya no están.
    async fn limpiar_estados(&self) -> Result<(), RpcError> {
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
        let chosen_reaction = if can_reply { self.reaccion_a(&s).await? } else { None };
        Ok(Story {
            id: p.story_id,
            date: (s.timestamp / 1000) as i64,
            content,
            caption,
            can_reply,
            reactions: if can_reply { acciones::REACCIONES.map(String::from).to_vec() } else { Vec::new() },
            chosen_reaction,
            views: None,
            can_see_viewers: false,
        })
    }

    /// Lo último que has contestado con un emoji a un estado.
    async fn reaccion_a(&self, s: &Guardada) -> Result<Option<String>, RpcError> {
        let yo = self.yo()?;
        let hilo = Thread::Contact(s.sender.into());
        let guardados = self.almacen()?.messages(&hilo, s.timestamp..).await.map_err(error)?;
        let mias = guardados.flatten().filter_map(|c| {
            let e = convertir::escrito(&c, &yo).filter(|e| e.propio)?;
            let de_este = e.datos.story_context.as_ref()?.sent_timestamp == Some(s.timestamp);
            e.datos.reaction.as_ref().filter(|_| de_este)?.emoji.clone().map(|emoji| (e.ts, emoji))
        });
        Ok(mias.max_by_key(|(ts, _)| *ts).map(|(_, emoji)| emoji))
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

    /// Un estado tuyo publicado desde el móvil: presage no los guarda.
    pub(super) async fn publicado(&self, ts: u64, message: &StoryMessage) -> Result<(), RpcError> {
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
