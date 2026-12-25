//! Conversión entre los tipos de TDLib y el modelo común de Zumby (CLAUDE.md §3).
//!
//! - Los desplazamientos de las entidades ya vienen en UTF-16 en los dos lados: se copian.
//! - `messageAnimatedEmoji` (un emoji suelto con animación, p. ej. 📳) se convierte en texto,
//!   para que el core detecte los zumbidos igual que con `messageText` (§8).
//! - La multimedia viaja como `MediaFile` con el id de fichero de TDLib; la ruta solo si ya está
//!   descargada (nunca bytes, §3).

use tdlib_rs::{enums, types};
use zumby_protocol::{
    BotButton, BotKeyboard, ButtonAction, ChatMessage, ContactCard, EntityKind, FormattedText, InlineResult,
    LinkPreview, MediaFile, MessageContent, Poll, PollOption, Story, StoryContent, TextEntity,
};

/// Un mensaje de TDLib en el modelo común. `remitente` da el id y el nombre de quien lo envía.
pub fn mensaje(
    m: &types::Message,
    remitente: impl Fn(&enums::MessageSender) -> (String, Option<String>),
) -> ChatMessage {
    let (sender_id, sender_name) = remitente(&m.sender_id);
    ChatMessage {
        id: m.id.to_string(),
        chat_id: m.chat_id.to_string(),
        sender_id,
        sender_name,
        outgoing: m.is_outgoing,
        date: i64::from(m.date),
        edit_date: (m.edit_date > 0).then_some(i64::from(m.edit_date)),
        reply_to: match &m.reply_to {
            Some(enums::MessageReplyTo::Message(r)) if r.message_id != 0 => Some(r.message_id.to_string()),
            _ => None,
        },
        forwarded: m.forward_info.is_some(),
        // El nombre lo pone `convertido`, que conoce a los usuarios y los chats.
        forwarded_from: None,
        status: None,
        reactions: reacciones(m.interaction_info.as_ref()),
        views: vistas(m),
        comments: comentarios(m.interaction_info.as_ref()).filter(|_| m.is_channel_post),
        album: (m.media_album_id != 0).then(|| m.media_album_id.to_string()),
        buttons: botones(m.reply_markup.as_ref()),
        content: contenido(&m.content),
    }
}

/// Un estado (historia). Del vídeo, la versión H.264 si la hay: la otra es H.265, que no se ve en
/// todos los sistemas.
pub fn historia(h: &types::Story, reactions: Vec<String>) -> Story {
    use enums::StoryContent as C;
    let content = match &h.content {
        C::Photo(p) => foto(&p.photo.sizes, 1280).map(|file| StoryContent::Photo { file }),
        C::Video(v) => {
            let v = v.alternative_video.as_ref().unwrap_or(&v.video);
            let file = MediaFile {
                mime: Some("video/mp4".into()),
                width: positivo(v.width),
                height: positivo(v.height),
                ..archivo(&v.video)
            };
            Some(StoryContent::Video { file, duration: v.duration.max(0.0).ceil() as u32 })
        }
        _ => None,
    };
    Story {
        id: h.id.to_string(),
        date: i64::from(h.date),
        content: content.unwrap_or(StoryContent::Unsupported),
        caption: texto(&h.caption),
        can_reply: h.can_be_replied,
        reactions,
        chosen_reaction: match &h.chosen_reaction_type {
            Some(enums::ReactionType::Emoji(e)) => Some(e.emoji.clone()),
            _ => None,
        },
        can_see_viewers: h.can_get_interactions,
        views: h.interaction_info.as_ref().and_then(|i| u32::try_from(i.view_count).ok()),
    }
}

/// Las visualizaciones de una publicación de un canal (las reenviadas a un grupo también las traen,
/// pero son las del original).
pub fn vistas(m: &types::Message) -> Option<u32> {
    let vistas = m.interaction_info.as_ref().filter(|_| m.is_channel_post)?.view_count;
    u32::try_from(vistas).ok().filter(|n| *n > 0)
}

/// Los comentarios de una publicación de un canal. `None`: no se puede comentar.
pub fn comentarios(info: Option<&types::MessageInteractionInfo>) -> Option<u32> {
    u32::try_from(info?.reply_info.as_ref()?.reply_count).ok()
}

/// Las reacciones con emoji (las de emojis personalizados y las de pago no se pasan).
pub fn reacciones(info: Option<&types::MessageInteractionInfo>) -> Vec<zumby_protocol::Reaction> {
    let Some(r) = info.and_then(|i| i.reactions.as_ref()) else { return Vec::new() };
    r.reactions
        .iter()
        .filter_map(|x| match &x.r#type {
            enums::ReactionType::Emoji(e) => Some(zumby_protocol::Reaction {
                emoji: e.emoji.clone(),
                count: x.total_count.max(0) as u32,
                chosen: x.is_chosen,
            }),
            _ => None,
        })
        .collect()
}

