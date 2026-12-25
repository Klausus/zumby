//! Las mini apps de los bots: de dónde sale su dirección. Lleva quién es el usuario, firmado por
//! Telegram, así que solo se pide de los bots a los que ha dicho que sí y no se apunta en el
//! registro.

use tdlib_rs::{enums, functions, types};
use zumby_protocol::{OpenWebAppParams, RpcError, WebApp, WebAppSource};

use crate::{Modulo, error_td, id_numerico};

/// Lo que pone en el botón que abre la mini app del bot, si la tiene.
pub fn boton(menu: Option<&types::BotMenuButton>, tipo: &enums::UserType) -> Option<String> {
    // TODO(i18n): con Fluent (§9).
    match (menu, tipo) {
        (Some(b), _) if !b.url.is_empty() => {
            Some(if b.text.trim().is_empty() { "Abrir app".into() } else { b.text.clone() })
        }
        (_, enums::UserType::Bot(b)) if b.has_main_web_app => Some("Abrir app".into()),
        _ => None,
    }
}

/// Qué hay que abrir.
enum Que {
    /// Un botón de un mensaje o el del bot.
    Direccion(String),
    /// Un botón de su teclado.
    Teclado(String),
    /// La principal del bot, con el parámetro del enlace.
    Principal(String),
    /// Una con nombre: el nombre y el parámetro.
    ConNombre(String, String),
}

/// `None` si no es una mini app.
pub async fn abrir(m: &Modulo, p: &OpenWebAppParams) -> Result<Option<WebApp>, RpcError> {
    let chat = id_numerico(&p.chat_id)?;
    let Some((bot, que)) = buscar(m, chat, &p.source).await? else { return Ok(None) };
    let enums::User::User(u) = functions::get_user(bot, m.cliente()).await.map_err(error_td)?;
    let mut app = WebApp { bot_id: bot.to_string(), bot_name: u.first_name, url: None, launch_id: None };
    if !p.trusted.contains(&app.bot_id) {
        return Ok(Some(app));
    }
    let c = m.cliente();
    let url = match que {
        Que::Direccion(url) => {
            let enums::WebAppInfo::WebAppInfo(i) =
                functions::open_web_app(chat, bot, url, None, None, apertura(), c).await.map_err(error_td)?;
            app.launch_id = Some(i.launch_id.to_string());
            i.url
        }
        Que::Teclado(url) => direccion(functions::get_web_app_url(bot, url, apertura(), c).await)?,
        Que::Principal(parametro) => {
            let enums::MainWebApp::MainWebApp(i) =
                functions::get_main_web_app(chat, bot, parametro, apertura(), c).await.map_err(error_td)?;
            i.url
        }
        // Sin darle permiso para escribir al usuario.
        Que::ConNombre(nombre, parametro) => {
            direccion(functions::get_web_app_link_url(chat, bot, nombre, parametro, false, apertura(), c).await)?
        }
    };
    app.url = Some(url);
    Ok(Some(app))
}

fn direccion(r: Result<enums::HttpUrl, types::Error>) -> Result<String, RpcError> {
    let enums::HttpUrl::HttpUrl(u) = r.map_err(error_td)?;
    Ok(u.url)
}

