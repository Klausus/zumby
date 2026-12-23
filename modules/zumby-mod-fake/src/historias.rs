//! Estados de prueba (como en `docs/mockup/Estados.dc.html`): con `--medios`, fotos y un vídeo; sin
//! multimedia, de texto. Los vistos y las reacciones duran lo que dure el proceso.

use std::sync::Mutex;

use zumby_protocol::{ChatKind, ChatStories, FormattedText, MediaFile, Story, StoryContent, StoryItem};

use crate::datos::{MEDIOS, NOMBRE_PROPIO};

/// Quien no tiene chat en la lista, y no se puede contestar.
const OCULTO: &str = "pedro";
pub const PROPIO: &str = "yo";

struct Autor {
    chat: &'static str,
    nombre: &'static str,
    tipo: ChatKind,
    /// Hace cuántos minutos publicó cada uno (el más antiguo, primero).
    hace: &'static [i64],
    /// Ya se vieron antes de arrancar.
    vistos: bool,
}

const AUTORES: &[Autor] = &[
    Autor { chat: PROPIO, nombre: NOMBRE_PROPIO, tipo: ChatKind::Direct, hace: &[180], vistos: true },
    Autor { chat: "1", nombre: "Ana García", tipo: ChatKind::Direct, hace: &[95, 48, 20], vistos: false },
    Autor { chat: "2", nombre: "Marc Puig", tipo: ChatKind::Direct, hace: &[150, 120], vistos: false },
    Autor { chat: "7", nombre: "Noticias Tech", tipo: ChatKind::Channel, hace: &[240], vistos: false },
    Autor { chat: "3", nombre: "Mamá", tipo: ChatKind::Direct, hace: &[900, 840], vistos: true },
    Autor { chat: OCULTO, nombre: "Pedro Sanz", tipo: ChatKind::Direct, hace: &[300], vistos: false },
];

/// (chat, id) de los vistos.
static VISTOS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static REACCIONES: Mutex<Vec<(String, String, String)>> = Mutex::new(Vec::new());

fn resumen(a: &Autor) -> ChatStories {
    let ahora = crate::ahora();
    let vistos = VISTOS.lock().unwrap_or_else(|e| e.into_inner());
    let stories = a.hace.iter().enumerate().map(|(i, minutos)| {
        let id = (i + 1).to_string();
        let seen = a.vistos || vistos.iter().any(|(c, v)| c == a.chat && *v == id);
        StoryItem { id, date: ahora - minutos * 60, seen }
    });
    ChatStories {
        chat_id: a.chat.into(),
        title: a.nombre.into(),
        kind: a.tipo,
        is_self: a.chat == PROPIO,
        hidden: a.chat == OCULTO,
        stories: stories.collect(),
    }
}

pub fn todas() -> Vec<ChatStories> {
    AUTORES.iter().map(resumen).collect()
}

pub fn de(chat: &str) -> Option<ChatStories> {
    AUTORES.iter().find(|a| a.chat == chat).map(resumen)
}

pub fn ver(chat: &str, id: &str) {
    let mut vistos = VISTOS.lock().unwrap_or_else(|e| e.into_inner());
    let clave = (chat.to_string(), id.to_string());
    if !vistos.contains(&clave) {
        vistos.push(clave);
    }
}

pub fn reaccionar(chat: &str, id: &str, emoji: Option<&str>) {
    let mut reacciones = REACCIONES.lock().unwrap_or_else(|e| e.into_inner());
    reacciones.retain(|(c, i, _)| c != chat || i != id);
    if let Some(e) = emoji {
        reacciones.push((chat.into(), id.into(), e.into()));
    }
}

pub fn una(chat: &str, id: &str) -> Option<Story> {
    let autor = AUTORES.iter().find(|a| a.chat == chat)?;
    let item = resumen(autor).stories.into_iter().find(|s| s.id == id)?;
    let fichero = |id: &str, mime: &str, w, h| MediaFile {
        id: id.into(),
        mime: Some(mime.into()),
        width: Some(w),
        height: Some(h),
        ..MediaFile::default()
    };
    let texto = |t: &str, fondo| StoryContent::Text { text: t.into(), background: Some(fondo) };
    let medios = MEDIOS.get().is_some();
    let (content, pie) = match (chat, id) {
        ("1", "2") if medios => {
            (StoryContent::Video { file: fichero("video.mp4", "video/mp4", 1280, 720), duration: 12 }, "En directo")
        }
        ("1", "3") | (PROPIO, _) | ("7", _) if medios => {
            (StoryContent::Photo { file: fichero("foto.png", "image/png", 1280, 720) }, "Último día en Lisboa")
        }
        ("3", "1") => (StoryContent::Unsupported, ""),
        ("1", _) => (texto("¡Buenos días desde Lisboa! ☀️", 0x7a_3b_62), ""),
        ("2", _) => (texto("Hoy toca montaña 🏔️\nVuelvo el lunes", 0x1a_4a_7a), ""),
        _ => (texto("Un estado de texto", 0x2a_7a_37), ""),
    };
    let propio = chat == PROPIO;
    let elegida = REACCIONES.lock().unwrap_or_else(|e| e.into_inner());
    Some(Story {
        id: item.id,
        date: item.date,
        content,
        caption: FormattedText::plain(pie),
        can_reply: autor.tipo == ChatKind::Direct && !propio,
        reactions: if propio { Vec::new() } else { ["❤", "👍", "🔥", "😁"].map(String::from).to_vec() },
        chosen_reaction: elegida.iter().find(|(c, i, _)| c == chat && i == id).map(|r| r.2.clone()),
        views: propio.then_some(14),
    })
}
