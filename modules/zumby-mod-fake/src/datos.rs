//! Datos falsos: los chats de los mockups y un historial generado para cada uno.
//!
//! El historial es siempre el mismo para cada chat (ids del 1 al N), con texto con formato,
//! enlaces, emojis, mensajes largos y algún zumbido. Las fechas acaban una hora antes de que
//! arranque el módulo.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use zumby_protocol::{
    ChatKind, ChatMessage, ChatSummary, EntityKind, FormattedText, FoundChat, FoundMessage, FoundMessages, FoundPost,
    FoundPosts, LinkPreview, MediaFile, MessageContent, MessageStatus, PostSearchLimits, PresenceEvent, PresenceStatus,
    Reaction, TextEntity,
};

pub const NOMBRE_PROPIO: &str = "Joan";

/// (id, título, tipo, no leídos, participantes (id, nombre), mensajes de historial)
type Chat = (&'static str, &'static str, ChatKind, u32, &'static [(&'static str, &'static str)], u32);

/// Los mismos chats que salen en los mockups (`docs/mockup/Main.dc.html`).
const CHATS: &[Chat] = &[
    ("1", "Ana García", ChatKind::Direct, 2, &[("ana", "Ana García")], 400),
    ("2", "Marc Puig", ChatKind::Direct, 0, &[("marc", "Marc Puig")], 60),
    ("3", "Mamá", ChatKind::Direct, 0, &[("mama", "Mamá")], 120),
    (
        "4",
        "Familia",
        ChatKind::Group,
        12,
        &[("mama", "Mamá"), ("rosa", "Tía Rosa"), ("pau", "Pau"), ("abuela", "Abuela Carmen")],
        250,
    ),
    (
        "5",
        "Equipo Backend",
        ChatKind::Group,
        3,
        &[("laura", "Laura Vidal"), ("sergi", "Sergi Mas"), ("nuria", "Núria Ferrer")],
        150,
    ),
    ("6", "Despliegues", ChatKind::Bot, 0, &[("bot", "Despliegues")], 40),
    ("7", "Noticias Tech", ChatKind::Channel, 0, &[("canal", "Noticias Tech")], 30),
    // Una sala (grupo de más de 50): ver `MIEMBROS_SALA`.
    (
        "8",
        "Rust en español",
        ChatKind::Group,
        7,
        &[("iker", "Iker Sola"), ("berta", "Berta Roig"), ("dani", "Dani Prat")],
        60,
    ),
];

/// Chats públicos que no se siguen (`search_public`); al seguirlos salen en la lista.
const PUBLICOS: &[Chat] = &[
    ("canal-1", "Rust al día", ChatKind::Channel, 0, &[("rustaldia", "Rust al día")], 40),
    (
        "canal-2",
        "Rust en español: noticias",
        ChatKind::Channel,
        0,
        &[("rustnoticias", "Rust en español: noticias")],
        25,
    ),
    ("canal-3", "Cocina fácil", ChatKind::Channel, 0, &[("cocinafacil", "Cocina fácil")], 60),
    ("canal-4", "Fotografía de montaña", ChatKind::Channel, 0, &[("fotomontana", "Fotografía de montaña")], 30),
    ("canal-5", "Rust GRATIS premium", ChatKind::Channel, 0, &[("rustgratis", "Rust GRATIS premium")], 5),
    ("grupo-1", "Rust principiantes", ChatKind::Group, 0, &[("rustprincipiantes", "Leo Ros"), ("eva", "Eva Pons")], 45),
    // Un bot al que aún no se ha escrito: sin mensajes.
    ("bot-1", "Rust Docs Bot", ChatKind::Bot, 0, &[("rust_docs_bot", "Rust Docs Bot")], 0),
    // Privado: no sale al buscar, solo con su enlace (`INVITACION`).
    (PRIVADO, "Excursión al Montseny", ChatKind::Group, 0, &[("nuria", "Núria Sala"), ("pol", "Pol Riera")], 20),
    ("persona-1", "Rustam Ortiz", ChatKind::Direct, 0, &[("rustam_ortiz", "Rustam Ortiz")], 0),
];

const PRIVADO: &str = "privado-1";
/// Enlaces de invitación de prueba: uno en el que se entra y otro en el que te tienen que aceptar.
pub const INVITACION: &str = "https://t.me/+zumbyPrueba";
pub const INVITACION_CON_PERMISO: &str = "https://t.me/+zumbyPermiso";

/// De qué chat es un enlace de invitación; `None`, si ha caducado.
pub fn invitacion(enlace: &str) -> Option<FoundChat> {
    let con_permiso = enlace == INVITACION_CON_PERMISO;
    if enlace != INVITACION && !con_permiso {
        return None;
    }
    let mut chat = resumen(buscar(PRIVADO)?);
    let dentro = sigue(PRIVADO) && !con_permiso;
    if !dentro {
        chat = ChatSummary { members: Some(14), read_only: true, ..ChatSummary::new("", chat.title, ChatKind::Group) };
    }
    chat.not_joined = !dentro;
    Some(FoundChat {
        chat,
        username: None,
        monthly_users: None,
        verified: false,
        suspicious: false,
        invite: (!dentro).then(|| enlace.into()),
        needs_approval: con_permiso,
        description: Some("Salida del domingo".into()),
    })
}

/// Entra con un enlace de invitación.
pub fn entrar_con(enlace: &str) -> Option<ChatSummary> {
    (enlace == INVITACION).then(|| seguir(PRIVADO)).flatten()
}

/// Seguidores de un canal.
fn seguidores(chat: &str) -> u32 {
    match chat {
        "canal-1" => 12_430,
        "canal-2" => 3_120,
        "canal-3" => 1_250_000,
        "canal-4" => 86_400,
        "canal-5" => 412,
        _ => SEGUIDORES,
    }
}

/// Los chats en los que está `texto` (o su usuario); sin texto, unos canales recomendados.
pub fn buscar_publicos(texto: &str) -> Vec<FoundChat> {
    let texto = texto.trim().trim_start_matches('@').to_lowercase();
    todos()
        .chain(PUBLICOS)
        .filter(|c| match texto.as_str() {
            "" => !sigue(c.0) && c.2 == ChatKind::Channel && c.0 != "canal-5",
            _ if c.0 == PRIVADO && !sigue(PRIVADO) => false,
            t => c.1.to_lowercase().contains(t) || c.4[0].0.contains(t),
        })
        .map(|c| FoundChat {
            chat: ChatSummary { not_joined: !sigue(c.0), ..resumen(c) },
            username: PUBLICOS.iter().any(|p| p.0 == c.0).then(|| c.4[0].0.into()),
            monthly_users: (c.2 == ChatKind::Bot).then_some(31_200),
            verified: c.0 == "canal-1",
            suspicious: c.0 == "canal-5",
            invite: None,
            needs_approval: false,
            description: None,
        })
        .collect()
}

/// Búsquedas gratis por palabras que da el servicio de pruebas.
const BUSQUEDAS: u32 = 3;
static BUSCADO: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Publicaciones de los canales con ese texto, como Telegram: por `#etiqueta`, sin límite; por
/// palabras, unas pocas búsquedas (repetir una no gasta). De 10 en 10.
pub fn buscar_publicaciones(texto: &str, desde: &str) -> FoundPosts {
    let texto = texto.trim().to_lowercase();
    let etiqueta = texto.strip_prefix('#');
    let mut buscado = BUSCADO.lock().unwrap();
    let repetida = buscado.contains(&texto);
    let quedan = BUSQUEDAS.saturating_sub(buscado.len() as u32);
    let limites = |remaining| Some(PostSearchLimits { daily: BUSQUEDAS, remaining, next_in: 0 });
    if texto.is_empty() {
        return FoundPosts { limits: limites(quedan), ..FoundPosts::default() };
    }
    let mut limits = None;
    if etiqueta.is_none() {
        if !repetida && quedan == 0 {
            return FoundPosts { limits: limites(0), exceeded: true, ..FoundPosts::default() };
        }
        if !repetida {
            buscado.push(texto.clone());
        }
        limits = limites(BUSQUEDAS - buscado.len() as u32);
    }
    drop(buscado);
    let busca = etiqueta.unwrap_or(&texto);
    let mut posts: Vec<FoundPost> = Vec::new();
    for c in todos().chain(PUBLICOS).filter(|c| c.2 == ChatKind::Channel) {
        let Some(chat) = buscar_publicos(c.1).into_iter().find(|e| e.chat.id == c.0) else { continue };
        let suyas = (1..=total(c.0)).filter_map(|n| del_historial(c.0, &n.to_string()));
        posts.extend(
            suyas
                .filter(|m| m.content.text().to_lowercase().contains(busca))
                .map(|message| FoundPost { chat: chat.clone(), message }),
        );
    }
    posts.sort_by_key(|p| std::cmp::Reverse(p.message.date));
    let desde: usize = desde.parse().unwrap_or(0);
    let next_offset = (posts.len() > desde + 10).then(|| (desde + 10).to_string());
    let posts = posts.into_iter().skip(desde).take(10).collect();
    FoundPosts { posts, next_offset, limits, exceeded: false }
}

/// Busca en los mensajes de tus chats, como si preguntara al servidor: 20 por página.
pub fn buscar_mensajes(texto: &str, chat: Option<&str>, desde: &str) -> FoundMessages {
    let texto = texto.trim().to_lowercase();
    if texto.is_empty() {
        return FoundMessages::default();
    }
    let mut messages: Vec<FoundMessage> = Vec::new();
    for c in todos().filter(|c| sigue(c.0) && chat.is_none_or(|x| x == c.0)) {
        let suyos = (1..=total(c.0)).map(|n| mensaje(c.0, n));
        let suyos = suyos.filter(|m| m.content.text().to_lowercase().contains(&texto));
        messages.extend(suyos.map(|message| FoundMessage { chat: resumen(c), message }));
    }
    messages.sort_by_key(|f| std::cmp::Reverse(f.message.date));
    let desde: usize = desde.parse().unwrap_or(0);
    let next_offset = (messages.len() > desde + 20).then(|| (desde + 20).to_string());
    FoundMessages { messages: messages.into_iter().skip(desde).take(20).collect(), next_offset }
}

/// ¿Está en la lista de chats?
fn sigue(chat: &str) -> bool {
    if PUBLICOS.iter().any(|c| c.0 == chat) {
        SEGUIDOS.lock().unwrap().iter().any(|c| c == chat)
    } else {
        !DEJADOS.lock().unwrap().iter().any(|c| c == chat)
    }
}

/// Mete un chat en la lista: al seguirlo o al escribirle por primera vez.
pub fn seguir(chat: &str) -> Option<ChatSummary> {
    let c = buscar(chat)?;
    DEJADOS.lock().unwrap().retain(|d| d != chat);
    if !sigue(chat) {
        SEGUIDOS.lock().unwrap().push(chat.into());
    }
    Some(resumen(c))
}

/// Está sin seguir (o sin haberle escrito).
pub fn es_nuevo(chat: &str) -> bool {
    buscar(chat).is_some() && !sigue(chat)
}

pub fn dejar(chat: String) {
    SEGUIDOS.lock().unwrap().retain(|c| *c != chat);
    DEJADOS.lock().unwrap().push(chat);
}

/// Participantes de la sala «Rust en español» (los demás grupos tienen los suyos y tú).
const MIEMBROS_SALA: u32 = 1340;

/// Chats de más (`--chats-extra N` o ZUMBY_FAKE_CHATS_EXTRA): "Contacto 1"…, más antiguos que
/// los de los mockups. Sirven para probar listas largas y chats sin historial guardado (el núcleo
/// solo baja al principio el de los 30 más recientes).
pub static CHATS_EXTRA: OnceLock<Vec<Chat>> = OnceLock::new();

/// Todos los chats: los de los mockups y los de más.
fn todos() -> impl Iterator<Item = &'static Chat> {
    CHATS.iter().chain(CHATS_EXTRA.get().into_iter().flatten())
}

