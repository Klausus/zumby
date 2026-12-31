//! El bot de pruebas, «Despliegues» (como `docs/mockup/Bot.dc.html`): botones, comandos, teclado y
//! un mensaje que se va editando.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::json;
use zumby_protocol::{
    BotButton, BotCommand, BotInfo, BotKeyboard, ButtonAction, ChatActivity, ChatInfo, ChatKeyboardEvent, ChatMessage,
    EntityKind, FormattedText, InlineQueryParams, InlineResult, InlineResults, MediaFile, MessageContent,
    MessageDeletedEvent, MessageEditedEvent, MessageStatus, OpenWebAppParams, PressButtonParams, PressButtonResult,
    RpcError, SendWebAppDataParams, TextEntity, TypingEvent, WebApp, WebAppRequestParams, WebAppSource, events,
};

use crate::{Salida, ahora, buscar_mensaje, mensaje_nuevo, recordar};

pub const CHAT: &str = "6";
const USUARIO: &str = "despliegues_bot";
const AUTOR: (&str, &str) = ("bot", "Despliegues");
const COMANDOS: &[(&str, &str)] = &[
    ("estado", "Estado de los entornos"),
    ("desplegar", "Lanzar un despliegue"),
    ("video", "Bajar un vídeo"),
    ("logs", "Últimas líneas de log"),
    ("panel", "Un botón que abre la mini app"),
    ("ayuda", "Lista de comandos"),
];
const LOGS: &str = "10:02 build ok\n10:03 tests ok (128)\n10:03 imagen subida";

const TECLA_PANEL: &str = "Abrir el panel";

static TECLADO: Mutex<Option<BotKeyboard>> = Mutex::new(None);

fn boton(text: &str, action: ButtonAction) -> BotButton {
    BotButton { text: text.into(), action }
}

/// Texto con un tramo con formato (`parte` sale en `t`).
fn con_formato(t: &str, partes: &[(&str, EntityKind)]) -> FormattedText {
    let utf16 = |x: &str| x.encode_utf16().count() as u32;
    let entities = partes
        .iter()
        .filter_map(|(parte, kind)| {
            let i = t.find(parte)?;
            Some(TextEntity { offset: utf16(&t[..i]), length: utf16(parte), kind: kind.clone() })
        })
        .collect();
    FormattedText { text: t.into(), entities }
}

fn estado() -> (FormattedText, Vec<Vec<BotButton>>) {
    let tabla = "DEV      OK   v2.14.0\nPREPRO   OK   v2.13.2\nPRO      OK   v2.13.1";
    let texto =
        con_formato(&format!("Estado de los entornos:\n{tabla}"), &[(tabla, EntityKind::Pre { language: None })]);
    let botones = vec![
        vec![boton("Desplegar v2.14.0 a PREPRO", ButtonAction::Callback), boton("Ver logs", ButtonAction::Callback)],
        vec![boton("Abrir panel web", ButtonAction::Url { url: "https://example.com/panel?entorno=preprod".into() })],
        vec![
            boton("Copiar versión", ButtonAction::Copy { value: "v2.14.0".into() }),
            boton("Mini app", ButtonAction::WebApp),
        ],
        vec![
            boton("Buscar una versión 🔎", ButtonAction::Inline),
            boton("Compartir una versión", ButtonAction::InlineOther),
        ],
    ];
    (texto, botones)
}

fn ayuda() -> FormattedText {
    let lineas: Vec<String> = COMANDOS.iter().map(|(c, d)| format!("/{c} – {d}")).collect();
    let nombres: Vec<String> = COMANDOS.iter().map(|(c, _)| format!("/{c}")).collect();
    let partes: Vec<(&str, EntityKind)> = nombres.iter().map(|n| (n.as_str(), EntityKind::BotCommand)).collect();
    con_formato(&format!("Esto es lo que sé hacer:\n{}", lineas.join("\n")), &partes)
}

/// Los dos últimos mensajes del historial: tu «/estado» y lo que contestó.
pub fn del_historial(contestado: bool) -> ChatMessage {
    let (texto, botones) =
        if contestado { estado() } else { (con_formato("/estado", &[("/estado", EntityKind::BotCommand)]), vec![]) };
    ChatMessage {
        id: String::new(),
        chat_id: CHAT.into(),
        sender_id: if contestado { AUTOR.0 } else { "yo" }.into(),
        sender_name: Some(if contestado { AUTOR.1 } else { crate::datos::NOMBRE_PROPIO }.into()),
        outgoing: !contestado,
        date: 0,
        edit_date: None,
        reply_to: None,
        forwarded: false,
        forwarded_from: None,
        status: (!contestado).then_some(MessageStatus::Read),
        reactions: Vec::new(),
        views: None,
        comments: None,
        album: None,
        buttons: botones,
        content: MessageContent::plain_text(texto),
    }
}

