//! Las mini apps de los bots de Telegram: webs que hablan con la app por mensajes con nombre
//! (`web_app_close`, `web_app_setup_main_button`…).
//!
//! Aquí se decide qué hace cada uno, sin nada de ventanas. La web es de un desconocido:
//! - Solo puede pedir lo de [`Puente::atender`]. Nada llega al núcleo salvo dos cosas que la app
//!   pasa a Telegram: lo que manda al bot al terminar y lo que guarda en su nube.
//! - El teléfono, el permiso para escribirte, los pagos, el portapapeles, la cámara, el micrófono y
//!   la ubicación se le niegan (como si dijeras que no).
//! - Los botones y los avisos que pide se dibujan en otra vista, la barra, que ella no puede tocar.

use std::time::{Duration, Instant};
use zumby_i18n::t;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// La página de pruebas y la barra, en el protocolo interno.
pub const PRUEBA: &str = "prueba.html";
pub const BARRA: &str = "barra.html";
/// Con esta dirección se abre la página de pruebas (la da `zumby-mod-fake`).
pub const URL_PRUEBA: &str = "zumbyweb://localhost/prueba.html";

/// Lo más que puede mandar de una vez (Telegram no admite más de 4096 bytes para el bot).
const MAX_DATOS: usize = 4096;
const MAX_PETICION: usize = 64 * 1024;
/// Entre un enlace y el siguiente: que no pueda abrir pestañas sin parar.
const ENTRE_ENLACES: Duration = Duration::from_millis(1500);

/// Lo que manda la app al abrirla, en la primera línea de la entrada (la dirección lleva quién
/// eres: en la línea de órdenes la vería cualquier programa).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Apertura {
    pub url: String,
    pub titulo: String,
    /// Se ha abierto desde el teclado del bot: puede mandarle un texto al terminar.
    #[serde(default)]
    pub puede_mandar: bool,
}

/// De la mini app a la app, una línea cada uno.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "que", rename_all = "snake_case")]
pub enum ParaZumby {
    /// Un texto para el bot. Después se cierra.
    Datos { datos: String },
    /// Un enlace de Telegram.
    Enlace { url: String },
    /// Algo de su nube.
    Peticion { id: String, metodo: String, parametros: String },
}

/// De la app a la mini app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "que", rename_all = "snake_case")]
pub enum DeZumby {
    Respuesta { id: String, resultado: Result<String, String> },
}

/// Lo que hay que hacer.
#[derive(Debug, Clone, PartialEq)]
pub enum Efecto {
    /// Contarle algo a la página.
    Avisar(&'static str, Value),
    /// Ha cambiado la barra.
    Barra,
    /// Decirle el tamaño que tiene.
    Medidas,
    Navegador(String),
    Zumby(ParaZumby),
    Cerrar,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Boton {
    texto: String,
    fondo: String,
    tinta: String,
    activo: bool,
    cargando: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Dialogo {
    titulo: String,
    texto: String,
    /// (id, texto, "peligro" o "").
    botones: Vec<(String, String, String)>,
}

/// Lo que se ve en la barra.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Barra {
    atras: bool,
    principal: Option<Boton>,
    secundario: Option<Boton>,
    dialogo: Option<Dialogo>,
}

impl Barra {
    pub fn vacia(&self) -> bool {
        !self.atras && self.principal.is_none() && self.secundario.is_none() && self.dialogo.is_none()
    }

    /// Un diálogo ocupa toda la ventana.
    pub fn entera(&self) -> bool {
        self.dialogo.is_some()
    }
}

/// De quién es el diálogo que se ve.
#[derive(PartialEq)]
enum Pregunta {
    DeLaPagina,
    Cerrar,
    Aviso,
}

#[derive(Default)]
pub struct Puente {
    pub barra: Barra,
    pregunta: Option<Pregunta>,
    confirmar_cierre: bool,
    puede_mandar: bool,
    enlace: Option<Instant>,
}

fn texto(v: &Value, clave: &str, maximo: usize) -> String {
    v[clave].as_str().unwrap_or_default().chars().take(maximo).collect()
}

/// `#rrggbb` o el de por defecto.
fn color(v: &Value, clave: &str, si_no: &str) -> String {
    let c = v[clave].as_str().unwrap_or_default();
    let vale = c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit());
    if vale { c.into() } else { si_no.into() }
}

fn boton(v: &Value, fondo: &str, tinta: &str) -> Option<Boton> {
    let texto = texto(v, "text", 64);
    (v["is_visible"] == true && !texto.trim().is_empty()).then(|| Boton {
        texto,
        fondo: color(v, "color", fondo),
        tinta: color(v, "text_color", tinta),
        activo: v["is_active"] != false,
        cargando: v["is_progress_visible"] == true,
    })
}

/// Una dirección de Telegram, que se abre en Zumby.
pub fn es_de_telegram(url: &str) -> bool {
    if url.starts_with("tg:") {
        return true;
    }
    let Some(resto) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else { return false };
    let servidor = resto.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    ["t.me", "www.t.me", "telegram.me", "telegram.dog"].contains(&servidor.as_str())
}

fn es_web(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && url.len() < 8192
}

impl Puente {
    pub fn nuevo(puede_mandar: bool) -> Self {
        Self { puede_mandar, ..Self::default() }
    }

