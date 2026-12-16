//! Cómo se abren los vídeos (ajuste "Abrir los vídeos", CLAUDE.md §5). Viene de la prueba de la
//! fase 0 (`spikes/poc-conversacion/src/video.rs`).
//!
//! 1. **Dentro del chat** (por defecto): la ventana se ensancha y el visor (`wry`) va dentro,
//!    como vista nativa hija de la ventana de Slint. En Linux se usa el 2 (las vistas hijas de
//!    WebKitGTK solo funcionan en X11 y necesitan el bucle de GTK).
//! 2. **En una ventana aparte**: el ejecutable `zumby-web`.
//! 3. **Con VLC**, si está instalado.
//! 4. **En el navegador** del sistema.
//!
//! Si una forma falla, se abre en ventana aparte.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ModoVideo {
    Integrado,
    Ventana,
    Vlc,
    Navegador,
}

impl ModoVideo {
    pub fn desde(texto: &str) -> Option<Self> {
        match texto {
            "integrado" => Some(Self::Integrado),
            "ventana" => Some(Self::Ventana),
            "vlc" => Some(Self::Vlc),
            "navegador" => Some(Self::Navegador),
            _ => None,
        }
    }
}

/// El ajuste del usuario (Ajustes › General › Abrir los vídeos). VLC, si no está instalado, pasa a
/// la ventana aparte.
pub fn modo_por_defecto() -> ModoVideo {
    let elegido = crate::APP.with(|a| a.borrow().as_ref().and_then(|app| ModoVideo::desde(&app.prefs().video)));
    match elegido.unwrap_or(ModoVideo::Integrado) {
        ModoVideo::Vlc if vlc().is_none() => ModoVideo::Ventana,
        modo => modo,
    }
}

pub fn titulo(ruta: &Path) -> String {
    zumby_web::Contenido::Video(ruta.to_path_buf()).titulo()
}

/// Opción 2: ventana aparte (`zumby-web video <ruta> --desde S`). Si no está el visor, con la
/// aplicación del sistema.
pub fn abrir_ventana(ruta: &Path, desde: f64) {
    let visor = crate::carpeta_binarios().join(if cfg!(windows) { "zumby-web.exe" } else { "zumby-web" });
    let resultado = if visor.exists() {
        Command::new(&visor)
            .arg("video")
            .arg(ruta)
            .args(["--desde", &format!("{desde:.1}")])
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    } else {
        eprintln!("[zumby] no está {}: se abre con el sistema", visor.display());
        crate::abrir_con_sistema(ruta)
    };
    if let Err(e) = resultado {
        eprintln!("[zumby] no se pudo abrir el vídeo {}: {e}", ruta.display());
    }
}

/// Opción 1: el visor dentro de la ventana de chat. Uno por ventana.
#[derive(Default)]
pub struct Integrado {
    webview: RefCell<Option<wry::WebView>>,
    ruta: RefCell<Option<PathBuf>>,
    arranque: slint::Timer,
}

impl Integrado {
    /// Crea el webview como vista hija de la ventana, en el rectángulo `hueco` (lógico).
    pub fn abrir(self: &Rc<Self>, ventana: &slint::Window, ruta: &Path, hueco: wry::Rect) -> Result<(), String> {
        self.cerrar();
        let webview = zumby_web::preparar(&zumby_web::Contenido::Video(ruta.to_path_buf()), 0.0)
            .with_bounds(hueco)
            .build_as_child(&ventana.window_handle())
            .map_err(|e| e.to_string())?;
        *self.webview.borrow_mut() = Some(webview);
        *self.ruta.borrow_mut() = Some(ruta.to_path_buf());

        // WebKit rechaza el play() de la propia página; el de la app sí vale (§5).
        let sonando = Arc::new(AtomicBool::new(false));
        let debil = Rc::downgrade(self);
        let inicio = Instant::now();
        self.arranque.start(slint::TimerMode::Repeated, Duration::from_millis(500), move || {
            let Some(integrado) = debil.upgrade() else { return };
            if sonando.load(Ordering::Relaxed) || inicio.elapsed() > zumby_web::ARRANQUE {
                integrado.arranque.stop();
                return;
            }
            if let Some(webview) = integrado.webview.borrow().as_ref() {
                let sonando = sonando.clone();
                let _ = webview.evaluate_script_with_callback(zumby_web::SCRIPT_ARRANCAR, move |estado| {
                    if estado.contains("sonando") && !sonando.swap(true, Ordering::Relaxed) {
                        eprintln!("[zumby] vídeo en marcha a los {:?}", inicio.elapsed());
                    }
                });
            }
        });
        Ok(())
    }

