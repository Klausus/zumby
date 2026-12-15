//! `zumby-web`: webview bajo demanda, en su propio proceso (CLAUDE.md §2 y §5).
//!
//! Uso:
//!   zumby-web video <ruta>                     visor de un vídeo local
//!   zumby-web youtube <id> [iframe|directa]    reproductor de YouTube (ver más abajo)
//!   zumby-web url <url-http(s)>                una web cualquiera
//! Opciones:
//!   --acoplado X Y ANCHO ALTO  ventana sin marco del sistema en esa posición (píxeles físicos),
//!                              pegada a la ventana de chat y con su mismo estilo: una página
//!                              propia dibuja el borde y la barra de título (con ✕) y el contenido
//!                              va encima, en una vista hija. Lee órdenes por stdin, una por línea:
//!                              `mover X Y ANCHO ALTO`, `mostrar`, `ocultar`, `cerrar`. Se cierra
//!                              al acabarse stdin (si la app se cierra, el visor también).
//!   --diagnostico S            imprime cada segundo, durante S s, el estado de la página
//!   --salir-tras S             se cierra a los S s
//!
//! (Las órdenes por stdin son texto simple para la prueba de la fase 0; en la app serán JSON-RPC.)
//!
//! Falta (fase 1): hablar con la app por JSON-RPC por stdio (abrir, cerrar, varias ventanas).
//!
//! Seguridad (CLAUDE.md §5):
//! - **No se registra ningún manejador de IPC**: la página no puede llamar a nada de Zumby.
//!   El modo diagnóstico usa `evaluate_script_with_callback`, que solo puede iniciar la app.
//! - Las páginas propias y el fichero se sirven por el protocolo interno `zumbyweb`, que solo
//!   da el fichero recibido por argumento (nada más del disco).
//! - Solo se navega a nuestras páginas y a YouTube; las ventanas nuevas (enlaces con
//!   `target=_blank`) se abren en el navegador del sistema.
//!
//! YouTube exige la cabecera Referer al reproductor incrustado (error 153). Dos estrategias:
//! - `iframe`: página propia con el reproductor oficial (IFrame API) dentro de un iframe.
//! - `directa`: se abre la URL del reproductor en la ventana, con una cabecera Referer propia.

use std::borrow::Cow;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::http::{HeaderMap, HeaderValue, Request, Response, StatusCode, header};
use wry::{NewWindowResponse, Rect, WebView, WebViewBuilder};

/// Protocolo interno. En macOS y Linux las páginas quedan en `zumbyweb://localhost/...`;
/// en Windows, wry lo traduce a `http://zumbyweb.localhost/...`.
const PROTOCOLO: &str = "zumbyweb";
/// Origen que se manda como Referer a YouTube (la web del proyecto).
const REFERER: &str = "https://zumby.klausus.dev/";
/// Durante cuánto tiempo se intenta arrancar el vídeo al abrir el visor.
const ARRANQUE: Duration = Duration::from_secs(10);
/// Máximo que se devuelve en una respuesta parcial (Range) del vídeo.
const TROZO_MAXIMO: u64 = 4 * 1024 * 1024;

enum Contenido {
    Video(PathBuf),
    YouTube { id: String, directa: bool },
    Url(String),
}

/// Posición y tamaño en píxeles físicos.
#[derive(Clone, Copy, Debug)]
struct Geometria {
    x: i32,
    y: i32,
    ancho: u32,
    alto: u32,
}

struct Argumentos {
    contenido: Contenido,
    acoplado: Option<Geometria>,
    diagnostico: Option<u64>,
    salir_tras: Option<u64>,
}

/// Órdenes de la app al visor acoplado (llegan por stdin).
#[derive(Debug)]
enum Orden {
    Mover(Geometria),
    Mostrar(bool),
    Cerrar,
}

