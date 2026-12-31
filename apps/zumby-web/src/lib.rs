//! Visor web de Zumby (CLAUDE.md §2 y §5): vídeo local, YouTube y webs, con `wry`.
//!
//! Se usa de dos formas:
//! - **Dentro de la ventana de chat** (por defecto): la app crea el webview como vista hija de
//!   su ventana de Slint con [`preparar`] + `build_as_child`. Funciona en macOS y Windows; en
//!   Linux las vistas hijas solo van en X11, así que allí se usa la otra forma.
//! - **En una ventana aparte**: el ejecutable `zumby-web`, un proceso propio.
//!
//! Seguridad (CLAUDE.md §5):
//! - **No se registra ningún manejador de IPC** en los vídeos y las webs: la página no puede llamar
//!   a nada de Zumby. Las mini apps sí hablan con su ventana, y solo con ella ([`miniapp`]). La app sí puede ejecutar scripts en ella (`evaluate_script`), por ejemplo para arrancar el vídeo.
//! - Las páginas propias y el fichero se sirven por el protocolo interno `zumbyweb`, que solo
//!   da el fichero indicado (nada más del disco).
//! - Solo se navega a nuestras páginas y a YouTube; las ventanas nuevas (enlaces con
//!   `target=_blank`) se abren en el navegador del sistema.
//!
//! YouTube exige la cabecera Referer al reproductor incrustado (error 153). Dos estrategias:
//! - `directa` (la buena): se abre la URL del reproductor con una cabecera Referer propia.
//! - `iframe`: página propia con el reproductor oficial (IFrame API) en un iframe. Da el error 153.

pub mod miniapp;

use std::borrow::Cow;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use wry::http::{HeaderMap, HeaderValue, Request, Response, StatusCode, header};
use wry::{NewWindowResponse, PermissionResponse, WebViewBuilder};

/// Protocolo interno. En macOS y Linux las páginas quedan en `zumbyweb://localhost/...`;
/// en Windows, wry lo traduce a `http://zumbyweb.localhost/...`.
const PROTOCOLO: &str = "zumbyweb";
/// Origen que se manda como Referer a YouTube (la web del proyecto).
const REFERER: &str = "https://zumby.klausus.dev/";
/// Durante cuánto tiempo se intenta arrancar el vídeo al abrir el visor.
pub const ARRANQUE: Duration = Duration::from_secs(10);
/// Máximo que se devuelve en una respuesta parcial (Range) del vídeo.
const TROZO_MAXIMO: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
pub enum Contenido {
    Video(PathBuf),
    YouTube { id: String, directa: bool },
    Url(String),
}

impl Contenido {
    pub fn titulo(&self) -> String {
        match self {
            Contenido::Video(ruta) => {
                zumby_i18n::t!("Vídeo · {}", ruta.file_name().unwrap_or_default().to_string_lossy())
            }
            Contenido::YouTube { .. } => "YouTube".to_string(),
            Contenido::Url(url) => url.clone(),
        }
    }

    /// Si hay un vídeo que arrancar al abrir.
    pub fn tiene_video(&self) -> bool {
        matches!(self, Contenido::Video(_) | Contenido::YouTube { .. })
    }
}