    /// Ya ha pasado bastante desde el último enlace.
    fn deja_abrir(&mut self) -> bool {
        let deja = self.enlace.is_none_or(|t| t.elapsed() > ENTRE_ENLACES);
        if deja {
            self.enlace = Some(Instant::now());
        }
        deja
    }

    /// Un enlace que se ha pulsado en la página o que ha pedido abrir ella.
    pub fn enlace(&mut self, url: &str) -> Vec<Efecto> {
        if es_de_telegram(url) && self.deja_abrir() {
            vec![Efecto::Zumby(ParaZumby::Enlace { url: url.into() })]
        } else if es_web(url) && self.deja_abrir() {
            vec![Efecto::Navegador(url.into())]
        } else {
            Vec::new()
        }
    }

    fn preguntar(&mut self, de: Pregunta, titulo: &str, texto: &str, botones: Vec<(String, String, String)>) {
        self.pregunta = Some(de);
        self.barra.dialogo = Some(Dialogo { titulo: titulo.into(), texto: texto.into(), botones });
    }

    /// Un mensaje de la página.
    pub fn atender(&mut self, evento: &str, v: &Value) -> Vec<Efecto> {
        let id = v["req_id"].clone();
        let no_se_puede = || json!({ "req_id": id, "error": "UNSUPPORTED" });
        let avisar = |nombre, datos| vec![Efecto::Avisar(nombre, datos)];
        match evento {
            "web_app_close" => vec![Efecto::Cerrar],
            "web_app_request_viewport" => vec![Efecto::Medidas],
            "web_app_request_theme" => avisar("theme_changed", json!({ "theme_params": tema() })),
            "web_app_request_safe_area" => avisar("safe_area_changed", sin_margenes()),
            "web_app_request_content_safe_area" => avisar("content_safe_area_changed", sin_margenes()),
            "web_app_setup_main_button" => {
                self.barra.principal = boton(v, "#1f6fd1", "#ffffff");
                vec![Efecto::Barra]
            }
            "web_app_setup_secondary_button" => {
                self.barra.secundario = boton(v, "#e3eefb", "#1f6fd1");
                vec![Efecto::Barra]
            }
            "web_app_setup_back_button" => {
                self.barra.atras = v["is_visible"] == true;
                vec![Efecto::Barra]
            }
            "web_app_setup_closing_behavior" => {
                self.confirmar_cierre = v["need_confirmation"] == true;
                Vec::new()
            }
            "web_app_open_popup" => {
                let botones: Vec<_> = v["buttons"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(3)
                    .map(|b| {
                        let nombre = match b["type"].as_str().unwrap_or_default() {
                            "ok" => t!("Aceptar").into(),
                            "close" => t!("Cerrar").into(),
                            "cancel" => t!("Cancelar").into(),
                            _ => texto(b, "text", 64),
                        };
                        let peligro = if b["type"] == "destructive" { "peligro" } else { "" };
                        (texto(b, "id", 64), nombre, peligro.into())
                    })
                    .collect();
                if self.pregunta.is_some() || botones.is_empty() {
                    return avisar("popup_closed", json!({}));
                }
                self.preguntar(Pregunta::DeLaPagina, &texto(v, "title", 64), &texto(v, "message", 1024), botones);
                vec![Efecto::Barra]
            }
            "web_app_open_link" => match v["url"].as_str() {
                Some(url) => self.enlace(url),
                None => Vec::new(),
            },
            "web_app_open_tg_link" => match v["path_full"].as_str().filter(|r| r.starts_with('/')) {
                Some(ruta) => self.enlace(&format!("https://t.me{ruta}")),
                None => Vec::new(),
            },
            "web_app_data_send" => match v["data"].as_str().filter(|d| self.puede_mandar && !d.is_empty()) {
                Some(d) if d.len() <= MAX_DATOS => {
                    vec![Efecto::Zumby(ParaZumby::Datos { datos: d.into() }), Efecto::Cerrar]
                }
                _ => Vec::new(),
            },
            "web_app_invoke_custom_method" => {
                let parametros = v["params"].to_string();
                let (Some(id), Some(metodo)) = (id.as_str(), v["method"].as_str()) else { return Vec::new() };
                if parametros.len() + metodo.len() + id.len() > MAX_PETICION {
                    return avisar("custom_method_invoked", json!({ "req_id": id, "error": "DATA_TOO_LONG" }));
                }
                let peticion = ParaZumby::Peticion { id: id.into(), metodo: metodo.into(), parametros };
                vec![Efecto::Zumby(peticion)]
            }
            "web_app_open_invoice" => {
                let mut v = avisar("invoice_closed", json!({ "slug": v["slug"], "status": "cancelled" }));
                if self.pregunta.is_none() {
                    let cerrar = vec![(String::new(), t!("Cerrar").into(), String::new())];
                    self.preguntar(
                        Pregunta::Aviso,
                        t!("Pagos"),
                        t!("Zumby no hace pagos. Hazlo desde el móvil."),
                        cerrar,
                    );
                    v.push(Efecto::Barra);
                }
                v
            }
            // Lo que se le niega.
            "web_app_request_write_access" => avisar("write_access_requested", json!({ "status": "cancelled" })),
            "web_app_request_phone" => avisar("phone_requested", json!({ "status": "cancelled" })),
            "web_app_request_file_download" => avisar("file_download_requested", json!({ "status": "cancelled" })),
            "web_app_read_text_from_clipboard" => avisar("clipboard_text_received", json!({ "req_id": id })),
            "web_app_open_scan_qr_popup" => avisar("scan_qr_popup_closed", json!({})),
            "web_app_biometry_get_info" => avisar("biometry_info_received", json!({ "available": false })),
            "web_app_check_location" => avisar("location_checked", json!({ "available": false })),
            "web_app_request_location" => avisar("location_requested", json!({ "available": false })),
            "web_app_request_fullscreen" => avisar("fullscreen_failed", json!({ "error": "UNSUPPORTED" })),
            "web_app_check_home_screen" => avisar("home_screen_checked", json!({ "status": "unsupported" })),
            "web_app_request_emoji_status_access" => {
                avisar("emoji_status_access_requested", json!({ "status": "cancelled" }))
            }
            "web_app_set_emoji_status" => avisar("emoji_status_failed", json!({ "error": "UNSUPPORTED" })),
            "web_app_send_prepared_message" => avisar("prepared_message_failed", json!({ "error": "UNSUPPORTED" })),
            "web_app_start_accelerometer" => avisar("accelerometer_failed", json!({ "error": "UNSUPPORTED" })),
            "web_app_start_gyroscope" => avisar("gyroscope_failed", json!({ "error": "UNSUPPORTED" })),
            "web_app_start_device_orientation" => {
                avisar("device_orientation_failed", json!({ "error": "UNSUPPORTED" }))
            }
            e if e.starts_with("web_app_device_storage_") => avisar("device_storage_failed", no_se_puede()),
            e if e.starts_with("web_app_secure_storage_") => avisar("secure_storage_failed", no_se_puede()),
            // Los colores de la cabecera, la vibración…: nada que hacer.
            _ => Vec::new(),
        }
    }

    /// Se ha pulsado algo de la barra: `principal`, `secundario`, `atras` o `dialogo:<id>`.
    pub fn pulsado(&mut self, que: &str) -> Vec<Efecto> {
        let activo = |b: &Option<Boton>| b.as_ref().is_some_and(|b| b.activo && !b.cargando);
        match que {
            "principal" if activo(&self.barra.principal) => vec![Efecto::Avisar("main_button_pressed", json!({}))],
            "secundario" if activo(&self.barra.secundario) => {
                vec![Efecto::Avisar("secondary_button_pressed", json!({}))]
            }
            "atras" if self.barra.atras => vec![Efecto::Avisar("back_button_pressed", json!({}))],
            _ => {
                let Some(id) = que.strip_prefix("dialogo:") else { return Vec::new() };
                self.barra.dialogo = None;
                match self.pregunta.take() {
                    Some(Pregunta::DeLaPagina) => {
                        vec![Efecto::Barra, Efecto::Avisar("popup_closed", json!({ "button_id": id }))]
                    }
                    Some(Pregunta::Cerrar) if id == "si" => vec![Efecto::Cerrar],
                    _ => vec![Efecto::Barra],
                }
            }
        }
    }

    /// El usuario cierra la ventana. Si la página lo ha pedido, se pregunta antes; a la segunda, se
    /// cierra.
    pub fn cerrar(&mut self) -> Vec<Efecto> {
        if !self.confirmar_cierre || self.pregunta == Some(Pregunta::Cerrar) {
            return vec![Efecto::Cerrar];
        }
        let botones = vec![
            ("no".into(), t!("Seguir aquí").into(), String::new()),
            ("si".into(), t!("Cerrar").into(), "peligro".into()),
        ];
        self.preguntar(
            Pregunta::Cerrar,
            t!("¿Cerrar la mini app?"),
            t!("Puede que lo que has hecho no se guarde."),
            botones,
        );
        vec![Efecto::Barra]
    }

    /// Lo que contesta la app.
    pub fn de_zumby(&self, d: DeZumby) -> Vec<Efecto> {
        let DeZumby::Respuesta { id, resultado } = d;
        let datos = match resultado {
            Ok(r) => json!({ "req_id": id, "result": serde_json::from_str(&r).unwrap_or(Value::String(r)) }),
            Err(e) => json!({ "req_id": id, "error": e }),
        };
        vec![Efecto::Avisar("custom_method_invoked", datos)]
    }
}

fn sin_margenes() -> Value {
    json!({ "top": 0, "bottom": 0, "left": 0, "right": 0 })
}

/// Los colores de Zumby (los mismos que manda el módulo de Telegram al abrirla).
fn tema() -> Value {
    json!({
        "bg_color": "#ffffff", "secondary_bg_color": "#f5f9fe", "header_bg_color": "#f5f9fe",
        "bottom_bar_bg_color": "#f5f9fe", "section_bg_color": "#ffffff", "section_separator_color": "#d6e4f5",
        "text_color": "#1b2633", "accent_text_color": "#1f6fd1", "section_header_text_color": "#1d4f91",
        "subtitle_text_color": "#5b6b7f", "destructive_text_color": "#d13438", "hint_color": "#5b6b7f",
        "link_color": "#1f6fd1", "button_color": "#1f6fd1", "button_text_color": "#ffffff"
    })
}

/// Lo que se añade a la página para que nos hable, como en la app oficial de escritorio. `clave`
/// distingue lo que dice ella de lo que diga una web metida dentro.
pub fn script(clave: &str) -> String {
    format!(
        r#"Object.defineProperty(window, "TelegramWebviewProxy", {{ value: Object.freeze({{
  postEvent: (t, d) => window.ipc.postMessage(JSON.stringify(["{clave}", String(t), String(d ?? "")]))
}}) }});"#
    )
}