fn buscar(chat: &str) -> Option<&'static Chat> {
    todos().chain(PUBLICOS).find(|c| c.0 == chat)
}

/// Reacciones de algunos mensajes del historial (en los grupos, de más gente).
fn reacciones_de(chat: &str, n: u32) -> Vec<Reaction> {
    let grupo = tipo(chat) == Some(ChatKind::Group);
    let r = |emoji: &str, count: u32, chosen: bool| Reaction { emoji: emoji.into(), count, chosen };
    if tipo(chat) == Some(ChatKind::Channel) {
        // Las de un canal son de mucha gente, y a veces de muchos tipos (no caben en una línea).
        let varias = ["❤️", "👍", "🔥", "🎉", "😂", "😮", "🙏", "👏", "🤔"];
        let cuantas = [2, 1, 0, 9, 3][n as usize % 5];
        return (0..cuantas)
            .map(|i| r(varias[i], (12_400 >> (i + n as usize % 4)) as u32, i == 1 && n.is_multiple_of(4)))
            .collect();
    }
    match n % 13 {
        3 => vec![r("👍", if grupo { 4 } else { 1 }, false)],
        8 => vec![r("❤️", 2, true), r("😂", if grupo { 3 } else { 1 }, false)],
        11 if grupo => vec![r("🔥", 12, false), r("🎉", 5, false), r("👍", 2, true)],
        _ => Vec::new(),
    }
}