/// Los botones de un bot debajo de un mensaje. Los que abren algo de la app oficial (pagos, juegos,
/// menciones en otro chat…) van como «no soportado».
pub fn botones(r: Option<&enums::ReplyMarkup>) -> Vec<Vec<BotButton>> {
    use enums::InlineKeyboardButtonType as T;
    let Some(enums::ReplyMarkup::InlineKeyboard(k)) = r else { return Vec::new() };
    let boton = |b: &types::InlineKeyboardButton| BotButton {
        text: b.text.clone(),
        action: match &b.r#type {
            T::Callback(_) => ButtonAction::Callback,
            T::Url(u) => ButtonAction::Url { url: u.url.clone() },
            // Sin identificarse en la web con la cuenta de Telegram.
            T::LoginUrl(u) => ButtonAction::Url { url: u.url.clone() },
            T::SwitchInline(s) if matches!(s.target_chat, enums::TargetChat::Current) => ButtonAction::Inline,
            T::SwitchInline(s) if matches!(s.target_chat, enums::TargetChat::Chosen(_)) => ButtonAction::InlineOther,
            T::WebApp(_) => ButtonAction::WebApp,
            T::CopyText(c) => ButtonAction::Copy { value: c.text.clone() },
            _ => ButtonAction::Unsupported,
        },
    };
    // Las filas vacías también cuentan: el botón se pulsa por su sitio.
    k.rows.iter().map(|f| f.iter().map(boton).collect()).collect()
}

/// Un resultado de buscar con un bot. La miniatura va con el id de esta TDLib: no se guarda, y
/// muchas son de fuera de Telegram y no tienen id remoto.
pub fn encontrado(r: &enums::InlineQueryResult) -> InlineResult {
    use enums::InlineQueryResult as R;
    let mini = |t: Option<&types::Thumbnail>| {
        use enums::ThumbnailFormat as F;
        t.filter(|t| matches!(t.format, F::Jpeg | F::Png | F::Webp)).map(|t| t.file.id.to_string())
    };
    let hecho = |id: &str, titulo: &str, si_no: &str, description: &str, thumbnail_id| InlineResult {
        id: id.into(),
        title: if titulo.trim().is_empty() { si_no.into() } else { titulo.into() },
        description: description.into(),
        thumbnail_id,
    };
    // TODO(i18n): con Fluent (§9).
    match r {
        R::Article(a) => hecho(&a.id, &a.title, "Artículo", &a.description, mini(a.thumbnail.as_ref())),
        R::Audio(a) => {
            let x = &a.audio;
            let caratula = x.album_cover_thumbnail.as_ref().or_else(|| x.external_album_covers.first());
            hecho(&a.id, &x.title, "Audio", &x.performer, mini(caratula))
        }
        R::Video(v) => hecho(&v.id, &v.title, "Vídeo", &v.description, mini(v.video.thumbnail.as_ref())),
        R::Photo(p) => {
            let t = p.photo.sizes.first().map(|t| t.photo.id.to_string());
            hecho(&p.id, &p.title, "Foto", &p.description, t)
        }
        R::Document(d) => hecho(&d.id, &d.title, "Documento", &d.description, mini(d.document.thumbnail.as_ref())),
        R::Animation(a) => hecho(&a.id, &a.title, "GIF", "", mini(a.animation.thumbnail.as_ref())),
        R::Sticker(s) => hecho(&s.id, &s.sticker.emoji, "Sticker", "Sticker", mini(s.sticker.thumbnail.as_ref())),
        R::VoiceNote(v) => hecho(&v.id, &v.title, "Nota de voz", "", None),
        R::Contact(c) => {
            let nombre = format!("{} {}", c.contact.first_name, c.contact.last_name);
            hecho(&c.id, nombre.trim(), "Contacto", &c.contact.phone_number, mini(c.thumbnail.as_ref()))
        }
        R::Venue(v) => hecho(&v.id, &v.venue.title, "Lugar", &v.venue.address, mini(v.thumbnail.as_ref())),
        R::Location(l) => hecho(&l.id, &l.title, "Ubicación", "", mini(l.thumbnail.as_ref())),
        R::Game(g) => hecho(&g.id, &g.game.title, "Juego", &g.game.description, None),
    }
}