/// Un id de YouTube válido: 11 caracteres de `[A-Za-z0-9_-]`.
pub fn id_youtube_valido(id: &str) -> bool {
    id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Prepara el webview para un contenido: protocolo interno, navegación limitada, ventanas
/// nuevas al navegador del sistema, autoplay y la URL inicial. `desde` es el segundo por el que
/// empieza el vídeo (para seguir donde iba al sacarlo del chat). Falta construirlo (como vista
/// hija de una ventana o en una ventana propia).
pub fn preparar<'a>(contenido: &Contenido, desde: f64) -> WebViewBuilder<'a> {
    let desde = if desde.is_finite() { desde.max(0.0) } else { 0.0 };
    let fichero = match contenido {
        Contenido::Video(ruta) => Some(ruta.clone()),
        _ => None,
    };
    // `#t=` (media fragments) hace que el vídeo empiece en ese segundo.
    let pagina_video = fichero.as_ref().map(|_| PAGINA_VIDEO.replace("{DESDE}", &format!("{desde:.1}")));
    let pagina_youtube = match contenido {
        Contenido::YouTube { id, .. } => Some(
            PAGINA_YOUTUBE
                .replace("{ID}", id)
                .replace("{REFERER}", REFERER)
                .replace("{DESDE}", &(desde as u64).to_string()),
        ),
        _ => None,
    };
    let builder = WebViewBuilder::new()
        .with_autoplay(true)
        .with_asynchronous_custom_protocol(PROTOCOLO.into(), move |_, peticion, respuesta| {
            let fichero = fichero.clone();
            let pagina_video = pagina_video.clone();
            let pagina_youtube = pagina_youtube.clone();
            // En otro hilo: leer del disco no debe frenar la ventana.
            std::thread::spawn(move || {
                let paginas = Paginas { video: pagina_video.as_deref(), youtube: pagina_youtube.as_deref() };
                respuesta.respond(servir(&peticion, fichero.as_deref(), paginas));
            });
        })
        .with_navigation_handler(|url| {
            let permitida = navegacion_permitida(&url);
            if !permitida {
                eprintln!("[zumby-web] navegación bloqueada: {url}");
            }
            permitida
        })
        .with_new_window_req_handler(|url, _| {
            abrir_en_navegador(&url);
            NewWindowResponse::Deny
        });
    match contenido {
        Contenido::Video(_) => builder.with_url(url_interna("video.html")),
        Contenido::YouTube { directa: false, .. } => builder.with_url(url_interna("youtube.html")),
        Contenido::YouTube { id, directa: true } => {
            let mut cabeceras = HeaderMap::new();
            cabeceras.insert(header::REFERER, HeaderValue::from_static(REFERER));
            builder.with_url_and_headers(
                format!(
                    "https://www.youtube-nocookie.com/embed/{id}?autoplay=1&mute=1&playsinline=1&start={}",
                    desde as u64
                ),
                cabeceras,
            )
        }
        Contenido::Url(url) => builder.with_url(url),
    }
}

/// La web de una mini app. Sin cámara, micrófono, ubicación, descargas ni nada guardado de una vez
/// para otra (lo que quiera guardar, en su nube). `al_salir` recibe los enlaces que no se abren en
/// ella: los de Telegram y las ventanas nuevas.
pub fn preparar_miniapp<'a>(
    url: &str,
    script: &str,
    mensaje: impl Fn(String) + 'static,
    al_salir: impl Fn(String) + Clone + 'static,
) -> Result<WebViewBuilder<'a>, String> {
    let prueba = url == miniapp::URL_PRUEBA;
    let url = if prueba { url_interna(miniapp::PRUEBA) } else { url.to_string() };
    if !prueba && !url.starts_with("https://") {
        return Err("la mini app no tiene una dirección segura (https)".into());
    }
    let otra = al_salir.clone();
    let mut builder = WebViewBuilder::new();
    if prueba {
        builder = builder.with_custom_protocol(PROTOCOLO.into(), |_, p| servir_miniapp(&p, miniapp::PRUEBA));
    }
    Ok(builder
        .with_incognito(true)
        .with_devtools(false)
        .with_clipboard(false)
        .with_initialization_script(script)
        .with_permission_handler(|_| PermissionResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_ipc_handler(move |p| mensaje(p.into_body()))
        .with_navigation_handler(move |url| {
            if miniapp::es_de_telegram(&url) {
                al_salir(url);
                return false;
            }
            url.starts_with("https://")
                || url.starts_with("about:")
                || url.starts_with("blob:")
                || (prueba && url == url_interna(miniapp::PRUEBA))
        })
        .with_new_window_req_handler(move |url, _| {
            otra(url);
            NewWindowResponse::Deny
        })
        .with_url(url))
}

/// La barra de una mini app: una página nuestra que solo dice qué se ha pulsado.
pub fn preparar_barra<'a>(pulsado: impl Fn(String) + 'static) -> WebViewBuilder<'a> {
    WebViewBuilder::new()
        .with_incognito(true)
        .with_devtools(false)
        .with_accept_first_mouse(true)
        .with_custom_protocol(PROTOCOLO.into(), |_, p| servir_miniapp(&p, miniapp::BARRA))
        .with_ipc_handler(move |p| pulsado(p.into_body()))
        .with_navigation_handler(|url| url == url_interna(miniapp::BARRA))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_url(url_interna(miniapp::BARRA))
}

fn servir_miniapp(peticion: &Request<Vec<u8>>, cual: &str) -> Respuesta {
    if peticion.uri().path().trim_start_matches('/') != cual {
        return estado(StatusCode::NOT_FOUND);
    }
    pagina(if cual == miniapp::BARRA { include_str!("barra.html") } else { include_str!("prueba.html") }.into())
}

fn url_interna(pagina: &str) -> String {
    if cfg!(windows) {
        format!("http://{PROTOCOLO}.localhost/{pagina}")
    } else {
        format!("{PROTOCOLO}://localhost/{pagina}")
    }
}

