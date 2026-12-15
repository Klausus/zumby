//! Cómo se abren los vídeos (ajuste del usuario, CLAUDE.md §5):
//! 1. En una ventana aparte de `zumby-web`.
//! 2. Acoplado: `zumby-web` sin marco, pegado al borde derecho de la ventana de chat, que lo
//!    mueve y lo redimensiona con ella. En Wayland no se pueden colocar ventanas: se usa el 1.
//! 3. Con VLC, si está instalado.
//! 4. En el navegador del sistema.

use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ModoVideo {
    Ventana,
    Acoplado,
    Vlc,
    Navegador,
}

impl ModoVideo {
    pub fn desde(texto: &str) -> Option<Self> {
        match texto {
            "ventana" => Some(Self::Ventana),
            "acoplado" => Some(Self::Acoplado),
            "vlc" => Some(Self::Vlc),
            "navegador" => Some(Self::Navegador),
            _ => None,
        }
    }
}

pub enum Medio {
    Local(PathBuf),
    YouTube(&'static str),
}

impl Medio {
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

/// Posición y tamaño en píxeles físicos.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Geometria {
    pub x: i32,
    pub y: i32,
    pub ancho: u32,
    pub alto: u32,
}

impl std::fmt::Display for Geometria {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} {} {}", self.x, self.y, self.ancho, self.alto)
    }
}

/// `zumby-web` está junto a este ejecutable (en la app, junto a `zumby-app`).
fn binario_visor() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("zumby-web"))
}

/// Opción 1: ventana aparte. Registra 15 s de diagnóstico en stderr (prueba de la fase 0).
pub fn abrir_ventana(medio: &Medio) {
    let Some(binario) = binario_visor() else { return };
    match Command::new(&binario).args(medio.args_visor()).args(["--diagnostico", "15"]).spawn() {
        Ok(hijo) => eprintln!("[poc] visor en ventana aparte (pid {})", hijo.id()),
        Err(e) => eprintln!("[poc] no se pudo lanzar {}: {e} (¿falta cargo build -p zumby-web?)", binario.display()),
    }
}

/// Opción 2: el visor pegado a una ventana de chat. Uno por ventana.
#[derive(Default)]
pub struct Acoplado {
    visor: RefCell<Option<(Child, ChildStdin)>>,
    vigilancia: slint::Timer,
}

impl Acoplado {
    /// Avisa cuando el visor se cierra por su cuenta (con su ✕).
    pub fn vigilar(self: &Rc<Self>, al_cerrarse: impl Fn() + 'static) {
        let debil = Rc::downgrade(self);
        self.vigilancia.start(slint::TimerMode::Repeated, Duration::from_millis(300), move || {
            let Some(acoplado) = debil.upgrade() else { return };
            if !acoplado.abierto() {
                acoplado.vigilancia.stop();
                al_cerrarse();
            }
        });
    }

    pub fn abrir(&self, medio: &Medio, g: Geometria) {
        self.cerrar();
        let Some(binario) = binario_visor() else { return };
        let hijo = Command::new(&binario)
            .args(medio.args_visor())
            .arg("--acoplado")
            .args(g.to_string().split(' '))
            .args(["--diagnostico", "15"])
            .stdin(Stdio::piped())
            .spawn();
        match hijo {
            Ok(mut hijo) => {
                eprintln!("[poc] visor acoplado (pid {}) en {g}", hijo.id());
                let entrada = hijo.stdin.take().expect("stdin con tubería");
                *self.visor.borrow_mut() = Some((hijo, entrada));
            }
            Err(e) => eprintln!("[poc] no se pudo lanzar {}: {e}", binario.display()),
        }
    }

    pub fn abierto(&self) -> bool {
        let mut visor = self.visor.borrow_mut();
        let sigue = visor.as_mut().is_some_and(|(hijo, _)| matches!(hijo.try_wait(), Ok(None)));
        if !sigue {
            *visor = None;
        }
        sigue
    }

    fn enviar(&self, orden: &str) {
        if let Some((_, entrada)) = self.visor.borrow_mut().as_mut() {
            let _ = writeln!(entrada, "{orden}");
        }
    }

    pub fn mover(&self, g: Geometria) {
        self.enviar(&format!("mover {g}"));
    }

    pub fn mostrar(&self, visible: bool) {
        self.enviar(if visible { "mostrar" } else { "ocultar" });
    }

    pub fn cerrar(&self) {
        if let Some((mut hijo, entrada)) = self.visor.borrow_mut().take() {
            // Al cerrar stdin el visor se cierra solo; se espera en otro hilo.
            drop(entrada);
            std::thread::spawn(move || {
                let _ = hijo.wait();
            });
        }
    }
}

impl Drop for Acoplado {
    fn drop(&mut self) {
        self.cerrar();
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

/// Opción 3: VLC. Con YouTube, VLC usa su propio extractor, que a veces deja de funcionar.
pub fn abrir_vlc(medio: &Medio) -> Result<(), String> {
    let vlc = vlc().ok_or("VLC no está instalado")?;
    let mut orden = if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg("-a").arg(&vlc);
        c
    } else {
        Command::new(&vlc)
    };
    orden.arg(medio.destino()).spawn().map(|_| ()).map_err(|e| e.to_string())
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