/// El teclado de un bot. Los botones que piden el teléfono, la ubicación… no se pasan.
pub fn teclado(r: Option<&enums::ReplyMarkup>) -> Option<BotKeyboard> {
    let Some(enums::ReplyMarkup::ShowKeyboard(k)) = r else { return None };
    let rows: Vec<Vec<String>> = k
        .rows
        .iter()
        .map(|f| {
            use enums::KeyboardButtonType as T;
            let de_texto = |b: &&types::KeyboardButton| matches!(b.r#type, T::Text | T::WebApp(_));
            f.iter().filter(de_texto).map(|b| b.text.clone()).collect::<Vec<_>>()
        })
        .filter(|f| !f.is_empty())
        .collect();
    let abre = |b: &&types::KeyboardButton| matches!(b.r#type, enums::KeyboardButtonType::WebApp(_));
    (!rows.is_empty()).then(|| BotKeyboard {
        rows,
        web_apps: k.rows.iter().flatten().filter(abre).map(|b| b.text.clone()).collect(),
        message_id: None,
        placeholder: no_vacio(&k.input_field_placeholder),
    })
}

pub fn contenido(c: &enums::MessageContent) -> MessageContent {
    use enums::MessageContent as C;
    match c {
        C::MessageText(t) => MessageContent::Text {
            text: texto(&t.text),
            preview: t.link_preview.as_ref().and_then(vista_previa_enlace).map(Box::new),
        },
        C::MessageAnimatedEmoji(e) => MessageContent::plain_text(FormattedText::plain(e.emoji.clone())),
        C::MessagePhoto(p) => {
            // Para el chat basta un tamaño de hasta 1280 px (los tamaños van de menor a mayor).
            let file = foto(&p.photo.sizes, 1280).unwrap_or_default();
            MessageContent::Photo { file, caption: texto(&p.caption) }
        }
        C::MessageVideo(v) => MessageContent::Video {
            file: MediaFile {
                mime: no_vacio(&v.video.mime_type),
                width: positivo(v.video.width),
                height: positivo(v.video.height),
                file_name: no_vacio(&v.video.file_name),
                thumbnail_id: miniatura(v.video.thumbnail.as_ref()),
                ..archivo(&v.video.video)
            },
            caption: texto(&v.caption),
            duration: v.video.duration.max(0) as u32,
            round: false,
            animation: false,
        },
        // Los GIF de Telegram son vídeos MP4 sin sonido.
        C::MessageAnimation(a) => MessageContent::Video {
            file: MediaFile {
                mime: no_vacio(&a.animation.mime_type),
                width: positivo(a.animation.width),
                height: positivo(a.animation.height),
                file_name: no_vacio(&a.animation.file_name),
                thumbnail_id: miniatura(a.animation.thumbnail.as_ref()),
                ..archivo(&a.animation.animation)
            },
            caption: texto(&a.caption),
            duration: a.animation.duration.max(0) as u32,
            round: false,
            animation: true,
        },
        C::MessageVideoNote(v) => MessageContent::Video {
            file: MediaFile {
                width: positivo(v.video_note.length),
                height: positivo(v.video_note.length),
                mime: Some("video/mp4".into()),
                thumbnail_id: miniatura(v.video_note.thumbnail.as_ref()),
                ..archivo(&v.video_note.video)
            },
            caption: FormattedText::default(),
            duration: v.video_note.duration.max(0) as u32,
            round: true,
            animation: false,
        },
        C::MessageVoiceNote(v) => MessageContent::Voice {
            file: MediaFile {
                mime: no_vacio(&v.voice_note.mime_type),
                waveform: onda(&v.voice_note.waveform),
                ..archivo(&v.voice_note.voice)
            },
            duration: v.voice_note.duration.max(0) as u32,
        },
        C::MessageAudio(a) => MessageContent::Audio {
            file: MediaFile {
                mime: no_vacio(&a.audio.mime_type),
                file_name: no_vacio(&a.audio.file_name),
                ..archivo(&a.audio.audio)
            },
            duration: a.audio.duration.max(0) as u32,
            title: match (no_vacio(&a.audio.performer), no_vacio(&a.audio.title)) {
                (Some(p), Some(t)) => Some(format!("{p} – {t}")),
                (p, t) => t.or(p),
            },
            caption: texto(&a.caption),
        },
        C::MessageDocument(d) => MessageContent::Document {
            file: MediaFile {
                mime: no_vacio(&d.document.mime_type),
                file_name: no_vacio(&d.document.file_name),
                ..archivo(&d.document.document)
            },
            caption: texto(&d.caption),
        },
        C::MessageSticker(s) => MessageContent::Sticker {
            file: MediaFile {
                width: positivo(s.sticker.width),
                height: positivo(s.sticker.height),
                mime: Some(
                    match s.sticker.format {
                        enums::StickerFormat::Webp => "image/webp",
                        enums::StickerFormat::Tgs => "application/x-tgsticker",
                        enums::StickerFormat::Webm => "video/webm",
                    }
                    .into(),
                ),
                // La imagen fija de los stickers animados (TGS y WebM).
                thumbnail_id: miniatura(s.sticker.thumbnail.as_ref()),
                ..archivo(&s.sticker.sticker)
            },
            emoji: no_vacio(&s.sticker.emoji),
        },
        C::MessagePoll(p) => MessageContent::Poll(encuesta(&p.poll)),
        C::MessageContact(c) => {
            let c = &c.contact;
            let telefono_propio = no_vacio(&c.phone_number).map(|t| telefono(&t));
            let mas = de_vcard(&c.vcard);
            let mut phones: Vec<String> = telefono_propio.clone().into_iter().collect();
            for t in mas.phones {
                if !phones.iter().any(|p| cifras(p) == cifras(&t)) {
                    phones.push(t);
                }
            }
            let nombre = format!("{} {}", c.first_name, c.last_name).trim().to_string();
            MessageContent::Contact {
                name: no_vacio(&nombre).or(telefono_propio).unwrap_or_else(|| "Contacto".into()),
                organization: mas.organization,
                phones,
                emails: mas.emails,
            }
        }
        otro => MessageContent::Unsupported { description: descripcion(otro) },
    }
}

/// Telegram los da sin el «+».
pub fn telefono(t: &str) -> String {
    if t.starts_with('+') { t.into() } else { format!("+{t}") }
}

fn cifras(t: &str) -> String {
    t.chars().filter(char::is_ascii_digit).collect()
}

pub fn contacto_tdlib(c: &ContactCard) -> types::Contact {
    let (nombre, apellidos) = c.name.trim().split_once(' ').unwrap_or((c.name.trim(), ""));
    let corto = |t: &str| t.trim().chars().take(64).collect::<String>();
    // El correo, la empresa y los demás teléfonos solo caben en la vCard.
    let mas = c.organization.is_some() || !c.emails.is_empty() || c.phones.len() > 1;
    let vcard = Some(vcard(c)).filter(|v| mas && v.len() <= 2048).unwrap_or_default();
    types::Contact {
        phone_number: c.phones.first().map(|t| format!("+{}", cifras(t))).unwrap_or_default(),
        first_name: corto(nombre),
        last_name: corto(apellidos),
        vcard,
        user_id: 0,
    }
}

fn vcard(c: &ContactCard) -> String {
    let valor = |t: &str| t.replace('\\', "\\\\").replace(',', "\\,").replace(';', "\\;").replace(['\r', '\n'], " ");
    let mut v = format!("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:{}\r\n", valor(&c.name));
    let mut linea = |que: &str, t: &str| v.push_str(&format!("{que}:{}\r\n", valor(t)));
    c.phones.iter().for_each(|t| linea("TEL;TYPE=CELL", t));
    c.emails.iter().for_each(|t| linea("EMAIL", t));
    c.organization.iter().for_each(|t| linea("ORG", t));
    v + "END:VCARD"
}

/// Los teléfonos, los correos y la empresa de una vCard. La escribe otra persona: lo raro se ignora.
fn de_vcard(texto: &str) -> ContactCard {
    // Una línea que empieza por un espacio sigue a la anterior.
    let entero = texto.replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "");
    let mut c = ContactCard::default();
    for (nombre, valor) in entero.lines().filter_map(|l| l.split_once(':')) {
        let nombre = nombre.split(';').next().unwrap_or_default().rsplit('.').next().unwrap_or_default();
        let limpio = |t: &str| no_vacio(t.trim());
        let sin_barras = |t: &str| t.replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\");
        match nombre.to_ascii_uppercase().as_str() {
            "TEL" => c.phones.extend(limpio(valor.trim_start_matches("tel:"))),
            "EMAIL" => c.emails.extend(limpio(&sin_barras(valor))),
            // «Empresa;Departamento».
            "ORG" => c.organization = limpio(&sin_barras(valor.trim_end_matches(';'))).map(|o| o.replace(';', ", ")),
            _ => {}
        }
    }
    c.phones.truncate(10);
    c.emails.truncate(10);
    c
}

fn encuesta(p: &types::Poll) -> Poll {
    let votada = p.options.iter().any(|o| o.is_chosen);
    let (multiple, correcta) = match &p.r#type {
        enums::PollType::Regular(r) => (r.allow_multiple_answers, None),
        enums::PollType::Quiz(q) => (false, Some(q.correct_option_id)),
    };
    Poll {
        question: p.question.text.clone(),
        options: p
            .options
            .iter()
            .enumerate()
            .map(|(i, o)| PollOption {
                text: o.text.text.clone(),
                // Hasta entonces TDLib dice 0.
                votes: (votada || p.is_closed).then_some(o.voter_count.max(0) as u32),
                chosen: o.is_chosen,
                correct: correcta == Some(i as i32),
            })
            .collect(),
        multiple,
        closed: p.is_closed,
        // Un cuestionario se contesta una sola vez.
        can_vote: !p.is_closed && !(votada && correcta.is_some()),
        voters: p.total_voter_count.max(0) as u32,
    }
}