fn navegacion_permitida(url: &str) -> bool {
    const PERMITIDAS: [&str; 6] = [
        "zumbyweb://",
        "http://zumbyweb.localhost/",
        "https://www.youtube-nocookie.com/",
        "https://www.youtube.com/",
        "https://youtube.com/",
        "about:",
    ];
    PERMITIDAS.iter().any(|p| url.starts_with(p))
}

/// Abre un enlace en el navegador del sistema (solo http y https).
pub fn abrir_en_navegador(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        eprintln!("[zumby-web] enlace ignorado: {url}");
        return;
    }
    eprintln!("[zumby-web] se abre en el navegador: {url}");
    #[cfg(target_os = "macos")]
    let orden = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let orden = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let orden = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(e) = orden {
        eprintln!("[zumby-web] no se pudo abrir el navegador: {e}");
    }
}

type Respuesta = Response<Cow<'static, [u8]>>;

/// Responde a `zumbyweb://localhost/<ruta>`: las páginas propias y el único fichero permitido.
/// Páginas propias ya rellenadas para este contenido.
struct Paginas<'a> {
    video: Option<&'a str>,
    youtube: Option<&'a str>,
}

fn servir(peticion: &Request<Vec<u8>>, fichero: Option<&Path>, paginas: Paginas) -> Respuesta {
    match peticion.uri().path() {
        "/video.html" => match paginas.video {
            Some(html) => pagina(html.to_string()),
            None => estado(StatusCode::NOT_FOUND),
        },
        "/youtube.html" => match paginas.youtube {
            Some(html) => pagina(html.to_string()),
            None => estado(StatusCode::NOT_FOUND),
        },
        "/medio" => match fichero {
            Some(ruta) => servir_fichero(ruta, peticion.headers().get(header::RANGE)),
            None => estado(StatusCode::NOT_FOUND),
        },
        _ => estado(StatusCode::NOT_FOUND),
    }
}

fn pagina(html: String) -> Respuesta {
    Response::builder()
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .body(Cow::Owned(html.into_bytes()))
        .expect("respuesta válida")
}

fn estado(codigo: StatusCode) -> Respuesta {
    Response::builder().status(codigo).body(Cow::Borrowed(&[][..])).expect("respuesta válida")
}

/// Sirve el fichero con soporte de peticiones parciales (Range → 206): sin esto, `<video>` y
/// `<audio>` fallan en WebKit.
fn servir_fichero(ruta: &Path, rango: Option<&HeaderValue>) -> Respuesta {
    let resultado = (|| -> std::io::Result<Respuesta> {
        let mut f = File::open(ruta)?;
        let total = f.metadata()?.len();
        let tipo = tipo_mime(ruta);
        let Some((inicio, fin)) = rango.and_then(|r| r.to_str().ok()).and_then(|r| interpretar_rango(r, total)) else {
            // Sin Range: se anuncia que se aceptan y se devuelve el principio.
            let mut datos = Vec::new();
            f.take(TROZO_MAXIMO).read_to_end(&mut datos)?;
            let parcial = (datos.len() as u64) < total;
            let mut r = Response::builder()
                .header(header::CONTENT_TYPE, tipo)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_LENGTH, datos.len());
            if parcial {
                r = r
                    .status(StatusCode::PARTIAL_CONTENT)
                    .header(header::CONTENT_RANGE, format!("bytes 0-{}/{total}", datos.len().saturating_sub(1)));
            }
            return Ok(r.body(Cow::Owned(datos)).expect("respuesta válida"));
        };
        let fin = fin.min(inicio + TROZO_MAXIMO - 1);
        f.seek(SeekFrom::Start(inicio))?;
        let mut datos = Vec::with_capacity((fin - inicio + 1) as usize);
        f.take(fin - inicio + 1).read_to_end(&mut datos)?;
        Ok(Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, tipo)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_RANGE, format!("bytes {inicio}-{fin}/{total}"))
            .header(header::CONTENT_LENGTH, datos.len())
            .body(Cow::Owned(datos))
            .expect("respuesta válida"))
    })();
    resultado.unwrap_or_else(|e| {
        eprintln!("[zumby-web] error leyendo {}: {e}", ruta.display());
        estado(StatusCode::INTERNAL_SERVER_ERROR)
    })
}