/// Seguidores del canal.
const SEGUIDORES: u32 = 48_213;

/// Visualizaciones de una publicación del canal: las más antiguas tienen más.
pub fn vistas(chat: &str, id: &str) -> Option<u32> {
    let n: u32 = id.parse().ok()?;
    (tipo(chat) == Some(ChatKind::Channel)).then(|| 2_140 + total(chat).saturating_sub(n) * 1_737)
}

/// Chats silenciados (y hasta cuándo, si no es para siempre) y dejados en esta sesión.
pub static SILENCIADOS: Mutex<Vec<(String, Option<std::time::Instant>)>> = Mutex::new(Vec::new());
static DEJADOS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// De los `PUBLICOS`, los que se han seguido.
static SEGUIDOS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Tipo de un chat.
pub fn tipo(chat: &str) -> Option<ChatKind> {
    buscar(chat).map(|c| c.2)
}

pub fn titulo(chat: &str) -> Option<&'static str> {
    buscar(chat).map(|c| c.1)
}

/// Un mensaje del historial generado (ids de 1 al total del chat).
pub fn del_historial(chat: &str, id: &str) -> Option<ChatMessage> {
    if chat.contains('#') {
        return crate::comentarios::mensajes(chat).into_iter().find(|m| m.id == id);
    }
    let n: u32 = id.parse().ok()?;
    (buscar(chat).is_some() && (1..=total(chat)).contains(&n)).then(|| mensaje(chat, n))
}

/// Mensajes de más al final del chat con Ana (`--historial-extra`).
pub static HISTORIAL_EXTRA: OnceLock<u32> = OnceLock::new();

/// Mensajes del chat: los suyos y, en el de Ana, los de más. Las fechas se calculan con los
/// suyos (`mensaje`), así que los de siempre no cambian y los de más van detrás.
fn total(chat: &str) -> u32 {
    let base = buscar(chat).map_or(0, |c| c.5);
    if chat == "1" { base + HISTORIAL_EXTRA.get().copied().unwrap_or(0) } else { base }
}

/// Los chats de más acaban antes: "extra-i", i días antes que los de los mockups.
fn desfase(chat: &str) -> i64 {
    chat.strip_prefix("extra-").and_then(|n| n.parse::<i64>().ok()).map_or(0, |n| n * 86_400)
}

/// Prepara `n` chats de más.
pub fn crear_chats_extra(n: u32) {
    let chats = (1..=n)
        .map(|i| {
            let nombre: &'static str = Box::leak(format!("Contacto {i}").into_boxed_str());
            let id: &'static str = Box::leak(format!("extra-{i}").into_boxed_str());
            let participantes: &'static [(&'static str, &'static str)] = Box::leak(Box::new([(id, nombre)]));
            (id, nombre, ChatKind::Direct, 0, participantes, 30)
        })
        // Y uno sin ningún mensaje.
        .chain([("sin-mensajes", "Contacto sin mensajes", ChatKind::Direct, 0, &[] as &[_], 0)])
        .collect();
    let _ = CHATS_EXTRA.set(chats);
}

/// Carpeta con multimedia de prueba (`--medios`): `foto.png`, `sticker.webp`, `sticker.tgs`,
/// `sticker.webm`, `animacion.gif`, `nota.ogg`, `video.mp4` y `video-miniatura.png`. Sin ella, el historial es solo de texto.
pub static MEDIOS: OnceLock<PathBuf> = OnceLock::new();