/// Una foto en el mayor de sus tamaños que no pase de `lado` píxeles (o el menor que haya).
fn foto(tamanos: &[types::PhotoSize], lado: i32) -> Option<MediaFile> {
    let t = tamanos.iter().rev().find(|t| t.width.max(t.height) <= lado).or_else(|| tamanos.first())?;
    Some(MediaFile {
        width: positivo(t.width),
        height: positivo(t.height),
        mime: Some("image/jpeg".into()),
        ..archivo(&t.photo)
    })
}

/// La imagen de una miniatura de vídeo o animación, con sus medidas.
fn foto_de_miniatura(t: Option<&types::Thumbnail>) -> Option<MediaFile> {
    let id = miniatura(t)?;
    t.map(|t| MediaFile { id, width: positivo(t.width), height: positivo(t.height), ..archivo(&t.file) })
}

/// La vista previa de un enlace (la prepara el servidor de Telegram). `None` si no trae nada que
/// enseñar además de la dirección, que ya está en el texto.
fn vista_previa_enlace(p: &types::LinkPreview) -> Option<LinkPreview> {
    use enums::LinkPreviewType as L;
    // En grande ocupa hasta 320 px (el doble en pantallas de alta densidad).
    let lado = if p.show_large_media { 800 } else { 320 };
    let imagen = |f: &Option<types::Photo>| f.as_ref().and_then(|f| foto(&f.sizes, lado));
    let perfil = |f: &Option<types::ChatPhoto>| f.as_ref().and_then(|f| foto(&f.sizes, 320));
    let (image, video, segundos) = match &p.r#type {
        L::Album(a) => match a.media.first() {
            Some(enums::LinkPreviewAlbumMedia::Photo(f)) => (foto(&f.photo.sizes, lado), false, 0),
            Some(enums::LinkPreviewAlbumMedia::Video(v)) => {
                (foto_de_miniatura(v.video.thumbnail.as_ref()), true, v.video.duration)
            }
            None => (None, false, 0),
        },
        L::Animation(a) => (foto_de_miniatura(a.animation.thumbnail.as_ref()), false, 0),
        L::App(a) => (foto(&a.photo.sizes, lado), false, 0),
        L::Article(a) => (imagen(&a.photo), false, 0),
        L::Photo(f) => (foto(&f.photo.sizes, lado), false, 0),
        L::WebApp(w) => (imagen(&w.photo), false, 0),
        L::StoryAlbum(a) => (imagen(&a.photo_icon), false, 0),
        L::ChannelBoost(c) => (perfil(&c.photo), false, 0),
        L::Chat(c) => (perfil(&c.photo), false, 0),
        L::DirectMessagesChat(c) => (perfil(&c.photo), false, 0),
        L::SupergroupBoost(c) => (perfil(&c.photo), false, 0),
        L::User(u) => (perfil(&u.photo), false, 0),
        L::VideoChat(c) => (perfil(&c.photo), false, 0),
        L::EmbeddedAudioPlayer(e) => (imagen(&e.thumbnail), false, e.duration),
        L::EmbeddedAnimationPlayer(e) => (imagen(&e.thumbnail), true, e.duration),
        L::EmbeddedVideoPlayer(e) => (imagen(&e.thumbnail), true, e.duration),
        L::ExternalVideo(e) => (None, true, e.duration),
        L::Video(v) => {
            (imagen(&v.cover).or_else(|| foto_de_miniatura(v.video.thumbnail.as_ref())), true, v.video.duration)
        }
        L::VideoNote(v) => (foto_de_miniatura(v.video_note.thumbnail.as_ref()), true, v.video_note.duration),
        _ => (None, false, 0),
    };
    let (title, description) = (no_vacio(&p.title), no_vacio(&p.description.text));
    if title.is_none() && description.is_none() && image.is_none() {
        return None;
    }
    Some(LinkPreview {
        url: p.url.clone(),
        site_name: no_vacio(&p.site_name),
        title,
        description,
        large: image.is_some() && (p.show_large_media || video),
        image,
        video,
        duration: segundos.max(0) as u32,
    })
}

