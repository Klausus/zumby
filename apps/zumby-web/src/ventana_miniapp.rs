//! La ventana de una mini app: la web y, debajo, la barra con sus botones (que también enseña sus
//! diálogos). La barra es otra vista y solo se crea cuando hace falta.

use std::cell::RefCell;
use std::io::{BufRead, Write};
use std::rc::Rc;
use zumby_i18n::t;

use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use wry::{Rect, WebView};
use zumby_web::miniapp::{self, Apertura, DeZumby, Efecto, ParaZumby, Puente};
use zumby_web::{preparar_barra, preparar_miniapp};

const MEDIDAS: (f64, f64) = (420.0, 720.0);
const ALTO_BARRA: f64 = 60.0;

enum Suceso {
    /// Un mensaje de la página.
    Pagina(String),
    Barra(String),
    /// La página quiere ir a otro sitio (o abrir otra ventana).
    Enlace(String),
    Zumby(DeZumby),
    /// La app se ha cerrado.
    SinZumby,
}

struct Ventana {
    window: Window,
    web: WebView,
    barra: Option<WebView>,
    /// La barra ya ha cargado.
    barra_lista: bool,
    puente: Puente,
    proxy: EventLoopProxy<Suceso>,
    /// Apunta lo que se dicen la página y la ventana.
    registro: bool,
}

impl Ventana {
    fn colocar(&self) {
        let m = self.window.inner_size().to_logical::<f64>(self.window.scale_factor());
        let b = &self.puente.barra;
        let abajo = if b.vacia() || b.entera() { 0.0 } else { ALTO_BARRA };
        let hueco = |y: f64, alto: f64| Rect {
            position: LogicalPosition::new(0.0, y).into(),
            size: LogicalSize::new(m.width, alto.max(1.0)).into(),
        };
        let _ = self.web.set_bounds(hueco(0.0, m.height - abajo));
        if let Some(barra) = &self.barra {
            let _ = barra.set_visible(!b.vacia());
            let _ = barra.set_bounds(if b.entera() {
                hueco(0.0, m.height)
            } else {
                hueco(m.height - ALTO_BARRA, ALTO_BARRA)
            });
        }
        self.avisar(
            "viewport_changed",
            &serde_json::json!({ "width": m.width, "height": m.height - abajo, "is_state_stable": true, "is_expanded": true }),
        );
    }

    fn avisar(&self, evento: &str, datos: &serde_json::Value) {
        if self.registro {
            eprintln!("→ {evento} {datos}");
        }
        let _ = self.web.evaluate_script(&miniapp::script_evento(evento, datos));
    }

    fn pintar_barra(&mut self) {
        if self.barra.is_none() && !self.puente.barra.vacia() {
            let proxy = self.proxy.clone();
            let hecha = preparar_barra(move |que| {
                let _ = proxy.send_event(Suceso::Barra(que));
            })
            .build_as_child(&self.window);
            match hecha {
                Ok(b) => self.barra = Some(b),
                Err(e) => eprintln!("[zumby-web] no se pudo crear la barra: {e}"),
            }
        }
        if let Some(b) = self.barra.as_ref().filter(|_| self.barra_lista) {
            let _ = b.evaluate_script(&format!("pintar({})", serde_json::json!(self.puente.barra)));
        }
        self.colocar();
    }

    /// Devuelve si hay que cerrar.
    fn hacer(&mut self, efectos: Vec<Efecto>) -> bool {
        for e in efectos {
            match e {
                Efecto::Avisar(evento, datos) => self.avisar(evento, &datos),
                Efecto::Barra => self.pintar_barra(),
                Efecto::Medidas => self.colocar(),
                Efecto::Navegador(url) => zumby_web::abrir_en_navegador(&url),
                Efecto::Zumby(p) => decir(&p),
                Efecto::Cerrar => return true,
            }
        }
        false
    }
}

fn decir(p: &ParaZumby) {
    let mut salida = std::io::stdout().lock();
    let _ = writeln!(salida, "{}", serde_json::json!(p));
    let _ = salida.flush();
}