/// Los últimos mensajes del chat con Ana, con `--medios`: un GIF como documento, foto, stickers
/// (WebP, TGS y WebM), nota de voz, vídeos (uno con miniatura, dos como las animaciones de Telegram) y
/// documento. Los ficheros no vienen descargados: se piden con `download_file` (el id es el
/// nombre del fichero dentro de la carpeta).
fn multimedia(n: u32) -> Option<MessageContent> {
    MEDIOS.get()?;
    let f = |id: &str, mime: &str, ancho, alto| MediaFile {
        id: id.into(),
        mime: Some(mime.into()),
        width: ancho,
        height: alto,
        ..MediaFile::default()
    };
    // Con `--historial-extra` hay más de 400: esos son de solo texto.
    Some(match 400_u32.checked_sub(n)? {
        15 => MessageContent::Poll(zumby_protocol::Poll {
            question: "¿Qué día quedamos para la cena de fin de año con toda la gente del trabajo?".into(),
            options: [("El viernes", 3), ("El sábado, que al día siguiente no hay que madrugar", 5), ("El domingo", 0)]
                .map(|(t, v)| zumby_protocol::PollOption { text: t.into(), votes: Some(v), ..Default::default() })
                .into(),
            multiple: true,
            can_vote: true,
            voters: 6,
            ..Default::default()
        }),
        14 => MessageContent::Contact {
            name: "Lucía Ferrer".into(),
            organization: Some("Taller Ferrer".into()),
            phones: vec!["+34 600 000 000".into()],
            emails: vec!["lucia@ejemplo.dev".into()],
        },
        // Enlaces con la imagen en grande: YouTube (se ve en Zumby), TikTok (vertical) y una web.
        13 => MessageContent::Text {
            text: FormattedText::plain("Jajaja pues esto te va a gustar: https://youtu.be/M7lc1UVf-VE?t=30"),
            preview: Some(Box::new(LinkPreview {
                url: "https://youtu.be/M7lc1UVf-VE?t=30".into(),
                site_name: Some("YouTube".into()),
                title: Some("Así eran los messengers de 2005".into()),
                description: Some("Un repaso a la mensajería de hace veinte años.".into()),
                image: Some(imagen("video-miniatura.png", 1280, 720)),
                large: true,
                video: true,
                duration: 728,
            })),
        },
        12 => MessageContent::Text {
            text: FormattedText::plain("https://www.tiktok.com/@zumby/video/1"),
            preview: Some(Box::new(LinkPreview {
                url: "https://www.tiktok.com/@zumby/video/1".into(),
                site_name: Some("TikTok".into()),
                title: Some("Zumbidos en la oficina".into()),
                image: Some(imagen("foto.png", 576, 1024)),
                large: true,
                video: true,
                ..LinkPreview::default()
            })),
        },
        11 => MessageContent::Text {
            text: FormattedText::plain("https://ejemplo.dev/noticia"),
            preview: Some(Box::new(LinkPreview {
                url: "https://ejemplo.dev/noticia".into(),
                title: Some("Una noticia con un título bastante largo que no cabe en una sola línea de la tarjeta".into()),
                description: Some("La descripción también es larga, para comprobar que se corta con puntos suspensivos y que la tarjeta no crece sin límite cuando la web manda un párrafo entero en sus metadatos, como hacen muchos periódicos.".into()),
                image: Some(imagen("foto.png", 960, 540)),
                large: true,
                ..LinkPreview::default()
            })),
        },
        // Un sticker de vídeo (VP9 con transparencia), sin miniatura.
        10 => MessageContent::Sticker {
            file: f("sticker.webm", "video/webm", Some(512), Some(512)),
            emoji: Some("🟣".into()),
        },
        9 => MessageContent::Document {
            file: MediaFile {
                file_name: Some("animacion.gif".into()),
                ..f("animacion.gif", "image/gif", Some(320), Some(180))
            },
            caption: FormattedText::default(),
        },
        8 => MessageContent::Photo {
            file: f("foto.png", "image/png", Some(960), Some(540)),
            caption: FormattedText::plain("Mira qué atardecer 🌅"),
        },
        6 => MessageContent::Sticker {
            file: f("sticker.webp", "image/webp", Some(512), Some(512)),
            emoji: Some("😺".into()),
        },
        // Un TGS sin miniatura (la app lo pinta en cuanto se descarga).
        7 => MessageContent::Sticker {
            file: f("sticker.tgs", "application/x-tgsticker", Some(512), Some(512)),
            emoji: Some("🔵".into()),
        },
        4 => MessageContent::Voice {
            file: MediaFile {
                waveform: Some((0..60).map(|i| ((i * 7) % 31) as u8).collect()),
                ..f("nota.ogg", "audio/ogg", None, None)
            },
            duration: 3,
        },
        // Animaciones como las de Telegram (GIF convertidos a MP4): una con la miniatura en
        // MP4 y otra sin miniatura (la app saca un fotograma del vídeo).
        5 => MessageContent::Video {
            file: MediaFile {
                thumbnail_id: Some("video.mp4".into()),
                ..f("video.mp4", "video/mp4", Some(1280), Some(720))
            },
            caption: FormattedText::plain("Animación con miniatura en MP4"),
            duration: 12,
            round: false,
            animation: true,
        },
        3 => MessageContent::Video {
            file: MediaFile { size: Some(4_700_000), ..f("video.mp4", "video/mp4", Some(1280), Some(720)) },
            caption: FormattedText::plain("Animación sin miniatura"),
            duration: 12,
            round: false,
            animation: true,
        },
        2 => MessageContent::Video {
            file: MediaFile {
                thumbnail_id: Some("video-miniatura.png".into()),
                ..f("video.mp4", "video/mp4", Some(1280), Some(720))
            },
            caption: FormattedText::default(),
            duration: 12,
            round: false,
            animation: false,
        },
        1 => MessageContent::Document {
            file: MediaFile {
                file_name: Some("presupuesto.pdf".into()),
                size: Some(245_760),
                ..f("foto.png", "application/pdf", None, None)
            },
            caption: FormattedText::default(),
        },
        _ => return None,
    })
}