/// Texto para lo que todavía no se dibuja (mensajes de servicio, encuestas…).
fn descripcion(c: &enums::MessageContent) -> String {
    use enums::MessageContent as C;
    match c {
        C::MessageLocation(_) | C::MessageVenue(_) => "📍 Ubicación".into(),
        C::MessageDice(d) => d.emoji.clone(),
        C::MessageCall(_) => "📞 Llamada".into(),
        C::MessageChatAddMembers(_) | C::MessageChatJoinByLink | C::MessageChatJoinByRequest => {
            "Se ha unido al grupo".into()
        }
        C::MessageChatDeleteMember(_) => "Ha salido del grupo".into(),
        C::MessageChatChangeTitle(t) => format!("Ha cambiado el nombre a «{}»", t.title),
        C::MessageChatChangePhoto(_) => "Ha cambiado la foto".into(),
        C::MessageBasicGroupChatCreate(_) | C::MessageSupergroupChatCreate(_) => "Ha creado el grupo".into(),
        C::MessagePinMessage(_) => "Ha fijado un mensaje".into(),
        C::MessageExpiredPhoto | C::MessageExpiredVideo => "La foto o el vídeo ha caducado".into(),
        C::MessageStory(_) => "Historia".into(),
        _ => "Mensaje que Zumby todavía no sabe mostrar".into(),
    }
}