/// El bot y lo que hay que abrir.
async fn buscar(m: &Modulo, chat: i64, origen: &WebAppSource) -> Result<Option<(i64, Que)>, RpcError> {
    match origen {
        WebAppSource::Button { message_id, row, column, text } => {
            let id = id_numerico(message_id)?;
            let enums::Message::Message(x) = functions::get_message(chat, id, m.cliente()).await.map_err(error_td)?;
            let Some(bot) = bot_de(&x) else { return Ok(None) };
            let Some(enums::ReplyMarkup::InlineKeyboard(k)) = x.reply_markup else { return Ok(None) };
            let boton = k.rows.into_iter().nth(*row as usize).and_then(|f| f.into_iter().nth(*column as usize));
            Ok(match boton.filter(|b| b.text == *text).map(|b| b.r#type) {
                Some(enums::InlineKeyboardButtonType::WebApp(w)) => Some((bot, Que::Direccion(w.url))),
                _ => None,
            })
        }
        WebAppSource::Key { text } => {
            let enums::Chat::Chat(c) = functions::get_chat(chat, m.cliente()).await.map_err(error_td)?;
            if c.reply_markup_message_id == 0 {
                return Ok(None);
            }
            let mensaje = functions::get_message(chat, c.reply_markup_message_id, m.cliente()).await;
            let enums::Message::Message(x) = mensaje.map_err(error_td)?;
            let Some(bot) = bot_de(&x) else { return Ok(None) };
            let Some(enums::ReplyMarkup::ShowKeyboard(k)) = x.reply_markup else { return Ok(None) };
            Ok(k.rows.into_iter().flatten().filter(|b| b.text == *text).find_map(|b| match b.r#type {
                enums::KeyboardButtonType::WebApp(w) => Some((bot, Que::Teclado(w.url))),
                _ => None,
            }))
        }
        WebAppSource::Menu => {
            // En un chat individual, el id del chat es el del usuario.
            let enums::UserFullInfo::UserFullInfo(i) =
                functions::get_user_full_info(chat, m.cliente()).await.map_err(error_td)?;
            match i.bot_info.and_then(|b| b.menu_button).filter(|b| !b.url.is_empty()) {
                // El botón puede llevar un enlace a una mini app con nombre.
                Some(b) => Ok(de_enlace(m, &b.url).await?.or(Some((chat, Que::Direccion(b.url))))),
                None => Ok(Some((chat, Que::Principal(String::new())))),
            }
        }
        WebAppSource::Link { url } => de_enlace(m, url).await,
    }
}

async fn de_enlace(m: &Modulo, url: &str) -> Result<Option<(i64, Que)>, RpcError> {
    use enums::InternalLinkType as L;
    // Con un enlace que no es de Telegram da un error.
    let (nombre, que) = match functions::get_internal_link_type(url.into(), m.cliente()).await {
        Ok(L::WebApp(w)) => (w.bot_username, Que::ConNombre(w.web_app_short_name, w.start_parameter)),
        Ok(L::MainWebApp(w)) => (w.bot_username, Que::Principal(w.start_parameter)),
        _ => return Ok(None),
    };
    let enums::Chat::Chat(c) = functions::search_public_chat(nombre, m.cliente()).await.map_err(error_td)?;
    let enums::ChatType::Private(p) = c.r#type else { return Ok(None) };
    if let Que::ConNombre(nombre, _) = &que {
        functions::search_web_app(p.user_id, nombre.clone(), m.cliente()).await.map_err(error_td)?;
    }
    Ok(Some((p.user_id, que)))
}

fn bot_de(x: &types::Message) -> Option<i64> {
    match &x.sender_id {
        _ if x.via_bot_user_id != 0 => Some(x.via_bot_user_id),
        enums::MessageSender::User(u) => Some(u.user_id),
        enums::MessageSender::Chat(_) => None,
    }
}

/// Los colores de Zumby (los mismos que da `zumby-web` si la página los vuelve a pedir).
fn apertura() -> types::WebAppOpenParameters {
    types::WebAppOpenParameters {
        theme: Some(types::ThemeParameters {
            background_color: 0xffffff,
            secondary_background_color: 0xf5f9fe,
            header_background_color: 0xf5f9fe,
            bottom_bar_background_color: 0xf5f9fe,
            section_background_color: 0xffffff,
            section_separator_color: 0xd6e4f5,
            text_color: 0x1b2633,
            accent_text_color: 0x1f6fd1,
            section_header_text_color: 0x1d4f91,
            subtitle_text_color: 0x5b6b7f,
            destructive_text_color: 0xd13438,
            hint_color: 0x5b6b7f,
            link_color: 0x1f6fd1,
            button_color: 0x1f6fd1,
            button_text_color: 0xffffff,
        }),
        application_name: "zumby".into(),
        mode: Some(enums::WebAppOpenMode::FullSize),
    }
}
