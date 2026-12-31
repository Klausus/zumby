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

/// Lo que se abre: un fichero descargado o un vídeo de YouTube.
#[derive(Clone, Debug, PartialEq)]
pub enum Video {
    Fichero(PathBuf),
    YouTube { id: String, titulo: String },
}

impl Video {
    pub fn titulo(&self) -> String {
        match self {
            Self::YouTube { titulo, .. } if !titulo.is_empty() => format!("YouTube · {titulo}"),
            _ => self.contenido().titulo(),
        }
    }

    fn contenido(&self) -> zumby_web::Contenido {
        match self {
            Self::Fichero(ruta) => zumby_web::Contenido::Video(ruta.clone()),
            // Directa: dentro de un iframe da el error 153 (§5).
            Self::YouTube { id, .. } => zumby_web::Contenido::YouTube { id: id.clone(), directa: true },
        }
    }
}

/// La página de un vídeo de YouTube, empezando en `desde`.
fn url_youtube(id: &str, desde: f64) -> String {
    let desde = desde.max(0.0) as u64;
    let tiempo = if desde > 0 { format!("&t={desde}s") } else { String::new() };
    format!("https://www.youtube.com/watch?v={id}{tiempo}")
}

/// Opción 2: ventana aparte (`zumby-web video <ruta> --desde S`). Si no está el visor, con la
/// aplicación del sistema.
pub fn abrir_ventana(video: &Video, desde: f64) {
    let visor = crate::carpeta_binarios().join(if cfg!(windows) { "zumby-web.exe" } else { "zumby-web" });
    let resultado = if visor.exists() {
        let mut orden = Command::new(&visor);
        orden.env(zumby_i18n::VARIABLE, zumby_i18n::actual().codigo());
        match video {
            Video::Fichero(ruta) => orden.arg("video").arg(ruta),
            Video::YouTube { id, .. } => orden.args(["youtube", id, "directa"]),
        };
        orden.args(["--desde", &format!("{desde:.1}")]).spawn().map(|_| ()).map_err(|e| e.to_string())
    } else {
        eprintln!("[zumby] no está {}: se abre con el sistema", visor.display());
        match video {
            Video::Fichero(ruta) => crate::abrir_con_sistema(ruta),
            Video::YouTube { id, .. } => {
                crate::abrir_enlace(&url_youtube(id, desde));
                Ok(())
            }
        }
    };
    if let Err(e) = resultado {
        eprintln!("[zumby] no se pudo abrir el vídeo {video:?}: {e}");
    }
}

/// Opción 1: el visor dentro de la ventana de chat. Uno por ventana.
#[derive(Default)]
pub struct Integrado {
    webview: RefCell<Option<wry::WebView>>,
    video: RefCell<Option<Video>>,
    arranque: slint::Timer,
}

impl Integrado {
    /// Crea el webview como vista hija de la ventana, en el rectángulo `hueco` (lógico).
    pub fn abrir(
        self: &Rc<Self>,
        ventana: &slint::Window,
        video: &Video,
        desde: f64,
        hueco: wry::Rect,
    ) -> Result<(), String> {
        self.cerrar();
        let webview = zumby_web::preparar(&video.contenido(), desde)
            .with_bounds(hueco)
            .build_as_child(&ventana.window_handle())
            .map_err(|e| e.to_string())?;
        *self.webview.borrow_mut() = Some(webview);
        *self.video.borrow_mut() = Some(video.clone());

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

    pub fn video(&self) -> Option<Video> {
        self.video.borrow().clone()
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

    /// Por qué segundo va y si ha terminado. La respuesta llega más tarde (quizá en otro hilo).
    pub fn estado(&self, al_saberlo: impl Fn(f64, bool) + Send + 'static) {
        const SCRIPT: &str = r#"(() => { const v = document.querySelector("video"); return v ? (v.ended ? -1 : v.currentTime) : 0; })()"#;
        if let Some(webview) = self.webview.borrow().as_ref() {
            let _ = webview.evaluate_script_with_callback(SCRIPT, move |valor| {
                let segundo: f64 = valor.trim().parse().unwrap_or(0.0);
                al_saberlo(if segundo < 0.0 { f64::MAX } else { segundo }, segundo < 0.0);
            });
        }
    }

    pub fn pausar(&self, si: bool) {
        self.ejecutar(if si { "v.pause()" } else { "v.ended || v.play()" });
    }

    pub fn silenciar(&self, si: bool) {
        self.ejecutar(if si { "v.muted = true" } else { "v.muted = false" });
    }

    /// Algo con el vídeo (`v`) de la página.
    fn ejecutar(&self, orden: &str) {
        if let Some(webview) = self.webview.borrow().as_ref() {
            let _ = webview.evaluate_script(&format!(
                r#"(() => {{ const v = document.querySelector("video"); if (v) {{ {orden}; }} }})()"#
            ));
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
        // Antes, que se calle: WebKit puede tardar en soltarlo.
        self.pausar(true);
        self.webview.borrow_mut().take();
        self.video.borrow_mut().take();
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
pub fn abrir_vlc(video: &Video, desde: f64) -> Result<(), String> {
    let vlc = vlc().ok_or(zumby_i18n::t!("VLC no está instalado"))?;
    // En macOS se lanza el ejecutable de dentro del .app: con `open -a` los argumentos
    // (como --start-time) se pierden si VLC ya estaba abierto.
    let ejecutable = if cfg!(target_os = "macos") { vlc.join("Contents/MacOS/VLC") } else { vlc };
    let mut orden = Command::new(ejecutable);
    orden.arg(format!("--start-time={desde:.1}"));
    match video {
        Video::Fichero(ruta) => orden.arg(ruta),
        // Depende del extractor de VLC, que a veces falla (§5).
        Video::YouTube { id, .. } => orden.arg(url_youtube(id, 0.0)),
    };
    orden.spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Opción 4: el navegador por defecto (no la aplicación asociada a .mp4, que sería un
/// reproductor).
pub fn abrir_navegador(video: &Video, desde: f64) -> Result<(), String> {
    match video {
        Video::Fichero(ruta) => abrir_fichero_en_navegador(ruta).map(|_| ()).map_err(|e| e.to_string()),
        Video::YouTube { id, .. } => {
            crate::abrir_enlace(&url_youtube(id, desde));
            Ok(())
        }
    }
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