/// Texto que se ve en la lista de chats para el último mensaje.
pub fn vista_previa(c: &MessageContent) -> String {
    let con = |icono: &str, texto: &FormattedText| {
        if texto.text.is_empty() { icono.to_string() } else { format!("{icono} {}", texto.text) }
    };
    match c {
        MessageContent::Text { text, .. } => text.text.clone(),
        MessageContent::Photo { caption, .. } => con("📷 Foto", caption),
        MessageContent::Video { caption, animation: true, .. } => con("GIF", caption),
        MessageContent::Video { caption, .. } => con("🎬 Vídeo", caption),
        MessageContent::Voice { .. } => "🎤 Nota de voz".into(),
        MessageContent::Audio { title, .. } => format!("🎵 {}", title.as_deref().unwrap_or("Audio")),
        MessageContent::Document { file, caption } => {
            con(&format!("📄 {}", file.file_name.as_deref().unwrap_or("Documento")), caption)
        }
        MessageContent::Sticker { emoji, .. } => format!("{} Sticker", emoji.as_deref().unwrap_or("")).trim().into(),
        MessageContent::Poll(p) => format!("📊 Encuesta: {}", p.question),
        MessageContent::Contact { name, .. } => format!("👤 Contacto: {name}"),
        MessageContent::Unsupported { description } => description.clone(),
    }
}

fn archivo(f: &types::File) -> MediaFile {
    let tamano = if f.size > 0 { f.size } else { f.expected_size };
    MediaFile {
        id: id_fichero(f),
        path: (f.local.is_downloading_completed && !f.local.path.is_empty()).then(|| f.local.path.clone()),
        size: (tamano > 0).then_some(tamano as u64),
        ..MediaFile::default()
    }
}

/// Id de la miniatura si la app la sabe dibujar: una imagen, o un MP4 pequeño (la de las
/// animaciones), del que la app saca un fotograma. TGS y WebM, no.
fn miniatura(t: Option<&types::Thumbnail>) -> Option<String> {
    let t = t?;
    use enums::ThumbnailFormat as F;
    matches!(t.format, F::Jpeg | F::Png | F::Webp | F::Gif | F::Mpeg4).then(|| id_fichero(&t.file))
}

/// Prefijo de los ids remotos.
pub const REMOTO: &str = "r:";

/// Id de un fichero que sigue valiendo tras reiniciar: el remoto (`r:<id>`), que TDLib
/// convierte con `getRemoteFile`. El de `File.id` solo vale mientras dura esta TDLib: al
/// reiniciar, el mismo número puede ser otro fichero. Sin id remoto (algo que aún se está
/// subiendo), el local.
pub fn id_fichero(f: &types::File) -> String {
    if f.remote.id.is_empty() { f.id.to_string() } else { format!("{REMOTO}{}", f.remote.id) }
}

/// La forma de onda de TDLib: valores de 5 bits empaquetados, en base64.
fn onda(base64: &str) -> Option<Vec<u8>> {
    let bytes = desde_base64(base64)?;
    let total = bytes.len() * 8 / 5;
    let valores: Vec<u8> = (0..total)
        .map(|i| {
            let bit = i * 5;
            let (byte, desplazamiento) = (bit / 8, bit % 8);
            let par = u16::from(bytes[byte]) | (u16::from(*bytes.get(byte + 1).unwrap_or(&0)) << 8);
            ((par >> desplazamiento) & 0x1f) as u8
        })
        .collect();
    (!valores.is_empty()).then_some(valores)
}

/// Lo contrario de `onda`: valores de 0 a 31, empaquetados de 5 en 5 bits y en base64.
pub fn onda_tdlib(valores: &[u8]) -> String {
    let mut bytes = vec![0u8; (valores.len() * 5).div_ceil(8)];
    for (i, v) in valores.iter().enumerate() {
        let bit = i * 5;
        let (byte, desplazamiento) = (bit / 8, bit % 8);
        let par = u16::from((*v).min(31)) << desplazamiento;
        bytes[byte] |= par as u8;
        if let Some(siguiente) = bytes.get_mut(byte + 1) {
            *siguiente |= (par >> 8) as u8;
        }
    }
    a_base64(&bytes)
}

fn a_base64(bytes: &[u8]) -> String {
    const LETRAS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut salida = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for trozo in bytes.chunks(3) {
        let n = (u32::from(trozo[0]) << 16)
            | (u32::from(*trozo.get(1).unwrap_or(&0)) << 8)
            | u32::from(*trozo.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= trozo.len() {
                salida.push(LETRAS[(n >> (18 - 6 * i) & 0x3f) as usize] as char);
            } else {
                salida.push('=');
            }
        }
    }
    salida
}

fn desde_base64(texto: &str) -> Option<Vec<u8>> {
    let valor = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    };
    let mut salida = Vec::with_capacity(texto.len() * 3 / 4);
    let (mut acumulado, mut bits) = (0u32, 0);
    for c in texto.bytes().filter(|c| *c != b'=' && !c.is_ascii_whitespace()) {
        acumulado = (acumulado << 6) | u32::from(valor(c)?);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            salida.push((acumulado >> bits) as u8);
        }
    }
    Some(salida)
}

fn positivo(n: i32) -> Option<u32> {
    (n > 0).then_some(n as u32)
}

fn no_vacio(s: &str) -> Option<String> {
    (!s.trim().is_empty()).then(|| s.to_string())
}