/// Lee lo que manda ese script: el evento y sus datos.
pub fn leer(clave: &str, mensaje: &str) -> Option<(String, Value)> {
    if mensaje.len() > 2 * MAX_PETICION {
        return None;
    }
    let [c, evento, datos]: [String; 3] = serde_json::from_str(mensaje).ok()?;
    (c == clave).then(|| (evento, serde_json::from_str(&datos).unwrap_or(Value::Null)))
}

/// El código que cuenta un evento a la página.
pub fn script_evento(nombre: &str, datos: &Value) -> String {
    format!(
        "(() => {{ const w = window.Telegram && window.Telegram.WebView; if (w && w.receiveEvent) w.receiveEvent({}, {datos}); }})()",
        json!(nombre)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn botones_y_dialogos() {
        let mut p = Puente::nuevo(false);
        assert!(p.barra.vacia() && p.pulsado("principal").is_empty());
        let b = json!({ "is_visible": true, "text": "Pagar", "color": "url(x)", "text_color": "#000000" });
        assert_eq!(p.atender("web_app_setup_main_button", &b), [Efecto::Barra]);
        let puesto = p.barra.principal.clone().unwrap();
        assert_eq!((puesto.fondo.as_str(), puesto.tinta.as_str()), ("#1f6fd1", "#000000"));
        assert_eq!(p.pulsado("principal"), [Efecto::Avisar("main_button_pressed", json!({}))]);
        p.atender("web_app_setup_main_button", &json!({ "is_visible": false }));
        assert!(p.barra.vacia());

        let d = json!({ "message": "¿Seguro?", "buttons": [{ "id": "a", "type": "ok" }, { "id": "b", "type": "destructive", "text": "Borrar" }] });
        p.atender("web_app_open_popup", &d);
        assert!(p.barra.entera());
        // Uno encima de otro, no.
        assert_eq!(p.atender("web_app_open_popup", &d), [Efecto::Avisar("popup_closed", json!({}))]);
        assert_eq!(p.pulsado("dialogo:b")[1], Efecto::Avisar("popup_closed", json!({ "button_id": "b" })));
        assert!(p.barra.vacia());
    }

    #[test]
    fn cerrar_con_y_sin_pregunta() {
        let mut p = Puente::nuevo(false);
        assert_eq!(p.cerrar(), [Efecto::Cerrar]);
        p.atender("web_app_setup_closing_behavior", &json!({ "need_confirmation": true }));
        assert_eq!(p.cerrar(), [Efecto::Barra]);
        assert_eq!(p.pulsado("dialogo:no"), [Efecto::Barra]);
        p.cerrar();
        assert_eq!(p.pulsado("dialogo:si"), [Efecto::Cerrar]);
    }

    #[test]
    fn enlaces() {
        let mut p = Puente::nuevo(false);
        assert!(p.atender("web_app_open_link", &json!({ "url": "file:///etc/passwd" })).is_empty());
        assert!(p.atender("web_app_open_link", &json!({ "url": "javascript:alert(1)" })).is_empty());
        let web = "https://example.com/a";
        assert_eq!(p.atender("web_app_open_link", &json!({ "url": web })), [Efecto::Navegador(web.into())]);
        // Seguidos, no.
        assert!(p.atender("web_app_open_link", &json!({ "url": web })).is_empty());
        p.enlace = None;
        let tg = Efecto::Zumby(ParaZumby::Enlace { url: "https://t.me/rustaldia".into() });
        assert_eq!(p.atender("web_app_open_tg_link", &json!({ "path_full": "/rustaldia" })), [tg]);
        assert!(!es_de_telegram("https://t.me.malo.dev/x") && !es_de_telegram("https://example.com/t.me/"));
    }

    #[test]
    fn lo_que_llega_a_telegram() {
        // Solo si se abrió desde el teclado del bot.
        let datos = json!({ "data": "pedido 3" });
        assert!(Puente::nuevo(false).atender("web_app_data_send", &datos).is_empty());
        let mandado = Efecto::Zumby(ParaZumby::Datos { datos: "pedido 3".into() });
        assert_eq!(Puente::nuevo(true).atender("web_app_data_send", &datos), [mandado, Efecto::Cerrar]);
        assert!(Puente::nuevo(true).atender("web_app_data_send", &json!({ "data": "x".repeat(4097) })).is_empty());

        let mut p = Puente::nuevo(false);
        let v = json!({ "req_id": "r1", "method": "getStorageKeys", "params": {} });
        let (id, metodo) = ("r1".to_string(), "getStorageKeys".to_string());
        let pedido = ParaZumby::Peticion { id: id.clone(), metodo, parametros: "{}".into() };
        assert_eq!(p.atender("web_app_invoke_custom_method", &v), [Efecto::Zumby(pedido)]);
        let r = p.de_zumby(DeZumby::Respuesta { id, resultado: Ok(r#"["a"]"#.into()) });
        assert_eq!(r, [Efecto::Avisar("custom_method_invoked", json!({ "req_id": "r1", "result": ["a"] }))]);
    }

    #[test]
    fn solo_se_escucha_a_la_pagina() {
        assert_eq!(leer("k", r#"["k","web_app_close",""]"#), Some(("web_app_close".into(), Value::Null)));
        assert_eq!(leer("k", r#"["otra","web_app_close",""]"#), None);
        assert_eq!(leer("k", "hola"), None);
    }
}