/// Una hora antes de arrancar: ahí acaba el historial.
fn base() -> i64 {
    static BASE: OnceLock<i64> = OnceLock::new();
    *BASE.get_or_init(|| SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) - 3600)
}

pub fn chats() -> Vec<ChatSummary> {
    todos().chain(PUBLICOS).filter(|c| sigue(c.0)).map(resumen).collect()
}

fn resumen(&(id, titulo, tipo, no_leidos, participantes, _): &Chat) -> ChatSummary {
    let ultimo = (total(id) > 0).then(|| mensaje(id, total(id)));
    ChatSummary {
        id: id.into(),
        title: titulo.into(),
        kind: tipo,
        unread: no_leidos,
        last_message: ultimo.as_ref().map(|u| u.content.text().chars().take(100).collect()),
        last_activity: ultimo.map(|u| u.date),
        // Para ver los dos pies: los chats individuales, de extremo a extremo.
        encryption: Some(if tipo == ChatKind::Direct {
            zumby_protocol::Encryption::EndToEnd
        } else {
            zumby_protocol::Encryption::ClientServer
        }),
        muted: SILENCIADOS.lock().unwrap().iter().any(|(s, _)| s == id),
        // Los grupos, con el número que da `get_chat_info` (los participantes y tú); el
        // canal, uno grande.
        members: match tipo {
            ChatKind::Group if id == "8" => Some(MIEMBROS_SALA),
            ChatKind::Group if id == "grupo-1" => Some(5_840),
            ChatKind::Group => Some(participantes.len() as u32 + 1),
            ChatKind::Channel => Some(seguidores(id)),
            _ => None,
        },
        // En el canal no puedes escribir (no eres administrador).
        // Ni en un grupo en el que no has entrado.
        read_only: tipo == ChatKind::Channel || (tipo == ChatKind::Group && !sigue(id)),
        not_joined: false,
        comments: false,
        photo: crate::fotos::de(id),
    }
}

/// Los `limite` mensajes anteriores a `antes` (o los últimos), en orden cronológico.
pub fn historial(chat: &str, antes: Option<&str>, alrededor: Option<&str>, limite: u32) -> Vec<ChatMessage> {
    if chat.contains('#') {
        let hasta = antes.and_then(|a| a.parse::<u64>().ok()).unwrap_or(u64::MAX);
        let mut suyos = crate::comentarios::mensajes(chat);
        suyos.retain(|m| m.id.parse::<u64>().is_ok_and(|n| n < hasta));
        return suyos.split_off(suyos.len().saturating_sub(limite as usize));
    }
    if buscar(chat).is_none() {
        return Vec::new();
    }
    let total = total(chat);
    if let Some(n) = alrededor {
        let Some(n) = n.parse::<u32>().ok().filter(|n| (1..=total).contains(n)) else { return Vec::new() };
        let inicio = n.saturating_sub(limite / 2).max(1);
        return (inicio..=(inicio + limite - 1).min(total)).map(|n| mensaje(chat, n)).collect();
    }
    let fin = match antes {
        // Los ids del historial son números del 1 al total; uno nuevo (mayor) pide desde el final.
        Some(id) => id.parse::<u32>().map_or(total, |n| n.saturating_sub(1).min(total)),
        None => total,
    };
    let inicio = fin.saturating_sub(limite) + 1;
    (inicio..=fin).map(|n| mensaje(chat, n)).collect()
}

/// Participantes de un grupo (contigo).
pub fn info(chat: &str) -> zumby_protocol::ChatInfo {
    let Some(&(_, _, tipo, _, participantes, _)) = buscar(chat) else { return Default::default() };
    if tipo == ChatKind::Direct && chat == "1" {
        // Como en el mockup de la conversación.
        return zumby_protocol::ChatInfo {
            description: Some("De vuelta de Lisboa. ¡Tengo fotos!".into()),
            ..Default::default()
        };
    }
    if chat == crate::bot::CHAT {
        return crate::bot::info();
    }
    if tipo == ChatKind::Channel {
        return zumby_protocol::ChatInfo {
            member_count: Some(seguidores(chat)),
            description: Some(match chat {
                "7" => "La actualidad de la tecnología, sin ruido.".into(),
                _ => "Un canal público de prueba.".into(),
            }),
            link: Some(match chat {
                "7" => "https://ejemplo.dev/noticiastech".into(),
                _ => format!("https://ejemplo.dev/{}", participantes[0].0),
            }),
            ..Default::default()
        };
    }
    if tipo != ChatKind::Group {
        return Default::default();
    }
    let mut members: Vec<_> = participantes
        .iter()
        .map(|(id, nombre)| zumby_protocol::ChatMemberInfo {
            id: (*id).into(),
            name: (*nombre).into(),
            is_self: false,
            photo: crate::fotos::de(nombre),
        })
        .collect();
    members.push(zumby_protocol::ChatMemberInfo {
        id: "yo".into(),
        name: NOMBRE_PROPIO.into(),
        is_self: true,
        photo: None,
    });
    let total = if chat == "8" { MIEMBROS_SALA } else { members.len() as u32 };
    zumby_protocol::ChatInfo {
        member_count: Some(total),
        members,
        description: Some("Grupo de prueba".into()),
        // La sala la has creado tú.
        is_owner: chat == "8",
        // En el del trabajo está el bot de los despliegues.
        group_bots: if chat == "5" { crate::bot::info().bot.into_iter().collect() } else { Vec::new() },
        ..Default::default()
    }
}

