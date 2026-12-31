//! Estados de prueba (como en `docs/mockup/Estados.dc.html`): con `--medios`, fotos y un vídeo; sin
//! multimedia, de texto. Los vistos y las reacciones duran lo que dure el proceso.

use std::sync::Mutex;

use zumby_protocol::{
    ChatKind, ChatStories, FormattedText, MediaFile, PostStoryParams, Story, StoryContent, StoryItem, StoryPermission,
    StoryViewer, StoryViewers,
};

use crate::datos::{MEDIOS, NOMBRE_PROPIO};

/// Quien no tiene chat en la lista, y no se puede contestar.
const OCULTO: &str = "pedro";
pub const PROPIO: &str = "yo";
/// No es un contacto (sale en «Descubrir»): sus estados solo se ven desde su conversación.
const SIN_SEGUIR: &str = "persona-1";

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
    Autor { chat: SIN_SEGUIR, nombre: "Rustam Ortiz", tipo: ChatKind::Direct, hace: &[60, 30], vistos: false },
    Autor { chat: OCULTO, nombre: "Pedro Sanz", tipo: ChatKind::Direct, hace: &[300], vistos: false },
];

/// (chat, id) de los vistos.
static VISTOS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
/// Los tuyos publicados en esta sesión: (id, fecha, lo que se mandó).
static PUBLICADOS: Mutex<Vec<(String, i64, PostStoryParams)>> = Mutex::new(Vec::new());
/// Los tuyos eliminados.
static ELIMINADOS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// (chat, oculto): lo cambiado en esta sesión.
static OCULTOS: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());
static REACCIONES: Mutex<Vec<(String, String, String)>> = Mutex::new(Vec::new());

fn resumen(a: &Autor) -> ChatStories {
    let ahora = crate::ahora();
    let vistos = VISTOS.lock().unwrap_or_else(|e| e.into_inner());
    let stories = a.hace.iter().enumerate().map(|(i, minutos)| {
        let id = (i + 1).to_string();
        let seen = a.vistos || vistos.iter().any(|(c, v)| c == a.chat && *v == id);
        StoryItem { id, date: ahora - minutos * 60, seen }
    });
    let mut stories: Vec<StoryItem> = stories.collect();
    if a.chat == PROPIO {
        let publicados = PUBLICADOS.lock().unwrap_or_else(|e| e.into_inner());
        stories.extend(publicados.iter().map(|(id, date, _)| StoryItem { id: id.clone(), date: *date, seen: true }));
        let eliminados = ELIMINADOS.lock().unwrap_or_else(|e| e.into_inner());
        stories.retain(|s| !eliminados.contains(&s.id));
    }
    let ocultos = OCULTOS.lock().unwrap_or_else(|e| e.into_inner());
    let oculto = ocultos.iter().rev().find(|(c, _)| c == a.chat).map(|(_, si)| *si);
    ChatStories {
        chat_id: a.chat.into(),
        title: a.nombre.into(),
        kind: a.tipo,
        is_self: a.chat == PROPIO,
        hidden: oculto.unwrap_or(a.chat == OCULTO),
        unlisted: a.chat == SIN_SEGUIR,
        stories,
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

/// Con `ZUMBY_FAKE_ESTADOS_COMO_SIGNAL=1`, quién los ve lo decide el móvil y los vídeos son cortos.
pub fn permiso() -> StoryPermission {
    let como_signal = std::env::var_os("ZUMBY_FAKE_ESTADOS_COMO_SIGNAL").is_some();
    StoryPermission {
        allowed: true,
        reason: None,
        caption_max: Some(200),
        audience: como_signal.then(|| "Tus contactos de Signal, menos 3 (24)".into()),
        h264: como_signal,
        video_max: como_signal.then_some(30),
    }
}

pub fn publicar(p: PostStoryParams) {
    let mut publicados = PUBLICADOS.lock().unwrap_or_else(|e| e.into_inner());
    let id = (100 + publicados.len()).to_string();
    eprintln!("[mod-fake] estado {id} para {:?}, con {:?}", p.audience, p.people);
    publicados.push((id, crate::ahora(), p));
}

/// La ruta de un estado publicado, por su id de fichero.
pub fn publicado(fichero: &str) -> Option<String> {
    let id = fichero.strip_prefix("publicado-")?;
    let publicados = PUBLICADOS.lock().unwrap_or_else(|e| e.into_inner());
    publicados.iter().find(|(i, ..)| i == id).map(|(_, _, p)| p.path.clone())
}

pub fn eliminar(chat: &str, id: &str) -> bool {
    let suyo = chat == PROPIO && una(chat, id).is_some();
    if suyo {
        ELIMINADOS.lock().unwrap_or_else(|e| e.into_inner()).push(id.into());
    }
    suyo
}

pub fn ocultar(chat: &str, si: bool) {
    OCULTOS.lock().unwrap_or_else(|e| e.into_inner()).push((chat.into(), si));
}

/// De 10 en 10: el primero de la sesión lo ven 14 personas; los recién publicados, nadie.
pub fn espectadores(id: &str, desde: &str) -> StoryViewers {
    const NOMBRES: [&str; 7] =
        ["Ana García", "Marc Puig", "Mamá", "Laura Vidal", "Pedro Sanz", "Núria Ferrer", "Sergio Mora"];
    let total: usize = if id == "1" { 14 } else { 0 };
    let desde = desde.parse().unwrap_or(0).min(total);
    let hasta = (desde + 10).min(total);
    let viewers = (desde..hasta).map(|i| StoryViewer {
        name: if i < 7 { NOMBRES[i].into() } else { format!("{} {}", NOMBRES[i - 7], i) },
        date: crate::ahora() - 600 * (i as i64 + 1),
        reaction: (i % 5 == 0).then(|| "❤".into()),
    });
    StoryViewers {
        total: total as u32,
        viewers: viewers.collect(),
        next_offset: if hasta < total { hasta.to_string() } else { String::new() },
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
    let publicados = PUBLICADOS.lock().unwrap_or_else(|e| e.into_inner());
    let publicado = publicados.iter().find(|(i, ..)| chat == PROPIO && i == id).map(|(_, _, p)| p.clone());
    drop(publicados);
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
    let (content, pie) = match &publicado {
        Some(p) if p.video => {
            let file = fichero(&format!("publicado-{id}"), "video/mp4", 720, 1280);
            (StoryContent::Video { file, duration: p.duration_ms.div_ceil(1000) }, p.caption.text.as_str())
        }
        Some(p) => {
            let file = fichero(&format!("publicado-{id}"), "image/jpeg", 1080, 1920);
            (StoryContent::Photo { file }, p.caption.text.as_str())
        }
        None => (content, pie),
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
        views: propio.then_some(if publicado.is_some() { 0 } else { 14 }),
        can_see_viewers: propio,
    })
}