fn main() -> wry::Result<()> {
    let Argumentos { contenido, acoplado, diagnostico, salir_tras } = argumentos().unwrap_or_else(|e| {
        eprintln!("[zumby-web] {e}");
        eprintln!(
            "uso: zumby-web video <ruta> | youtube <id> [iframe|directa] | url <url> \
             [--acoplado X Y ANCHO ALTO] [--diagnostico S] [--salir-tras S]"
        );
        std::process::exit(2);
    });

    let event_loop = EventLoopBuilder::<Orden>::with_user_event().build();
    let mut ventana = WindowBuilder::new().with_title("Zumby");
    ventana = match acoplado {
        Some(g) => ventana
            .with_decorations(false)
            .with_transparent(true)
            .with_position(PhysicalPosition::new(g.x, g.y))
            .with_inner_size(PhysicalSize::new(g.ancho, g.alto)),
        None => ventana.with_inner_size(LogicalSize::new(960.0, 560.0)),
    };
    let window = ventana.build(&event_loop).expect("no se pudo crear la ventana");

    if acoplado.is_some() {
        let proxy = event_loop.create_proxy();
        std::thread::spawn(move || {
            for linea in std::io::stdin().lines() {
                let Ok(linea) = linea else { break };
                match interpretar_orden(&linea) {
                    Some(orden) => {
                        let _ = proxy.send_event(orden);
                    }
                    None => eprintln!("[zumby-web] orden desconocida: {linea}"),
                }
            }
            // Sin stdin, la app ya no está: el visor se cierra.
            let _ = proxy.send_event(Orden::Cerrar);
        });
    }

    let fichero = match &contenido {
        Contenido::Video(ruta) => Some(ruta.clone()),
        _ => None,
    };
    let pagina_youtube = match &contenido {
        Contenido::YouTube { id, .. } => Some(PAGINA_YOUTUBE.replace("{ID}", id).replace("{REFERER}", REFERER)),
        _ => None,
    };

    let mut builder = WebViewBuilder::new()
        .with_autoplay(true)
        .with_asynchronous_custom_protocol(PROTOCOLO.into(), move |_, peticion, respuesta| {
            let fichero = fichero.clone();
            let pagina_youtube = pagina_youtube.clone();
            // En otro hilo: leer del disco no debe frenar la ventana.
            std::thread::spawn(move || {
                respuesta.respond(servir(&peticion, fichero.as_deref(), pagina_youtube.as_deref()));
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

    let titulo = match &contenido {
        Contenido::Video(ruta) => format!("Vídeo · {}", ruta.file_name().unwrap_or_default().to_string_lossy()),
        Contenido::YouTube { .. } => "YouTube".to_string(),
        Contenido::Url(url) => url.clone(),
    };
    window.set_title(&format!("Zumby · {titulo}"));

    // Acoplado: primero el marco (detrás), luego el contenido encima.
    let marco = match acoplado {
        Some(_) => Some(crear_marco(&window, &titulo, event_loop.create_proxy())?),
        None => None,
    };

    builder = match &contenido {
        Contenido::Video(_) => builder.with_url(url_interna("video.html")),
        Contenido::YouTube { directa: false, .. } => builder.with_url(url_interna("youtube.html")),
        Contenido::YouTube { id, directa: true } => {
            let mut cabeceras = HeaderMap::new();
            cabeceras.insert(header::REFERER, HeaderValue::from_static(REFERER));
            builder.with_url_and_headers(
                format!("https://www.youtube-nocookie.com/embed/{id}?autoplay=1&mute=1&playsinline=1"),
                cabeceras,
            )
        }
        Contenido::Url(url) => builder.with_url(url),
    };

    let webview = if marco.is_some() {
        // Vista hija: en Linux solo funciona en X11, pero en Wayland no se usa el modo acoplado.
        builder.with_bounds(hueco_contenido(&window)).build_as_child(&window)?
    } else {
        construir(builder, &window)?
    };

    // En ventana aparte, el visor se abre porque el usuario lo ha pedido: al frente. Acoplado,
    // el foco se queda en el chat.
    if acoplado.is_none() {
        window.set_focus();
    }

    // Arranque del vídeo: WebKit rechaza el play() de la propia página (NotAllowedError, aunque
    // esté sin sonido), pero acepta el que lanza la app con evaluate_script, que cuenta como
    // acción del usuario (y lo es: acaba de pulsar el vídeo). Se reintenta hasta que suena.
    let sonando = Arc::new(AtomicBool::new(!matches!(contenido, Contenido::Video(_) | Contenido::YouTube { .. })));
    let inicio = Instant::now();
    let mut siguiente_diagnostico = inicio + Duration::from_secs(1);
    let mut siguiente_arranque = inicio + Duration::from_millis(500);
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let ahora = Instant::now();
        let transcurrido = inicio.elapsed();
        if salir_tras.is_some_and(|s| transcurrido > Duration::from_secs(s)) {
            *control_flow = ControlFlow::Exit;
            return;
        }
        let mut despertar: Option<Instant> = None;
        if !sonando.load(Ordering::Relaxed) && transcurrido < ARRANQUE {
            if ahora >= siguiente_arranque {
                let sonando = sonando.clone();
                let _ = webview.evaluate_script_with_callback(SCRIPT_ARRANCAR, move |estado| {
                    if estado.contains("sonando") {
                        eprintln!("[zumby-web] vídeo en marcha a los {:?}", transcurrido);
                        sonando.store(true, Ordering::Relaxed);
                    }
                });
                siguiente_arranque = ahora + Duration::from_millis(500);
            }
            despertar = Some(siguiente_arranque);
        }
        let diagnosticando = diagnostico.is_some_and(|s| transcurrido <= Duration::from_secs(s));
        if diagnosticando || salir_tras.is_some() {
            if ahora >= siguiente_diagnostico {
                if diagnosticando {
                    let segundo = transcurrido.as_secs();
                    let _ = webview.evaluate_script_with_callback(SCRIPT_DIAGNOSTICO, move |estado| {
                        eprintln!("[zumby-web] t={segundo:>2}s {estado}");
                    });
                }
                siguiente_diagnostico += Duration::from_secs(1);
            }
            despertar = Some(despertar.map_or(siguiente_diagnostico, |d| d.min(siguiente_diagnostico)));
        }
        if let Some(d) = despertar {
            *control_flow = ControlFlow::WaitUntil(d);
        }
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } | Event::UserEvent(Orden::Cerrar) => {
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(Orden::Mover(g)) => {
                window.set_outer_position(PhysicalPosition::new(g.x, g.y));
                window.set_inner_size(PhysicalSize::new(g.ancho, g.alto));
            }
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => {
                if let Some(marco) = &marco {
                    let _ = marco.set_bounds(rectangulo(&window, 0.0, 0.0, 0.0, 0.0));
                    let _ = webview.set_bounds(hueco_contenido(&window));
                }
            }
            Event::UserEvent(Orden::Mostrar(visible)) => window.set_visible(visible),
            _ => {}
        }
    })
}

#[cfg(not(target_os = "linux"))]
fn construir(builder: WebViewBuilder, window: &tao::window::Window) -> wry::Result<WebView> {
    builder.build(window)
}

#[cfg(target_os = "linux")]
fn construir(builder: WebViewBuilder, window: &tao::window::Window) -> wry::Result<WebView> {
    use tao::platform::unix::WindowExtUnix;
    use wry::WebViewBuilderExtUnix;
    builder.build_gtk(window.default_vbox().expect("tao crea una caja GTK por defecto"))
}

/// Medidas del marco, en píxeles lógicos (iguales que en la ventana de chat de Slint):
/// borde de 1 px, barra de título de 30 px, línea de 1 px y margen de 8 px alrededor del vídeo.
/// El borde izquierdo no se dibuja: es el borde derecho del chat.
const MARGEN_SUPERIOR: f64 = 1.0 + 30.0 + 1.0 + 8.0;
const MARGEN_LADOS: f64 = 8.0;
const MARGEN_DERECHO: f64 = 8.0 + 1.0;
const MARGEN_INFERIOR: f64 = 8.0 + 1.0;

/// Rectángulo de la ventana menos los márgenes (arriba, derecha, abajo, izquierda), en lógicos.
fn rectangulo(window: &tao::window::Window, arriba: f64, derecha: f64, abajo: f64, izquierda: f64) -> Rect {
    let tamano = window.inner_size().to_logical::<f64>(window.scale_factor());
    Rect {
        position: wry::dpi::LogicalPosition::new(izquierda, arriba).into(),
        size: wry::dpi::LogicalSize::new(
            (tamano.width - izquierda - derecha).max(1.0),
            (tamano.height - arriba - abajo).max(1.0),
        )
        .into(),
    }
}

fn hueco_contenido(window: &tao::window::Window) -> Rect {
    rectangulo(window, MARGEN_SUPERIOR, MARGEN_DERECHO, MARGEN_INFERIOR, MARGEN_LADOS)
}

/// Página propia que dibuja el marco del visor acoplado. El ✕ es un enlace a `cerrar`, que se
/// intercepta aquí: no hay IPC, y esta página no tiene contenido de terceros.
fn crear_marco(
    window: &tao::window::Window,
    titulo: &str,
    proxy: tao::event_loop::EventLoopProxy<Orden>,
) -> wry::Result<WebView> {
    let html = PAGINA_MARCO.replace("{TITULO}", &escapar_html(titulo));
    WebViewBuilder::new()
        .with_transparent(true)
        .with_bounds(rectangulo(window, 0.0, 0.0, 0.0, 0.0))
        .with_custom_protocol(PROTOCOLO.into(), move |_, peticion| match peticion.uri().path() {
            "/marco.html" => pagina(html.clone()),
            _ => estado(StatusCode::NOT_FOUND),
        })
        .with_navigation_handler(move |url| {
            if url.ends_with("/cerrar") {
                let _ = proxy.send_event(Orden::Cerrar);
                return false;
            }
            url.ends_with("/marco.html")
        })
        .with_url(url_interna("marco.html"))
        .build_as_child(window)
}

fn escapar_html(texto: &str) -> String {
    texto.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn interpretar_orden(linea: &str) -> Option<Orden> {
    let mut partes = linea.split_whitespace();
    match partes.next()? {
        "mover" => Some(Orden::Mover(interpretar_geometria(&partes.collect::<Vec<_>>())?)),
        "mostrar" => Some(Orden::Mostrar(true)),
        "ocultar" => Some(Orden::Mostrar(false)),
        "cerrar" => Some(Orden::Cerrar),
        _ => None,
    }
}

fn interpretar_geometria(valores: &[&str]) -> Option<Geometria> {
    let [x, y, ancho, alto] = valores else { return None };
    Some(Geometria { x: x.parse().ok()?, y: y.parse().ok()?, ancho: ancho.parse().ok()?, alto: alto.parse().ok()? })
}

fn argumentos() -> Result<Argumentos, String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut segundos = |opcion: &str| -> Result<Option<u64>, String> {
        let Some(i) = args.iter().position(|a| a == opcion) else { return Ok(None) };
        let valor = args.get(i + 1).and_then(|s| s.parse().ok()).ok_or(format!("{opcion} necesita segundos"))?;
        args.drain(i..=i + 1);
        Ok(Some(valor))
    };
    let diagnostico = segundos("--diagnostico")?;
    let salir_tras = segundos("--salir-tras")?;
    let mut acoplado = None;
    if let Some(i) = args.iter().position(|a| a == "--acoplado") {
        let valores: Vec<&str> = args.iter().skip(i + 1).take(4).map(String::as_str).collect();
        acoplado = Some(interpretar_geometria(&valores).ok_or("--acoplado necesita X Y ANCHO ALTO")?);
        args.drain(i..=i + 4);
    }
    let contenido = match (args.first().map(String::as_str), args.get(1)) {
        (Some("video"), Some(ruta)) => {
            let ruta = std::fs::canonicalize(ruta).map_err(|e| format!("no se encuentra {ruta}: {e}"))?;
            Contenido::Video(ruta)
        }
        (Some("youtube"), Some(id)) => {
            let valido = id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            if !valido {
                return Err(format!("id de YouTube no válido: {id}"));
            }
            let directa = args.get(2).is_some_and(|e| e == "directa");
            Contenido::YouTube { id: id.clone(), directa }
        }
        (Some("url"), Some(url)) if url.starts_with("https://") || url.starts_with("http://") => {
            Contenido::Url(url.clone())
        }
        _ => return Err("argumentos no válidos".into()),
    };
    Ok(Argumentos { contenido, acoplado, diagnostico, salir_tras })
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
fn abrir_en_navegador(url: &str) {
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
fn servir(peticion: &Request<Vec<u8>>, fichero: Option<&Path>, pagina_youtube: Option<&str>) -> Respuesta {
    match peticion.uri().path() {
        "/video.html" if fichero.is_some() => pagina(PAGINA_VIDEO.to_string()),
        "/youtube.html" => match pagina_youtube {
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
</head><body><video id="v" controls playsinline src="medio"></video></body></html>"#;

/// Marco del visor acoplado: mismo borde, barra de título y colores que la ventana de chat.
const PAGINA_MARCO: &str = r##"<!doctype html>
<html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'">
<style>
html, body { margin: 0; height: 100%; background: transparent; overflow: hidden;
  font: 13px "Segoe UI", -apple-system, "Noto Sans", sans-serif; -webkit-user-select: none; cursor: default; }
.marco { box-sizing: border-box; height: 100%; display: flex; flex-direction: column; overflow: hidden;
  border: 1px solid #7f9fc8; border-left: none; border-radius: 0 8px 8px 0;
  background: linear-gradient(180deg, #e3eefb 0, #f7fafe 86px, #f7fafe 100%); }
.barra { height: 30px; flex: none; display: flex; align-items: center; padding: 0 4px 0 10px;
  background: linear-gradient(180deg, #f5f9fe 0%, #d6e4f5 100%); border-bottom: 1px solid #b5cbe6; }
.titulo { flex: 1; color: #16406f; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.boton { width: 30px; height: 22px; border-radius: 4px; display: flex; align-items: center; justify-content: center; }
.boton:hover { background: #c7d9ef; }
.hueco { margin: 8px; flex: 1; background: #000; }
</style></head><body><div class="marco">
<div class="barra"><span class="titulo">{TITULO}</span>
<a class="boton" href="cerrar" title="Cerrar"><svg width="10" height="10" viewBox="0 0 10 10">
<path d="M 1.5 1.5 L 8.5 8.5 M 8.5 1.5 L 1.5 8.5" stroke="#2c4a6e" stroke-width="1.4" fill="none"/></svg></a></div>
<div class="hueco"></div></div></body></html>"##;

/// Arranca el vídeo de la página (el local o el de YouTube). Lo lanza la app, no la página.
const SCRIPT_ARRANCAR: &str = r#"(() => {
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
    playerVars: { autoplay: 1, mute: 1, playsinline: 1, origin: "{REFERER}" },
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
const SCRIPT_DIAGNOSTICO: &str = r#"(() => {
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
    use super::{Orden, interpretar_orden, interpretar_rango};

    #[test]
    fn ordenes() {
        assert!(
            matches!(interpretar_orden("mover 10 -20 300 400"), Some(Orden::Mover(g)) if g.y == -20 && g.alto == 400)
        );
        assert!(matches!(interpretar_orden("ocultar"), Some(Orden::Mostrar(false))));
        assert!(matches!(interpretar_orden("cerrar"), Some(Orden::Cerrar)));
        assert!(interpretar_orden("mover 1 2 3").is_none());
        assert!(interpretar_orden("borrar todo").is_none());
    }

    #[test]
    fn rangos() {
        assert_eq!(interpretar_rango("bytes=0-1", 100), Some((0, 1)));
        assert_eq!(interpretar_rango("bytes=10-", 100), Some((10, 99)));
        assert_eq!(interpretar_rango("bytes=-20", 100), Some((80, 99)));
        assert_eq!(interpretar_rango("bytes=50-500", 100), Some((50, 99)));
        assert_eq!(interpretar_rango("bytes=90-10", 100), None);
        assert_eq!(interpretar_rango("items=0-1", 100), None);
    }
}