/// Abre la mini app que llega por la entrada y no vuelve. `probar`: pulsa ese botón de la página de
/// pruebas al cargar. `registro`: apunta todo lo que se dicen, también los datos (solo para probar a
/// mano; la app no lo usa).
pub fn abrir(probar: Vec<u32>, salir_tras: Option<u64>, registro: bool) -> Result<(), String> {
    let mut linea = String::new();
    std::io::stdin().lock().read_line(&mut linea).map_err(|e| e.to_string())?;
    let apertura: Apertura = serde_json::from_str(&linea).map_err(|e| format!("apertura no válida: {e}"))?;

    let event_loop = EventLoopBuilder::<Suceso>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title(&apertura.titulo)
        .with_inner_size(LogicalSize::new(MEDIDAS.0, MEDIDAS.1))
        .with_min_inner_size(LogicalSize::new(300.0, 380.0))
        .build(&event_loop)
        .map_err(|e| e.to_string())?;
    let proxy = event_loop.create_proxy();
    let (de_pagina, de_enlace) = (proxy.clone(), proxy.clone());
    let clave = clave();
    let web = preparar_miniapp(
        &apertura.url,
        &miniapp::script(&clave),
        move |m| {
            let _ = de_pagina.send_event(Suceso::Pagina(m));
        },
        move |url| {
            let _ = de_enlace.send_event(Suceso::Enlace(url));
        },
    )?;
    let web = construir(web, &window).map_err(|e| e.to_string())?;
    window.set_focus();
    #[cfg(target_os = "macos")]
    menu_edicion();

    // Lo que diga la app; si se cierra, la mini app también.
    let de_zumby = proxy.clone();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            match serde_json::from_str(&l) {
                Ok(d) => drop(de_zumby.send_event(Suceso::Zumby(d))),
                Err(e) => eprintln!("[zumby-web] línea no válida: {e}"),
            }
        }
        let _ = de_zumby.send_event(Suceso::SinZumby);
    });
    if let Some(s) = salir_tras {
        let proxy = proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(s));
            let _ = proxy.send_event(Suceso::SinZumby);
        });
    }

    let puente = Puente::nuevo(apertura.puede_mandar);
    let v = Rc::new(RefCell::new(Ventana { window, web, barra: None, barra_lista: false, puente, proxy, registro }));
    v.borrow().colocar();
    // Solo con nuestra página: en otra no significaría nada.
    let mut por_probar = if apertura.url == miniapp::URL_PRUEBA { probar } else { Vec::new() };
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let mut v = v.borrow_mut();
        let cerrar = match event {
            Event::UserEvent(Suceso::Pagina(m)) => {
                let Some((evento, datos)) = miniapp::leer(&clave, &m) else { return };
                if registro {
                    eprintln!("← {evento} {datos}");
                }
                if evento == "web_app_ready" {
                    for n in std::mem::take(&mut por_probar) {
                        let _ = v.web.evaluate_script(&format!("probar({n})"));
                    }
                }
                let efectos = v.puente.atender(&evento, &datos);
                v.hacer(efectos)
            }
            Event::UserEvent(Suceso::Barra(que)) if que == "lista" => {
                v.barra_lista = true;
                v.pintar_barra();
                false
            }
            Event::UserEvent(Suceso::Barra(que)) => {
                let efectos = v.puente.pulsado(&que);
                v.hacer(efectos)
            }
            Event::UserEvent(Suceso::Enlace(url)) => {
                let efectos = v.puente.enlace(&url);
                v.hacer(efectos)
            }
            Event::UserEvent(Suceso::Zumby(d)) => {
                let efectos = v.puente.de_zumby(d);
                v.hacer(efectos)
            }
            Event::UserEvent(Suceso::SinZumby) => true,
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => {
                v.colocar();
                false
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                let efectos = v.puente.cerrar();
                v.hacer(efectos)
            }
            _ => false,
        };
        if cerrar {
            *control_flow = ControlFlow::Exit;
        }
    })
}

/// En macOS, ⌘C, ⌘V y compañía son órdenes del menú «Edición»: sin él no llegan a la web.
#[cfg(target_os = "macos")]
fn menu_edicion() {
    use objc2::{MainThreadMarker, MainThreadOnly, sel};
    use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem};
    use objc2_foundation::NSString;
    let Some(mtm) = MainThreadMarker::new() else { return };
    let elemento = |titulo: &str, accion, tecla: &str| {
        let (titulo, tecla) = (NSString::from_str(titulo), NSString::from_str(tecla));
        // SAFETY: son acciones de AppKit que contesta la vista con el foco.
        unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &titulo, accion, &tecla) }
    };
    let menus = [
        ("Zumby", vec![(t!("Cerrar"), sel!(performClose:), "w")]),
        (
            t!("Edición"),
            vec![
                (t!("Deshacer"), sel!(undo:), "z"),
                (t!("Rehacer"), sel!(redo:), "Z"),
                (t!("Cortar"), sel!(cut:), "x"),
                (t!("Copiar"), sel!(copy:), "c"),
                (t!("Pegar"), sel!(paste:), "v"),
                (t!("Seleccionar todo"), sel!(selectAll:), "a"),
            ],
        ),
    ];
    let barra = NSMenu::new(mtm);
    for (titulo, ordenes) in menus {
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(titulo));
        for (nombre, accion, tecla) in ordenes {
            menu.addItem(&elemento(nombre, Some(accion), tecla));
        }
        let hueco = elemento(titulo, None, "");
        hueco.setSubmenu(Some(&menu));
        barra.addItem(&hueco);
    }
    NSApplication::sharedApplication(mtm).setMainMenu(Some(&barra));
}

/// Una clave que no se puede adivinar.
fn clave() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let uno = || RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", uno(), uno())
}

#[cfg(not(target_os = "linux"))]
fn construir(web: wry::WebViewBuilder, window: &Window) -> wry::Result<WebView> {
    web.build_as_child(window)
}

/// En Linux la web ocupa toda la ventana y la barra no sale (las vistas hijas no van en Wayland).
#[cfg(target_os = "linux")]
fn construir(web: wry::WebViewBuilder, window: &Window) -> wry::Result<WebView> {
    use tao::platform::unix::WindowExtUnix;
    use wry::WebViewBuilderExtUnix;
    web.build_gtk(window.default_vbox().expect("tao crea una caja GTK por defecto"))
}