/// En los canales no; en los grupos se puede elegir si son anónimas (como en Telegram) y en los
/// demás no lo son (como en Signal).
pub fn encuestas(chat: &str) -> Option<zumby_protocol::PollLimits> {
    use zumby_protocol::PollAnonymity::{Never, Optional};
    let tipo = tipo(chat).filter(|t| *t != ChatKind::Channel)?;
    Some(zumby_protocol::PollLimits {
        options: 10,
        question_length: 255,
        option_length: 100,
        anonymity: if tipo == ChatKind::Group { Optional } else { Never },
    })
}

pub fn agenda() -> Vec<zumby_protocol::ContactCard> {
    let personas = CHATS.iter().filter(|c| c.2 == ChatKind::Direct).map(|c| c.1);
    let mas = ["Lucía Ferrer", "Òscar Riera", "Zoe Martín", "Bruno Sala", "Carla Pons"];
    personas
        .chain(mas)
        .zip(1..)
        .map(|(nombre, i)| zumby_protocol::ContactCard {
            id: Some(CHATS.iter().find(|c| c.1 == nombre).map_or_else(|| format!("c{i}"), |c| c.0.into())),
            name: nombre.into(),
            phones: vec![format!("+34 600 000 0{i:02}")],
            ..Default::default()
        })
        .collect()
}

/// Quién contesta cuando escribes en un chat: el contacto o, en un grupo, los dos primeros
/// (para probar "X e Y están escribiendo"). En los canales y bots, nadie.
pub fn quien_contesta(chat: &str) -> Vec<(&'static str, &'static str)> {
    if chat.contains('#') {
        return vec![("laura", "Laura")];
    }
    let Some((_, _, tipo, _, participantes, _)) = buscar(chat) else { return Vec::new() };
    match tipo {
        ChatKind::Direct => participantes.iter().take(1).copied().collect(),
        ChatKind::Group => participantes.iter().take(2).copied().collect(),
        ChatKind::Bot | ChatKind::Channel => Vec::new(),
    }
}

/// Lo que contesta el contacto. A un zumbido, otro zumbido.
pub fn respuesta(recibido: &str) -> FormattedText {
    let limpio: String = recibido.chars().filter(|c| !c.is_whitespace() && *c != '\u{FE0F}').collect();
    if limpio == "\u{1F4F3}" {
        return FormattedText::plain("📳");
    }
    const RESPUESTAS: &[&str] = &[
        "¡Jajaja! 😂",
        "Vale, me parece bien 👍",
        "¿En serio? 😮",
        "Ahora no puedo, te digo luego",
        "Perfecto, nos vemos ahí",
        "😍😍",
    ];
    let indice = recibido.chars().map(|c| c as usize).sum::<usize>() % RESPUESTAS.len();
    FormattedText::plain(RESPUESTAS[indice])
}

/// El mensaje espontáneo número `n`: (chat, id del autor, nombre, texto). Uno de cada seis es
/// un zumbido de Ana (para probar que abre la conversación).
/// Presencia de los contactos al dar la lista: Ana en línea, Marc visto hace 7 min, Mamá
/// «recientemente» y, de los de más, uno de cada tipo por turnos (algunos, desconocida).
pub fn presencias() -> Vec<PresenceEvent> {
    let ahora = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let mut v = vec![
        PresenceEvent { chat_id: "1".into(), status: PresenceStatus::Online { expires: Some(ahora + 300) } },
        PresenceEvent { chat_id: "2".into(), status: PresenceStatus::Offline { last_seen: Some(ahora - 7 * 60) } },
        PresenceEvent { chat_id: "3".into(), status: PresenceStatus::Recently },
    ];
    let extra = CHATS_EXTRA.get().map(Vec::as_slice).unwrap_or_default();
    for (i, c) in extra.iter().enumerate() {
        let status = match i % 5 {
            0 => PresenceStatus::Online { expires: Some(ahora + 300) },
            1 => PresenceStatus::Offline { last_seen: Some(ahora - 3 * 3600) },
            2 => PresenceStatus::LastWeek,
            3 => PresenceStatus::LastMonth,
            _ => continue,
        };
        v.push(PresenceEvent { chat_id: c.0.into(), status });
    }
    v
}

pub fn espontaneo(n: u64) -> (&'static str, &'static str, &'static str, &'static str) {
    // Cada vez un chat distinto: individuales, grupos, el bot y el canal (que no debe avisar), un
    // zumbido de Ana y otro de Pau en Familia.
    const RONDA: &[(&str, &str, &str, &str)] = &[
        ("1", "ana", "Ana García", "¿Estás por aquí?"),
        ("4", "rosa", "Tía Rosa", "¿Quién trae el postre el domingo? 🍰"),
        ("5", "laura", "Laura Vidal", "El deploy en PREPRO ha ido bien ✅"),
        // Zumbido en un grupo: solo la línea, salvo con «Temblar también en grupos».
        ("4", "pau", "Pau", "📳"),
        ("2", "marc", "Marc Puig", "¿Has visto el partido? ⚽"),
        ("3", "mama", "Mamá", "¿Vienes a cenar el viernes?"),
        ("1", "ana", "Ana García", "📳"),
        ("5", "sergi", "Sergi Mas", "¿Alguien me revisa el PR antes de las seis?"),
        ("6", "bot", "Despliegues", "Despliegue #482 terminado en 3 min"),
        ("4", "abuela", "Abuela Carmen", "Os he hecho croquetas 😋"),
        ("7", "canal", "Noticias Tech", "Ya está aquí la nueva versión de Rust"),
        ("2", "marc", "Marc Puig", "Te paso las fotos luego 📸"),
        ("5", "nuria", "Núria Ferrer", "Mañana hay daily a las 9:30"),
    ];
    RONDA[n as usize % RONDA.len()]
}

