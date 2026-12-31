//! `zumby-web`: el visor web en una ventana aparte, en su propio proceso (CLAUDE.md §2 y §5).
//! Lo usa la app cuando el usuario elige "ventana aparte" o cuando no se puede meter el visor
//! dentro de la ventana de chat (Linux). La lógica está en la librería (`lib.rs`).
//!
//! Uso:
//!   zumby-web video <ruta>                     visor de un vídeo local
//!   zumby-web youtube <id> [iframe|directa]    reproductor de YouTube
//!   zumby-web url <url-http(s)>                una web cualquiera
//!   zumby-web miniapp                          una mini app de Telegram (`miniapp::Apertura` por la
//!                                              entrada; después, un JSON por línea en cada sentido)
//! Opciones (para pruebas):
//!   --desde S         empieza el vídeo en el segundo S (al sacarlo del chat sigue donde iba)
//!   --diagnostico S   imprime cada segundo, durante S s, el estado de la página
//!   --salir-tras S    se cierra a los S s
//!   --probar N,N      (miniapp, con su página de pruebas) pulsa esos botones al cargar
//!   --registro        (miniapp) apunta lo que se dicen la página y la ventana
//!
//! Falta (fase 1): hablar con la app por JSON-RPC por stdio (abrir, cerrar, varias ventanas).

mod ventana_miniapp;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::{WebView, WebViewBuilder};
use zumby_web::{ARRANQUE, Contenido, SCRIPT_ARRANCAR, SCRIPT_DIAGNOSTICO, id_youtube_valido, preparar};

struct Argumentos {
    contenido: Contenido,
    desde: f64,
    diagnostico: Option<u64>,
    salir_tras: Option<u64>,
}

fn main() -> wry::Result<()> {
    // El de la app, que es quien lo abre.
    zumby_i18n::poner(
        std::env::var(zumby_i18n::VARIABLE)
            .map_or_else(|_| zumby_i18n::Idioma::del_sistema(), |i| zumby_i18n::Idioma::de(&i)),
    );
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "miniapp") {
        let valor = |o: &str| args.iter().position(|a| a == o).and_then(|i| args.get(i + 1));
        // Cuando la abre la app, por la variable de entorno.
        let probar = valor("--probar").cloned().or_else(|| std::env::var("ZUMBY_MINIAPP_PROBAR").ok());
        let probar = probar.map(|v| v.split(',').filter_map(|n| n.parse().ok()).collect());
        let salir = valor("--salir-tras").and_then(|s| s.parse().ok());
        if let Err(e) =
            ventana_miniapp::abrir(probar.unwrap_or_default(), salir, args.iter().any(|a| a == "--registro"))
        {
            eprintln!("[zumby-web] no se pudo abrir la mini app: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let Argumentos { contenido, desde, diagnostico, salir_tras } = argumentos().unwrap_or_else(|e| {
        eprintln!("[zumby-web] {e}");
        eprintln!(
            "uso: zumby-web video <ruta> | youtube <id> [iframe|directa] | url <url> \
             [--desde S] [--diagnostico S] [--salir-tras S]"
        );
        std::process::exit(2);
    });

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title(format!("Zumby · {}", contenido.titulo()))
        .with_inner_size(LogicalSize::new(960.0, 560.0))
        .build(&event_loop)
        .expect("no se pudo crear la ventana");
    let webview = construir(preparar(&contenido, desde), &window)?;

    // El visor se abre porque el usuario lo ha pedido: al frente.
    window.set_focus();

    // Arranque del vídeo: WebKit rechaza el play() de la propia página (NotAllowedError, aunque
    // esté sin sonido), pero acepta el que lanza la app con evaluate_script, que cuenta como
    // acción del usuario (y lo es: acaba de pulsar el vídeo). Se reintenta hasta que suena.
    let sonando = Arc::new(AtomicBool::new(!contenido.tiene_video()));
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
                arrancar(&webview, &sonando, transcurrido);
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
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            *control_flow = ControlFlow::Exit;
        }
    })
}

fn arrancar(webview: &WebView, sonando: &Arc<AtomicBool>, transcurrido: Duration) {
    let sonando = sonando.clone();
    let _ = webview.evaluate_script_with_callback(SCRIPT_ARRANCAR, move |estado| {
        if estado.contains("sonando") {
            eprintln!("[zumby-web] vídeo en marcha a los {transcurrido:?}");
            sonando.store(true, Ordering::Relaxed);
        }
    });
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

fn argumentos() -> Result<Argumentos, String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut desde = 0.0;
    if let Some(i) = args.iter().position(|a| a == "--desde") {
        desde = args.get(i + 1).and_then(|s| s.parse().ok()).ok_or("--desde necesita segundos")?;
        args.drain(i..=i + 1);
    }
    let mut segundos = |opcion: &str| -> Result<Option<u64>, String> {
        let Some(i) = args.iter().position(|a| a == opcion) else { return Ok(None) };
        let valor = args.get(i + 1).and_then(|s| s.parse().ok()).ok_or(format!("{opcion} necesita segundos"))?;
        args.drain(i..=i + 1);
        Ok(Some(valor))
    };
    let diagnostico = segundos("--diagnostico")?;
    let salir_tras = segundos("--salir-tras")?;
    let contenido = match (args.first().map(String::as_str), args.get(1)) {
        (Some("video"), Some(ruta)) => {
            let ruta = std::fs::canonicalize(ruta).map_err(|e| format!("no se encuentra {ruta}: {e}"))?;
            Contenido::Video(ruta)
        }
        (Some("youtube"), Some(id)) if id_youtube_valido(id) => {
            let directa = args.get(2).is_some_and(|e| e == "directa");
            Contenido::YouTube { id: id.clone(), directa }
        }
        (Some("url"), Some(url)) if url.starts_with("https://") || url.starts_with("http://") => {
            Contenido::Url(url.clone())
        }
        _ => return Err("argumentos no válidos".into()),
    };
    Ok(Argumentos { contenido, desde, diagnostico, salir_tras })
}