pub fn info() -> ChatInfo {
    ChatInfo {
        description: Some("Bot privado del equipo".into()),
        bot: Some(BotInfo {
            username: Some(USUARIO.into()),
            commands: COMANDOS
                .iter()
                .map(|(c, d)| BotCommand { command: (*c).into(), description: (*d).into() })
                .collect(),
            web_app: Some("Panel".into()),
        }),
        keyboard: TECLADO.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        ..ChatInfo::default()
    }
}

fn poner_teclado(salida: &Salida, teclado: Option<BotKeyboard>) {
    let mut actual = TECLADO.lock().unwrap_or_else(|e| e.into_inner());
    if *actual != teclado {
        actual.clone_from(&teclado);
        salida.evento(events::CHAT_KEYBOARD, json!(ChatKeyboardEvent { chat_id: CHAT.into(), keyboard: teclado }));
    }
}

fn decir(salida: &Salida, texto: FormattedText, botones: Vec<Vec<BotButton>>) -> ChatMessage {
    let mut m = mensaje_nuevo(CHAT, Some(AUTOR), MessageContent::plain_text(texto));
    m.buttons = botones;
    recordar(&m);
    salida.evento(events::MESSAGE, json!(m));
    m
}

fn haciendo(salida: &Salida, typing: bool, activity: ChatActivity) {
    let (sender_id, sender_name) = (AUTOR.0.into(), Some(AUTOR.1.into()));
    let evento = TypingEvent { chat_id: CHAT.into(), sender_id, sender_name, typing, activity };
    salida.evento(events::TYPING, json!(evento));
}

fn borrar(salida: &Salida, m: &ChatMessage) {
    let evento = MessageDeletedEvent { chat_id: CHAT.into(), message_ids: vec![m.id.clone()], gone: false };
    salida.evento(events::MESSAGE_DELETED, json!(evento));
}

/// Como los bots que bajan vídeos: avisa, cambia el aviso por un menú alto de calidades…
fn elegir_video(salida: &Salida) {
    let aviso = decir(salida, FormattedText::plain("Analizando el enlace…"), vec![]);
    std::thread::sleep(Duration::from_millis(600));
    borrar(salida, &aviso);
    let calidades = ["1080p · ~13 MB", "720p · ~9 MB", "480p · ~7 MB", "360p · ~6 MB", "240p · ~5 MB", "144p · ~4 MB"];
    let botones = calidades
        .iter()
        .map(|c| format!("🎥 {c}"))
        .chain(["🎵 Solo audio", "📝 Subtítulos", "🖼 Miniatura"].map(String::from))
        .map(|t| vec![boton(&t, ButtonAction::Callback)])
        .collect();
    decir(salida, FormattedText::plain("Un vídeo de prueba\n\nElige la calidad:"), botones);
}

/// … y, al elegir, borra el menú, enseña el progreso, lo borra y manda el vídeo.
fn bajar_video(salida: &Salida, menu: &ChatMessage) {
    borrar(salida, menu);
    let mut m =
        decir(salida, FormattedText::plain("Descargando… 0 %"), vec![vec![boton("Parar", ButtonAction::Callback)]]);
    for n in [25, 50, 75, 100] {
        std::thread::sleep(Duration::from_millis(700));
        m.content = MessageContent::plain_text(FormattedText::plain(format!("Descargando… {n} %")));
        recordar(&m);
        let (chat_id, message_id) = (CHAT.into(), m.id.clone());
        let evento = MessageEditedEvent {
            chat_id,
            message_id,
            content: Some(m.content.clone()),
            edit_date: Some(ahora()),
            buttons: None,
        };
        salida.evento(events::MESSAGE_EDITED, json!(evento));
    }
    haciendo(salida, true, ChatActivity::SendingVideo);
    std::thread::sleep(Duration::from_millis(2000));
    borrar(salida, &m);
    let file = MediaFile { id: "video.mp4".into(), width: Some(640), height: Some(360), ..MediaFile::default() };
    let caption = FormattedText::plain("Aquí lo tienes");
    let video = MessageContent::Video { file, caption, duration: 12, round: false, animation: false };
    salida.evento(events::MESSAGE, json!(mensaje_nuevo(CHAT, Some(AUTOR), video)));
}