/// Texto con entidades de TDLib → modelo común.
pub fn texto(t: &types::FormattedText) -> FormattedText {
    use enums::TextEntityType as T;
    let entities = t
        .entities
        .iter()
        .filter_map(|e| {
            let kind = match &e.r#type {
                T::Bold => EntityKind::Bold,
                T::Italic => EntityKind::Italic,
                T::Underline => EntityKind::Underline,
                T::Strikethrough => EntityKind::Strikethrough,
                T::Spoiler => EntityKind::Spoiler,
                T::Code => EntityKind::Code,
                T::Pre => EntityKind::Pre { language: None },
                T::PreCode(p) => EntityKind::Pre { language: no_vacio(&p.language) },
                T::TextUrl(u) => EntityKind::TextUrl { url: u.url.clone() },
                // Un enlace escrito tal cual: la dirección es el propio texto.
                T::Url => EntityKind::TextUrl { url: subcadena_utf16(&t.text, e.offset, e.length)? },
                T::Mention | T::MentionName(_) => EntityKind::Mention,
                T::BotCommand => EntityKind::BotCommand,
                T::BlockQuote | T::ExpandableBlockQuote => EntityKind::Quote,
                _ => return None,
            };
            Some(TextEntity { offset: e.offset.max(0) as u32, length: e.length.max(0) as u32, kind })
        })
        .collect();
    FormattedText { text: t.text.clone(), entities }
}