// ───────────────────────────── Historial generado ─────────────────────────────

/// Construye un texto a partir de tramos `(texto, estilo)`, con los desplazamientos en UTF-16
/// como lo haría un módulo real.
fn tramos(partes: &[(&str, Option<EntityKind>)]) -> FormattedText {
    let mut texto = String::new();
    let mut entidades = Vec::new();
    for (parte, estilo) in partes {
        let offset = texto.encode_utf16().count() as u32;
        texto.push_str(parte);
        if let Some(kind) = estilo {
            entidades.push(TextEntity { offset, length: parte.encode_utf16().count() as u32, kind: kind.clone() });
        }
    }
    FormattedText { text: texto, entities: entidades }
}

/// Plantillas: (es propio, texto). Se recorren en orden a lo largo del historial.
fn plantilla(n: usize) -> (bool, FormattedText) {
    use EntityKind::*;
    let p = FormattedText::plain;
    let todas: [(bool, FormattedText); 16] = [
        (false, p("Ya estoy de vuelta de Lisboa 🇵🇹✈️")),
        (false, p("¿Café mañana por la mañana? ☕")),
        (true, p("¡Claro! A las 10 en el sitio de siempre 👍🏽")),
        (
            true,
            tramos(&[
                ("Por cierto, estoy haciendo un ", None),
                ("cliente tipo messenger", Some(Bold)),
                (" para WhatsApp y Telegram 😎", None),
            ]),
        ),
        (false, p("Jajaja qué nostalgia 😂😂 ¿Tendrá zumbidos?")),
        (
            true,
            tramos(&[
                ("Mira esto: ", None),
                ("cómo construir un cliente ligero", Some(TextUrl { url: "https://blog.ejemplo.dev/clientes".into() })),
            ]),
        ),
        (
            false,
            tramos(&[
                ("Mañana ", None),
                ("sin falta", Some(Italic)),
                (" a las 10 (", None),
                ("no a las 9:30", Some(Strikethrough)),
                (") y trae el cable ", None),
                ("USB-C", Some(Code)),
            ]),
        ),
        (false, p("👨‍👩‍👧‍👦 Comida familiar el domingo en casa de la abuela")),
        (false, p("📳")),
        (true, p("Perdona, estaba en la ducha jaja 🚿")),
        (true, p("😀")),
        (false, p("❤️🔥✨")),
        (
            true,
            tramos(&[
                ("¿Has visto el ", None),
                ("subrayado", Some(Underline)),
                (" y la ", None),
                ("negrita", Some(Bold)),
                ("?", None),
            ]),
        ),
        (
            false,
            p(
                "Este es un mensaje largo para comprobar cómo se reparten las líneas cuando el texto no cabe en el ancho de la ventana. Incluye acentos (áéíóú, ñ, ü), signos de apertura ¿¡ y algún emoji en medio 🙂.",
            ),
        ),
        (false, p("Banderas y nuevos: 🇪🇸 🇫🇷 🇯🇵 🏳️‍🌈 👩🏻‍💻 🧑🏿‍🚀 🫠 🪿")),
        (true, p("Vale, hablamos luego 👋")),
    ];
    let (propio, texto) = &todas[n % todas.len()];
    (*propio, texto.clone())
}

/// Un texto del historial **inventado**, con una vista previa de ejemplo si lleva un enlace (esas
/// webs no existen). La de los mensajes que se envían es de verdad (`zumby-previas`). La imagen,
/// solo con `--medios`.
fn con_previa_de_ejemplo(texto: FormattedText) -> MessageContent {
    let url = texto.entities.iter().find_map(|e| match &e.kind {
        EntityKind::TextUrl { url } => Some(url.clone()),
        _ => None,
    });
    let preview = url.map(|url| {
        Box::new(LinkPreview {
            url,
            title: Some("Cómo construir un cliente de mensajería ligero".into()),
            description: Some("Arquitectura por procesos, webviews y cómo mantener la memoria a raya.".into()),
            image: MEDIOS.get().map(|_| imagen("foto.png", 960, 540)),
            ..LinkPreview::default()
        })
    });
    MessageContent::Text { text: texto, preview }
}

fn imagen(id: &str, ancho: u32, alto: u32) -> MediaFile {
    MediaFile {
        id: id.into(),
        mime: Some("image/png".into()),
        width: Some(ancho),
        height: Some(alto),
        ..MediaFile::default()
    }
}

/// Con `--medios`, el canal y la sala tienen un álbum: las fotos de la 2 a la 6 (o la 1 a la 3)
/// contando desde el final. Devuelve cuál es del álbum, desde 0.
fn en_album(chat: &str, n: u32) -> Option<u32> {
    MEDIOS.get()?;
    let (desde, hasta) = match chat {
        "7" => (2, 6),
        "8" => (1, 3),
        _ => return None,
    };
    let final_ = total(chat).checked_sub(n)?;
    (desde..=hasta).contains(&final_).then(|| hasta - final_)
}