/// Resultados por página.
const PAGINA: usize = 10;

/// Lo que encuentra al escribir `@despliegues_bot texto`. La consulta es `texto|página`.
pub fn buscar(p: &InlineQueryParams) -> InlineResults {
    if p.bot != USUARIO {
        return InlineResults::default();
    }
    let busca = p.query.trim().to_lowercase();
    let desde: usize = p.offset.parse().unwrap_or(0);
    let mut results: Vec<_> = (0..38)
        .map(|n| format!("v2.{}.0", 37 - n))
        .filter(|v| v.contains(&busca))
        .map(|v| InlineResult {
            title: format!("Versión {v}"),
            description: "Publicada en diciembre · 128 tests".into(),
            thumbnail_id: crate::datos::MEDIOS.get().map(|_| "foto.png".into()),
            id: v,
        })
        .skip(desde)
        .take(PAGINA + 1)
        .collect();
    let next_offset = if results.len() > PAGINA { (desde + PAGINA).to_string() } else { String::new() };
    results.truncate(PAGINA);
    InlineResults { query_id: format!("{busca}|{desde}"), results, next_offset }
}

/// El resultado es de esa página (en Telegram, cada una tiene su id de consulta).
pub fn es_de(consulta: &str, resultado: &str) -> bool {
    let Some((query, offset)) = consulta.split_once('|') else { return false };
    let p = InlineQueryParams { chat_id: CHAT.into(), bot: USUARIO.into(), query: query.into(), offset: offset.into() };
    buscar(&p).results.iter().any(|r| r.id == resultado)
}

/// La mini app de pruebas, que está en `zumby-web`.
pub fn abrir_miniapp(p: &OpenWebAppParams) -> Option<WebApp> {
    let es = match &p.source {
        WebAppSource::Button { text, .. } => text == "Mini app",
        WebAppSource::Key { text } => text == TECLA_PANEL,
        WebAppSource::Menu => true,
        WebAppSource::Link { url } => url.contains(USUARIO),
    };
    let url = p.trusted.iter().any(|b| b == USUARIO).then(|| "zumbyweb://localhost/prueba.html".into());
    es.then(|| WebApp { bot_id: USUARIO.into(), bot_name: AUTOR.1.into(), url, launch_id: Some("1".into()) })
}

/// Su nube: lo que guarda la mini app, mientras dure el proceso.
pub fn nube(p: &WebAppRequestParams) -> Result<String, RpcError> {
    static NUBE: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
    let mut nube = NUBE.lock().unwrap_or_else(|e| e.into_inner());
    let v: serde_json::Value = serde_json::from_str(&p.params).unwrap_or_default();
    let claves = || v["keys"].as_array().into_iter().flatten().filter_map(|k| k.as_str().map(String::from));
    let r = match p.method.as_str() {
        "saveStorageValue" => {
            nube.insert(v["key"].as_str().unwrap_or_default().into(), v["value"].as_str().unwrap_or_default().into());
            json!(true)
        }
        "getStorageValues" => {
            json!(claves().map(|k| (k.clone(), nube.get(&k).cloned().unwrap_or_default())).collect::<BTreeMap<_, _>>())
        }
        "getStorageKeys" => json!(nube.keys().collect::<Vec<_>>()),
        "deleteStorageValues" => {
            claves().for_each(|k| drop(nube.remove(&k)));
            json!(true)
        }
        _ => return Err(RpcError::new(1000, "METHOD_INVALID")),
    };
    Ok(r.to_string())
}

/// Lo que manda la mini app al terminar.
pub fn datos(salida: &Salida, p: &SendWebAppDataParams) {
    decir(salida, FormattedText::plain(format!("La mini app me ha mandado: {}", p.data)), vec![]);
}