/// `bytes=INICIO-[FIN]` o `bytes=-SUFIJO`. Devuelve el rango cerrado `[inicio, fin]`.
fn interpretar_rango(valor: &str, total: u64) -> Option<(u64, u64)> {
    let (a, b) = valor.strip_prefix("bytes=")?.split(',').next()?.trim().split_once('-')?;
    if total == 0 {
        return None;
    }
    let (inicio, fin) = if a.is_empty() {
        let sufijo: u64 = b.parse().ok()?;
        (total.saturating_sub(sufijo), total - 1)
    } else {
        let inicio: u64 = a.parse().ok()?;
        let fin = if b.is_empty() { total - 1 } else { b.parse::<u64>().ok()?.min(total - 1) };
        (inicio, fin)
    };
    (inicio <= fin).then_some((inicio, fin))
}

fn tipo_mime(ruta: &Path) -> &'static str {
    match ruta.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("m4a") => "audio/mp4",
        Some("mp3") => "audio/mpeg",
        Some("ogg" | "oga" | "opus") => "audio/ogg",
        Some("pdf") => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// Visor de vídeo. `medio` es relativo para que funcione con el origen de cada plataforma.
const PAGINA_VIDEO: &str = r#"<!doctype html>
<html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; media-src 'self'; style-src 'unsafe-inline'">
<style>html,body{margin:0;height:100%;background:#000}video{width:100%;height:100%;outline:none}</style>
</head><body><video id="v" controls playsinline src="medio#t={DESDE}"></video></body></html>"#;

/// Segundo por el que va el vídeo (para seguir en otro sitio). Lo lanza la app.
pub const SCRIPT_TIEMPO: &str =
    r#"(() => { const v = document.querySelector("video"); return v ? v.currentTime : 0; })()"#;

/// Arranca el vídeo de la página (el local o el de YouTube). Lo lanza la app, no la página.
pub const SCRIPT_ARRANCAR: &str = r#"(() => {
  const v = document.querySelector("video");
  if (!v) return "sin vídeo";
  if (!v.paused && v.currentTime > 0) return "sonando";
  v.play();
  return "play";
})()"#;

/// Reproductor oficial de YouTube (IFrame API) en un iframe de youtube-nocookie.com.
/// `zumbyEstado` solo lo lee la app con `evaluate_script_with_callback` (modo diagnóstico).
const PAGINA_YOUTUBE: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><meta name="referrer" content="strict-origin-when-cross-origin">
<style>html,body{margin:0;height:100%;background:#000}#p{width:100%;height:100%}</style>
</head><body><div id="p"></div>
<script>
window.zumbyEstado = { fase: "cargando api" };
function onYouTubeIframeAPIReady() {
  zumbyEstado.fase = "api lista";
  new YT.Player("p", {
    host: "https://www.youtube-nocookie.com",
    videoId: "{ID}",
    playerVars: { autoplay: 1, mute: 1, playsinline: 1, start: {DESDE}, origin: "{REFERER}" },
    events: {
      onReady: (e) => { zumbyEstado.fase = "listo"; e.target.playVideo(); },
      onStateChange: (e) => { zumbyEstado.estado = e.data; zumbyEstado.t = e.target.getCurrentTime(); },
      onError: (e) => { zumbyEstado.error = e.data; }
    }
  });
}
</script>
<script src="https://www.youtube.com/iframe_api"></script>
</body></html>"#;

/// Estado del reproductor para el modo diagnóstico.
pub const SCRIPT_DIAGNOSTICO: &str = r#"(() => {
  const v = document.querySelector("video");
  const err = document.querySelector(".ytp-error-content-wrap-reason, .ytp-error");
  return {
    url: location.href.slice(0, 60),
    referrer: document.referrer,
    visible: document.visibilityState,
    zumby: window.zumbyEstado || null,
    error: err ? err.innerText.trim().slice(0, 100) : null,
    video: v ? { listo: v.readyState, t: Math.round(v.currentTime * 10) / 10, pausado: v.paused,
                 duracion: v.duration, ancho: v.videoWidth, error: v.error && v.error.code } : null
  };
})()"#;

#[cfg(test)]
mod tests {
    use super::{id_youtube_valido, interpretar_rango};

    #[test]
    fn rangos() {
        assert_eq!(interpretar_rango("bytes=0-1", 100), Some((0, 1)));
        assert_eq!(interpretar_rango("bytes=10-", 100), Some((10, 99)));
        assert_eq!(interpretar_rango("bytes=-20", 100), Some((80, 99)));
        assert_eq!(interpretar_rango("bytes=50-500", 100), Some((50, 99)));
        assert_eq!(interpretar_rango("bytes=90-10", 100), None);
        assert_eq!(interpretar_rango("items=0-1", 100), None);
    }

    #[test]
    fn ids_de_youtube() {
        assert!(id_youtube_valido("M7lc1UVf-VE"));
        assert!(!id_youtube_valido("M7lc1UVf-V"));
        assert!(!id_youtube_valido("../etc/pass"));
    }
}