/// La foto (o el vídeo) número `i` de un álbum; el pie, en la primera.
fn foto_de_album(i: u32) -> MessageContent {
    let caption =
        FormattedText::plain(if i == 0 { "Las mejores fotos de la feria de este fin de semana 📸" } else { "" });
    let (ancho, alto) = [(960, 540), (540, 960), (800, 800), (1280, 720), (960, 700)][i as usize % 5];
    if i == 3 {
        let file = MediaFile {
            thumbnail_id: Some("video-miniatura.png".into()),
            mime: Some("video/mp4".into()),
            ..imagen("video.mp4", 1280, 720)
        };
        return MessageContent::Video { file, caption, duration: 12, round: false, animation: false };
    }
    MessageContent::Photo { file: imagen("foto.png", ancho, alto), caption }
}

/// Las últimas publicaciones del canal, como en el mockup (0 es la última).
fn publicacion(desde_el_final: u32) -> Option<MessageContent> {
    Some(match desde_el_final {
        0 => {
            let text = tramos(&[
                ("Consejo del día:", Some(EntityKind::Bold)),
                (
                    " activa la verificación en dos pasos en todas tus cuentas de mensajería. Te explicamos cómo hacerlo en dos minutos.",
                    None,
                ),
            ]);
            let preview = Some(Box::new(LinkPreview {
                url: "https://noticiastech.ejemplo.dev/dos-pasos".into(),
                site_name: Some("noticiastech.ejemplo.dev".into()),
                title: Some("Verificación en dos pasos, paso a paso".into()),
                image: MEDIOS.get().map(|_| imagen("foto.png", 96, 96)),
                ..LinkPreview::default()
            }));
            MessageContent::Text { text, preview }
        }
        1 if MEDIOS.get().is_some() => MessageContent::Photo {
            file: imagen("foto.png", 960, 540),
            caption: FormattedText::plain(
                "Resumen de la semana: nuevos portátiles con más batería, una actualización importante de seguridad y la feria de videojuegos de este fin de semana.",
            ),
        },
        n => foto_de_album(en_album("7", total("7") - n)?),
    })
}

/// El mensaje número `n` (de 1 a total) del chat.
fn mensaje(chat: &str, n: u32) -> ChatMessage {
    let &(_, _, tipo, _, participantes, total) = buscar(chat).expect("chat conocido");
    let (mut propio, texto) = plantilla(n as usize + chat.len());
    if matches!(tipo, ChatKind::Channel | ChatKind::Bot) {
        propio = false;
    }
    let (autor_id, autor) = if propio {
        ("yo", NOMBRE_PROPIO)
    } else {
        participantes[(n as usize * 7 + n as usize / 3) % participantes.len()]
    };
    // El final de la conversación con el bot, como en el mockup.
    if chat == crate::bot::CHAT && n + 1 >= total {
        let m = ChatMessage {
            id: n.to_string(),
            date: base() - i64::from(total - n) * 5,
            ..crate::bot::del_historial(n == total)
        };
        return m;
    }
    // Entre 1 y 14 minutos entre mensajes, y una pausa de un día cada 40.
    let separacion: i64 = (1..=n as i64).map(|i| 60 * (1 + i * 37 % 14) + if i % 40 == 0 { 86_400 } else { 0 }).sum();
    let todo: i64 = (1..=total as i64).map(|i| 60 * (1 + i * 37 % 14) + if i % 40 == 0 { 86_400 } else { 0 }).sum();
    let album = en_album(chat, n);
    let reenviado = tipo == ChatKind::Group && !chat.contains('#') && total - n == 2;
    // Todas las de un álbum llevan la misma fecha.
    let fecha = base() - (todo - separacion) - desfase(chat);
    let fecha = if album.is_some() { base() - 600 } else { fecha };
    ChatMessage {
        id: n.to_string(),
        chat_id: chat.into(),
        sender_id: autor_id.into(),
        sender_name: Some(autor.into()),
        outgoing: propio,
        date: fecha,
        edit_date: None,
        // De vez en cuando, una respuesta a un mensaje de un poco antes.
        reply_to: (n % 9 == 4 && n > 3).then(|| (n - 3).to_string()),
        // En los grupos, alguno reenviado.
        forwarded: reenviado,
        forwarded_from: reenviado.then(|| "Noticias Tech".into()),
        status: propio.then_some(MessageStatus::Read),
        reactions: reacciones_de(chat, n),
        views: vistas(chat, &n.to_string()),
        comments: crate::comentarios::cuantos(chat, &n.to_string()),
        album: album.map(|_| format!("album-{chat}")),
        buttons: Vec::new(),
        content: (match chat {
            "1" => multimedia(n),
            "7" => publicacion(total - n),
            _ if album.is_some() => album.map(foto_de_album),
            _ => None,
        })
        .unwrap_or_else(|| con_previa_de_ejemplo(texto)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paginas_del_historial() {
        let ultimos = historial("1", None, None, 50);
        assert_eq!((ultimos.len(), ultimos[0].id.as_str(), ultimos[49].id.as_str()), (50, "351", "400"));
        let anteriores = historial("1", Some("351"), None, 50);
        assert_eq!((anteriores[0].id.as_str(), anteriores[49].id.as_str()), ("301", "350"));
        assert_eq!(historial("1", Some("3"), None, 50).len(), 2);
        assert!(historial("1", Some("1"), None, 50).is_empty());
        assert!(historial("no-existe", None, None, 50).is_empty());
        // En orden y con la fecha creciente.
        assert!(ultimos.windows(2).all(|p| p[0].date < p[1].date));
        assert!(ultimos[49].date <= base());
    }
}