/// Modelo común → texto con entidades de TDLib (para enviar).
pub fn texto_tdlib(t: &FormattedText) -> types::FormattedText {
    use enums::TextEntityType as T;
    let entities = t
        .entities
        .iter()
        .filter_map(|e| {
            let r#type = match &e.kind {
                EntityKind::Bold => T::Bold,
                EntityKind::Italic => T::Italic,
                EntityKind::Underline => T::Underline,
                EntityKind::Strikethrough => T::Strikethrough,
                EntityKind::Spoiler => T::Spoiler,
                EntityKind::Code => T::Code,
                EntityKind::Pre { language: None } => T::Pre,
                EntityKind::Pre { language: Some(l) } => {
                    T::PreCode(types::TextEntityTypePreCode { language: l.clone() })
                }
                EntityKind::TextUrl { url } => T::TextUrl(types::TextEntityTypeTextUrl { url: url.clone() }),
                EntityKind::Quote => T::BlockQuote,
                // Las menciones por @nombre las detecta el servidor.
                EntityKind::Mention | EntityKind::BotCommand => return None,
            };
            Some(types::TextEntity { offset: e.offset as i32, length: e.length as i32, r#type })
        })
        .collect();
    types::FormattedText { text: t.text.clone(), entities }
}

/// El trozo de `texto` entre `inicio` y `inicio + largo`, contados en unidades UTF-16.
fn subcadena_utf16(texto: &str, inicio: i32, largo: i32) -> Option<String> {
    let unidades: Vec<u16> = texto.encode_utf16().collect();
    let desde = usize::try_from(inicio).ok()?;
    let hasta = desde.checked_add(usize::try_from(largo).ok()?)?;
    String::from_utf16(unidades.get(desde..hasta)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn de_json(v: serde_json::Value) -> enums::MessageContent {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn texto_con_entidades_y_enlace_tras_emoji() {
        // "😀 mira https://x.es" — el emoji ocupa 2 unidades UTF-16.
        let t: types::FormattedText = serde_json::from_value(json!({
            "text": "😀 mira https://x.es",
            "entities": [
                { "offset": 3, "length": 4, "type": { "@type": "textEntityTypeBold" } },
                { "offset": 8, "length": 12, "type": { "@type": "textEntityTypeUrl" } },
                { "offset": 0, "length": 2, "type": { "@type": "textEntityTypeHashtag" } }
            ]
        }))
        .unwrap();
        let comun = texto(&t);
        assert_eq!(comun.entities.len(), 2, "el hashtag no tiene equivalente");
        assert_eq!(comun.entities[0].kind, EntityKind::Bold);
        assert_eq!(comun.entities[1].kind, EntityKind::TextUrl { url: "https://x.es".into() });
        assert_eq!(texto_tdlib(&comun).entities.len(), 2);
    }

    #[test]
    fn emoji_animado_es_texto_para_detectar_zumbidos() {
        let c = de_json(json!({
            "@type": "messageAnimatedEmoji",
            "emoji": "📳",
            "animated_emoji": { "sticker_width": 0, "sticker_height": 0, "fitzpatrick_type": 0 }
        }));
        assert_eq!(contenido(&c), MessageContent::plain_text(FormattedText::plain("📳")));
    }

    #[test]
    fn documento_sin_descargar_y_servicio() {
        let c = de_json(json!({
            "@type": "messageDocument",
            "document": {
                "file_name": "factura.pdf", "mime_type": "application/pdf",
                "document": { "id": 7, "size": 1234, "expected_size": 1234,
                    "local": { "path": "", "can_be_downloaded": true, "can_be_deleted": false,
                        "is_downloading_active": false, "is_downloading_completed": false,
                        "download_offset": 0, "downloaded_prefix_size": 0, "downloaded_size": 0 },
                    "remote": { "id": "x", "unique_id": "y", "is_uploading_active": false,
                        "is_uploading_completed": true, "uploaded_size": 1234 } }
            },
            "caption": { "text": "", "entities": [] }
        }));
        let MessageContent::Document { file, .. } = contenido(&c) else { panic!("no es un documento") };
        // El id remoto, que sigue valiendo tras reiniciar (el 7 es solo de esta TDLib).
        assert_eq!((file.id.as_str(), file.path, file.size), ("r:x", None, Some(1234)));
        assert_eq!(file.file_name.as_deref(), Some("factura.pdf"));
        assert_eq!(vista_previa(&contenido(&c)), "📄 factura.pdf");

        let fijado = de_json(json!({ "@type": "messagePinMessage", "message_id": 5 }));
        assert_eq!(vista_previa(&contenido(&fijado)), "Ha fijado un mensaje");
    }

    #[test]
    fn onda_de_cinco_bits() {
        // 0b11111 seguido de 0b00001 → bytes 0x3f 0x00 ("PwA=").
        assert_eq!(desde_base64("PwA="), Some(vec![0x3f, 0x00]));
        assert_eq!(onda("PwA=").unwrap()[..2], [31, 1]);
        assert_eq!(onda(""), None);
    }

    #[test]
    fn onda_de_ida_y_vuelta() {
        assert_eq!(a_base64(&[0x3f, 0x00]), "PwA=");
        assert_eq!(a_base64(b"hola"), "aG9sYQ==");
        let valores: Vec<u8> = (0..100).map(|i| (i * 7 % 32) as u8).collect();
        assert_eq!(onda(&onda_tdlib(&valores)).unwrap()[..100], valores[..]);
    }

    #[test]
    fn subcadenas_fuera_de_rango() {
        assert_eq!(subcadena_utf16("hola", 1, 2).as_deref(), Some("ol"));
        assert_eq!(subcadena_utf16("hola", 3, 5), None);
        assert_eq!(subcadena_utf16("hola", -1, 2), None);
    }

    #[test]
    fn botones_y_teclado_de_un_bot() {
        let boton = |text: &str, tipo| types::InlineKeyboardButton {
            text: text.into(),
            r#type: tipo,
            icon_custom_emoji_id: 0,
            style: enums::ButtonStyle::Default,
        };
        use enums::InlineKeyboardButtonType as T;
        let r = enums::ReplyMarkup::InlineKeyboard(types::ReplyMarkupInlineKeyboard {
            rows: vec![vec![
                boton("Ver", T::Callback(types::InlineKeyboardButtonTypeCallback { data: "eA==".into() })),
                boton("Web", T::Url(types::InlineKeyboardButtonTypeUrl { url: "https://x.es".into() })),
                boton("Pagar", T::Buy),
            ]],
        });
        let b = botones(Some(&r));
        let acciones: Vec<_> = b[0].iter().map(|b| b.action.clone()).collect();
        assert_eq!(
            acciones,
            [ButtonAction::Callback, ButtonAction::Url { url: "https://x.es".into() }, ButtonAction::Unsupported]
        );
        assert!(teclado(Some(&r)).is_none());

        let tecla = |text: &str, tipo| types::KeyboardButton {
            text: text.into(),
            r#type: tipo,
            icon_custom_emoji_id: 0,
            style: enums::ButtonStyle::Default,
        };
        let k = enums::ReplyMarkup::ShowKeyboard(types::ReplyMarkupShowKeyboard {
            rows: vec![
                vec![tecla("Sí", enums::KeyboardButtonType::Text), tecla("No", enums::KeyboardButtonType::Text)],
                vec![tecla("Mi teléfono", enums::KeyboardButtonType::RequestPhoneNumber)],
            ],
            ..Default::default()
        });
        assert!(botones(Some(&k)).is_empty());
        assert_eq!(teclado(Some(&k)).unwrap().rows, [["Sí", "No"]]);
    }

    #[test]
    fn contactos_de_ida_y_vuelta() {
        let c = ContactCard {
            name: "Lucía Ferrer Mas".into(),
            organization: Some("Taller, S; L".into()),
            phones: vec!["+34 600 000 000".into(), "+34 911".into()],
            emails: vec!["lucia@ejemplo.dev".into()],
        };
        let td = contacto_tdlib(&c);
        assert_eq!((td.first_name.as_str(), td.last_name.as_str()), ("Lucía", "Ferrer Mas"));
        assert_eq!(td.phone_number, "+34600000000");
        let leido = de_vcard(&td.vcard);
        assert_eq!((leido.phones, leido.emails), (c.phones.clone(), c.emails.clone()));
        assert!(leido.organization.unwrap().starts_with("Taller, S"));
        // Sin nada más, no hace falta.
        let solo = ContactCard { name: "Ana".into(), phones: vec!["+34600".into()], ..Default::default() };
        assert!(contacto_tdlib(&solo).vcard.is_empty());
        let raro = de_vcard("item1.EMAIL;type=INTERNET:a@b.c\nTEL;x=y\nTEL:+1\n 23\nNOTE:x");
        assert_eq!((raro.emails, raro.phones), (vec!["a@b.c".to_string()], vec!["+123".to_string()]));
    }
}
