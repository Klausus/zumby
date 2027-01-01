//! Actualizaciones (CLAUDE.md §16): buscarlas al arrancar y una vez al día, o a mano en Ajustes ›
//! General; se descargan solas y se instalan al pulsar «Reiniciar y actualizar». Las comprobaciones
//! (versión más nueva, firma y repositorio oficial) son las de `zumby-actualizar`, las mismas en los dos
//! casos; el cambio de la app lo hace `sustituir.rs`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use slint::{ComponentHandle, Global, ModelRc, SharedString, Timer, TimerMode, VecModel};
use zumby_actualizar::{Descargada, Equipo, Error, Origen, Version};
use zumby_i18n::t;

use crate::{Actualizacion, App, VERSION};

const IDENTIFICADOR: &str =
    if cfg!(feature = "actualizar-pruebas") { "dev.klausus.zumby-prueba" } else { "dev.klausus.zumby" };
const WEB: &str = "https://zumby.klausus.dev/";
const CADA: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Default)]
enum Fase {
    #[default]
    Nada,
    Buscando,
    AlDia,
    /// La versión y cuánto lleva (de 0 a 1).
    Descargando(Version, f32),
    /// Sin la descarga, solo para ver la interfaz (`probar`).
    Lista(Version, Option<Box<Descargada>>),
    Preparando(Version),
    /// Lo que ha pasado y si se puede bajar de la web.
    Error(String, bool),
}

type Pintar = Box<dyn Fn(&Estado) -> bool>;

#[derive(Default)]
struct Estado {
    fase: Fase,
    novedades: Vec<String>,
    /// Hay quien la ponga: está instalada, en macOS.
    disponible: bool,
    /// «Luego»: la tira no vuelve a salir hasta que se abra Zumby otra vez.
    oculta: bool,
    ventanas: Vec<Pintar>,
    reloj: Timer,
    ultima: Option<SystemTime>,
}

thread_local! {
    static ESTADO: RefCell<Estado> = RefCell::default();
}

/// Las ventanas que enseñan las actualizaciones: Ajustes, la lista y el modo lite.
pub fn vestir<C>(ventana: &C)
where
    C: ComponentHandle + 'static,
    for<'a> Actualizacion<'a>: Global<'a, C>,
{
    let g = ventana.global::<Actualizacion>();
    g.on_buscar(|| con_app(|app| buscar(app, true)));
    g.on_instalar(|| con_app(instalar));
    g.on_ocultar(|| cambiar(|e| e.oculta = true));
    g.on_abrir_web(|| {
        if let Err(e) = crate::abrir_con_sistema(Path::new(WEB)) {
            eprintln!("[zumby] no se pudo abrir la web: {e}");
        }
    });
    let debil = ventana.as_weak();
    let pintar: Pintar = Box::new(move |e| debil.upgrade().map(|v| pintar(&v.global::<Actualizacion>(), e)).is_some());
    ESTADO.with_borrow_mut(|e| {
        pintar(e);
        e.ventanas.push(pintar);
    });
}

fn pintar(g: &Actualizacion, e: &Estado) {
    let (fase, version, texto) = match &e.fase {
        Fase::Nada => ("", None, String::new()),
        Fase::Buscando => ("buscando", None, t!("Buscando…").into()),
        Fase::AlDia => ("al-dia", None, t!("Tienes la última versión.").into()),
        Fase::Descargando(v, a) => {
            ("descargando", Some(*v), t!("Descargando Zumby {v}… {} %", (a * 100.0).floor() as u32))
        }
        Fase::Lista(v, _) => ("lista", Some(*v), t!("Zumby {v} está lista.")),
        Fase::Preparando(v) => ("preparando", Some(*v), t!("Preparando Zumby {v}…")),
        Fase::Error(texto, _) => ("error", None, texto.clone()),
    };
    g.set_disponible(e.disponible);
    g.set_fase(fase.into());
    g.set_version(version.map(|v| v.to_string()).unwrap_or_default().into());
    g.set_texto(texto.into());
    g.set_avance(if let Fase::Descargando(_, a) = e.fase { a } else { 0.0 });
    g.set_desde_la_web(matches!(e.fase, Fase::Error(_, true)));
    g.set_tira(!e.oculta && matches!(e.fase, Fase::Lista(..) | Fase::Preparando(_)));
    let novedades: Vec<SharedString> = e.novedades.iter().map(SharedString::from).collect();
    g.set_novedades(ModelRc::new(VecModel::from(novedades)));
}

