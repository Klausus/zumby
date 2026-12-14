//! `zumby-web`: webview bajo demanda, en su propio proceso (CLAUDE.md §2 y §5).
//!
//! Esqueleto: abre la URL que recibe como argumento en una ventana.
//! Falta: hablar con la app por JSON-RPC (abrir, cerrar, varias ventanas), el visor de vídeo
//! y el origen `https` propio para YouTube.
//!
//! Seguridad: **no se registra ningún manejador de IPC**, así que la página no puede llamar
//! a nada de Zumby.

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

fn main() -> wry::Result<()> {
    let Some(url) = std::env::args().nth(1) else {
        eprintln!("uso: zumby-web <url>");
        std::process::exit(2);
    };
    if !(url.starts_with("https://") || url.starts_with("http://") || url.starts_with("file://")) {
        eprintln!("[zumby-web] solo se admiten URL http, https o file: {url}");
        std::process::exit(2);
    }

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("Zumby")
        .with_inner_size(LogicalSize::new(960.0, 600.0))
        .build(&event_loop)
        .expect("no se pudo crear la ventana");

    let builder = WebViewBuilder::new().with_url(url);

    #[cfg(not(target_os = "linux"))]
    let _webview = builder.build(&window)?;

    #[cfg(target_os = "linux")]
    let _webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("tao crea una caja GTK por defecto"))?
    };

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            *control_flow = ControlFlow::Exit;
        }
    })
}
