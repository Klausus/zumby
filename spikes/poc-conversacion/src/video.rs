//! Cómo se abren los vídeos (ajuste del usuario, CLAUDE.md §5):
//! 1. Dentro del chat (por defecto): la ventana se ensancha y el visor (`wry`) va dentro, como
//!    vista nativa hija de la ventana de Slint. En Linux se usa el 2 (las vistas hijas de
//!    WebKitGTK solo funcionan en X11 y necesitan el bucle de GTK).
//! 2. En una ventana aparte: el ejecutable `zumby-web`.
//! 3. Con VLC, si está instalado.
//! 4. En el navegador del sistema.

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

#[derive(Clone)]
pub enum Medio {
    Local(PathBuf),
    YouTube(&'static str),
}

impl Medio {
    fn contenido(&self) -> zumby_web::Contenido {
        match self {
            Medio::Local(ruta) => zumby_web::Contenido::Video(ruta.clone()),
            Medio::YouTube(id) => zumby_web::Contenido::YouTube { id: (*id).into(), directa: true },
        }
    }

    pub fn titulo(&self) -> String {
        self.contenido().titulo()
    }

    fn args_visor(&self) -> Vec<String> {
        match self {
            Medio::Local(ruta) => vec!["video".into(), ruta.to_string_lossy().into_owned()],
            Medio::YouTube(id) => vec!["youtube".into(), (*id).into(), "directa".into()],
        }
    }

    /// Lo que se pasa a VLC o al navegador.
    fn destino(&self) -> String {
        match self {
            Medio::Local(ruta) => ruta.to_string_lossy().into_owned(),
            Medio::YouTube(id) => format!("https://www.youtube.com/watch?v={id}"),
        }
    }
}

/// `zumby-web` está junto a este ejecutable (en la app, junto a `zumby-app`).
fn binario_visor() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("zumby-web"))
}

/// Opción 1: ventana aparte. Registra 15 s de diagnóstico en stderr (prueba de la fase 0).
pub fn abrir_ventana(medio: &Medio, desde: f64) {
    let Some(binario) = binario_visor() else { return };
    let desde = format!("{desde:.1}");
    match Command::new(&binario).args(medio.args_visor()).args(["--desde", &desde, "--diagnostico", "15"]).spawn() {
        Ok(hijo) => eprintln!("[poc] visor en ventana aparte (pid {})", hijo.id()),
        Err(e) => eprintln!("[poc] no se pudo lanzar {}: {e} (¿falta cargo build -p zumby-web?)", binario.display()),
    }
}

/// Opción 1: el visor dentro de la ventana de chat. Uno por ventana.
#[derive(Default)]
pub struct Integrado {
    webview: RefCell<Option<wry::WebView>>,
    medio: RefCell<Option<Medio>>,
    arranque: slint::Timer,
}

impl Integrado {
    /// Crea el webview como vista hija de la ventana, en el rectángulo `hueco` (lógico).
    pub fn abrir(self: &Rc<Self>, ventana: &slint::Window, medio: &Medio, hueco: wry::Rect) -> Result<(), String> {
        self.cerrar();
        let t = Instant::now();
        let webview = zumby_web::preparar(&medio.contenido(), 0.0)
            .with_bounds(hueco)
            .build_as_child(&ventana.window_handle())
            .map_err(|e| e.to_string())?;
        eprintln!("[poc] visor dentro del chat creado en {:?}", t.elapsed());
        *self.webview.borrow_mut() = Some(webview);
        *self.medio.borrow_mut() = Some(medio.clone());

        // WebKit rechaza el play() de la página; el de la app sí vale (ver zumby-web).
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
                        eprintln!("[poc] vídeo en marcha a los {:?}", inicio.elapsed());
                    }
                });
            }
        });
        Ok(())
    }

    pub fn medio(&self) -> Option<Medio> {
        self.medio.borrow().clone()
    }

    /// Pregunta al vídeo por qué segundo va. La respuesta llega en otro momento (y quizá en
    /// otro hilo): `al_saberlo` recibe el segundo.
    pub fn tiempo(&self, al_saberlo: impl Fn(f64) + Send + 'static) {
        match self.webview.borrow().as_ref() {
            Some(webview) => {
                let pedido = webview.evaluate_script_with_callback(zumby_web::SCRIPT_TIEMPO, move |valor| {
                    al_saberlo(valor.trim().parse().unwrap_or(0.0));
                });
                if pedido.is_err() {
                    eprintln!("[poc] no se pudo leer el tiempo del vídeo");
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
        self.medio.borrow_mut().take();
    }
}

/// Dónde está VLC, si está instalado.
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

/// Opción 3: VLC, empezando en el segundo `desde`. Con YouTube, VLC usa su propio extractor,
/// que a veces deja de funcionar.
pub fn abrir_vlc(medio: &Medio, desde: f64) -> Result<(), String> {
    let vlc = vlc().ok_or("VLC no está instalado")?;
    // En macOS se lanza el ejecutable de dentro del .app: con `open -a` los argumentos
    // (como --start-time) se pierden si VLC ya estaba abierto.
    let ejecutable = if cfg!(target_os = "macos") { vlc.join("Contents/MacOS/VLC") } else { vlc };
    Command::new(ejecutable)
        .arg(format!("--start-time={desde:.1}"))
        .arg(medio.destino())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Opción 4: navegador. Un fichero local se abre con el navegador por defecto (no con la
/// aplicación asociada a .mp4, que sería un reproductor).
pub fn abrir_navegador(medio: &Medio) -> Result<(), String> {
    let destino = medio.destino();
    let orden = match medio {
        Medio::YouTube(_) => abrir_url(&destino),
        Medio::Local(_) => abrir_fichero_en_navegador(&destino),
    };
    orden.map(|_| ()).map_err(|e| e.to_string())
}

fn abrir_url(url: &str) -> std::io::Result<Child> {
    if cfg!(target_os = "macos") {
        Command::new("open").arg(url).spawn()
    } else if cfg!(windows) {
        Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn()
    } else {
        Command::new("xdg-open").arg(url).spawn()
    }
}

fn abrir_fichero_en_navegador(ruta: &str) -> std::io::Result<Child> {
    if cfg!(target_os = "macos") {
        // En la app se hará con NSWorkspace desde Rust (objc2); para la prueba basta JXA.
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
        eprintln!("[poc] navegador por defecto: {navegador}");
        Command::new("open").arg("-a").arg(navegador).arg(ruta).spawn()
    } else if cfg!(windows) {
        // Sin probar: Edge viene con Windows 10/11. En la app, el navegador por defecto del registro.
        Command::new("cmd").args(["/C", "start", "", "msedge", ruta]).spawn()
    } else {
        // Sin probar: el .desktop del navegador por defecto.
        let salida = Command::new("xdg-settings").args(["get", "default-web-browser"]).output()?;
        let escritorio = String::from_utf8_lossy(&salida.stdout).trim().to_string();
        Command::new("gtk-launch").arg(escritorio).arg(format!("file://{ruta}")).spawn()
    }
}