/// Cambia algo y lo pinta en todas las ventanas.
fn cambiar(que: impl FnOnce(&mut Estado)) {
    ESTADO.with_borrow_mut(|e| {
        que(e);
        let mut ventanas = std::mem::take(&mut e.ventanas);
        ventanas.retain(|v| v(e));
        e.ventanas = ventanas;
    });
}

/// Otra vez, en el idioma de ahora.
pub fn repintar() {
    cambiar(|_| {});
}

fn con_app(que: impl FnOnce(&Rc<App>)) {
    if let Some(app) = crate::APP.with(|a| a.borrow().clone()) {
        que(&app);
    }
}

/// De un hilo a la interfaz.
fn en_la_interfaz(que: impl FnOnce(&Rc<App>) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || con_app(que));
}

fn carpeta(datos: &Path) -> PathBuf {
    datos.join("actualizacion")
}

/// Al arrancar. Solo la app instalada puede actualizarse.
pub fn empezar(app: &Rc<App>) {
    if !(cfg!(target_os = "macos") && crate::sistema::instalada()) {
        return;
    }
    let c = carpeta(&app.datos);
    let fallo = std::fs::read_to_string(c.join("fallo")).unwrap_or_default();
    // Se dice una vez; que no se ofrezca sola se recuerda.
    let avisar = !fallo.is_empty() && !c.join("fallo-dicho").exists();
    if avisar {
        let _ = std::fs::write(c.join("fallo-dicho"), "");
    }
    cambiar(|e| {
        e.disponible = true;
        if avisar {
            let texto = t!("Zumby {} no se ha podido poner y se ha vuelto a la {}.", fallo, VERSION);
            e.fase = Fase::Error(texto, true);
        }
    });
    // Ya hay ventanas: quien la ha abierto al actualizar puede irse.
    #[cfg(target_os = "macos")]
    {
        let datos = app.datos.clone();
        Timer::single_shot(Duration::from_secs(4), move || crate::sustituir::arranco(&datos));
    }
    // Cada hora se mira si ya ha pasado un día: así también cuenta el tiempo suspendido.
    ESTADO.with_borrow(|e| {
        e.reloj.start(TimerMode::Repeated, Duration::from_secs(60 * 60), || con_app(|app| buscar(app, false)));
    });
    Timer::single_shot(Duration::from_secs(20), || con_app(|app| buscar(app, false)));
}

/// Busca y, si hay una nueva, la descarga. `a_mano`: la ha pedido el usuario. Las comprobaciones son
/// las mismas; solo cambia que se dice lo que pasa aunque no haya ninguna o falle.
fn buscar(app: &Rc<App>, a_mano: bool) {
    let toca = ESTADO.with_borrow(|e| {
        let libre = matches!(e.fase, Fase::Nada | Fase::AlDia | Fase::Error(..));
        let hoy = e.ultima.is_some_and(|u| u.elapsed().is_ok_and(|hace| hace < CADA));
        e.disponible && libre && (a_mano || (!hoy && app.prefs().buscar_actualizaciones))
    });
    if !toca {
        return;
    }
    cambiar(|e| {
        e.ultima = Some(SystemTime::now());
        if a_mano {
            e.fase = Fase::Buscando;
        }
    });
    let c = carpeta(&app.datos);
    let hecho = std::thread::Builder::new().name("actualizar".into()).spawn(move || {
        let fallo = if a_mano { String::new() } else { std::fs::read_to_string(c.join("fallo")).unwrap_or_default() };
        let r = buscar_y_descargar(&c, &fallo);
        if let Err(e) = &r {
            eprintln!("[zumby] actualizaciones: {e}");
        }
        en_la_interfaz(move |_| {
            cambiar(|e| match r {
                Ok(Some(d)) => {
                    eprintln!("[zumby] actualizaciones: la {} está lista", d.nueva.version);
                    e.novedades = d.nueva.novedades(zumby_i18n::actual().codigo()).to_vec();
                    e.fase = Fase::Lista(d.nueva.version, Some(Box::new(d)));
                }
                Ok(None) if a_mano => e.fase = Fase::AlDia,
                // Sin conexión se volverá a probar. Lo demás no es normal: se dice siempre.
                Err(error) if a_mano || !matches!(error, Error::Red(_)) => {
                    e.fase = Fase::Error(explicar(&error), false);
                }
                _ => {
                    if matches!(e.fase, Fase::Descargando(..) | Fase::Buscando) {
                        e.fase = Fase::Nada;
                    }
                    // Sin conexión, otra vez dentro de una hora.
                    if matches!(r, Err(Error::Red(_))) {
                        e.ultima = None;
                    }
                }
            });
        });
    });
    if let Err(e) = hecho {
        cambiar(|s| s.fase = Fase::Error(e.to_string(), true));
    }
}