    pub fn ruta(&self) -> Option<PathBuf> {
        self.ruta.borrow().clone()
    }

    /// Pregunta al vídeo por qué segundo va. La respuesta llega más tarde (quizá en otro hilo).
    pub fn tiempo(&self, al_saberlo: impl Fn(f64) + Send + 'static) {
        match self.webview.borrow().as_ref() {
            Some(webview) => {
                let pedido = webview.evaluate_script_with_callback(zumby_web::SCRIPT_TIEMPO, move |valor| {
                    al_saberlo(valor.trim().parse().unwrap_or(0.0));
                });
                if pedido.is_err() {
                    eprintln!("[zumby] no se pudo leer el tiempo del vídeo");
                }
            }
            None => al_saberlo(0.0),
        }
    }

    pub fn abierto(&self) -> bool {
        self.webview.borrow().is_some()
    }

    pub fn colocar(&self, hueco: wry::Rect) {
        if let Some(webview) = self.webview.borrow().as_ref() {
            let _ = webview.set_bounds(hueco);
        }
    }

    /// Destruye el webview (no se oculta: así deja de gastar).
    pub fn cerrar(&self) {
        self.arranque.stop();
        self.webview.borrow_mut().take();
        self.ruta.borrow_mut().take();
    }
}

/// VLC instalado (en `/Applications`, `Program Files\VideoLAN` o el `PATH`).
pub fn vlc() -> Option<PathBuf> {
    let candidatas: Vec<PathBuf> = if cfg!(target_os = "macos") {
        let mut v = vec![PathBuf::from("/Applications/VLC.app")];
        if let Some(casa) = std::env::var_os("HOME") {
            v.push(Path::new(&casa).join("Applications/VLC.app"));
        }
        v
    } else if cfg!(windows) {
        ["ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .filter_map(std::env::var_os)
            .map(|p| Path::new(&p).join("VideoLAN/VLC/vlc.exe"))
            .collect()
    } else {
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).map(|d| d.join("vlc")).collect()).unwrap_or_default()
    };
    candidatas.into_iter().find(|p| p.exists())
}

/// Opción 3: VLC, empezando en el segundo `desde`.
pub fn abrir_vlc(ruta: &Path, desde: f64) -> Result<(), String> {
    let vlc = vlc().ok_or("VLC no está instalado")?;
    // En macOS se lanza el ejecutable de dentro del .app: con `open -a` los argumentos
    // (como --start-time) se pierden si VLC ya estaba abierto.
    let ejecutable = if cfg!(target_os = "macos") { vlc.join("Contents/MacOS/VLC") } else { vlc };
    Command::new(ejecutable)
        .arg(format!("--start-time={desde:.1}"))
        .arg(ruta)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Opción 4: el navegador por defecto (no la aplicación asociada a .mp4, que sería un
/// reproductor).
pub fn abrir_navegador(ruta: &Path) -> Result<(), String> {
    abrir_fichero_en_navegador(ruta).map(|_| ()).map_err(|e| e.to_string())
}

fn abrir_fichero_en_navegador(ruta: &Path) -> std::io::Result<Child> {
    if cfg!(target_os = "macos") {
        // TODO: con NSWorkspace desde Rust (objc2) en lugar de JXA.
        let navegador = Command::new("osascript")
            .args([
                "-l",
                "JavaScript",
                "-e",
                "ObjC.import('AppKit'); $.NSWorkspace.sharedWorkspace.URLForApplicationToOpenURL(\
                 $.NSURL.URLWithString('https://example.com')).path.js",
            ])
            .output()?;
        let navegador = String::from_utf8_lossy(&navegador.stdout).trim().to_string();
        Command::new("open").arg("-a").arg(navegador).arg(ruta).spawn()
    } else if cfg!(windows) {
        // Sin probar: Edge viene con Windows 10/11.
        Command::new("cmd").args(["/C", "start", "", "msedge"]).arg(ruta).spawn()
    } else {
        // Sin probar: el .desktop del navegador por defecto.
        let salida = Command::new("xdg-settings").args(["get", "default-web-browser"]).output()?;
        let escritorio = String::from_utf8_lossy(&salida.stdout).trim().to_string();
        Command::new("gtk-launch").arg(escritorio).arg(format!("file://{}", ruta.display())).spawn()
    }
}