/// Contesta a lo que se le escribe.
pub fn contestar(salida: Salida, recibido: String) {
    std::thread::spawn(move || {
        let escribiendo = |typing| haciendo(&salida, typing, ChatActivity::Typing);
        std::thread::sleep(Duration::from_millis(300));
        escribiendo(true);
        std::thread::sleep(Duration::from_millis(500));
        escribiendo(false);
        match recibido.trim() {
            "/panel" => {
                decir(&salida, FormattedText::plain("Aquí tienes el panel."), vec![]);
                poner_teclado(
                    &salida,
                    Some(BotKeyboard {
                        rows: vec![vec![TECLA_PANEL.into(), "/estado".into()]],
                        web_apps: vec![TECLA_PANEL.into()],
                        ..BotKeyboard::default()
                    }),
                );
            }
            "/estado" => {
                let (texto, botones) = estado();
                decir(&salida, texto, botones);
            }
            "/desplegar" => {
                decir(&salida, FormattedText::plain("¿En qué entorno?"), vec![]);
                let rows = [&["DEV", "PREPRO"][..], &["Cancelar"]].map(|f| f.iter().map(|t| (*t).into()).collect());
                poner_teclado(
                    &salida,
                    Some(BotKeyboard {
                        web_apps: vec![],
                        rows: rows.to_vec(),
                        placeholder: Some("Elige un entorno".into()),
                        message_id: None,
                    }),
                );
            }
            entorno @ ("DEV" | "PREPRO") => {
                poner_teclado(&salida, None);
                desplegar(&salida, entorno);
            }
            "Cancelar" => {
                poner_teclado(&salida, None);
                decir(&salida, FormattedText::plain("Cancelado."), vec![]);
            }
            "/logs" => {
                decir(&salida, con_formato(LOGS, &[(LOGS, EntityKind::Pre { language: None })]), vec![]);
            }
            "/video" => elegir_video(&salida),
            "/start" | "/ayuda" => {
                decir(&salida, ayuda(), vec![]);
            }
            _ => {
                let t = con_formato("No te entiendo. Prueba con /ayuda", &[("/ayuda", EntityKind::BotCommand)]);
                decir(&salida, t, vec![]);
            }
        }
    });
}

/// Un mensaje que se va editando con el progreso.
fn desplegar(salida: &Salida, entorno: &str) {
    let texto = |n: u32| {
        let t = if n < 100 {
            format!("Desplegando v2.14.0 en {entorno}… {n} %")
        } else {
            format!("v2.14.0 desplegada en {entorno} ✅")
        };
        con_formato(&t, &[("v2.14.0", EntityKind::Bold)])
    };
    let cancelar = vec![vec![boton("Parar", ButtonAction::Callback)]];
    let mut m = decir(salida, texto(0), cancelar);
    for n in [20, 40, 60, 80, 100] {
        std::thread::sleep(Duration::from_millis(700));
        m.content = MessageContent::plain_text(texto(n));
        m.edit_date = Some(ahora());
        if n == 100 {
            m.buttons = vec![vec![boton("Ver logs", ButtonAction::Callback)]];
        }
        recordar(&m);
        let evento = MessageEditedEvent {
            chat_id: CHAT.into(),
            message_id: m.id.clone(),
            content: Some(m.content.clone()),
            edit_date: m.edit_date,
            buttons: (n == 100).then(|| m.buttons.clone()),
        };
        salida.evento(events::MESSAGE_EDITED, json!(evento));
    }
}

pub fn pulsar(salida: &Salida, p: &PressButtonParams) -> Result<PressButtonResult, RpcError> {
    let m = buscar_mensaje(&p.chat_id, &p.message_id)?;
    let boton = m.buttons.get(p.row as usize).and_then(|f| f.get(p.column as usize));
    if boton.is_some_and(|b| matches!(b.action, ButtonAction::Inline | ButtonAction::InlineOther) && b.text == p.text) {
        return Ok(PressButtonResult { compose: Some(format!("@{USUARIO} ")), ..Default::default() });
    }
    if !boton.is_some_and(|b| b.action == ButtonAction::Callback && b.text == p.text) {
        return Err(RpcError::new(RpcError::INVALID_PARAMS, "ese botón ya no está"));
    }
    std::thread::sleep(Duration::from_millis(300));
    let di = |text: &str, alert| PressButtonResult { text: Some(text.into()), alert, ..Default::default() };
    Ok(match p.text.as_str() {
        "Ver logs" => di(LOGS, true),
        t if t.starts_with("🎥") => {
            let salida = salida.clone();
            std::thread::spawn(move || bajar_video(&salida, &m));
            PressButtonResult::default()
        }
        "Parar" => di("Ya es tarde para pararlo", false),
        _ => {
            let salida = salida.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(400));
                desplegar(&salida, "PREPRO");
            });
            di("Despliegue en marcha", false)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formato_y_botones() {
        let a = ayuda();
        assert_eq!(a.entities.len(), COMANDOS.len());
        assert_eq!((a.entities[0].offset, a.entities[0].length), (25, 7));
        let h = crate::datos::historial(CHAT, None, None, 2);
        assert_eq!((h[0].content.text(), h[0].outgoing, h[1].buttons.len()), ("/estado", true, 4));
        assert!(h[0].date < h[1].date);
    }
}