fn buscar_y_descargar(c: &Path, fallo: &str) -> Result<Option<Descargada>, Error> {
    let Some(nueva) = zumby_actualizar::buscar(&origen(c), &equipo())? else {
        limpiar(c, None);
        return Ok(None);
    };
    if nueva.version.to_string() == fallo {
        return Ok(None);
    }
    limpiar(c, Some(nueva.version));
    let version = nueva.version;
    let mut dicho = -1.0;
    let mut avance = move |llevo: u64, total: u64| {
        let a = llevo as f32 / total.max(1) as f32;
        if a - dicho >= 0.01 {
            dicho = a;
            en_la_interfaz(move |_| cambiar(|e| e.fase = Fase::Descargando(version, a)));
        }
    };
    let total = nueva.tamano;
    nueva.descargar(c, |llevo| avance(llevo, total)).map(Some)
}

/// Lo de otras veces: las descargas que ya no sirven y lo que dejó un cambio a medias.
fn limpiar(c: &Path, menos: Option<Version>) {
    for f in std::fs::read_dir(c).into_iter().flatten().flatten() {
        let nombre = f.file_name().to_string_lossy().into_owned();
        let sirve = menos.is_some_and(|v| nombre.starts_with(&format!("Zumby-{v}-")));
        if f.path().is_dir() {
            let _ = std::fs::remove_dir_all(f.path());
        } else if !sirve && !nombre.starts_with("fallo") {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

#[cfg(not(feature = "actualizar-pruebas"))]
fn origen(_: &Path) -> Origen {
    Origen::oficial()
}

/// El servidor y la clave de `herramientas/probar-actualizacion.sh`.
#[cfg(feature = "actualizar-pruebas")]
fn origen(c: &Path) -> Origen {
    let leer = |f: &str| std::fs::read_to_string(c.with_file_name(f)).unwrap_or_default();
    Origen::de_pruebas(leer("prueba-servidor").trim(), leer("prueba-clave").trim())
}

fn equipo() -> Equipo {
    let sistema = match std::env::consts::ARCH {
        "aarch64" => format!("{}-arm64", std::env::consts::OS),
        otra => format!("{}-{otra}", std::env::consts::OS),
    };
    Equipo {
        version: Version::leer(VERSION).unwrap_or(Version(0, 0, 0)),
        sistema,
        version_sistema: orden("/usr/bin/sw_vers", &["-productVersion"]).unwrap_or_default(),
    }
}

fn explicar(e: &Error) -> String {
    match e {
        Error::Red(_) => t!("No se ha podido buscar. Revisa la conexión y prueba otra vez.").into(),
        Error::Firma(_) => t!("Lo publicado no lleva una firma válida de Zumby: no se instala nada.").into(),
        Error::Origen(_) => t!("La descarga no viene del repositorio oficial de Zumby: no se instala.").into(),
        Error::Disco(e) => t!("No se ha podido guardar la actualización: {e}"),
    }
}

/// «Reiniciar y actualizar»: la saca del `.dmg`, la comprueba otra vez y cierra Zumby, que la pone al
/// terminar (`main`).
fn instalar(app: &Rc<App>) {
    let Some(d) = ESTADO.with_borrow(|e| if let Fase::Lista(_, d) = &e.fase { d.clone() } else { None }) else {
        return;
    };
    cambiar(|e| {
        e.fase = Fase::Preparando(d.nueva.version);
        e.oculta = false;
    });
    let c = carpeta(&app.datos);
    let _ = std::thread::Builder::new().name("actualizar".into()).spawn(move || {
        let r = preparar(&d, &c);
        en_la_interfaz(move |app| match r {
            Ok((actual, nueva)) => {
                *app.relevo.borrow_mut() = Some((actual, nueva));
                let _ = slint::quit_event_loop();
            }
            Err(e) => {
                eprintln!("[zumby] actualizaciones: {e}");
                cambiar(|s| s.fase = Fase::Error(t!("No se ha podido actualizar: {e}"), true));
            }
        });
    });
}

/// La app de ahora y la nueva, ya fuera del `.dmg`.
fn preparar(d: &Descargada, c: &Path) -> Result<(PathBuf, PathBuf), String> {
    let actual = app_actual().ok_or_else(|| t!("Zumby no está instalada").to_string())?;
    if !se_puede_cambiar(&actual, c) {
        return Err(t!("no hay permiso para cambiarla donde está").into());
    }
    // Ha podido pasar un rato desde la descarga.
    d.comprobar().map_err(|e| explicar(&e))?;
    let (montaje, carpeta_nueva) = (c.join("montaje"), c.join("nueva"));
    let _ = std::fs::remove_dir_all(&carpeta_nueva);
    std::fs::create_dir_all(&carpeta_nueva).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&montaje).map_err(|e| e.to_string())?;
    let nueva = carpeta_nueva.join("Zumby.app");
    let (m, r, n) = (montaje.to_string_lossy(), d.ruta.to_string_lossy(), nueva.to_string_lossy());
    // Por si se quedó montado de otra vez.
    let _ = orden("/usr/bin/hdiutil", &["detach", "-quiet", "-force", &m]);
    let sin_abrir = ["attach", "-quiet", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint", &m, &r];
    orden("/usr/bin/hdiutil", &sin_abrir)?;
    let copiada = orden("/usr/bin/ditto", &[&montaje.join("Zumby.app").to_string_lossy(), &n]);
    if orden("/usr/bin/hdiutil", &["detach", "-quiet", &m]).is_err() {
        let _ = orden("/usr/bin/hdiutil", &["detach", "-quiet", "-force", &m]);
    }
    copiada?;
    orden("/usr/bin/codesign", &["--verify", "--deep", "--strict", &n])?;
    let (id, version) = (dato(&nueva, "CFBundleIdentifier"), dato(&nueva, "CFBundleShortVersionString"));
    if id.as_deref() != Some(IDENTIFICADOR) || version != Some(d.nueva.version.to_string()) {
        return Err(t!("lo descargado no es la versión anunciada").into());
    }
    Ok((actual, nueva))
}

/// Un dato de `Info.plist`.
pub fn dato(app: &Path, clave: &str) -> Option<String> {
    let plist = app.join("Contents/Info.plist");
    orden("/usr/bin/plutil", &["-extract", clave, "raw", "-o", "-", &plist.to_string_lossy()]).ok()
}

/// La `.app` que se está ejecutando.
fn app_actual() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    exe.ancestors().find(|r| r.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)
}

/// Se puede escribir donde está y en ella, y en el mismo disco que los datos (el intercambio lo pide).
#[cfg(unix)]
fn se_puede_cambiar(app: &Path, c: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let escribir = |r: &Path| {
        // SAFETY: la ruta termina en cero.
        std::ffi::CString::new(r.as_os_str().as_bytes())
            .is_ok_and(|r| unsafe { libc::access(r.as_ptr(), libc::W_OK) } == 0)
    };
    let disco = |r: &Path| r.metadata().map(|m| m.dev()).ok();
    app.parent().is_some_and(escribir) && escribir(app) && disco(app).is_some() && disco(app) == disco(c)
}

#[cfg(not(unix))]
fn se_puede_cambiar(_: &Path, _: &Path) -> bool {
    false
}

/// Ejecuta un programa del sistema y da lo que escribe.
fn orden(programa: &str, argumentos: &[&str]) -> Result<String, String> {
    let s = Command::new(programa).args(argumentos).output().map_err(|e| e.to_string())?;
    if !s.status.success() {
        let nombre = programa.rsplit('/').next().unwrap_or_default();
        return Err(format!("{nombre}: {}", String::from_utf8_lossy(&s.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&s.stdout).trim().to_string())
}

/// Para ver la interfaz sin nada publicado (`--accion actualizar:FASE`). Con `sola`, busca ya y, si hay
/// una, la instala.
pub fn probar(fase: &str) {
    if cfg!(feature = "actualizar-pruebas") && fase == "sola" {
        Timer::single_shot(Duration::from_secs(6), || con_app(|app| buscar(app, false)));
        let espera = Timer::default();
        espera.start(TimerMode::Repeated, Duration::from_millis(300), || con_app(instalar));
        return std::mem::forget(espera);
    }
    let v = Version(0, 2, 0);
    cambiar(|e| {
        e.disponible = true;
        e.novedades = vec!["Zumby se actualiza sola.".into(), "Arreglado un fallo al abrir los vídeos.".into()];
        e.fase = match fase {
            "buscando" => Fase::Buscando,
            "al-dia" => Fase::AlDia,
            "descargando" => Fase::Descargando(v, 0.42),
            "lista" => Fase::Lista(v, None),
            "preparando" => Fase::Preparando(v),
            "error" => Fase::Error(explicar(&Error::Firma(String::new())), true),
            _ => Fase::Nada,
        };
    });
}
